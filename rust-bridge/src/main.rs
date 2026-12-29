#![cfg_attr(windows, windows_subsystem = "windows")]

mod apc60;
mod api;
mod bridge;
mod controller;
mod mapping;

use bridge::{Action, Bridge, ConnectedDevice, LinkState, LogEvent, Settings, Status};
use gpui::prelude::FluentBuilder;
use gpui::{
    App, AppContext, Bounds, ClickEvent, Context, Div, Entity, FontWeight, InteractiveElement,
    IntoElement, ParentElement, Render, SharedString, Stateful, StatefulInteractiveElement, Styled,
    TitlebarOptions, Window, WindowBounds, WindowOptions, div, px, rgb, size, svg,
};
use gpui_component::input::{Input, InputEvent, InputState};
use mapping::Model;
use std::borrow::Cow;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;

const INK: u32 = 0xf0f0f0;
const MUTED: u32 = 0xb6b6b6;
const ACCENT: u32 = 0x84bfee;
const BACKGROUND: u32 = 0x1a1a1a;
const SURFACE: u32 = 0x1d1d1d;
const INSET: u32 = 0x171717;
const BAR: u32 = 0x202020;
const LINE: u32 = 0x333333;
const GREEN: u32 = 0xa7dfbf;
const RED: u32 = 0xf2aaa5;
const RAIL_WIDTH: f32 = 174.;
const SELECTED: u32 = 0x2d2d2d;
const UI_FONT: &str = "Inal Sans";

fn load_ui_font(cx: &App) -> &'static str {
    let fonts: [&[u8]; 4] = [
        include_bytes!("../assets/fonts/InalSans-Regular.ttf"),
        include_bytes!("../assets/fonts/InalSans-Medium.ttf"),
        include_bytes!("../assets/fonts/InalSans-SemiBold.ttf"),
        include_bytes!("../assets/fonts/InalSans-Bold.ttf"),
    ];
    if cx
        .text_system()
        .add_fonts(fonts.into_iter().map(Cow::Borrowed).collect())
        .is_ok()
    {
        UI_FONT
    } else {
        "Segoe UI"
    }
}

fn confirm_window_close(window: &Window, cx: &App) {
    let confirmation_open = std::rc::Rc::new(std::cell::Cell::new(false));
    window.on_window_should_close(cx, move |window, cx| {
        if confirmation_open.replace(true) {
            return false;
        }

        let answer = window.prompt(
            gpui::PromptLevel::Info,
            "Czy na pewno zamknąć aplikację?",
            None,
            &[
                gpui::PromptButton::cancel("Anuluj"),
                gpui::PromptButton::ok("Zamknij"),
            ],
            cx,
        );
        let confirmation_open = confirmation_open.clone();
        window
            .spawn(cx, async move |cx| {
                let confirmed = answer.await == Ok(1);
                confirmation_open.set(false);
                if confirmed {
                    let _ = cx.update(|window, _| window.remove_window());
                }
            })
            .detach();
        false
    });
}

fn main() -> anyhow::Result<()> {
    let bridge = Bridge::start()?;
    let actions = bridge.actions.clone();
    let shared = bridge.status.clone();
    gpui_platform::application()
        .with_assets(gpui_kit_assets::AllAssets)
        .run(move |cx: &mut App| {
            let font = load_ui_font(cx);
            gpui_component::init(cx);
            gpui_component::theme::Theme::change(gpui_component::theme::ThemeMode::Dark, None, cx);
            gpui_component::theme::Theme::update(cx, |theme| {
                theme.font_family = font.into();
                theme.font_size = px(14.);
            });
            let bounds = Bounds::centered(None, size(px(1190.), px(865.)), cx);
            let window = cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    window_min_size: Some(size(px(680.), px(620.))),
                    titlebar: Some(TitlebarOptions {
                        title: Some(concat!("dot2 MIDI ", env!("CARGO_PKG_VERSION")).into()),
                        ..Default::default()
                    }),
                    ..Default::default()
                },
                move |window, cx| {
                    confirm_window_close(window, cx);
                    window.set_rem_size(px(16.));
                    let panel = cx.new(|cx| Panel::new(actions, shared, font, window, cx));
                    cx.new(|cx| gpui_component::Root::new(panel, window, cx))
                },
            );
            cx.spawn(async move |cx| {
                if let Err(error) = window.await {
                    eprintln!("{error:#}");
                    cx.update(|cx| cx.quit());
                }
            })
            .detach();
            cx.on_window_closed(|cx, _| {
                if cx.windows().is_empty() {
                    cx.quit();
                }
            })
            .detach();
            cx.activate(true);
        });
    bridge.shutdown();
    Ok(())
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Selection {
    All,
    Midi(u64),
    Api,
}

