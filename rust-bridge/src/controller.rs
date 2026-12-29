use crate::bridge::{ConnectedDevice, DeviceState, KeyState};
use crate::mapping::{CUE_LEVEL_CC, Model, cue_level_delta};
use crate::{ACCENT, BACKGROUND, GREEN, INK, INSET, LINE, MUTED, RED, SURFACE, icon, pill};
use gpui::prelude::FluentBuilder;
use gpui::{Div, FontWeight, ParentElement, Styled, div, px, rgb};

const PAD: f32 = 27.0;
const GAP: f32 = 3.0;
const FUNCTION_HEIGHT: f32 = 16.0;
const METER_HEIGHT: f32 = 67.0;
const METER_WIDTH: f32 = 10.0;
const PRESSED: u32 = 0xb5e7cc;
const RELEASED: u32 = 0x445b52;
const KEY_FACE: u32 = 0x303030;
const KEY_EDGE: u32 = 0x4a4a4a;
const METER: u32 = 0x84b9dd;
const TRACK_LABELS: [&str; 8] = ["1", "2", "3", "4", "5", "6", "7", "8"];
const SCENES: [&str; 5] = ["S1", "S2", "S3", "S4", "S5"];
const TRACK_CONTROLS: [&str; 4] = ["Pan", "A", "B", "C"];
const DEVICE_CONTROLS: [&str; 8] = ["Clip", "Dev", "←", "→", "Detail", "Quant", "Dub", "Metro"];
const APC40_TRANSPORT: [(u8, &str); 3] = [(91, "▶"), (92, "■"), (93, "●")];
const APC40_NAVIGATION: [&str; 8] = [
    "Góra",
    "Dół",
    "Prawo",
    "Lewo",
    "Shift",
    "Tap Tempo",
    "Nudge +",
    "Nudge −",
];

pub fn device_panel(
    model: Model,
    device: Option<&ConnectedDevice>,
    route: Div,
    blink_on: bool,
) -> Div {
    let empty = DeviceState::default();
    let state = device.map_or(&empty, |device| &device.midi);
    let status = match (device, &state.issue) {
        (None, _) => pill("Odłączono", MUTED),
        (Some(_), Some(_)) => pill("Sprawdź MIDI", RED),
        (Some(_), None) => pill("USB", GREEN),
    };
    let description = state
        .issue
        .as_deref()
        .or(state.port.as_deref())
        .unwrap_or("Oczekiwanie na USB");
    let last = state
        .last_pressed
        .map(|(channel, note)| control_name(model, channel, note))
        .unwrap_or_else(|| "Ostatni przycisk —".into());
    let hex = state
        .last
        .map(format_frame)
        .unwrap_or_else(|| "— — —".into());

    div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .rounded(px(5.))
        .bg(rgb(SURFACE))
        .border_1()
        .border_color(rgb(LINE))
        .overflow_hidden()
        .child(
            div()
                .min_h(px(55.))
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.))
                .px(px(15.))
                .border_b_1()
                .border_color(rgb(LINE))
                .bg(rgb(SURFACE))
                .child(
                    div()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .child(icon("keyboard-music", ACCENT))
                        .child(
                            div()
                                .min_w_0()
                                .child(div().text_base().font_weight(FontWeight::SEMIBOLD).child(
                                    device.map_or_else(
                                        || model.label().to_owned(),
                                        |d| d.name.clone(),
                                    ),
                                ))
                                .child(
                                    div()
                                        .truncate()
                                        .text_xs()
                                        .text_color(rgb(MUTED))
                                        .child(description.to_owned()),
                                ),
                        ),
                )
                .child(status),
        )
        .child(
            div()
                .h(px(37.))
                .px(px(15.))
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.))
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(MUTED))
                        .child(if device.is_some() {
                            if model == Model::Apc40 {
                                format!("Strona {} · Shift: polecenia", state.page + 1)
                            } else {
                                format!("Strona {}", state.page + 1)
                            }
                        } else {
                            format!("Domyślnie Wing {}", model.wing())
                        }),
                )
                .child(route),
        )
        .child(
            div()
                .mx(px(12.))
                .p(px(12.))
                .flex_grow_1()
                .flex()
                .justify_center()
                .items_stretch()
                .gap(px(15.))
                .rounded(px(5.))
                .bg(rgb(INSET))
                .child(track_bank(model, state, blink_on))
                .when(model == Model::Apc40, |plate| {
                    plate.child(apc40_controls(state))
                }),
        )
        .child(
            div()
                .min_h(px(39.))
                .mt(px(9.))
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.))
                .px(px(14.))
                .border_t_1()
                .border_color(rgb(LINE))
                .bg(rgb(INSET))
                .child(div().min_w_0().truncate().text_xs().child(last))
                .child(
                    div()
                        .flex_shrink_0()
                        .font_family("Consolas")
                        .text_xs()
                        .text_color(rgb(ACCENT))
                        .child(hex),
                ),
        )
}

