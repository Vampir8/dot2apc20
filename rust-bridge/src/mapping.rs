use crate::apc60::{Encoders, FADERS_20, FADERS_40, MASTER_PAGE_20, MASTER_PAGE_40, TRACK_CONTROL};
pub use crate::apc60::{PLAYBACK_NOTES, SCENE_NOTES};
use serde_json::{Value, json};
use std::collections::BTreeMap;

pub const CUE_LEVEL_CC: u8 = 47;

pub fn cue_level_delta(value: u8) -> i8 {
    if value <= 64 {
        if value == 64 { 0 } else { value as i8 }
    } else {
        (i16::from(value) - 128) as i8
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Model {
    Apc40,
    Apc20,
}

impl Model {
    pub const ALL: [Self; 2] = [Self::Apc20, Self::Apc40];

    pub fn detect(name: &str) -> Option<Self> {
        let compact: String = name
            .chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .map(|c| c.to_ascii_lowercase())
            .collect();
        if compact.contains("apc40")
            && !compact.contains("apc40mk2")
            && !compact.contains("apc40mkii")
        {
            Some(Self::Apc40)
        } else if compact.contains("apc20") {
            Some(Self::Apc20)
        } else {
            None
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Apc40 => "Akai APC40",
            Self::Apc20 => "Akai APC20",
        }
    }

    pub fn wing(self) -> u8 {
        match self {
            Self::Apc40 => 1,
            Self::Apc20 => 2,
        }
    }

    pub fn mode(self) -> [u8; 12] {
        let product = match self {
            Self::Apc40 => 0x73,
            Self::Apc20 => 0x7b,
        };
        let version = match self {
            Self::Apc40 => 4,
            Self::Apc20 => 2,
        };
        [
            0xf0,
            0x47,
            if self == Self::Apc20 { 0x7f } else { 0x00 },
            product,
            0x60,
            0,
            4,
            0x42,
            8,
            version,
            1,
            0xf7,
        ]
    }
}

#[derive(Clone, Copy, Debug)]
struct Target {
    exec: u16,
    page: u8,
    button: u8,
}

impl Target {
    fn message(self, pressed: bool, session: i64) -> Value {
        json!({"requestType":"playbacks_userInput", "cmdline":"", "execIndex":self.exec,
            "pageIndex":self.page, "buttonId":self.button, "pressed":pressed,
            "released":!pressed, "type":0, "session":session, "maxRequests":0})
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExecutorState {
    pub index: u16,
    programmed: bool,
    pub active: bool,
    channel: u8,
    note: u8,
}

impl ExecutorState {
    fn from_reply(start: u16, index: usize, note: u8, item: &Value) -> Option<Self> {
        let active = match &item["isRun"] {
            Value::Bool(value) => *value,
            value if value == 0 || value == "0" => false,
            value if value == 1 || value == "1" => true,
            _ => return None,
        };
        let index_in_dot2 = item["iExec"]
            .as_u64()
            .and_then(|value| u16::try_from(value).ok())
            .unwrap_or(start + index as u16);
        Some(Self {
            index: index_in_dot2,
            programmed: item["i"]["c"]
                .as_str()
                .is_some_and(|color| color != "#000000"),
            active,
            channel: 7 - index as u8,
            note,
        })
    }
}

pub struct Mapping {
    model: Model,
    pub page: u8,
    pub paired: bool,
    pub shift_held: bool,
    pub encoders: Encoders,
    arrow_step: f64,
    held: BTreeMap<(u8, u8), Target>,
}

#[derive(Clone, Copy)]
enum EditMode {
    Move,
    Copy,
    Delete,
    Edit,
}

impl EditMode {
    fn label(self) -> &'static str {
        match self {
            Self::Move => "Move",
            Self::Copy => "Copy",
            Self::Delete => "Delete",
            Self::Edit => "Edit",
        }
    }
}

#[derive(Default)]
pub struct EditShortcuts {
    mode: Option<EditMode>,
    source: Option<u16>,
}

impl EditShortcuts {
    pub fn input(
        &mut self,
        mapping: &Mapping,
        [status, key, value]: [u8; 3],
        session: i64,
    ) -> Option<(Option<Value>, String)> {
        if status & 0xf0 != 0x90 || value == 0 {
            return None;
        }
        if mapping.model == Model::Apc40 {
            if mapping.shift_held && (58..=61).contains(&key) {
                let mode = [
                    EditMode::Move,
                    EditMode::Copy,
                    EditMode::Delete,
                    EditMode::Edit,
                ][usize::from(key - 58)];
                self.mode = Some(mode);
                self.source = None;
                let prompt = match mode {
                    EditMode::Move | EditMode::Copy => "wskaż źródło",
                    EditMode::Delete | EditMode::Edit => "wskaż executor",
                };
                return Some((None, format!("{} · {prompt}", mode.label())));
            }
            if self.mode.is_some() && matches!(key, 91 | 92) {
                *self = Self::default();
                return Some((
                    (key == 92).then(|| command("Clear".into(), session)),
                    "Anulowano tryb poleceń".into(),
                ));
            }
            if self.mode.is_some() && key == 93 {
                return Some((None, "Tryb poleceń · wybierz executor".into()));
            }
        }

        let mode = self.mode?;
        let (_, target) = mapping.clip_executor(status & 0x0f, key)?;
        let target = target + 1;
        let text = match mode {
            EditMode::Move | EditMode::Copy => match self.source {
                None => {
                    self.source = Some(target);
                    return Some((None, format!("{} · {target} · wskaż cel", mode.label())));
                }
                Some(source) if source == target => {
                    *self = Self::default();
                    return Some((None, "Anulowano · ten sam executor".into()));
                }
                Some(source) => match mode {
                    EditMode::Move => format!("Move Exec {source} At {target} Please"),
                    _ => format!("Copy Exec {source} At Exec {target} Please"),
                },
            },
            EditMode::Delete => format!("Delete Executor {target} Please"),
            EditMode::Edit => format!("Edit Exec {target} Please"),
        };
        *self = Self::default();
        Some((Some(command(text.clone(), session)), text))
    }
}

impl Mapping {
    pub fn new(model: Model) -> Self {
        Self {
            model,
            page: 0,
            paired: false,
            shift_held: false,
            encoders: Encoders::default(),
            arrow_step: 0.5,
            held: BTreeMap::new(),
        }
    }

    pub fn set_paired(&mut self, paired: bool) {
        self.paired = paired;
        self.shift_held = false;
    }

    pub fn set_pair_page(&mut self, page: u8) {
        self.page = page;
    }

    fn pad_offset(&self) -> u16 {
        if self.model == Model::Apc20 { 8 } else { 0 }
    }

    fn clip_executor(&self, channel: u8, note: u8) -> Option<(u8, u16)> {
        if channel > 7 || !(52..=57).contains(&note) {
            return None;
        }
        let row = if note == 52 { 8 } else { note - 50 };
        Some((
            self.page,
            u16::from(row) * 100 + self.pad_offset() + 7 - u16::from(channel),
        ))
    }

    pub fn page_light(&self) -> Option<[u8; 3]> {
        match (self.model, self.page) {
            (Model::Apc20, MASTER_PAGE_20) | (Model::Apc40, MASTER_PAGE_40..=21) => {
                Some([0x90, 80, 1])
            }
            (Model::Apc20, 0..=7) => track_select_light(Some(self.page)),
            (Model::Apc40, 8..=15) => track_select_light(Some(self.page - 8)),
            _ => None,
        }
    }

    pub fn reset_controls(&mut self) {
        self.shift_held = false;
        self.arrow_step = 0.5;
        self.encoders = Encoders::default();
    }

    pub fn release_all(&mut self, session: i64) -> impl Iterator<Item = Value> {
        std::mem::take(&mut self.held)
            .into_values()
            .map(move |target| target.message(false, session))
    }

    pub fn playback_request(&self, view: u8, session: i64) -> Value {
        let (starts, counts, types, mode) = if view == 2 {
            (vec![0, 106, 206], vec![22, 16, 16], vec![2, 3, 3], 1)
        } else {
            (
                vec![300, 400, 500, 600, 700, 800],
                vec![16; 6],
                vec![3; 6],
                2,
            )
        };
        json!({"requestType":"playbacks", "startIndex":starts, "itemsCount":counts,
            "pageIndex":self.page, "itemsType":types, "view":view, "execButtonViewMode":mode,
            "buttonsViewMode":0, "session":session, "maxRequests":1})
    }

    pub fn input(&mut self, bytes: [u8; 3], session: Option<i64>) -> Option<Value> {
        let [status, key, value] = bytes;
        let channel = status & 15;
        let kind = status & 0xf0;
        match self.model {
            Model::Apc40 => self.apc40_input(kind, channel, key, value, session),
            Model::Apc20 => self.apc20_input(kind, channel, key, value, session),
        }
    }

    fn apc20_input(
        &mut self,
        kind: u8,
        channel: u8,
        key: u8,
        value: u8,
        session: Option<i64>,
    ) -> Option<Value> {
        if channel > 7 {
            return None;
        }
        let pressed = kind == 0x90 && value != 0;
        if pressed && matches!(key, 51 | 80) {
            self.page = if key == 80 { MASTER_PAGE_20 } else { channel };
            return session.map(|id| {
                command(
                    format!("Clear ; Page {}; Group $faderpage", self.page + 1),
                    id,
                )
            });
        }

        let session = session?;
        let track_fader = FADERS_20[usize::from(channel)];
        let normalized = f64::from(value.saturating_sub(2)) * 0.008;
        match (kind, key) {
            (0xb0, 7) => Some(self.fader(track_fader, normalized, session)),
            (0xb0, 14) => Some(self.fader(0, normalized, session)),
            (0xb0, CUE_LEVEL_CC) if value != 64 => Some(json!({
                "requestType":"encoder", "name":"TILT",
                "value":f64::from(cue_level_delta(value)) * 0.15,
                "session":session, "maxRequests":0
            })),
            (0x80 | 0x90, 48..=50 | 52..=57 | 81..=86) => {
                let (exec, page) = match key {
                    48 => (track_fader, self.page),
                    49 | 50 => {
                        let start = if key == 49 { 206 } else { 106 };
                        (
                            start + self.pad_offset() + 7 - u16::from(channel),
                            self.page,
                        )
                    }
                    81 => (800 + self.pad_offset(), MASTER_PAGE_20),
                    82..=86 => (
                        300 + self.pad_offset() + u16::from(key - 82) * 100,
                        MASTER_PAGE_20,
                    ),
                    _ => {
                        let (page, exec) = self.clip_executor(channel, key)?;
                        (exec, page)
                    }
                };
                self.button(
                    (channel, key),
                    Target {
                        exec,
                        page,
                        button: u8::from(key == 48),
                    },
                    pressed,
                    session,
                )
            }
            _ => None,
        }
    }

    fn apc40_input(
        &mut self,
        kind: u8,
        channel: u8,
        key: u8,
        value: u8,
        session: Option<i64>,
    ) -> Option<Value> {
        if channel > 7 {
            return None;
        }
        let pressed = kind == 0x90 && value != 0;
        match (kind, key) {
            (0xb0, 16..=23) => return self.encoders.turn(channel, key, value, session),
            (0x80 | 0x90, 98) => {
                self.shift_held = pressed;
                return None;
            }
            (0x90, 51 | 80 | 62..=65) if pressed => {
                self.page = match key {
                    51 => channel + 8,
                    80 => MASTER_PAGE_40,
                    _ => key - 62 + 18,
                };
                let group = if key == 51 || key == 80 {
                    "; Group $faderpage"
                } else {
                    ""
                };
                return session
                    .map(|id| command(format!("Clear ; Page {}{group}", self.page + 1), id));
            }
            (0x80 | 0x90, 100 | 101) => {
                self.arrow_step = match (pressed, key) {
                    (true, 100) => 5.,
                    (true, _) => 0.5,
                    (false, _) => 1.,
                };
                return None;
            }
            _ => {}
        }

        let session = session?;
        let normalized = f64::from(value.saturating_sub(2)) * 0.008;
        let fader = FADERS_40[usize::from(channel)];
        match (kind, key) {
            (0xb0, 7) => Some(self.fader(fader, normalized, session)),
            (0xb0, 14) => Some(command(
                format!(
                    "SpecialMaster 2.1 At {}",
                    f64::from(value.saturating_sub(2)) * 0.8
                ),
                session,
            )),
            (0xb0, CUE_LEVEL_CC) if value != 64 => Some(json!({
                "requestType":"encoder","name":"PAN","value":f64::from(cue_level_delta(value))*0.15,
                "session":session,"maxRequests":0
            })),
            (0xb0, 52..=55) => {
                Some(self.fader(TRACK_CONTROL[usize::from(key - 52)], normalized, session))
            }
            (0x90, 92) if pressed => Some(command("Clear".into(), session)),
            (0x90, 91 | 93) if pressed && !self.shift_held => self
                .encoders
                .change_page(if key == 91 { -1 } else { 1 }, session),
            (0x80 | 0x90, 60 | 61) if !pressed => Some(command(
                if key == 60 { "Previous" } else { "Next" }.into(),
                session,
            )),
            (0x80 | 0x90, 87..=90) => self.button(
                (channel, key),
                Target {
                    exec: TRACK_CONTROL[usize::from(key - 87)],
                    page: self.page,
                    button: u8::from(!self.shift_held),
                },
                pressed,
                session,
            ),
            (0x90, 94..=97) if pressed => {
                let name = if key < 96 { "TILT" } else { "PAN" };
                let step = if key % 2 == 0 {
                    self.arrow_step
                } else {
                    -self.arrow_step
                };
                Some(
                    json!({"requestType":"encoder", "name":name, "value":step, "session":session, "maxRequests":0}),
                )
            }
            (0x80 | 0x90, 48..=50 | 52..=57 | 81..=86) => {
                let (exec, page) = match key {
                    48 => (fader, self.page),
                    49 => (213 - u16::from(channel), self.page),
                    50 => (113 - u16::from(channel), self.page),
                    81 => (800, MASTER_PAGE_20),
                    82..=86 => (u16::from(key - 79) * 100, MASTER_PAGE_20),
                    _ => {
                        let (page, exec) = self.clip_executor(channel, key)?;
                        (exec, page)
                    }
                };
                self.button(
                    (channel, key),
                    Target {
                        exec,
                        page,
                        button: u8::from(key == 48),
                    },
                    pressed,
                    session,
                )
            }
            _ => None,
        }
    }

    fn fader(&self, exec: u16, value: f64, session: i64) -> Value {
        json!({"requestType":"playbacks_userInput", "execIndex":exec, "pageIndex":self.page,
            "faderValue":value, "type":1, "session":session, "maxRequests":0})
    }

    fn button(
        &mut self,
        id: (u8, u8),
        target: Target,
        pressed: bool,
        session: i64,
    ) -> Option<Value> {
        if !pressed {
            return self
                .held
                .remove(&id)
                .map(|target| target.message(false, session));
        }
        match self.held.entry(id) {
            std::collections::btree_map::Entry::Vacant(entry) => {
                entry.insert(target);
                Some(target.message(true, session))
            }
            std::collections::btree_map::Entry::Occupied(_) => None,
        }
    }

    pub fn read_playbacks(&self, view: u8, reply: &Value) -> Vec<ExecutorState> {
        let Some(groups) = reply["itemGroups"].as_array() else {
            return Vec::new();
        };
        let groups_to_read: &[(u8, u16)] = match view {
            2 => &[(48, 0), (50, 106), (49, 206)],
            3 => &[
                (53, 300),
                (54, 400),
                (55, 500),
                (56, 600),
                (57, 700),
                (52, 800),
            ],
            _ => return Vec::new(),
        };
        let mut states = Vec::new();
        for (group, &(note, start)) in groups.iter().zip(groups_to_read) {
            let Some(items) = group["items"].as_array() else {
                continue;
            };
            let first = self.pad_offset() + if note == 48 { 6 } else { 0 };
            for index in 0..8 {
                let state = items
                    .get(usize::from(first) + index)
                    .and_then(|item| item.get(0))
                    .and_then(|item| ExecutorState::from_reply(start + first, index, note, item))
                    .unwrap_or(ExecutorState {
                        index: start + first + index as u16,
                        programmed: false,
                        active: false,
                        channel: 7 - index as u8,
                        note,
                    });
                if self.page == MASTER_PAGE_20 && index == 0 && (53..=57).contains(&note) {
                    states.push(ExecutorState {
                        index: state.index,
                        programmed: state.programmed,
                        active: state.active,
                        channel: 0,
                        note: SCENE_NOTES[usize::from(note - 53)],
                    });
                }
                states.push(state);
            }
        }
        states
    }

    pub fn track_control_feedback(reply: &Value) -> impl Iterator<Item = (u8, u8)> + '_ {
        TRACK_CONTROL.into_iter().enumerate().map(|(index, exec)| {
            let value = reply["itemGroups"][0]["items"][usize::from(exec)][0]["executorBlocks"][0]
                ["fader"]["v"]
                .as_f64()
                .filter(|value| value.is_finite())
                .unwrap_or_default();
            (52 + index as u8, (value.clamp(0., 1.) * 127.) as u8)
        })
    }

    pub fn playback_led(view: u8, item: &ExecutorState) -> [u8; 3] {
        let velocity = if SCENE_NOTES.contains(&item.note) {
            u8::from(item.active || item.programmed)
        } else if view == 3 && (item.active || item.programmed) {
            let steady = match item.note {
                53 | 54 => 3,
                55 | 56 => 5,
                _ => 1,
            };
            steady + u8::from(item.active)
        } else {
            u8::from(item.active)
        };
        [0x90 | item.channel, item.note, velocity]
    }
}

fn track_select_light(channel: Option<u8>) -> Option<[u8; 3]> {
    channel
        .filter(|&channel| channel < 8)
        .map(|channel| [0x90 | channel, 51, 1])
}

fn command(command: String, session: i64) -> Value {
    json!({"requestType":"command","command":command,"session":session,"maxRequests":0})
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_wings_use_the_indices_from_the_node_scripts() {
        for (model, first_fader, first_button) in [(Model::Apc40, 6, 300), (Model::Apc20, 14, 308)]
        {
            let mut mapping = Mapping::new(model);
            let fade = mapping.input([0xb7, 7, 127], Some(42)).unwrap();
            assert_eq!(fade["execIndex"], first_fader);
            assert_eq!(fade["faderValue"], 1.0);
            let press = mapping.input([0x97, 53, 127], Some(42)).unwrap();
            assert_eq!(press["execIndex"], first_button);
            assert_eq!(press["session"], 42);
            assert_eq!(mapping.playback_request(3, 42)["startIndex"][0], 300);
        }
    }

    #[test]
    fn apc40_uses_the_js60_page_selectors() {
        let mut mapping = Mapping::new(Model::Apc40);
        let session = Some(42);
        let pan = mapping.input([0xb0, CUE_LEVEL_CC, 126], session).unwrap();
        assert_eq!(pan["name"], "PAN");
        assert_eq!(pan["value"], -0.3);
        assert!(mapping.input([0xb0, CUE_LEVEL_CC, 64], session).is_none());
        for (status, note, page, group) in [
            (0x90, 51, 9, "; Group $faderpage"),
            (0x92, 51, 11, "; Group $faderpage"),
            (0x90, 80, 18, "; Group $faderpage"),
            (0x90, 62, 19, ""),
            (0x90, 65, 22, ""),
        ] {
            let press = mapping.input([status, note, 127], session).unwrap();
            assert_eq!(press["command"], format!("Clear ; Page {page}{group}"));
            assert_eq!(mapping.page, page - 1);
            assert!(mapping.input([status, note, 0], session).is_none());
        }
    }

    #[test]
    fn solo_apc40_shift_is_momentary_and_keeps_fixed_executor_banks() {
        let mut mapping = Mapping::new(Model::Apc40);
        let session = Some(42);
        mapping.input([0x93, 51, 127], session);
        assert!(mapping.input([0x90, 98, 127], session).is_none());
        assert_eq!(mapping.page, 11);
        assert!(mapping.shift_held);
        let button = mapping.input([0x90, 87, 127], session).unwrap();
        assert_eq!(button["buttonId"], 0);
        let scene = mapping.input([0x90, 82, 127], session).unwrap();
        assert_eq!(scene["execIndex"], 300);
        assert_eq!(scene["pageIndex"], 16);
        let all = mapping.input([0x90, 81, 127], session).unwrap();
        assert_eq!(all["execIndex"], 800);
        assert_eq!(all["pageIndex"], 16);
        assert_eq!(
            mapping.input([0xb7, 7, 127], session).unwrap()["execIndex"],
            6
        );
        assert!(mapping.input([0x80, 98, 0], session).is_none());
        assert!(!mapping.shift_held);
        assert_eq!(
            mapping.input([0x80, 87, 0], session).unwrap()["buttonId"],
            0
        );
        assert_eq!(
            mapping.input([0x90, 87, 127], session).unwrap()["buttonId"],
            1
        );
        assert_eq!(
            mapping.input([0x80, 60, 0], session).unwrap()["command"],
            "Previous"
        );
    }

    #[test]
    fn paired_shift_is_momentary_and_edits_pads_across_the_two_controllers() {
        let mut apc40 = Mapping::new(Model::Apc40);
        let mut apc20 = Mapping::new(Model::Apc20);
        let mut shortcuts = EditShortcuts::default();
        let session = Some(42);
        apc40.set_paired(true);
        apc20.set_paired(true);
        apc40.input([0x90, 51, 127], session);
        apc40.input([0x90, 98, 127], session);
        assert_eq!(apc40.page, 8);
        assert!(apc40.shift_held);
        assert!(
            shortcuts
                .input(&apc40, [0x90, 59, 127], 42)
                .unwrap()
                .0
                .is_none()
        );
        apc40.input([0x90, 98, 0], session);
        assert!(!apc40.shift_held);
        assert!(
            shortcuts
                .input(&apc20, [0x90, 53, 127], 42)
                .unwrap()
                .0
                .is_none()
        );
        let (message, _) = shortcuts.input(&apc40, [0x90, 53, 127], 42).unwrap();
        assert_eq!(
            message.unwrap()["command"],
            "Copy Exec 316 At Exec 308 Please"
        );
        assert!(shortcuts.input(&apc40, [0x90, 60, 127], 42).is_none());
        apc40.input([0x90, 98, 127], session);
        assert!(
            shortcuts
                .input(&apc40, [0x90, 60, 127], 42)
                .unwrap()
                .0
                .is_none()
        );
        assert!(
            shortcuts
                .input(&apc40, [0x90, 92, 127], 42)
                .unwrap()
                .0
                .is_some_and(|message| message["command"] == "Clear")
        );
        assert!(shortcuts.input(&apc20, [0x90, 53, 127], 42).is_none());
    }

    #[test]
    fn paired_edit_shortcuts_act_once_on_the_selected_executor() {
        let mut apc = Mapping::new(Model::Apc40);
        apc.set_paired(true);
        apc.input([0x90, 98, 127], Some(42));
        let mut shortcuts = EditShortcuts::default();
        for (key, expected) in [
            (60, "Delete Executor 308 Please"),
            (61, "Edit Exec 308 Please"),
        ] {
            assert!(
                shortcuts
                    .input(&apc, [0x90, key, 127], 42)
                    .unwrap()
                    .0
                    .is_none()
            );
            assert!(shortcuts.input(&apc, [0x80, 53, 0], 42).is_none());
            let (message, _) = shortcuts.input(&apc, [0x90, 53, 127], 42).unwrap();
            assert_eq!(message.unwrap()["command"], expected);
            assert!(shortcuts.input(&apc, [0x90, 53, 127], 42).is_none());
        }
        shortcuts.input(&apc, [0x90, 58, 127], 42);
        assert!(
            shortcuts
                .input(&apc, [0x90, 53, 127], 42)
                .unwrap()
                .0
                .is_none()
        );
        let (message, _) = shortcuts.input(&apc, [0x91, 53, 127], 42).unwrap();
        assert_eq!(message.unwrap()["command"], "Move Exec 308 At 307 Please");
    }

    #[test]
    fn apc40_sends_js60_encoder_knob_and_stop_commands() {
        let mut mapping = Mapping::new(Model::Apc40);
        let session = Some(42);
        for (note, name, value) in [
            (94, "TILT", 0.5),
            (95, "TILT", -0.5),
            (96, "PAN", 0.5),
            (97, "PAN", -0.5),
        ] {
            assert_eq!(
                mapping.input([0x90, note, 127], session),
                Some(json!({
                    "requestType":"encoder", "name": name, "value":value, "session":42, "maxRequests":0
                }))
            );
        }
        for cc in 52..=55 {
            let knob = mapping.input([0xb0, cc, 127], session).unwrap();
            assert_eq!(knob["execIndex"], 57 - cc);
            assert_eq!(knob["faderValue"], 1.0);
        }
        assert_eq!(
            mapping.input([0xb0, 14, 127], session).unwrap()["command"],
            "SpecialMaster 2.1 At 100"
        );
        assert_eq!(
            mapping.input([0x90, 92, 127], session).unwrap()["command"],
            "Clear"
        );
    }

    #[test]
    fn solo_apc20_selects_tracks_and_launches_scenes_on_page_seventeen() {
        let session = Some(42);
        let mut mapping = Mapping::new(Model::Apc20);
        let select = mapping.input([0x94, 51, 127], session).unwrap();
        assert_eq!(select["command"], "Clear ; Page 5; Group $faderpage");
        assert_eq!(mapping.page_light(), Some([0x94, 51, 1]));
        let scene = mapping.input([0x90, 86, 127], session).unwrap();
        assert_eq!(scene["pageIndex"], 16);
        assert_eq!(scene["execIndex"], 708);
        assert_eq!(mapping.page, 4);
        let select = mapping.input([0x90, 80, 127], session).unwrap();
        assert_eq!(select["command"], "Clear ; Page 17; Group $faderpage");
        assert_eq!(mapping.page_light(), Some([0x90, 80, 1]));
        let release = mapping.input([0x90, 86, 0], session).unwrap();
        assert_eq!(release["pageIndex"], 16);
        assert_eq!(release["released"], true);
        assert_eq!(
            mapping.input([0x90, 81, 127], session).unwrap()["execIndex"],
            808
        );

        mapping.set_paired(true);
        let scene = mapping.input([0x90, 86, 127], session).unwrap();
        assert_eq!(scene["execIndex"], 708);
        assert_eq!(scene["pageIndex"], 16);
        assert_eq!(mapping.page, 16);
    }

    #[test]
    fn solo_apc20_master_cue_level_and_leds_follow_the_latest_script() {
        let session = Some(42);
        let mut mapping = Mapping::new(Model::Apc20);
        let master = mapping.input([0xb0, 14, 127], session).unwrap();
        assert_eq!(master["execIndex"], 0);
        assert_eq!(master["faderValue"], 1.0);
        let tilt = mapping.input([0xb0, 47, 126], session).unwrap();
        assert_eq!(tilt["name"], "TILT");
        assert_eq!(tilt["value"], -0.3);
        assert!(mapping.input([0xb0, 47, 64], session).is_none());
        let solo = mapping.input([0x90, 49, 127], session).unwrap();
        assert_eq!(solo["execIndex"], 221);
        let activator = mapping.input([0x90, 50, 127], session).unwrap();
        assert_eq!(activator["execIndex"], 121);
        let arm = mapping.input([0x90, 48, 127], session).unwrap();
        assert_eq!(arm["execIndex"], 21);
        assert_eq!(arm["buttonId"], 1);

        let mut faders = vec![json!([]); 22];
        let mut buttons = vec![json!([]); 16];
        faders[14] = json!([{"isRun":1}]);
        buttons[8] = json!([{"isRun":1}]);
        let reply = json!({"itemGroups":[
            {"items":faders}, {"items":buttons}, {"items":buttons}
        ]});
        let feedback: Vec<_> = mapping
            .read_playbacks(2, &reply)
            .iter()
            .map(|item| Mapping::playback_led(2, item))
            .collect();
        for note in [48, 50, 49] {
            assert!(feedback.contains(&[0x97, note, 1]));
        }
        for channel in 0..7 {
            assert!(feedback.contains(&[0x90 | channel, 49, 0]));
        }
        mapping.set_paired(true);
        assert_eq!(
            mapping
                .read_playbacks(2, &reply)
                .iter()
                .map(|item| Mapping::playback_led(2, item))
                .collect::<Vec<_>>(),
            feedback
        );
        mapping.input([0x80, 49, 0], session);
        assert_eq!(
            mapping.input([0x90, 49, 127], session).unwrap()["execIndex"],
            221
        );
        let reply = json!({"itemGroups":[{"items":buttons}]});
        assert_eq!(mapping.read_playbacks(3, &reply).len(), 8);
        mapping.input([0x90, 80, 127], session);
        let feedback: Vec<_> = mapping
            .read_playbacks(3, &reply)
            .iter()
            .map(|item| Mapping::playback_led(3, item))
            .collect();
        assert!(feedback.contains(&[0x90, 82, 1]));
        assert!(feedback.contains(&[0x97, 53, 4]));
    }

    #[test]
    fn zero_velocity_releases_the_executor_on_its_original_page() {
        let mut mapping = Mapping::new(Model::Apc40);
        let press = mapping.input([0x90, 48, 127], Some(42)).unwrap();
        mapping.input([0x92, 51, 127], Some(42));
        let release = mapping.input([0x90, 48, 0], Some(42)).unwrap();
        assert_eq!(release["execIndex"], press["execIndex"]);
        assert_eq!(release["buttonId"], 1);
        assert_eq!(release["pageIndex"], 0);
        assert_eq!(release["released"], true);
        assert_eq!(mapping.page, 10);
    }

    #[test]
    fn playback_requests_cover_both_controller_banks() {
        for model in [Model::Apc20, Model::Apc40] {
            let mapping = Mapping::new(model);
            let faders = mapping.playback_request(2, 42);
            assert_eq!(faders["startIndex"], json!([0, 106, 206]));
            assert_eq!(faders["itemsCount"], json!([22, 16, 16]));
            let pads = mapping.playback_request(3, 42);
            assert_eq!(pads["startIndex"], json!([300, 400, 500, 600, 700, 800]));
            assert_eq!(pads["itemsCount"], json!(vec![16; 6]));
        }
    }

    #[test]
    fn playback_feedback_handles_partial_and_empty_groups() {
        let mapping = Mapping::new(Model::Apc20);
        let mut items = vec![json!([]); 8];
        items.extend([
            json!([{"isRun":1}]),
            json!([{"isRun":0,"i":{"c":"#FF9900"}}]),
        ]);
        let reply = json!({"itemGroups":[{"items":items}]});
        assert_eq!(
            mapping
                .read_playbacks(3, &reply)
                .iter()
                .take(3)
                .map(|item| (item.index, item.active, Mapping::playback_led(3, item)))
                .collect::<Vec<_>>(),
            [
                (308, true, [0x97, 53, 4]),
                (309, false, [0x96, 53, 3]),
                (310, false, [0x95, 53, 0])
            ]
        );
        assert!(mapping.read_playbacks(3, &json!({})).is_empty());
        assert_eq!(Model::detect("MIDIIN2 (Akai APC 20)"), Some(Model::Apc20));
        assert_eq!(Model::detect("APC40 mkII"), None);
    }

    #[test]
    fn mode_two_uses_row_colors_and_only_blinks_active_executors() {
        let mapping = Mapping::new(Model::Apc40);
        let group = json!({"items":[
            [{"isRun":0,"i":{"c":"#000000"}}],
            [{"isRun":0,"i":{"c":"#FFFFFF"}}],
            [{"isRun":1,"i":{"c":"#000000"}}]
        ]});
        let reply = json!({"itemGroups": vec![group; 6]});
        let colors = mapping
            .read_playbacks(3, &reply)
            .iter()
            .map(|item| Mapping::playback_led(3, item)[2])
            .collect::<Vec<_>>();
        assert_eq!(
            colors
                .chunks_exact(8)
                .flat_map(|group| &group[..3])
                .copied()
                .collect::<Vec<_>>(),
            [0, 3, 4, 0, 3, 4, 0, 5, 6, 0, 5, 6, 0, 1, 2, 0, 1, 2]
        );
    }
}
