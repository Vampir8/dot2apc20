use crate::mapping::{
    CUE_LEVEL_CC, EditShortcuts, Mapping, Model, PLAYBACK_NOTES, SCENE_NOTES, cue_level_delta,
};
use crate::{apc60, api};
use anyhow::{Context, Result, bail};
use futures_util::{SinkExt, StreamExt};
use midir::{MidiInput, MidiInputConnection, MidiOutput, MidiOutputConnection};
use serde_json::{Value, json};
use std::collections::{BTreeMap, VecDeque};
use std::future::pending;
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::{net::TcpStream, sync::mpsc, task::JoinHandle as Task, time};
use tokio_tungstenite::{
    MaybeTlsStream, WebSocketStream, client_async, connect_async,
    tungstenite::{Message, client::IntoClientRequest},
};

type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;
type MidiEvent = (u64, [u8; 3]);
const IO_TIMEOUT: Duration = Duration::from_secs(2);

pub struct Settings {
    pub address: String,
    pub password: String,
}

pub enum Action {
    Connect(Settings),
    Disconnect,
    SetWing(u64, Option<u8>),
    Shutdown,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConnectedDevice {
    pub id: u64,
    pub model: Model,
    pub wing: Option<u8>,
    pub name: String,
    pub midi: DeviceState,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LogEvent {
    id: u64,
    pub elapsed: Duration,
    pub device: Option<u64>,
    pub source: String,
    pub midi: Option<(Model, [u8; 3])>,
    pub detail: String,
    pub sent: bool,
    pub observed: bool,
}

struct Outgoing {
    message: Value,
    event: Option<u64>,
}

impl From<Value> for Outgoing {
    fn from(message: Value) -> Self {
        Self {
            message,
            event: None,
        }
    }
}

#[derive(Default)]
struct Journal {
    rows: VecDeque<LogEvent>,
    sequence: u64,
}

impl Journal {
    fn push(&mut self, mut entry: LogEvent) -> u64 {
        self.sequence += 1;
        entry.id = self.sequence;
        let is_repeat = self.rows.front().is_some_and(|latest| {
            entry.device == latest.device
                && match (entry.midi, latest.midi) {
                    (Some((_, [status, cc, _])), Some((_, [old_status, old_cc, _]))) => {
                        status & 0xf0 == 0xb0
                            && status == old_status
                            && cc == old_cc
                            && entry.elapsed.saturating_sub(latest.elapsed)
                                < Duration::from_millis(160)
                    }
                    _ => false,
                }
        });
        if is_repeat {
            self.rows.pop_front();
        }
        self.rows.push_front(entry);
        self.rows.truncate(120);
        self.sequence
    }

    fn sent(&mut self, id: u64, sent: bool) {
        if let Some(item) = self.rows.iter_mut().find(|row| row.id == id) {
            item.sent = sent;
            if !sent {
                item.detail = format!("Błąd wysyłki · {}", item.detail);
            }
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DeviceState {
    pub port: Option<String>,
    pub issue: Option<String>,
    pub page: u8,
    pub paired: bool,
    pub page_light: Option<[u8; 3]>,
    pub received: u64,
    pub last: Option<[u8; 3]>,
    pub last_pressed: Option<(u8, u8)>,
    pub cue_delta: Option<i8>,
    playback_lights: [[u8; 8]; PLAYBACK_NOTES.len() + SCENE_NOTES.len() + 3],
    keys: BTreeMap<(u8, u8), KeyState>,
    controls: BTreeMap<(u8, u8), u8>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyState {
    Down,
    Released(Instant),
}

impl DeviceState {
    fn playback_row(note: u8) -> Option<usize> {
        PLAYBACK_NOTES
            .iter()
            .chain(&SCENE_NOTES)
            .chain(&[48, 49, 50])
            .position(|&entry| entry == note)
    }

    pub fn playback_light(&self, channel: u8, note: u8) -> u8 {
        Self::playback_row(note)
            .and_then(|row| self.playback_lights[row].get(usize::from(channel)))
            .copied()
            .unwrap_or_default()
    }

    pub fn playback_is_blinking(&self) -> bool {
        self.playback_lights
            .iter()
            .flatten()
            .any(|value| matches!(value, 2 | 4 | 6))
    }

    fn record_playback_light(&mut self, [status, note, velocity]: [u8; 3]) {
        if let Some(row) = Self::playback_row(note) {
            self.playback_lights[row][usize::from(status & 7)] = velocity;
        }
    }

    pub fn key(&self, channel: u8, note: u8) -> Option<KeyState> {
        self.keys.get(&(channel, note)).copied()
    }

    pub fn control(&self, channel: u8, cc: u8) -> Option<u8> {
        self.controls.get(&(channel, cc)).copied()
    }

    fn record(&mut self, [status, key, value]: [u8; 3], now: Instant) {
        let id = (status & 15, key);
        self.received += 1;
        self.last = Some([status, key, value]);
        match status & 0xf0 {
            0x90 if value != 0 => {
                self.keys.insert(id, KeyState::Down);
                self.last_pressed = Some(id);
            }
            0x80 | 0x90 if self.keys.get(&id) == Some(&KeyState::Down) => {
                self.keys.insert(id, KeyState::Released(now));
            }
            0xb0 => {
                self.controls.insert(id, value);
                if key == CUE_LEVEL_CC && value != 0 {
                    self.cue_delta = Some(cue_level_delta(value));
                }
            }
            _ => {}
        }
    }

    fn expire_releases(&mut self, now: Instant) {
        self.keys.retain(|_, state| match state {
            KeyState::Down => true,
            KeyState::Released(at) => now.duration_since(*at) < Duration::from_millis(220),
        });
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LinkState {
    Offline,
    Connecting,
    SigningIn,
    Online(i64),
    Retrying(String),
    Rejected(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Status {
    pub link: LinkState,
    pub devices: Vec<ConnectedDevice>,
    pub events: Vec<LogEvent>,
    pub midi_issue: Option<String>,
    pub sent: u64,
    pub api_address: Option<SocketAddr>,
    pub api_issue: Option<String>,
    pub api_clients: BTreeMap<u64, String>,
    pub api_events: Vec<LogEvent>,
}

pub struct Bridge {
    pub actions: mpsc::UnboundedSender<Action>,
    pub status: Arc<Mutex<Status>>,
    worker: JoinHandle<()>,
}

impl Bridge {
    pub fn start() -> Result<Self> {
        Self::start_on(api::PORT)
    }

    fn start_on(api_port: u16) -> Result<Self> {
        let (actions, inbox) = mpsc::unbounded_channel();
        let status = Arc::new(Mutex::new(Status {
            link: LinkState::Offline,
            devices: Default::default(),
            events: Default::default(),
            midi_issue: None,
            sent: 0,
            api_address: None,
            api_issue: None,
            api_clients: Default::default(),
            api_events: Default::default(),
        }));
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        let shared = status.clone();
        let worker = std::thread::Builder::new()
            .name("dot2-midi".into())
            .spawn(move || runtime.block_on(run(inbox, shared, api_port)))?;
        Ok(Self {
            actions,
            status,
            worker,
        })
    }

    pub fn shutdown(self) {
        let _ = self.actions.send(Action::Shutdown);
        let _ = self.worker.join();
    }
}

struct Device {
    state: ConnectedDevice,
    input_id: String,
    output_id: Option<String>,
    input: Option<MidiInputConnection<()>>,
    output: Option<MidiOutputConnection>,
    mapping: Mapping,
    ready_at: Instant,
    initialized: bool,
    leds: [[Option<u8>; 128]; 8],
}

impl Device {
    fn led(&mut self, message: [u8; 3]) {
        let [status, note, velocity] = message;
        let cached = &mut self.leds[usize::from(status & 7)][usize::from(note)];
        if let Some(output) = &mut self.output
            && *cached != Some(velocity)
        {
            if output.send(&message).is_ok() {
                *cached = Some(velocity);
            } else {
                self.output = None;
            }
        }
    }

    fn echo_knob(&mut self, channel: u8, controller: u8, value: u8) {
        if let Some(output) = &mut self.output
            && output.send(&[0xb0 | channel, controller, value]).is_err()
        {
            self.output = None;
        }
    }

    fn clear(&mut self) {
        self.clear_playbacks();
        if self.state.model == Model::Apc20 {
            for note in 0..90 {
                self.led([0x90, note, 0]);
            }
        }
        for channel in 0..8 {
            for note in 48..=51 {
                self.led([0x90 | channel, note, 0]);
            }
        }
        for note in 82..=86 {
            self.led([0x90, note, 0]);
        }
        self.led([0x90, 80, 0]);
    }

    fn clear_playbacks(&mut self) {
        self.state.midi.playback_lights = Default::default();
        for channel in 0..8 {
            for note in PLAYBACK_NOTES {
                self.led([0x90 | channel, note, 0]);
            }
            for note in 48..=50 {
                self.led([0x90 | channel, note, 0]);
            }
        }
        if self.state.model == Model::Apc20 {
            for note in SCENE_NOTES {
                self.led([0x90, note, 0]);
            }
        }
    }

    fn idle_lights(&mut self) {
        self.leds = [[None; 128]; 8];
        self.clear();
        if self.state.model == Model::Apc40 {
            self.mapping.encoders.reset_hardware();
            for cc in 16..=23 {
                self.echo_knob(0, cc, 64);
            }
        }
        self.state.midi.page_light = self.mapping.page_light();
        if let Some(light) = self.state.midi.page_light {
            self.led(light);
        }
    }

    fn reflect_pair_page(&mut self, page: u8) {
        let before = self.mapping.page_light();
        self.mapping.set_pair_page(page);
        self.state.midi.page = page;
        let after = self.mapping.page_light();
        self.state.midi.page_light = after;
        if self.initialized && self.state.wing.is_some() {
            self.clear_playbacks();
            if let Some([status, note, _]) = before {
                self.led([status, note, 0]);
            }
            if let Some(light) = after {
                self.led(light);
            }
        }
    }
}

impl Drop for Device {
    fn drop(&mut self) {
        self.clear();
    }
}

struct Endpoint<P> {
    port: P,
    id: String,
    name: String,
    model: Model,
    container: Option<String>,
}

fn choose_output<'a, I, O>(
    input: &Endpoint<I>,
    inputs: &[Endpoint<I>],
    outputs: &'a [Endpoint<O>],
) -> Option<&'a Endpoint<O>> {
    let same_model = |port: &&Endpoint<O>| port.model == input.model;
    let unique = |mut matches: Vec<&'a Endpoint<O>>| {
        if matches.len() == 1 {
            matches.pop()
        } else {
            None
        }
    };
    if let Some(key) = &input.container {
        let matches = outputs
            .iter()
            .filter(same_model)
            .filter(|port| port.container.as_ref() == Some(key))
            .collect::<Vec<_>>();
        if !matches.is_empty() {
            if inputs
                .iter()
                .filter(|port| port.model == input.model && port.container.as_ref() == Some(key))
                .count()
                != 1
            {
                return None;
            }
            return unique(matches);
        }
    }
    let identity = |id: &str| {
        id.split_once("#{")
            .map(|(device, _)| device.to_ascii_lowercase())
    };
    if let Some(key) = identity(&input.id) {
        let matches = outputs
            .iter()
            .filter(same_model)
            .filter(|port| {
                identity(&port.id).as_ref() == Some(&key) && !different_containers(input, port)
            })
            .collect::<Vec<_>>();
        if !matches.is_empty() {
            if inputs
                .iter()
                .filter(|port| {
                    port.model == input.model && identity(&port.id).as_ref() == Some(&key)
                })
                .count()
                != 1
            {
                return None;
            }
            return unique(matches);
        }
    }
    if inputs
        .iter()
        .filter(|port| port.model == input.model)
        .count()
        == 1
    {
        return unique(outputs.iter().filter(same_model).collect())
            .filter(|output| !different_containers(input, output));
    }
    None
}

fn different_containers<I, O>(input: &Endpoint<I>, output: &Endpoint<O>) -> bool {
    matches!((&input.container, &output.container), (Some(a), Some(b)) if a != b)
}

#[cfg(windows)]
fn physical_id(id: &str) -> Option<String> {
    use windows::Devices::Enumeration::DeviceInformation;
    use windows::Foundation::{Collections::IIterable, IPropertyValue};
    use windows::core::{GUID, HSTRING, Interface};
    let key = HSTRING::from("System.Devices.ContainerId");
    let requested = IIterable::<HSTRING>::try_from(vec![key.clone()]).ok()?;
    let info =
        DeviceInformation::CreateFromIdAsyncAdditionalProperties(&HSTRING::from(id), &requested)
            .ok()?
            .get()
            .ok()?;
    let value = info
        .Properties()
        .ok()?
        .Lookup(&key)
        .ok()?
        .cast::<IPropertyValue>()
        .ok()?;
    let guid = value.GetGuid().ok()?;
    (guid != GUID::zeroed() && guid != GUID::from_u128(0x00000000_0000_0000_ffff_ffffffffffff))
        .then(|| format!("{guid:?}"))
}

#[cfg(not(windows))]
fn physical_id(_: &str) -> Option<String> {
    None
}

fn scan(
    devices: &mut Vec<Device>,
    events: &mpsc::Sender<MidiEvent>,
    generation: &mut u64,
    session: Option<i64>,
    topology: &mut BTreeMap<String, Option<String>>,
    outgoing: &mut Vec<Outgoing>,
) -> Result<()> {
    let input = MidiInput::new("dot2 MIDI wejście")?;
    let output = MidiOutput::new("dot2 MIDI wyjście")?;
    let mut inputs = input
        .ports()
        .into_iter()
        .filter_map(|port| {
            let name = input.port_name(&port).ok()?;
            let model = Model::detect(&name)?;
            let id = port.id();
            let container = topology
                .entry(id.clone())
                .or_insert_with(|| physical_id(&id))
                .clone();
            Some(Endpoint {
                port,
                id,
                name,
                model,
                container,
            })
        })
        .collect::<Vec<_>>();
    let outputs = output
        .ports()
        .into_iter()
        .filter_map(|port| {
            let name = output.port_name(&port).ok()?;
            let model = Model::detect(&name)?;
            let id = port.id();
            let container = topology
                .entry(id.clone())
                .or_insert_with(|| physical_id(&id))
                .clone();
            Some(Endpoint {
                port,
                id,
                name,
                model,
                container,
            })
        })
        .collect::<Vec<_>>();
    topology.retain(|id, _| {
        inputs.iter().any(|port| &port.id == id) || outputs.iter().any(|port| &port.id == id)
    });
    devices.retain_mut(|device| {
        if inputs.iter().any(|port| port.id == device.input_id) {
            return true;
        }
        release(device, session, outgoing);
        false
    });
    inputs.sort_by_key(|port| {
        (
            port.model == Model::Apc40,
            port.name.clone(),
            port.id.clone(),
        )
    });
    let mut used = std::collections::BTreeSet::new();
    for port in &inputs {
        let index =
            if let Some(index) = devices.iter().position(|device| device.input_id == port.id) {
                index
            } else {
                *generation += 1;
                let id = *generation;
                let wing = port.model.wing();
                let assigned =
                    (!devices.iter().any(|device| device.state.wing == Some(wing))).then_some(wing);
                devices.push(Device {
                    state: ConnectedDevice {
                        id,
                        model: port.model,
                        wing: assigned,
                        name: format!("{} · {}", port.model.label(), id),
                        midi: DeviceState {
                            port: Some(port.name.clone()),
                            ..Default::default()
                        },
                    },
                    input_id: port.id.clone(),
                    output_id: None,
                    input: None,
                    output: None,
                    mapping: Mapping::new(port.model),
                    initialized: true,
                    ready_at: Instant::now(),
                    leds: [[None; 128]; 8],
                });
                devices.len() - 1
            };
        let device = &mut devices[index];
        device.state.midi.port = Some(port.name.clone());
        device.state.midi.issue = None;
        if device.input.is_none() {
            let id = device.state.id;
            let events = events.clone();
            let mut midi = MidiInput::new("dot2 MIDI wejście")?;
            midi.ignore(midir::Ignore::All);
            match midi.connect(
                &port.port,
                "dot2 MIDI",
                move |_, data, _| {
                    if let Ok(bytes) = <[u8; 3]>::try_from(data) {
                        let _ = events.try_send((id, bytes));
                    }
                },
                (),
            ) {
                Ok(input) => device.input = Some(input),
                Err(error) => {
                    device.state.midi.issue = Some(format!("Otwarcie wejścia MIDI: {error}"));
                    continue;
                }
            }
        }
        let output =
            choose_output(port, &inputs, &outputs).filter(|port| used.insert(port.id.as_str()));
        let output_id = output.map(|port| port.id.clone());
        if device.output_id != output_id {
            device.clear();
            device.output = None;
            device.output_id = output_id;
            device.initialized = true;
        }
        if device.output.is_none() {
            let result = (|| -> Result<()> {
                let Some(port) = output else {
                    bail!("Brak dopasowanego wyjścia LED");
                };
                let mut output = MidiOutput::new("dot2 LED")?
                    .connect(&port.port, "dot2 LED")
                    .map_err(|error| anyhow::anyhow!("Otwarcie wyjścia MIDI: {error}"))?;
                output
                    .send(&device.state.model.mode())
                    .context("Inicjalizacja kontrolera MIDI")?;
                device.output = Some(output);
                device.initialized = false;
                device.ready_at = Instant::now() + Duration::from_secs(1);
                device.leds = [[None; 128]; 8];
                Ok(())
            })();
            device.state.midi.issue = result.err().map(|error| error.to_string());
        }
    }
    Ok(())
}

fn release(device: &mut Device, session: Option<i64>, outgoing: &mut Vec<Outgoing>) {
    let releases = device.mapping.release_all(session.unwrap_or_default());
    if session.is_some() {
        outgoing.extend(releases.map(Outgoing::from));
    }
}

fn update_pair_mode(
    devices: &mut [Device],
    session: Option<i64>,
    outgoing: &mut Vec<Outgoing>,
) -> bool {
    let connected = |model| {
        devices
            .iter()
            .any(|device| device.state.model == model && device.input.is_some())
    };
    let paired = connected(Model::Apc20) && connected(Model::Apc40);
    let active_page = devices
        .iter()
        .filter(|device| device.input.is_some() && device.state.wing.is_some())
        .min_by_key(|device| device.state.id)
        .map(|device| device.mapping.page);
    let mut changed = false;
    for device in devices {
        if device.mapping.paired == paired {
            continue;
        }
        changed = true;
        release(device, session, outgoing);
        device.mapping.set_paired(paired);
        if paired && let Some(page) = active_page {
            device.mapping.set_pair_page(page);
            device.state.midi.page = page;
        }
        device.state.midi.paired = paired;
        device.state.midi.page_light = device.mapping.page_light();
        if device.initialized && device.state.wing.is_some() {
            device.idle_lights();
        }
    }
    changed
}

fn set_wing(
    devices: &mut [Device],
    id: u64,
    wing: Option<u8>,
    session: Option<i64>,
    outgoing: &mut Vec<Outgoing>,
) {
    if !matches!(wing, None | Some(1 | 2)) {
        return;
    }
    let Some(index) = devices.iter().position(|device| device.state.id == id) else {
        return;
    };
    if devices[index].state.wing == wing {
        return;
    }
    if let Some(previous) = devices
        .iter_mut()
        .find(|device| wing.is_some() && device.state.wing == wing)
    {
        release(previous, session, outgoing);
        previous.state.wing = None;
        previous.clear();
    }
    let device = &mut devices[index];
    release(device, session, outgoing);
    device.state.wing = wing;
    if wing.is_some() {
        device.idle_lights();
    } else {
        device.clear();
    }
}

enum Incoming {
    Ready,
    ForceLogin(i64),
    Login(bool),
    Playback(u8),
    PresetTypes,
    Rejected,
    Other,
}

fn session_number(reply: &Value) -> Option<i64> {
    reply["session"]
        .as_i64()
        .or_else(|| reply["session"].as_str()?.parse().ok())
}

fn classify(reply: &Value) -> Incoming {
    if session_number(reply) == Some(-1) {
        Incoming::Rejected
    } else if reply["forceLogin"] == true {
        match session_number(reply) {
            Some(id) => Incoming::ForceLogin(id),
            None => Incoming::Rejected,
        }
    } else if reply["status"] == "server ready" {
        Incoming::Ready
    } else if reply["responseType"] == "login" {
        Incoming::Login(reply["result"] == true)
    } else if reply["responseType"] == "presetTypes" {
        Incoming::PresetTypes
    } else if reply["responseType"] == "playbacks" {
        match reply["responseSubType"].as_u64() {
            Some(view @ 2..=3) => Incoming::Playback(view as u8),
            _ => Incoming::Other,
        }
    } else {
        Incoming::Other
    }
}

#[derive(Clone, Copy)]
struct Poll {
    device: u64,
    wing: u8,
    page: u8,
    at: Instant,
}

async fn open(address: String) -> Result<Socket> {
    let request = address.into_client_request()?;
    let mut socket = time::timeout(IO_TIMEOUT, async {
        // dot2 onPC listens on IPv4. On Windows, trying ::1 first can consume
        // the connection deadline before the client reaches 127.0.0.1.
        if request
            .uri()
            .host()
            .is_some_and(|host| host.eq_ignore_ascii_case("localhost"))
        {
            let port = request.uri().port_u16().unwrap_or(80);
            let stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).await?;
            let (socket, _) = client_async(request, MaybeTlsStream::Plain(stream)).await?;
            Ok::<_, anyhow::Error>(socket)
        } else {
            let (socket, _) = connect_async(request).await?;
            Ok(socket)
        }
    })
    .await
    .context("Przekroczono czas łączenia")??;
    // The original client sends a numeric text frame as soon as the socket opens.
    let seed = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    send(
        &mut socket,
        Message::Text((seed.subsec_nanos() & 0x00ff_ffff).to_string().into()),
    )
    .await?;
    Ok(socket)
}

async fn send(socket: &mut Socket, message: Message) -> Result<()> {
    time::timeout(IO_TIMEOUT, socket.send(message))
        .await
        .context("Brak odpowiedzi WebSocket")??;
    Ok(())
}

async fn next_frame(socket: &mut Option<Socket>) -> Result<Message> {
    match socket {
        Some(socket) => socket
            .next()
            .await
            .context("dot2 zamknęło połączenie")?
            .map_err(Into::into),
        None => pending().await,
    }
}

async fn next_connection(task: &mut Option<Task<Result<Socket>>>) -> Result<Socket> {
    match task {
        Some(task) => task.await?,
        None => pending().await,
    }
}

fn reset_session(devices: &mut [Device], shortcuts: &mut EditShortcuts) {
    *shortcuts = EditShortcuts::default();
    for device in devices {
        device.mapping.reset_controls();
        device.mapping.release_all(0).for_each(drop);
        if device.initialized && device.state.wing.is_some() {
            device.idle_lights();
        }
    }
}

fn describe_command(message: &Value) -> String {
    if let Some(command) = message["command"].as_str() {
        return command.to_owned();
    }
    if let Some(name) = message["name"].as_str() {
        return format!(
            "{name} · {:+}",
            message["value"].as_f64().unwrap_or_default()
        );
    }
    let exec = message["execIndex"].as_u64().unwrap_or_default();
    let page = message["pageIndex"].as_u64().unwrap_or_default() + 1;
    if let Some(value) = message["faderValue"].as_f64() {
        format!(
            "execIndex {exec} · str. {page} · suwak {:.0}%",
            value * 100.0
        )
    } else {
        format!(
            "execIndex {exec} · str. {page} · przycisk {}",
            message["buttonId"]
        )
    }
}

async fn run(
    mut actions: mpsc::UnboundedReceiver<Action>,
    shared: Arc<Mutex<Status>>,
    api_port: u16,
) {
    let (events, mut midi) = mpsc::channel::<MidiEvent>(2048);
    let mut state = shared.lock().unwrap().clone();
    let mut devices: Vec<Device> = Vec::new();
    let mut shortcuts = EditShortcuts::default();
    let mut generation = 0;
    let mut topology = BTreeMap::new();
    let mut playback = BTreeMap::new();
    let mut journal = Journal::default();
    let mut api_journal = Journal::default();
    let (api_events, mut api_inbox) = mpsc::channel(32);
    let mut api_server = match tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, api_port)).await
    {
        Ok(listener) => {
            state.api_address = listener.local_addr().ok();
            Some(tokio::spawn(api::serve(listener, api_events)))
        }
        Err(error) => {
            state.api_issue = Some(format!("Port {api_port} · {error}"));
            None
        }
    };
    let started = Instant::now();
    let mut socket = None;
    let mut connecting: Option<Task<Result<Socket>>> = None;
    let mut address = None::<String>;
    let mut credential = String::new();
    let mut retry_at = Instant::now();
    let mut last_rx = Instant::now();
    let mut next_scan = Instant::now();
    let mut next_heartbeat = Instant::now();
    let mut next_preset = Instant::now();
    let mut full_preset = true;
    let mut next_publish = Instant::now();
    let mut pending_polls: [Option<Poll>; 2] = [None, None];
    let mut next_slot = 0;
    let mut login_id = 0;
    let mut link_generation = 0;
    let mut cycle = time::interval(Duration::from_millis(50));
    cycle.set_missed_tick_behavior(time::MissedTickBehavior::Skip);

    loop {
        let mut outgoing = Vec::new();
        let mut failure = None;
        let session = match state.link {
            LinkState::Online(id) => Some(id),
            _ => None,
        };
        tokio::select! {
            result = async {
                match &mut api_server {
                    Some(server) => server.await,
                    None => pending().await,
                }
            } => {
                api_server = None;
                state.api_address = None;
                state.api_issue = Some(match result {
                    Ok(Err(error)) => error.to_string(),
                    Err(error) => error.to_string(),
                    _ => "Nasłuch API zakończony".into(),
                });
            }
            Some(event) = api_inbox.recv() => {
                let (source, detail, sent) = match event {
                    api::Event::Link(reply) => {
                        let _ = reply.send(session.map(|_| link_generation));
                        continue;
                    }
                    api::Event::Connected(id, name) => {
                        state.api_clients.insert(id, name.clone());
                        (name, "Połączono klienta".into(), false)
                    }
                    api::Event::Disconnected(id) => {
                        let name = state.api_clients.remove(&id).unwrap_or_else(|| "API".into());
                        (name, "Rozłączono klienta".into(), false)
                    }
                    api::Event::Rejected { client, id, code } => {
                        let source = state.api_clients.get(&client).cloned().unwrap_or_else(|| "API".into());
                        let request = id.map_or_else(|| "Żądanie".into(), |id| format!("Żądanie {id}"));
                        (source, format!("{request} odrzucone · {code}"), false)
                    }
                    api::Event::Command { client, command, reply } => {
                        let source = state.api_clients.get(&client).cloned().unwrap_or_else(|| "API".into());
                        let (result, detail) = if let Some((id, socket)) = session.zip(socket.as_mut()) {
                            let message = json!({"requestType":"command", "command":command, "session":id, "maxRequests":0});
                            match send(socket, Message::Text(message.to_string().into())).await {
                                Ok(()) => {
                                    state.sent += 1;
                                    (Ok(()), command)
                                }
                                Err(error) => {
                                    failure = Some(error.to_string());
                                    (Err("dot2_send_failed"), format!("Błąd wysyłki · {command}"))
                                }
                            }
                        } else {
                            (Err("dot2_offline"), format!("dot2 rozłączone · {command}"))
                        };
                        let sent = result.is_ok();
                        let _ = reply.send(result);
                        (source, detail, sent)
                    }
                };
                api_journal.push(LogEvent {
                    id: 0, elapsed: started.elapsed(), device: None, source,
                    midi: None, detail, sent, observed: false,
                });
            }
            action = actions.recv() => {
                match action {
                    Some(Action::SetWing(id, wing)) => {
                        set_wing(&mut devices, id, wing, session, &mut outgoing);
                        shortcuts = EditShortcuts::default();
                    }
                    other => {
                        if let Some(task) = connecting.take() {
                            task.abort();
                        }
                        if let Some(mut old) = socket.take() && let Some(id) = session {
                            let releases = devices.iter_mut()
                                .flat_map(|device| device.mapping.release_all(id)).collect::<Vec<_>>();
                            let _ = time::timeout(Duration::from_millis(350), async {
                                for release in releases {
                                    send(&mut old, Message::Text(release.to_string().into())).await?;
                                }
                                old.close(None).await?;
                                Ok::<_, anyhow::Error>(())
                            }).await;
                        }
                        reset_session(&mut devices, &mut shortcuts);
                        pending_polls = [None, None];
                        playback.clear();
                        login_id = 0;
                        match other {
                            Some(Action::Connect(config)) => {
                                credential = format!("{:x}", md5::compute(config.password.as_bytes()));
                                address = Some(config.address);
                                state.link = LinkState::Connecting;
                                retry_at = Instant::now();
                            }
                            Some(Action::Disconnect) => {
                                address = None;
                                state.link = LinkState::Offline;
                            }
                            Some(Action::Shutdown) | None => break,
                            Some(Action::SetWing(_, _)) => unreachable!(),
                        }
                    }
                }
            }
            result = next_connection(&mut connecting) => {
                connecting = None;
                match result {
                    Ok(connected) => {
                        socket = Some(connected);
                        last_rx = Instant::now();
                        next_heartbeat = last_rx + Duration::from_secs(1);
                        state.link = LinkState::SigningIn;
                    }
                    Err(error) => failure = Some(error.to_string()),
                }
            }
            result = next_frame(&mut socket) => {
                last_rx = Instant::now();
                match result {
                    Ok(Message::Text(text)) => {
                        if let Ok(reply) = serde_json::from_str::<Value>(&text) {
                            match classify(&reply) {
                                Incoming::Ready => outgoing.push(json!({"session":0}).into()),
                                Incoming::ForceLogin(id) => {
                                    login_id = id;
                                    state.link = LinkState::SigningIn;
                                    pending_polls = [None, None];
                                    playback.clear();
                                    reset_session(&mut devices, &mut shortcuts);
                                    outgoing.push(json!({"requestType":"login","username":"remote",
                                        "password":credential,"session":id,"maxRequests":10}).into());
                                }
                                Incoming::Login(true) => {
                                    link_generation += 1;
                                    full_preset = true;
                                    next_preset = Instant::now();
                                    state.link = LinkState::Online(session_number(&reply).filter(|id| *id > 0).unwrap_or(login_id));
                                }
                                Incoming::Rejected | Incoming::Login(false) => {
                                    socket = None;
                                    address = None;
                                    pending_polls = [None, None];
                                    playback.clear();
                                    reset_session(&mut devices, &mut shortcuts);
                                    state.link = LinkState::Rejected("Sprawdź Web Remote i hasło dot2.".into());
                                }
                                Incoming::Playback(view) => {
                                    if let Some(poll) = pending_polls[usize::from(view - 2)].take()
                                        && reply["iPage"].as_u64().is_none_or(|page| page == u64::from(poll.page) + 1)
                                        && let Some(device) = devices.iter_mut().find(|device| device.state.id == poll.device
                                            && device.state.wing == Some(poll.wing) && device.mapping.page == poll.page
                                            && device.initialized)
                                    {
                                        if device.state.model == Model::Apc40 && view == 2 {
                                            for (controller, value) in Mapping::track_control_feedback(&reply) {
                                                device.echo_knob(0, controller, value);
                                            }
                                        }
                                        for item in device.mapping.read_playbacks(view, &reply) {
                                            let light = Mapping::playback_led(view, &item);
                                            device.state.midi.record_playback_light(light);
                                            device.led(light);
                                            if playback.insert((poll.wing, poll.page, item.index), item.active)
                                                .is_some_and(|prior| prior != item.active)
                                            {
                                                let action = if item.active {"uruchomiono"} else {"zatrzymano"};
                                                journal.push(LogEvent {
                                                    id: 0, elapsed: started.elapsed(), device: Some(poll.device),
                                                    source: "dot2".into(), midi: None, sent: false, observed: true,
                                                    detail: format!("Wing {} · execIndex {} · str. {} · {action}", poll.wing, item.index, poll.page + 1),
                                                });
                                            }
                                        }
                                    }
                                }
                                Incoming::PresetTypes => {
                                    for device in devices.iter_mut().filter(|device| device.state.model == Model::Apc40) {
                                        full_preset |= !device.mapping.encoders.update_presets(&reply);
                                    }
                                }
                                Incoming::Other => {
                                    if let Some(kind @ ("command" | "playbacks_userInput" | "encoder")) = reply["responseType"].as_str() {
                                        let result = match reply["result"].as_bool() {
                                            Some(true) => "dot2 potwierdziło",
                                            Some(false) => "dot2 odrzuciło",
                                            None => "Odpowiedź dot2",
                                        };
                                        let target = reply["command"].as_str().map(str::to_owned)
                                            .or_else(|| reply["execIndex"].as_u64().map(|id| format!("execIndex {id}")))
                                            .unwrap_or_else(|| if kind == "command" { "polecenie".into() } else { "executor".into() });
                                        journal.push(LogEvent {
                                            id: 0, elapsed: started.elapsed(), device: None, source: "dot2".into(),
                                            midi: None, detail: format!("{result} · {target}"), sent: false, observed: true,
                                        });
                                    }
                                }
                            }
                        }
                    }
                    Ok(Message::Close(_)) => failure = Some("dot2 zamknęło połączenie".into()),
                    Ok(Message::Ping(_)) => {
                        if let Some(socket) = &mut socket {
                            let _ = time::timeout(IO_TIMEOUT, socket.flush()).await;
                        }
                    }
                    Ok(_) => {}
                    Err(error) => failure = Some(error.to_string()),
                }
            }
            Some((id, bytes)) = midi.recv() => {
                let mut selected_pair_page = None;
                if let Some(device) = devices.iter_mut().find(|device| device.state.id == id) {
                    let before = device.mapping.page_light();
                    device.state.midi.record(bytes, Instant::now());
                    let can_send = device.state.wing.is_some() && device.initialized;
                    let active_session = session.filter(|_| can_send);
                    let (mapped, shortcut_detail) = match active_session
                        .and_then(|session| shortcuts.input(&device.mapping, bytes, session))
                    {
                        Some((message, detail)) => (message, Some(detail)),
                        None => (device.mapping.input(bytes, active_session), None),
                    };
                    let page_changed = device.state.midi.page != device.mapping.page;
                    if page_changed && device.mapping.paired && can_send {
                        selected_pair_page = Some(device.mapping.page);
                    }
                    device.state.midi.page = device.mapping.page;
                    let after = device.mapping.page_light();
                    device.state.midi.page_light = after;
                    if can_send {
                        if page_changed {
                            device.clear_playbacks();
                        }
                        if before != after {
                            if let Some([status, note, _]) = before {
                                device.led([status, note, 0]);
                            }
                            if let Some(light) = after {
                                device.led(light);
                            }
                        }
                    }

                    if let Some((channel, controller)) = device.mapping.encoders.take_recenter()
                        && device.initialized
                    {
                        device.echo_knob(channel, controller, 64);
                    }
                    let kind = bytes[0] & 0xf0;
                    if matches!(kind, 0x80 | 0x90) || (kind == 0xb0 && device.initialized) {
                        let detail = if let Some(detail) = shortcut_detail {
                            detail
                        } else if let Some(message) = &mapped {
                            describe_command(message)
                        } else if page_changed {
                            format!("Strona {}", device.mapping.page + 1)
                        } else if device.state.wing.is_none() {
                            "Bez wyjścia do dot2".into()
                        } else if session.is_none() {
                            "Dot2 rozłączone".into()
                        } else {
                            "—".into()
                        };
                        let event = journal.push(LogEvent {
                            id: 0, elapsed: started.elapsed(), device: Some(id),
                            source: device.state.name.clone(), midi: Some((device.state.model, bytes)),
                            detail, sent: false, observed: false,
                        });
                        if let Some(message) = mapped {
                            if device.state.model == Model::Apc40 && kind == 0xb0 && (52..=55).contains(&bytes[1]) {
                                device.echo_knob(0, bytes[1], bytes[2]);
                            }
                            if message["command"].as_str().is_some_and(|text| text.starts_with("ATT ")) {
                                full_preset = true;
                            }
                            outgoing.push(Outgoing { message, event: Some(event) });
                        }
                    }
                }
                if let Some(page) = selected_pair_page {
                    for device in devices.iter_mut().filter(|device| device.state.id != id && device.mapping.paired) {
                        if device.mapping.page != page {
                            device.reflect_pair_page(page);
                        }
                    }
                }
            }
            _ = cycle.tick() => {
                let now = Instant::now();
                for device in &mut devices {
                    device.state.midi.expire_releases(now);
                    if !device.initialized && now >= device.ready_at {
                        if device.state.wing.is_some() { device.idle_lights(); }
                        device.initialized = true;
                    }
                }
                // Unit tests exercise the bridge without opening the user's MIDI ports.
                if cfg!(not(test)) && now >= next_scan {
                    next_scan = now + Duration::from_secs(1);
                    let previous_topology = (devices.len(), generation);
                    state.midi_issue = scan(&mut devices, &events, &mut generation, session, &mut topology, &mut outgoing)
                        .err().map(|error| error.to_string());
                    if update_pair_mode(&mut devices, session, &mut outgoing)
                        || previous_topology != (devices.len(), generation)
                    {
                        shortcuts = EditShortcuts::default();
                        full_preset = true;
                        pending_polls = [None, None];
                        playback.clear();
                    }
                }
                if socket.is_none() && connecting.is_none() && now >= retry_at
                    && let Some(address) = &address
                {
                    state.link = LinkState::Connecting;
                    connecting = Some(tokio::spawn(open(address.clone())));
                }
                if socket.is_some() && now.duration_since(last_rx) > Duration::from_secs(7) {
                    failure = Some("dot2 nie odpowiada".into());
                }
                if let Some(id) = session {
                    if now >= next_preset && devices.iter().any(|device| {
                        device.state.model == Model::Apc40 && device.state.wing.is_some() && device.input.is_some()
                    }) {
                        outgoing.push(apc60::preset_request(id, full_preset).into());
                        full_preset = false;
                        next_preset = now + Duration::from_millis(200);
                    }
                    if now >= next_heartbeat {
                        next_heartbeat = now + Duration::from_secs(1);
                        outgoing.push(json!({"session":id}).into());
                        outgoing.push(json!({"requestType":"getdata","data":"set","session":id,"maxRequests":1}).into());
                    }
                    for poll in &mut pending_polls {
                        if poll.is_some_and(|entry| now.duration_since(entry.at) >= IO_TIMEOUT) {
                            failure = Some("Brak danych playback z dot2".into());
                            *poll = None;
                        }
                    }
                    if pending_polls.iter().all(Option::is_none)
                        && let Some((index, wing)) = (0..devices.len()).map(|step| (next_slot + step) % devices.len())
                            .find_map(|index| {
                                let device = &devices[index];
                                device.state.wing.filter(|_| device.initialized && device.input.is_some())
                                    .map(|wing| (index, wing))
                            })
                    {
                        let device = &devices[index];
                        let poll = Poll { device: device.state.id, wing, page: device.mapping.page, at: now };
                        pending_polls = [Some(poll); 2];
                        for view in 2..=3 {
                            outgoing.push(device.mapping.playback_request(view, id).into());
                        }
                        next_slot = (index + 1) % devices.len();
                    }
                }
            }
        }

        if failure.is_none()
            && let Some(socket) = &mut socket
        {
            for Outgoing { message, event } in outgoing {
                let input = matches!(
                    message["requestType"].as_str(),
                    Some("playbacks_userInput" | "command" | "encoder")
                );
                match send(socket, Message::Text(message.to_string().into())).await {
                    Ok(()) => {
                        state.sent += u64::from(input);
                        if let Some(event) = event {
                            journal.sent(event, true);
                        }
                    }
                    Err(error) => {
                        if let Some(event) = event {
                            journal.sent(event, false);
                        }
                        failure = Some(error.to_string());
                        break;
                    }
                }
            }
        }
        if let Some(error) = failure {
            socket = None;
            pending_polls = [None, None];
            playback.clear();
            login_id = 0;
            retry_at = Instant::now() + Duration::from_secs(2);
            state.link = LinkState::Retrying(error);
            reset_session(&mut devices, &mut shortcuts);
        }
        let now = Instant::now();
        if now >= next_publish {
            next_publish = now + Duration::from_millis(20);
            state.devices = devices.iter().map(|device| device.state.clone()).collect();
            state
                .devices
                .sort_by_key(|device| (device.model == Model::Apc40, device.id));
            state.events = journal.rows.iter().cloned().collect();
            state.api_events = api_journal.rows.iter().cloned().collect();
            let mut snapshot = shared.lock().unwrap();
            if *snapshot != state {
                snapshot.clone_from(&state);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::net::TcpListener;
    use tokio_tungstenite::accept_async;

    #[test]
    fn four_usb_units_pair_by_identity_even_when_all_ports_have_the_same_name() {
        let endpoint = |number: usize, direction: &str| Endpoint {
            port: number,
            id: format!("endpoint-{direction}-{number}"),
            name: "Akai APC20".into(),
            model: Model::Apc20,
            container: Some(format!("physical-unit-{number}")),
        };
        let inputs = (0..4).map(|id| endpoint(id, "in")).collect::<Vec<_>>();
        let mut outputs = (0..4)
            .rev()
            .map(|id| endpoint(id, "out"))
            .collect::<Vec<_>>();
        for input in &inputs {
            assert_eq!(
                choose_output(input, &inputs, &outputs).unwrap().port,
                input.port
            );
        }
        outputs[1].container = None;
        assert!(choose_output(&inputs[2], &inputs, &outputs).is_none());
    }

    #[test]
    fn transferring_a_wing_releases_the_old_controller_before_enabling_the_new_one() {
        let device = |id, wing| Device {
            state: ConnectedDevice {
                id,
                model: Model::Apc20,
                wing,
                name: format!("APC20 · {id}"),
                midi: DeviceState::default(),
            },
            input_id: id.to_string(),
            output_id: None,
            input: None,
            output: None,
            mapping: Mapping::new(Model::Apc20),
            ready_at: Instant::now(),
            initialized: true,
            leds: [[None; 128]; 8],
        };
        let mut devices = vec![device(1, Some(2)), device(2, None)];
        assert!(
            devices[0]
                .mapping
                .input([0x97, 53, 127], Some(42))
                .is_some()
        );
        let mut outgoing = Vec::new();
        set_wing(&mut devices, 2, Some(2), Some(42), &mut outgoing);
        assert_eq!(outgoing.len(), 1);
        assert_eq!(outgoing[0].message["execIndex"], 308);
        assert_eq!(outgoing[0].message["released"], true);
        assert_eq!(devices[0].state.wing, None);
        assert_eq!(devices[1].state.wing, Some(2));
    }

    #[test]
    fn monitor_keeps_simultaneous_buttons_and_shows_quick_taps() {
        let now = Instant::now();
        let mut apc40 = DeviceState::default();
        let mut apc20 = DeviceState::default();
        apc40.record([0x90, 53, 127], now);
        apc40.record([0x97, 54, 127], now);
        apc20.record([0x97, 54, 127], now);
        apc40.record([0x90, 53, 0], now);
        apc40.record([0xb7, 7, 101], now);
        assert_eq!(apc40.key(0, 53), Some(KeyState::Released(now)));
        assert_eq!(apc40.key(7, 54), Some(KeyState::Down));
        assert_eq!(apc40.last_pressed, Some((7, 54)));
        assert_eq!(apc40.control(7, 7), Some(101));
        assert_eq!(apc20.control(7, 7), None);
        apc40.record([0x87, 54, 64], now);
        apc40.expire_releases(now + Duration::from_millis(250));
        assert_eq!(apc40.key(0, 53), None);
        assert_eq!(apc40.key(7, 54), None);
        assert_eq!(apc20.key(7, 54), Some(KeyState::Down));
    }

    #[test]
    fn cue_level_monitor_records_signed_motion() {
        let now = Instant::now();
        let mut state = DeviceState::default();
        for (frame, delta) in [
            ([0xb0, CUE_LEVEL_CC, 3], 3),
            ([0xb0, CUE_LEVEL_CC, 126], -2),
            ([0xb0, CUE_LEVEL_CC, 0], -2),
        ] {
            state.record(frame, now);
            assert_eq!(state.cue_delta, Some(delta));
        }
    }

    #[tokio::test]
    async fn routes_local_api_requests_and_keeps_dot2_alive_without_midi() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let dot2_address = listener.local_addr().unwrap();
        let address = format!("ws://localhost:{}/", dot2_address.port());
        drop(listener);
        let bridge = Bridge::start_on(0).unwrap();
        let result = time::timeout(Duration::from_secs(8), async {
            let api_address = loop {
                if let Some(address) = bridge.status.lock().unwrap().api_address {
                    break format!("ws://{address}/v1");
                }
                time::sleep(Duration::from_millis(10)).await;
            };
            let mut browser = api_address.as_str().into_client_request().unwrap();
            browser.headers_mut().insert("origin", "https://example.com".parse().unwrap());
            assert!(matches!(connect_async(browser).await, Err(tokio_tungstenite::tungstenite::Error::Http(response)) if response.status() == 403));
            let (mut client, _) = connect_async(api_address).await.unwrap();
            async fn request(client: &mut Socket, value: Value) -> Value {
                client.send(Message::Text(value.to_string().into())).await.unwrap();
                let reply = client.next().await.unwrap().unwrap();
                serde_json::from_str(reply.to_text().unwrap()).unwrap()
            }
            assert_eq!(request(&mut client, json!({"type":"hello", "name":"Test Rust"})).await,
                json!({"type":"ready", "version":1}));
            assert_eq!(request(&mut client, json!({"type":"on", "id":1, "page":2, "executor":5})).await,
                json!({"type":"error", "id":1, "code":"dot2_offline"}));
            assert_eq!(request(&mut client, json!({"type":"fader", "id":2, "page":2, "executor":5, "level":101})).await["code"], "invalid_level");
            assert_eq!(request(&mut client, json!({"type":"link", "id":6})).await,
                json!({"type":"link", "id":6, "generation": null}));
            assert_eq!(request(&mut client, json!({"type":"speed_master", "id":7, "master":5, "bpm":128.5})).await["code"], "invalid_speed_master");
            assert_eq!(request(&mut client, json!({"type":"speed_master", "id":8, "master":4, "bpm":226})).await["code"], "invalid_bpm");
            assert_eq!(request(&mut client, json!({"type":"goto_cue", "id":11, "page":2, "executor":5, "cue":"2; Off Thru"})).await["code"], "invalid_cue");

            bridge.actions.send(Action::Connect(Settings { address, password: "remote".into() })).ok().unwrap();
            loop {
                if matches!(bridge.status.lock().unwrap().link, LinkState::Retrying(_)) {
                    break;
                }
                time::sleep(Duration::from_millis(10)).await;
            }
            let listener = TcpListener::bind(dot2_address).await.unwrap();
            let (stream, _) = listener.accept().await.unwrap();
            let mut socket = accept_async(stream).await.unwrap();
            assert!(socket.next().await.unwrap().unwrap().is_text());
            socket
                .send(Message::Text(r#"{"status":"server ready"}"#.into()))
                .await
                .unwrap();
            assert_eq!(
                socket.next().await.unwrap().unwrap().to_text().unwrap(),
                r#"{"session":0}"#
            );
            socket
                .send(Message::Text(r#"{"forceLogin":true,"session":42}"#.into()))
                .await
                .unwrap();
            let login = socket.next().await.unwrap().unwrap();
            let login: Value = serde_json::from_str(login.to_text().unwrap()).unwrap();
            assert_eq!(
                login,
                json!({"requestType":"login","username":"remote",
                "password":"2c18e486683a3db1e645ad8523223b72","session":42,"maxRequests":10})
            );
            socket
                .send(Message::Text(
                    r#"{"responseType":"login","result":true,"session":42}"#.into(),
                ))
                .await
                .unwrap();
            loop {
                let message = socket.next().await.unwrap().unwrap();
                let request: Value = serde_json::from_str(message.to_text().unwrap()).unwrap();
                assert_eq!(request["session"], 42);
                assert_ne!(request["requestType"], "playbacks");
                if request["requestType"] == "getdata" {
                    break;
                }
            }
            assert_eq!(bridge.status.lock().unwrap().link, LinkState::Online(42));
            assert_eq!(request(&mut client, json!({"type":"link", "id":9})).await,
                json!({"type":"link", "id":9, "generation":1}));
            for (input, command) in [
                (json!({"type":"on", "id":3, "page":2, "executor":101}), "On Executor 2.101"),
                (json!({"type":"off", "id":4, "page":2, "executor":101}), "Off Executor 2.101"),
                (json!({"type":"fader", "id":5, "page":2, "executor":5, "level":45.25}), "Executor 2.5 At 45.25"),
                (json!({"type":"speed_master", "id":10, "master":4, "bpm":128.5}), "SpecialMaster 3.4 At 128.50"),
                (json!({"type":"goto_cue", "id":12, "page":2, "executor":101, "cue":3.25}), "Goto Cue 3.25 Executor 2.101"),
            ] {
                let expected_id = input["id"].clone();
                assert_eq!(request(&mut client, input).await, json!({"type":"result", "id":expected_id, "status":"sent"}));
                loop {
                    let message = socket.next().await.unwrap().unwrap();
                    let wire: Value = serde_json::from_str(message.to_text().unwrap()).unwrap();
                    if wire["requestType"] == "command" {
                        assert_eq!(wire, json!({"requestType":"command", "command":command, "session":42, "maxRequests":0}));
                        break;
                    }
                }
            }
            assert!(bridge.status.lock().unwrap().api_clients.values().any(|name| name == "Test Rust"));
            client.close(None).await.unwrap();
            loop {
                if bridge.status.lock().unwrap().api_clients.is_empty() {
                    break;
                }
                time::sleep(Duration::from_millis(10)).await;
            }
            let state = bridge.status.lock().unwrap();
            assert_eq!(state.api_events[0].detail, "Rozłączono klienta");
            assert_eq!(state.api_events.iter().filter(|event| event.sent).count(), 5);
            assert!(state.api_events.iter().any(|event| event.detail.contains("invalid_level")));
        })
        .await;
        bridge.shutdown();
        result.expect("local API or dot2 session timed out");
    }
}