fn track_bank(model: Model, state: &DeviceState, blink_on: bool) -> Div {
    let transport = TRACK_LABELS;
    let master = match model {
        Model::Apc40 => "Mst",
        Model::Apc20 => "Note",
    };
    let stop = match model {
        Model::Apc40 => "All",
        Model::Apc20 => "Shift",
    };

    div()
        .flex_shrink_0()
        .flex()
        .flex_col()
        .gap(px(GAP))
        .child(
            line().children(TRACK_LABELS.into_iter().chain(["Sc"]).map(|label| {
                div()
                    .w(px(PAD))
                    .text_center()
                    .text_color(rgb(MUTED))
                    .text_size(px(10.))
                    .child(label)
            })),
        )
        .children(SCENES.into_iter().enumerate().map(|(row, scene)| {
            let note = 53 + row as u8;
            line()
                .children((0..8).map(|channel| playback_key(state, channel, note, blink_on)))
                .child(feedback_key(state, 0, 82 + row as u8, scene, PAD, PAD))
        }))
        .child(
            line()
                .children((0..8).map(|ch| playback_key(state, ch, 52, blink_on)))
                .child(key(state, 0, 81, stop, PAD, PAD)),
        )
        .child(
            line()
                .children(
                    transport
                        .into_iter()
                        .enumerate()
                        .map(|(ch, label)| key(state, ch as u8, 51, label, PAD, 17.)),
                )
                .child(key(state, 0, 80, master, PAD, 17.)),
        )
        .child(
            line()
                .child(div().flex().flex_col().gap(px(GAP)).children(
                    [(50, "A"), (49, "S"), (48, "R")].map(|(note, label)| {
                        line().children(
                            (0..8)
                                .map(|channel| feedback_key(state, channel, note, label, PAD, 13.)),
                        )
                    }),
                ))
                .child(cue_level(state)),
        )
        .child(
            line()
                .mt(px(3.))
                .flex_1()
                .children((0..8).map(|channel| {
                    meter(state.control(channel, 7), TRACK_LABELS[channel as usize])
                }))
                .child(meter(state.control(0, 14), "M")),
        )
}

fn apc40_controls(state: &DeviceState) -> Div {
    const WIDTH: f32 = PAD * 4. + GAP * 3.;
    div()
        .w(px(WIDTH))
        .flex_shrink_0()
        .flex()
        .flex_col()
        .justify_between()
        .gap(px(7.))
        .child(
            knob_bank("Track Control", state, 48).child(
                line().children(
                    TRACK_CONTROLS
                        .into_iter()
                        .enumerate()
                        .map(|(col, label)| function_key(state, 87 + col as u8, label)),
                ),
            ),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(GAP))
                .child(section_label("Bank Select"))
                .child(
                    line()
                        .items_center()
                        .child(arrow_key(state, 97, "←"))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(GAP))
                                .child(arrow_key(state, 94, "↑"))
                                .child(arrow_key(state, 95, "↓")),
                        )
                        .child(arrow_key(state, 96, "→"))
                        .child(key(state, 0, 99, "Tap", PAD, FUNCTION_HEIGHT * 2.)),
                )
                .child(
                    line()
                        .child(function_key(state, 98, "Shift"))
                        .child(div().w(px(PAD)))
                        .child(function_key(state, 101, "−"))
                        .child(function_key(state, 100, "+")),
                ),
        )
        .child(
            knob_bank("Device Control", state, 16).children(
                DEVICE_CONTROLS
                    .chunks_exact(4)
                    .enumerate()
                    .map(|(row, labels)| {
                        line().children(labels.iter().enumerate().map(|(col, &label)| {
                            let label = if row == 0 && state.key(0, 98) == Some(KeyState::Down) {
                                ["Move", "Copy", "Del", "Edit"][col]
                            } else {
                                label
                            };
                            key(state, 0, 58 + (row * 4 + col) as u8, label, PAD, 16.)
                        }))
                    }),
            ),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(GAP))
                .child(section_label("Transport"))
                .child(div().flex().justify_center().gap(px(GAP)).children(
                    APC40_TRANSPORT.map(|(note, label)| key(state, 0, note, label, PAD, 16.)),
                )),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(5.))
                .child(section_label("Crossfader"))
                .child(
                    div()
                        .w_full()
                        .h(px(METER_WIDTH))
                        .rounded(px(2.))
                        .bg(rgb(KEY_FACE))
                        .child(
                            div()
                                .w(gpui::relative(
                                    state.control(0, 15).map_or(0.0, |v| f32::from(v) / 127.0),
                                ))
                                .h_full()
                                .bg(rgb(METER)),
                        ),
                ),
        )
}