impl Selection {
    fn key(self) -> usize {
        match self {
            Self::All => 0,
            Self::Api => 1,
            Self::Midi(id) => id as usize + 2,
        }
    }
}

struct Panel {
    address: Entity<InputState>,
    password: Entity<InputState>,
    actions: mpsc::UnboundedSender<Action>,
    state: Status,
    selected: Selection,
    show_events: bool,
    blink_on: bool,
    font: &'static str,
    error: Option<&'static str>,
}

impl Panel {
    fn new(
        actions: mpsc::UnboundedSender<Action>,
        shared: Arc<Mutex<Status>>,
        font: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let address = cx.new(|cx| InputState::new(window, cx).default_value("ws://127.0.0.1:80/"));
        let password = cx.new(|cx| {
            InputState::new(window, cx)
                .default_value("remote")
                .masked(true)
        });
        for field in [&address, &password] {
            cx.subscribe(field, |panel, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) && !panel.connected_or_waiting() {
                    panel.toggle(cx);
                }
            })
            .detach();
        }
        let state = shared.lock().unwrap().clone();
        cx.spawn(async move |view, cx| {
            let started = Instant::now();
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(32))
                    .await;
                let next = shared.lock().unwrap().clone();
                let blink_on = !next
                    .devices
                    .iter()
                    .any(|device| device.midi.playback_is_blinking())
                    || (started.elapsed().as_millis() / 360) % 2 == 0;
                if view
                    .update(cx, |panel, cx| {
                        if panel.state != next || panel.blink_on != blink_on {
                            if let Selection::Midi(id) = panel.selected
                                && !next.devices.iter().any(|device| device.id == id)
                            {
                                panel.selected = Selection::All;
                            }
                            panel.state = next;
                            panel.blink_on = blink_on;
                            cx.notify();
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        let mut panel = Self {
            address,
            password,
            actions,
            state,
            selected: Selection::All,
            show_events: false,
            blink_on: true,
            font,
            error: None,
        };
        panel.toggle(cx);
        panel
    }

    fn connected_or_waiting(&self) -> bool {
        !matches!(self.state.link, LinkState::Offline | LinkState::Rejected(_))
    }

    fn toggle(&mut self, cx: &mut Context<Self>) {
        self.error = None;
        let action = if self.connected_or_waiting() {
            Action::Disconnect
        } else {
            let value = self.address.read(cx).value();
            let address = value.trim();
            let Ok(request) = address.into_client_request() else {
                self.error = Some("Podaj poprawny adres, np. ws://127.0.0.1:80/.");
                cx.notify();
                return;
            };
            if request.uri().scheme_str() != Some("ws") || request.uri().host().is_none() {
                self.error = Some("Adres Web Remote musi zaczynać się od ws://.");
                cx.notify();
                return;
            }
            Action::Connect(Settings {
                address: address.to_owned(),
                password: self.password.read(cx).value().to_string(),
            })
        };
        if self.actions.send(action).is_err() {
            self.error = Some("Proces MIDI zakończył pracę. Uruchom aplikację ponownie.");
        }
        cx.notify();
    }

    fn tab(
        &self,
        id: Selection,
        label: String,
        sidebar: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let active = self.selected == id;
        div()
            .id(("device-tab", id.key()))
            .flex()
            .items_center()
            .gap(px(7.))
            .h(px(32.))
            .px(px(11.))
            .flex_shrink_0()
            .when(sidebar, |tab| tab.w_full())
            .rounded(px(5.))
            .bg(rgb(if active {
                SELECTED
            } else if sidebar {
                BAR
            } else {
                BACKGROUND
            }))
            .text_color(rgb(if active { INK } else { MUTED }))
            .text_sm()
            .hover(|style| style.bg(rgb(0x303030)))
            .cursor_pointer()
            .on_click(cx.listener(move |panel, event: &ClickEvent, _, cx| {
                if !event.is_right_click() {
                    panel.selected = id;
                    cx.notify();
                }
            }))
            .child(icon(
                match id {
                    Selection::Midi(_) => "keyboard-music",
                    Selection::All => "layout-grid",
                    Selection::Api => "plug",
                },
                if id == Selection::Api && !self.state.api_clients.is_empty() {
                    GREEN
                } else if active {
                    ACCENT
                } else {
                    MUTED
                },
            ))
            .child(label)
    }

    fn device_navigation(&self, sidebar: bool, cx: &mut Context<Self>) -> Div {
        div()
            .flex()
            .gap(px(4.))
            .p(px(8.))
            .when(sidebar, |rail| {
                rail.w(px(RAIL_WIDTH))
                    .flex_shrink_0()
                    .flex_col()
                    .bg(rgb(BAR))
                    .border_r_1()
                    .border_color(rgb(LINE))
                    .child(
                        div()
                            .px(px(10.))
                            .pt(px(6.))
                            .pb(px(3.))
                            .text_xs()
                            .text_color(rgb(MUTED))
                            .child("Urządzenia"),
                    )
            })
            .when(!sidebar, |tabs| tabs.flex_wrap().items_center())
            .child(self.tab(Selection::All, "Wszystkie".into(), sidebar, cx))
            .children(self.state.devices.iter().map(|device| {
                self.tab(Selection::Midi(device.id), device.name.clone(), sidebar, cx)
            }))
            .child(self.tab(
                Selection::Api,
                if self.state.api_clients.is_empty() {
                    "API".into()
                } else {
                    format!("API · {}", self.state.api_clients.len())
                },
                sidebar,
                cx,
            ))
    }

    fn route(&self, device: &ConnectedDevice, cx: &mut Context<Self>) -> Div {
        let id = device.id;
        div().flex().gap(px(3.)).children(
            [
                (None, "Bez wyjścia"),
                (Some(1), "Wing 1"),
                (Some(2), "Wing 2"),
            ]
            .into_iter()
            .enumerate()
            .map(|(index, (wing, label))| {
                let active = wing == device.wing;
                let occupied = wing.is_some()
                    && self
                        .state
                        .devices
                        .iter()
                        .any(|other| other.id != id && other.wing == wing);
                div()
                    .id(SharedString::from(format!("route-{id}-{index}")))
                    .px(px(6.))
                    .py(px(2.))
                    .rounded(px(4.))
                    .border_1()
                    .border_color(rgb(if active { 0x5b5b5b } else { LINE }))
                    .bg(rgb(if active { SELECTED } else { SURFACE }))
                    .text_color(rgb(if active { ACCENT } else { MUTED }))
                    .text_xs()
                    .child(if occupied {
                        format!("Przełącz {label}")
                    } else {
                        label.to_owned()
                    })
                    .cursor_pointer()
                    .hover(|style| style.bg(rgb(BAR)))
                    .on_click(cx.listener(move |panel, event: &ClickEvent, _, _| {
                        if !event.is_right_click() {
                            let _ = panel.actions.send(Action::SetWing(id, wing));
                        }
                    }))
            }),
        )
    }

    fn devices_view(&self, width: f32, cx: &mut Context<Self>) -> Div {
        let cols = if width >= 980. && self.selected == Selection::All {
            2
        } else {
            1
        };
        let visible = self
            .state
            .devices
            .iter()
            .filter(|device| {
                self.selected == Selection::All || self.selected == Selection::Midi(device.id)
            })
            .collect::<Vec<_>>();
        let mut cards = Vec::new();
        if self.state.devices.is_empty() {
            for model in Model::ALL {
                cards.push(controller::device_panel(model, None, div(), self.blink_on));
            }
        } else {
            for device in visible {
                cards.push(controller::device_panel(
                    device.model,
                    Some(device),
                    self.route(device, cx),
                    self.blink_on,
                ));
            }
        }
        div().flex().flex_col().gap(px(12.)).children(
            std::iter::from_fn(|| {
                if cards.is_empty() {
                    None
                } else {
                    let end = cols.min(cards.len());
                    Some(
                        div()
                            .flex()
                            .items_stretch()
                            .gap(px(12.))
                            .children(cards.drain(..end).collect::<Vec<_>>()),
                    )
                }
            })
            .collect::<Vec<_>>(),
        )
    }

    fn api_view(&self) -> Div {
        let count = self.state.api_clients.len();
        let (badge, tone) = if self.state.api_issue.is_some() {
            ("Błąd nasłuchu".into(), RED)
        } else if count > 0 {
            (format!("Połączenia · {count}"), GREEN)
        } else {
            ("Oczekiwanie na klienta".into(), MUTED)
        };
        let address = self.state.api_issue.clone().unwrap_or_else(|| {
            self.state.api_address.map_or_else(
                || "Uruchamianie API…".into(),
                |address| format!("ws://{address}/v1"),
            )
        });
        div()
            .rounded(px(5.))
            .border_1()
            .border_color(rgb(LINE))
            .bg(rgb(SURFACE))
            .overflow_hidden()
            .child(
                div()
                    .min_h(px(55.))
                    .px(px(15.))
                    .gap(px(8.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .child(icon("plug", ACCENT))
                            .child(
                                div()
                                    .min_w_0()
                                    .child(
                                        div()
                                            .text_sm()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child("Zewnętrzne API"),
                                    )
                                    .child(
                                        div()
                                            .truncate()
                                            .text_xs()
                                            .text_color(rgb(MUTED))
                                            .child(address),
                                    ),
                            ),
                    )
                    .child(pill(badge, tone)),
            )
            .child(
                event_columns(
                    "Czas".into(),
                    "Klient".into(),
                    None,
                    div().child("Zdarzenie"),
                )
                .bg(rgb(INSET))
                .text_color(rgb(MUTED))
                .border_t_1()
                .border_color(rgb(LINE)),
            )
            .when(self.state.api_events.is_empty(), |view| {
                view.child(
                    div()
                        .px(px(11.))
                        .py(px(12.))
                        .text_xs()
                        .text_color(rgb(MUTED))
                        .child("Brak zdarzeń API"),
                )
            })
            .children(
                self.state
                    .api_events
                    .iter()
                    .map(|event| event_row(event, false)),
            )
    }

    fn events_view(&self) -> Div {
        let events = self
            .state
            .events
            .iter()
            .filter(|event| match self.selected {
                Selection::Midi(id) => event.device.is_none_or(|source| source == id),
                _ => true,
            })
            .collect::<Vec<_>>();
        div()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .h(px(177.))
            .mx(px(14.))
            .mb(px(11.))
            .rounded(px(6.))
            .border_1()
            .border_color(rgb(LINE))
            .bg(rgb(SURFACE))
            .overflow_hidden()
            .child(
                div()
                    .h(px(34.))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_between()
                    .px(px(11.))
                    .border_b_1()
                    .border_color(rgb(LINE))
                    .bg(rgb(BAR))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(icon("list-clock", ACCENT))
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child("Zdarzenia"),
                            ),
                    )
                    .child(div().text_xs().text_color(rgb(MUTED)).child(
                        if matches!(self.selected, Selection::Midi(_)) {
                            "Wybrane urządzenie"
                        } else {
                            "Wszystkie urządzenia"
                        },
                    )),
            )
            .child(
                event_columns(
                    "Czas".into(),
                    "Źródło".into(),
                    Some("Sygnał MIDI".into()),
                    div().child("dot2"),
                )
                .bg(rgb(INSET))
                .text_color(rgb(MUTED)),
            )
            .child(
                div()
                    .id(("journal", self.selected.key()))
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .when(events.is_empty(), |list| {
                        list.child(
                            div()
                                .px(px(11.))
                                .py(px(12.))
                                .text_xs()
                                .text_color(rgb(MUTED))
                                .child("Oczekiwanie na zdarzenia MIDI"),
                        )
                    })
                    .children(events.into_iter().map(|event| event_row(event, true))),
            )
    }
}

impl Render for Panel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (link, tone, detail) = match &self.state.link {
            LinkState::Offline => ("Rozłączono", MUTED, "Web Remote jest rozłączone".to_owned()),
            LinkState::Connecting => (
                "Łączenie",
                ACCENT,
                "Otwieranie połączenia WebSocket…".to_owned(),
            ),
            LinkState::SigningIn => (
                "Logowanie",
                ACCENT,
                "Oczekiwanie na sesję Web Remote…".to_owned(),
            ),
            LinkState::Online(id) => ("Połączono", GREEN, format!("Sesja dot2 · {id}")),
            LinkState::Retrying(error) => ("Ponawianie", RED, error.clone()),
            LinkState::Rejected(error) => ("Odrzucono", RED, error.clone()),
        };
        let locked = self.connected_or_waiting();
        let width: f32 = window.viewport_size().width.into();
        let detail = self
            .error
            .map(str::to_owned)
            .or_else(|| self.state.midi_issue.clone())
            .unwrap_or(detail);
        let sidebar = width >= 800.;
        let content_width = width - if sidebar { RAIL_WIDTH } else { 0. };
        let boards = div()
            .id(("console", self.selected.key()))
            .flex_1()
            .min_w_0()
            .min_h_0()
            .overflow_y_scroll()
            .px(px(14.))
            .py(px(10.))
            .child(if self.selected == Selection::Api {
                self.api_view()
            } else {
                self.devices_view(content_width, cx)
            });

        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(BACKGROUND))
            .text_color(rgb(INK))
            .font_family(self.font)
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_between()
                    .h(px(43.))
                    .px(px(15.))
                    .border_b_1()
                    .border_color(rgb(LINE))
                    .bg(rgb(BAR))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(icon("sliders-vertical", ACCENT))
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child("dot2 MIDI"),
                            ),
                    )
                    .child(pill(link, tone)),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .flex_wrap()
                    .items_end()
                    .gap(px(9.))
                    .p(px(12.))
                    .border_b_1()
                    .border_color(rgb(LINE))
                    .bg(rgb(INSET))
                    .child(div().flex_1().min_w(px(210.)).child(field(
                        "Adres WebSocket",
                        &self.address,
                        locked,
                    )))
                    .child(div().w(px(150.)).child(field(
                        "Hasło Web Remote",
                        &self.password,
                        locked,
                    )))
                    .child(
                        div()
                            .id("połączenie")
                            .h(px(31.))
                            .w(px(102.))
                            .flex_shrink_0()
                            .rounded(px(4.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .gap(px(6.))
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .border_1()
                            .border_color(rgb(if locked { LINE } else { 0x5b5b5b }))
                            .bg(rgb(if locked { BAR } else { SELECTED }))
                            .text_color(rgb(INK))
                            .hover(|style| style.bg(rgb(0x393939)))
                            .cursor_pointer()
                            .on_click(cx.listener(|panel, event: &ClickEvent, _, cx| {
                                if !event.is_right_click() {
                                    panel.toggle(cx);
                                }
                            }))
                            .child(icon(if locked { "unplug" } else { "plug" }, ACCENT))
                            .child(match &self.state.link {
                                LinkState::Online(_) => "Rozłącz",
                                _ if locked => "Zatrzymaj",
                                _ => "Połącz",
                            }),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .when(!sidebar, |layout| layout.flex_col())
                    .child(self.device_navigation(sidebar, cx))
                    .child(boards),
            )
            .when(self.show_events, |root| root.child(self.events_view()))
            .child(
                div()
                    .h(px(37.))
                    .flex_shrink_0()
                    .px(px(15.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(14.))
                    .border_t_1()
                    .border_color(rgb(LINE))
                    .bg(rgb(INSET))
                    .text_xs()
                    .text_color(rgb(MUTED))
                    .child(div().min_w_0().truncate().child(detail))
                    .child(
                        div()
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .gap(px(14.))
                            .child(format!(
                                "Wejścia MIDI {}  ·  Wysłane {}",
                                self.state.devices.len(),
                                self.state.sent
                            ))
                            .child(
                                toolbar_button(
                                    ("journal-toggle", 0),
                                    if self.show_events {
                                        "Ukryj zdarzenia"
                                    } else {
                                        "Zdarzenia"
                                    },
                                    "list-clock",
                                    self.show_events,
                                )
                                .on_click(cx.listener(
                                    |panel, event: &ClickEvent, _, cx| {
                                        if !event.is_right_click() {
                                            panel.show_events = !panel.show_events;
                                            cx.notify();
                                        }
                                    },
                                )),
                            ),
                    ),
            )
    }
}

fn event_columns(time: String, source: String, signal: Option<String>, detail: Div) -> Div {
    div()
        .h(px(25.))
        .px(px(10.))
        .flex()
        .items_center()
        .gap(px(8.))
        .text_xs()
        .border_b_1()
        .border_color(rgb(LINE))
        .child(
            div()
                .w(px(67.))
                .flex_shrink_0()
                .font_family("Consolas")
                .child(time),
        )
        .child(div().w(px(126.)).flex_shrink_0().truncate().child(source))
        .when_some(signal, |row, signal| {
            row.child(div().w(px(200.)).flex_shrink_0().truncate().child(signal))
        })
        .child(detail.flex_1().min_w_0().truncate())
}

fn event_row(event: &LogEvent, show_midi: bool) -> Div {
    let ms = event.elapsed.as_millis();
    let time = format!(
        "{:02}:{:02}.{:03}",
        ms / 60_000,
        (ms / 1000) % 60,
        ms % 1000
    );
    let signal = show_midi.then(|| {
        event
            .midi
            .map(|(model, frame)| controller::event_signal(model, frame))
            .unwrap_or_else(|| "—".into())
    });
    let prefix = if event.sent { "Wysłano · " } else { "" };
    let detail = div()
        .text_color(rgb(if event.observed {
            GREEN
        } else if event.sent {
            ACCENT
        } else {
            MUTED
        }))
        .child(format!("{prefix}{}", event.detail));
    event_columns(time, event.source.clone(), signal, detail)
}

fn icon(name: &'static str, color: u32) -> impl IntoElement {
    svg()
        .path(format!("icons/{name}.svg"))
        .size(px(14.))
        .text_color(rgb(color))
}

fn toolbar_button(
    id: (&'static str, usize),
    label: &'static str,
    glyph: &'static str,
    active: bool,
) -> Stateful<Div> {
    div()
        .id(id)
        .h(px(32.))
        .px(px(10.))
        .gap(px(6.))
        .flex_shrink_0()
        .flex()
        .items_center()
        .rounded(px(5.))
        .border_1()
        .border_color(rgb(if active { LINE } else { BACKGROUND }))
        .bg(rgb(if active { BAR } else { BACKGROUND }))
        .text_sm()
        .text_color(rgb(if active { INK } else { MUTED }))
        .cursor_pointer()
        .hover(|style| style.bg(rgb(SURFACE)))
        .child(icon(glyph, if active { ACCENT } else { MUTED }))
        .child(label)
}

fn pill(text: impl Into<SharedString>, color: u32) -> Div {
    div()
        .flex_shrink_0()
        .flex()
        .items_center()
        .gap(px(6.))
        .text_xs()
        .text_color(rgb(color))
        .child(div().size(px(6.)).rounded_full().bg(rgb(color)))
        .child(text.into())
}

fn field(label: &'static str, state: &Entity<InputState>, locked: bool) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(3.))
        .child(div().text_xs().text_color(rgb(MUTED)).child(label))
        .child(
            div()
                .h(px(31.))
                .flex()
                .items_center()
                .rounded(px(4.))
                .border_1()
                .border_color(rgb(LINE))
                .bg(rgb(if locked { BAR } else { SURFACE }))
                .px(px(4.))
                .child(Input::new(state).appearance(false).disabled(locked)),
        )
}