fn knob_bank(label: &'static str, state: &DeviceState, first: u8) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(GAP))
        .child(section_label(label))
        .children((0..2).map(|row| knob_row(state, first + row * 4)))
}

fn cue_level(state: &DeviceState) -> Div {
    let motion = state.cue_delta.map(|delta| format!("{delta:+}"));
    div()
        .w(px(PAD))
        .flex_shrink_0()
        .flex()
        .flex_col()
        .items_center()
        .justify_between()
        .child(
            div()
                .size(px(PAD))
                .rounded_full()
                .border_1()
                .border_color(rgb(if motion.is_some() { METER } else { KEY_EDGE }))
                .bg(rgb(KEY_FACE))
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(10.))
                .text_color(rgb(INK))
                .child(motion.unwrap_or_else(|| "·".into())),
        )
        .child(
            div()
                .text_size(px(9.))
                .line_height(px(9.))
                .text_center()
                .text_color(rgb(MUTED))
                .child(div().child("Cue"))
                .child(div().child("Level")),
        )
}

fn section_label(label: &'static str) -> Div {
    div()
        .mt(px(2.))
        .text_xs()
        .text_color(rgb(MUTED))
        .child(label)
}

fn line() -> Div {
    div().flex().gap(px(GAP))
}

fn function_key(state: &DeviceState, note: u8, label: &'static str) -> Div {
    key(state, 0, note, label, PAD, FUNCTION_HEIGHT)
}

fn arrow_key(state: &DeviceState, note: u8, label: &'static str) -> Div {
    key(state, 0, note, label, PAD, 22.).text_size(px(13.))
}

fn playback_key(state: &DeviceState, channel: u8, note: u8, blink_on: bool) -> Div {
    let velocity = state.playback_light(channel, note);
    let base = key(state, channel, note, "", PAD, PAD);
    if velocity == 0 && state.key(channel, note).is_some() {
        return base;
    }

    let lit = velocity != 0 && (velocity % 2 == 1 || blink_on);
    let color = match velocity {
        1 | 2 => 0x5ca57b,
        3 | 4 => 0xca5458,
        5 | 6 => 0xd98936,
        _ => INSET,
    };
    let border = if state.key(channel, note).is_some() {
        PRESSED
    } else if lit {
        color
    } else {
        KEY_EDGE
    };
    base.bg(rgb(if lit { color } else { INSET }))
        .border_color(rgb(border))
}

fn feedback_key(
    state: &DeviceState,
    channel: u8,
    note: u8,
    label: &'static str,
    w: f32,
    h: f32,
) -> Div {
    key(state, channel, note, label, w, h).when(
        state.key(channel, note).is_none() && state.playback_light(channel, note) == 1,
        |key| {
            key.bg(rgb(0x5ca57b))
                .border_color(rgb(0x5ca57b))
                .text_color(rgb(BACKGROUND))
        },
    )
}

fn key(state: &DeviceState, channel: u8, note: u8, label: &'static str, w: f32, h: f32) -> Div {
    let selected = state
        .page_light
        .is_some_and(|[status, key, _]| status & 15 == channel && key == note);
    let (background, border, foreground) = match state.key(channel, note) {
        Some(KeyState::Down) => (PRESSED, PRESSED, BACKGROUND),
        Some(KeyState::Released(_)) => (RELEASED, PRESSED, INK),
        None if selected => (KEY_FACE, METER, INK),
        None => (KEY_FACE, KEY_EDGE, MUTED),
    };
    div()
        .w(px(w))
        .h(px(h))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(2.))
        .overflow_hidden()
        .border_1()
        .border_color(rgb(border))
        .bg(rgb(background))
        .text_color(rgb(foreground))
        .text_size(px(9.))
        .child(label)
}

fn knob_row(state: &DeviceState, first: u8) -> Div {
    line().children((0..4).map(|col| {
        let value = state.control(0, first + col);
        div()
            .size(px(PAD))
            .flex_shrink_0()
            .rounded_full()
            .border_1()
            .border_color(rgb(if value.is_some() { METER } else { KEY_EDGE }))
            .bg(rgb(KEY_FACE))
            .flex()
            .items_center()
            .justify_center()
            .text_size(px(9.))
            .text_color(rgb(INK))
            .child(value.map_or_else(|| "·".into(), |v| v.to_string()))
    }))
}

fn meter(value: Option<u8>, label: &'static str) -> Div {
    let percent = value.map(|v| (u32::from(v) * 100 + 63) / 127);
    div()
        .w(px(PAD))
        .flex_shrink_0()
        .flex()
        .flex_col()
        .items_center()
        .gap(px(3.))
        .child(
            div()
                .relative()
                .w(px(METER_WIDTH))
                .min_h(px(METER_HEIGHT))
                .flex_1()
                .overflow_hidden()
                .rounded(px(2.))
                .bg(rgb(KEY_FACE))
                .child(
                    div()
                        .absolute()
                        .left_0()
                        .right_0()
                        .bottom_0()
                        .h(gpui::relative(value.map_or(0., |v| f32::from(v) / 127.)))
                        .bg(rgb(if label == "M" { GREEN } else { METER })),
                ),
        )
        .child(
            div()
                .font_family("Consolas")
                .text_size(px(9.))
                .text_color(rgb(MUTED))
                .child(percent.map_or_else(|| "–".into(), |v| format!("{v}%"))),
        )
        .child(div().text_size(px(9.)).text_color(rgb(MUTED)).child(label))
}

pub fn format_frame([a, b, c]: [u8; 3]) -> String {
    format!("{a:02X} {b:02X} {c:02X}")
}

pub fn control_name(model: Model, channel: u8, note: u8) -> String {
    let track = channel + 1;
    match note {
        53..=57 => format!("Pad {} · ścieżka {track}", note - 52),
        48 => format!("Record Arm · ścieżka {track}"),
        49 => format!("Solo · ścieżka {track}"),
        50 => format!("Activator · ścieżka {track}"),
        51 => format!("Track Select · ścieżka {track}"),
        52 => format!("Clip Stop · ścieżka {track}"),
        80 if model == Model::Apc20 => "Note Mode".into(),
        80 => "Master".into(),
        81 if model == Model::Apc20 => "Shift".into(),
        81 => "Stop All Clips".into(),
        82..=86 => format!("Scene Launch {}", note - 81),
        58..=65 if model == Model::Apc40 => DEVICE_CONTROLS[(note - 58) as usize].into(),
        87..=90 if model == Model::Apc40 => {
            format!("Track {}", TRACK_CONTROLS[(note - 87) as usize])
        }
        91 if model == Model::Apc40 => "Play".into(),
        92 if model == Model::Apc40 => "Stop".into(),
        93 if model == Model::Apc40 => "Record".into(),
        94..=101 if model == Model::Apc40 => APC40_NAVIGATION[(note - 94) as usize].into(),
        _ => format!("Nuta {note} · kanał {track}"),
    }
}

pub fn event_signal(model: Model, [status, key, value]: [u8; 3]) -> String {
    let channel = status & 15;
    match status & 0xf0 {
        0xb0 => match key {
            7 => format!("Suwak {} · {value}", channel + 1),
            14 => format!("Master · {value}"),
            CUE_LEVEL_CC => format!("Cue Level · {:+}", cue_level_delta(value)),
            _ => format!("CC {key} · kanał {} · {value}", channel + 1),
        },
        0x90 if value != 0 => format!("↓ {}", control_name(model, channel, key)),
        _ => format!("↑ {}", control_name(model, channel, key)),
    }
}
