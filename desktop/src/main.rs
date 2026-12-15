#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

mod audio;
mod bridge;
mod hardware;
mod preset_files;
mod params;
mod rhythm;
mod tools;
#[cfg(target_os = "windows")]
mod window;

use bridge::Bridge;
use eframe::egui::{self, Color32, Frame, RichText, Stroke, Vec2};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{collections::BTreeMap, path::PathBuf, time::Duration};

const TEXT: Color32 = Color32::from_rgb(235, 239, 248);
const MUTED: Color32 = Color32::from_rgb(171, 186, 193);
const ACCENT: Color32 = Color32::from_rgb(101, 218, 192);
const ACTIVE: Color32 = Color32::from_rgb(151, 231, 212);
const SHELL: Color32 = Color32::from_rgb(26, 31, 35);
const SURFACE: Color32 = Color32::from_rgb(43, 51, 57);
const BACKGROUND: Color32 = Color32::from_rgb(17, 21, 24);
const PAGE_TITLE_SIZE: f32 = 23.0;
const PRESETS: u16 = 120;
const REFERENCE_SLOT: u16 = 8;
const DEMO_ORDER: [usize; 10] = [0, 1, 6, 2, 3, 4, 5, 7, 8, 9];
const EFFECTS: [(&str, &str); 10] = [
    ("WAH", "Wah"), ("FX1", "Effect 1"), ("FX2", "Effect 2"),
    ("DS", "Drive"), ("NAM", "Amp model"), ("CAB", "Cabinet"),
    ("EQ", "Equalizer"), ("MOD", "Modulation"), ("DLY", "Delay"), ("REV", "Reverb"),
];

#[derive(Clone, Deserialize, Serialize)]
struct Draft {
    name: String,
    volume: u8,
    enabled: [bool; 10],
    models: [u8; 10],
    #[serde(default = "demo_parameters")]
    parameters: [[i16; 12]; 10],
    #[serde(default = "default_tempo")]
    bpm: i16,
    #[serde(default)]
    pan: i16,
    order: [usize; 10],
}

fn default_tempo() -> i16 { 80 }

fn demo_parameters() -> [[i16; 12]; 10] {
    let mut values = [[0; 12]; 10];
    for (index, row) in values.iter_mut().enumerate() {
        *row = hardware::models(index)[0].defaults();
    }
    values
}

impl Draft {
    fn demo(slot: u16) -> Self {
        let name = match slot {
            1 => "Clean Slate", 2 => "Edge of Breakup", 3 => "Wide Chorus", 4 => "Warm Combo",
            5 => "Glass and Air", 6 => "Tight Rhythm", 7 => "Velvet Lead", 8 => "High Gain",
            9 => "Slow Bloom", 10 => "Studio Clean", 11 => "Dark Room", 12 => "Open Cabinet",
            _ => return Self::empty(slot),
        };
        Self {
            name: name.into(),
            volume: if slot == 8 { 30 } else { 50 },
            enabled: if slot == 8 {
                [false, true, true, false, true, false, true, false, false, false]
            } else {
                [false, false, false, slot % 2 == 0, true, true, true, false, false, slot % 3 == 0]
            },
            models: [0; 10], parameters: demo_parameters(), bpm: default_tempo(), pan: 0,
            order: DEMO_ORDER,
        }
    }

    fn empty(slot: u16) -> Self {
        Self {
            name: format!("Preset {}", slot_label(slot)), volume: 50, enabled: [false; 10],
            models: [0; 10], parameters: demo_parameters(), bpm: default_tempo(), pan: 0, order: DEMO_ORDER,
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Page {
    Presets,
    Models,
    Levels,
    Backups,
    Audio,
    Online,
}

struct App {
    bridge: Bridge,
    auto_zoom: f32,
    state: Value,
    discovery: Option<Value>,
    models: Value,
    pending: bool,
    page: Page,
    params: params::Params,
    offline: BTreeMap<u16, Draft>,
    offline_raw: BTreeMap<u16, Vec<u8>>,
    draft: Draft,
    draft_raw: Option<Vec<u8>>,
    slot: u16,
    loaded_slot: Option<u16>,
    active_slot: Option<u16>,
    live_requested: bool,
    order_changed: bool,
    changed_models: BTreeMap<usize, u8>,
    knobs: BTreeMap<usize, (u8, i16)>,
    tempo_changed: bool,
    pan_changed: bool,
    tap: Option<std::time::Instant>,
    active_effect: usize,
    module_images: [egui::TextureHandle; EFFECTS.len()],
    search: String,
    dirty: bool,
    notice: String,
    error: bool,
    save_to: Option<u16>,
    swap_to: Option<u16>,
    copied: bool,
    offline_copy: Option<(Draft, Option<Vec<u8>>)>,
    confirm: Option<(&'static str, Value, String)>,
    toolbox: tools::Toolbox,
    audio: audio::AudioPage,
    shot: Option<(PathBuf, u32)>,
}

impl App {
    fn new(cc: &eframe::CreationContext<'_>, shot: Option<PathBuf>) -> Self {
        let mut style = (*cc.egui_ctx.style()).clone();
        style.visuals = egui::Visuals::dark();
        style.visuals.override_text_color = Some(TEXT);
        style.visuals.panel_fill = BACKGROUND;
        style.visuals.window_fill = SURFACE;
        style.visuals.extreme_bg_color = BACKGROUND;
        style.visuals.selection.bg_fill = Color32::from_rgb(30, 75, 69);
        style.visuals.selection.stroke = Stroke::new(1.0_f32, ACCENT);
        style.visuals.widgets.inactive.bg_fill = SURFACE;
        style.visuals.widgets.inactive.weak_bg_fill = SURFACE;
        style.visuals.widgets.hovered.weak_bg_fill = Color32::from_rgb(55, 71, 76);
        style.visuals.widgets.active.weak_bg_fill = Color32::from_rgb(47, 88, 82);
        style.visuals.widgets.hovered.bg_fill = Color32::from_rgb(55, 71, 76);
        style.visuals.widgets.active.bg_fill = Color32::from_rgb(47, 88, 82);
        for visuals in [
            &mut style.visuals.widgets.inactive,
            &mut style.visuals.widgets.hovered,
            &mut style.visuals.widgets.active,
            &mut style.visuals.widgets.open,
        ] {
            visuals.corner_radius = egui::CornerRadius::same(6);
        }
        style.spacing.item_spacing = Vec2::new(8.0, 8.0);
        style.spacing.interact_size.y = 30.0;
        style.spacing.button_padding = Vec2::new(10.0, 5.0);
        style.visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(55, 65, 70));
        style.visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(87, 103, 110));
        style.text_styles.insert(egui::TextStyle::Body, egui::FontId::proportional(14.0));
        style.text_styles.insert(egui::TextStyle::Button, egui::FontId::proportional(14.0));
        cc.egui_ctx.set_style(style);
        let mut offline: BTreeMap<u16, Draft> = if shot.is_none() {
            cc.storage.and_then(|storage| eframe::get_value(storage, "offline_presets")).unwrap_or_default()
        } else {
            BTreeMap::new()
        };
        let offline_raw: BTreeMap<u16, Vec<u8>> = if shot.is_none() {
            cc.storage.and_then(|storage| eframe::get_value(storage, "offline_preset_records")).unwrap_or_default()
        } else {
            BTreeMap::new()
        };
        for (slot, raw) in &offline_raw {
            if let Some(draft) = offline.get_mut(slot) {
                if raw.len() == 388 {
                    draft.parameters = preset_files::parameters(raw);
                    draft.pan = i16::from_le_bytes([raw[18], raw[19]]);
                    draft.bpm = i16::from_le_bytes([raw[22], raw[23]]);
                }
            }
        }
        let draft_raw = offline_raw.get(&REFERENCE_SLOT).cloned();
        let mut app = Self {
            auto_zoom: 1.0,
            bridge: Bridge::new(cc.egui_ctx.clone()), state: Value::Null, models: Value::Null,
            discovery: (cfg!(all(windows, not(test))) && shot.is_none()).then_some(Value::Null),
            pending: false, page: Page::Presets, params: params::Params::default(), draft: offline.get(&8).cloned().unwrap_or_else(|| Draft::demo(8)),
            offline, offline_raw, draft_raw, slot: 8, loaded_slot: None, active_slot: None, live_requested: false, order_changed: false,
            changed_models: BTreeMap::new(), active_effect: 0, knobs: BTreeMap::new(), tempo_changed: false, pan_changed: false, tap: None,
            module_images: hardware::load_images(&cc.egui_ctx),
            search: String::new(), dirty: false, notice: String::new(), error: false, save_to: None,
            swap_to: None, copied: false, offline_copy: None, confirm: None, toolbox: tools::Toolbox::default(), audio: audio::AudioPage::default(), shot: shot.map(|path| (path, 0)),
        };
        if app.shot.is_some() {
            match std::env::var("WORKBENCH_VIEW").as_deref() {
                Ok("import") => app.page = Page::Models,
                Ok("levels") => app.page = Page::Levels,
                Ok("backup") => app.page = Page::Backups,
                Ok("audio") => app.page = Page::Audio,
                Ok("online") => app.page = Page::Online,
                Ok(tab) => app.params.tab = tab.parse::<usize>().unwrap_or(0).min(4),
                _ => {}
            }
        }
        if !cfg!(test) {
            app.send(if app.discovery.is_some() { "discover" } else { "state" }, Value::Null);
        }
        app
    }

    fn connected(&self) -> bool {
        self.state["connected"].as_bool() == Some(true)
    }

    fn busy(&self) -> bool {
        self.pending || self.state["job"]["state"] == "running"
    }

    fn writable(&self) -> bool {
        self.connected() && self.state["firmware_ok"] == true && self.state["official_app_running"] != true
    }

    fn send(&mut self, op: &'static str, args: Value) {
        if self.pending {
            return;
        }
        self.pending = self.bridge.send(op, args);
        if !self.pending {
            self.message("The device connection worker stopped.".into(), true);
        }
    }

    fn message(&mut self, text: String, error: bool) {
        self.notice = text;
        self.error = error;
    }

    fn replies(&mut self) {
        while let Ok(reply) = self.bridge.replies.try_recv() {
            self.pending = false;
            let result = match reply.value {
                Ok(result) => result,
                Err(error) => {
                    if self.connected() {
                        self.loaded_slot = None;
                        self.active_slot = None;
                        self.copied = false;
                        self.state = Value::Null;
                        self.models = Value::Null;
                        self.load_offline(self.slot);
                    }
                    self.message(error, true);
                    continue;
                }
            };
            let was_connected = self.connected();
            let job_was_running = self.state["job"]["state"] == "running";
            self.state = result["state"].clone();
            self.active_slot = result["active_slot"].as_u64()
                .and_then(|slot| u16::try_from(slot).ok()).filter(|slot| (1..=PRESETS).contains(slot));
            if let Some(error) = result["error"].as_str() {
                self.message(error.into(), true);
                continue;
            }
            let data = &result["data"];
            self.toolbox.receive(reply.op, data);
            match reply.op {
                "discover" => {
                    self.discovery = Some(data.clone());
                    self.message(String::new(),false);
                }
                "connect" => {
                    self.discovery = None;
                    self.params.tab = 0;
                    self.params.read_settings(&data["settings"]);
                    self.models = data["models"].clone();
                    self.loaded_slot = None;
                    self.message("USB connected. Reading the pedal’s preset.".into(), false);
                    if let Some(slot) = self.active_slot {
                        self.slot = slot;
                    }
                    self.send("load", json!({"slot": self.slot, "live": self.active_slot == Some(self.slot)}));
                }
                "disconnect" if was_connected => {
                    self.loaded_slot = None;
                    self.copied = false;
                    self.load_offline(self.slot);
                    self.message("Pedal disconnected. Demo presets are available.".into(), false);
                }
                "save_as" => self.message("Copy saved to the destination slot.".into(), false),
                "copy" => {
                    self.copied = true;
                    self.message("Preset copied. Choose a destination and open More to paste.".into(), false);
                }
                "export_one" => self.message("Preset exported.".into(), false),
                "export_bank" => self.message("All 120 presets exported.".into(), false),
                "load" | "activate" | "apply" | "preview" | "save" => {
                    match serde_json::from_value::<Draft>(data.clone()) {
                        Ok(mut draft) => {
                            let mut sorted = draft.order;
                            sorted.sort_unstable();
                            if sorted != [0, 1, 2, 3, 4, 5, 6, 7, 8, 9] {
                                draft.order = DEMO_ORDER;
                            }
                            self.draft = draft;
                            self.loaded_slot = Some(self.slot);
                            if !matches!(reply.op, "apply" | "preview") {
                                self.dirty = false;
                                self.order_changed = false;
                                self.changed_models.clear(); self.knobs.clear(); self.tempo_changed = false; self.pan_changed = false; self.tap = None;
                            }
                            let notice = match reply.op {
                                "apply" | "preview" => "Playing on the pedal. Use Save to store your changes.",
                                "activate" => "Preset selected on the pedal.",
                                "save" => "Preset saved and read back from the pedal.",
                                _ => "Preset read from the pedal.",
                            };
                            if reply.op == "load" && self.page == Page::Backups && self.state["job"]["kind"] == "restore_full" {
                                self.send("backups", Value::Null);
                            } else {
                                self.message(notice.into(), false);
                            }
                        }
                        Err(_) => self.message("The pedal returned an unreadable preset.".into(), true),
                    }
                }
                "settings" | "apply_settings" => {
                    self.params.read_settings(data);
                    self.message("Settings read back from the pedal.".into(), false);
                }
                "pedal_drum" => self.message(if data == true { "Drum Play sent to pedal." } else { "Drum Stop sent to pedal." }.into(), false),
                "drum" if data == "exported" => self.message("Drum loop exported as WAV.".into(), false),
                "drum" => self.params.playing = data == true,
                "import_backup" => {
                    self.message(format!("Verified and imported {} locally. The pedal is unchanged.", str_at(data, "name")), false);
                }
                "restore" => {
                    self.loaded_slot = None;
                    let notes = rows(&data["notes"]);
                    let summary = format!("Restore finished. {} entries reported.", notes.len());
                    self.message(summary, false);
                }
                "state" if job_was_running && self.state["job"]["state"] != "running" => {
                    if self.state["job"]["kind"] == "restore_full" {
                        self.loaded_slot = None;
                        let job = &self.state["job"];
                        if job["state"] == "done" {
                            self.models = job["models"].clone();
                            self.params.read_settings(&job["settings"]);
                            self.slot = self.active_slot.unwrap_or(self.slot);
                            self.message(format!("Full restore verified. Safety backup {}.", str_at(job, "backup")), false);
                            self.send("load", json!({"slot": self.slot}));
                        } else {
                            self.message(str_at(job, "error").into(), true);
                        }
                    }
                    if self.state["job"]["kind"] == "presets" {
                        self.loaded_slot = None;
                        if self.state["job"]["state"] == "done" {
                            self.dirty = false;
                            let backup = str_at(&self.state["job"], "backup");
                            self.message(format!("Preset changes verified. Backup {backup}."), false);
                            self.send("load", json!({"slot": self.slot}));
                        } else {
                            let job = &self.state["job"];
                            let backup = str_at(job, "backup");
                            let error = str_at(job, "error");
                            self.message(if backup.is_empty() { error.into() } else {
                                format!("{error} Backup {backup} is available.")
                            }, true);
                        }
                    }
                    if matches!(self.state["job"]["kind"].as_str(), Some("batch" | "levels")) {
                        self.loaded_slot = None;
                    }
                    if self.page == Page::Backups && !self.pending {
                        self.send("backups", Value::Null);
                    }
                }
                _ => {}
            }
        }
    }

    fn load_offline(&mut self, slot: u16) {
        self.draft = self.offline.get(&slot).cloned().unwrap_or_else(|| Draft::demo(slot));
        self.draft_raw = self.offline_raw.get(&slot).cloned();
        self.dirty = false;
        self.order_changed = false;
        self.live_requested = false;
        self.changed_models.clear(); self.knobs.clear(); self.tempo_changed = false; self.pan_changed = false; self.tap = None;
    }

    fn select(&mut self, slot: u16) {
        if self.dirty && slot != self.slot {
            self.confirm = Some(("select", json!(slot), format!(
                "Discard unsaved changes to preset {} and open {}?", slot_label(self.slot), slot_label(slot)
            )));
        } else {
            self.open(slot);
        }
    }

    fn open(&mut self, slot: u16) {
        self.slot = slot;
        self.loaded_slot = None;
        self.live_requested = false;
        if self.connected() {
            let op = if self.writable() { "activate" } else { "load" };
            self.send(op, json!({"slot": slot}));
        } else {
            self.load_offline(slot);
        }
    }

    fn live_edit(&mut self) {
        self.dirty = true;
        self.live_requested = self.writable()
            && self.active_slot == Some(self.slot) && self.loaded_slot == Some(self.slot);
    }

    fn patch(&self) -> Value {
        json!({
            "slot": self.slot, "name": self.draft.name, "volume": self.draft.volume,
            "knobs": self.knobs, "pan": self.pan_changed.then_some(self.draft.pan), "bpm": self.tempo_changed.then_some(self.draft.bpm),
            "enabled": self.draft.enabled, "models": self.changed_models,
            "order": self.order_changed.then_some(self.draft.order),
        })
    }

    fn header(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::top("header").frame(
            Frame::new().fill(SHELL).inner_margin(egui::Margin::symmetric(16, 6))
        ).show(ctx, |ui| {
            ui.horizontal(|ui| {
                if self.connected() {
                    ui.label(RichText::new("Tank Pro").size(17.0).strong());
                    ui.label(RichText::new(format!("v{}", self.state["device"]["firmware"])).color(MUTED));
                } else {
                    ui.label(RichText::new("Pedal Workbench").size(17.0).strong());
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    #[cfg(target_os = "windows")]
                    window::controls(ui);
                    let connected = self.connected();
                    let label = if connected { "Disconnect" } else if self.discovery.is_some() { "Refresh" } else { "Connect pedal" };
                    if ui.add_enabled(!self.busy(), egui::Button::new(label)).clicked() {
                        let op = if connected { "disconnect" } else { "discover" };
                        if !connected {
                            self.discovery = Some(Value::Null);
                            self.page = Page::Presets;
                        }
                        if self.dirty && connected {
                            self.confirm = Some((op, Value::Null, "Disconnect and discard unsaved pedal changes?".into()));
                        } else {
                            self.send(op, Value::Null);
                        }
                    }
                    let (label, color) = if connected { ("USB connected", ACTIVE) }
                        else if self.discovery.is_some() { ("", MUTED) }
                        else if self.draft_raw.is_some() { ("Offline preset", MUTED) }
                        else { ("Offline demo", MUTED) };
                    ui.label(RichText::new(label).color(color).size(13.0));
                    if self.params.playing && ui.add_enabled(!self.pending, egui::Button::new("Stop drum preview")).clicked() {
                        self.send("drum", Value::Null);
                    }
                    #[cfg(target_os = "windows")]
                    window::drag_area(ui);
                });
            });
        });
    }

    fn footer(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::bottom("status").frame(
            Frame::new().fill(SHELL).inner_margin(egui::Margin::symmetric(16, 7))
        ).show(ctx, |ui| {
            if self.connected() && self.state["firmware_ok"] != true {
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new(format!(
                        "Firmware {} is outside the companion tool’s verified write version.",
                        self.state["device"]["firmware"]
                    )).color(ACCENT));
                    if ui.add_enabled(!self.busy(), egui::Button::new("Enable writes for this connection")).clicked() {
                        self.confirm = Some(("ack", Value::Null, "Enable device writes on this unverified firmware?".into()));
                    }
                });
            }
            let job = &self.state["job"];
            if job["state"] == "running" {
                let ratio = job["done"].as_f64().unwrap_or(0.0) / job["total"].as_f64().unwrap_or(1.0).max(1.0);
                let caption = if job["kind"] == "audio_play" {
                    str_at(job, "message").to_owned()
                } else {
                    format!("{} · {} / {}", str_at(job, "message"), job["done"], job["total"])
                };
                ui.add(egui::ProgressBar::new(ratio as f32).text(caption));
            } else if self.notice.is_empty() {
                let default = if self.pending {
                    "Waiting for the companion tool…".into()
                } else if self.discovery.is_some() {
                    "Select the pedal to read its presets or work offline.".into()
                } else if self.connected() {
                    format!("{}  •  Firmware {}", str_at(&self.state["device"], "name"), self.state["device"]["firmware"])
                } else {
                    if self.draft_raw.is_some() {
                        "Offline preset library  •  Open More to import or export.".into()
                    } else {
                        "Demo mode  •  Connect your Tank Pro by USB to work with its presets.".into()
                    }
                };
                ui.label(RichText::new(default).color(MUTED));
            } else {
                ui.label(RichText::new(&self.notice).color(if self.error { ACCENT } else { MUTED }));
            }
        });
    }

    fn navigation(&mut self, ctx: &egui::Context) {
        egui::SidePanel::left("navigation").exact_width(100.0).resizable(false).frame(
            Frame::new().fill(SHELL).inner_margin(egui::Margin::symmetric(8, 12))
        ).show(ctx, |ui| {
            ui.spacing_mut().item_spacing.y = 4.0;
            ui.visuals_mut().widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
            ui.visuals_mut().widgets.inactive.bg_stroke = Stroke::NONE;
            for (page, name) in [(Page::Presets, "Editor"), (Page::Models, "Import"),
                (Page::Levels, "Level match"), (Page::Backups, "Backups"),
                (Page::Audio, "Audio tools"), (Page::Online, "Online")] {
                let name = if page == Page::Presets && self.discovery.is_some() { "Connect" } else { name };
                let selected = self.page == page;
                let width = ui.available_width();
                let button = egui::Button::new("").corner_radius(7).selected(selected);
                let height = (ui.max_rect().height() / 7.0 - 4.0).clamp(48.0, 67.0);
                let response = ui.add_sized([width, height], button);
                response.widget_info(|| egui::WidgetInfo::selected(
                    egui::WidgetType::SelectableLabel, ui.is_enabled(), selected, name
                ));
                let color = if selected { ACCENT } else if response.hovered() { TEXT } else { MUTED };
                let center = response.rect.center() - Vec2::new(0.0, 10.0);
                let painter = ui.painter();
                let stroke = Stroke::new(1.5_f32, color);
                let point = |x, y| center + Vec2::new(x, y);
                let line = |a: [f32; 2], b: [f32; 2]| {
                    painter.line_segment([point(a[0], a[1]), point(b[0], b[1])], stroke);
                };
                match page {
                    Page::Presets => {
                        for (y, x) in [(-5.0, -4.0), (0.0, 3.0), (5.0, -2.0)] {
                            line([-9.0, y], [9.0, y]);
                            painter.circle_filled(point(x, y), 2.15, color);
                        }
                    }
                    Page::Models => {
                        line([0.0, -8.0], [0.0, 4.0]);
                        line([-4.0, 0.0], [0.0, 4.0]);
                        line([0.0, 4.0], [4.0, 0.0]);
                        line([-8.0, 2.0], [-8.0, 8.0]);
                        line([-8.0, 8.0], [8.0, 8.0]);
                        line([8.0, 8.0], [8.0, 2.0]);
                    }
                    Page::Levels => {
                        for (x, height) in [(-7.0, 6.0), (-3.5, 12.0), (0.0, 18.0), (3.5, 12.0), (7.0, 6.0)] {
                            line([x, -height / 2.0], [x, height / 2.0]);
                        }
                    }
                    Page::Backups => {
                        painter.rect_stroke(egui::Rect::from_center_size(center, Vec2::new(20.0, 14.0)),
                            2, stroke, egui::StrokeKind::Inside);
                        line([-9.0, -3.0], [9.0, -3.0]);
                        line([-3.0, 1.0], [3.0, 1.0]);
                    }
                    Page::Audio => {
                        for (x, height) in [(-8.0_f32, 8.0_f32), (0.0, 17.0), (8.0, 11.0)] {
                            line([x, -height / 2.0], [x, height / 2.0]);
                            painter.circle_filled(point(x, height / 2.0), 2.0, color);
                        }
                    }
                    Page::Online => {
                        painter.circle_stroke(center, 9.0, stroke);
                        line([-8.0, 0.0], [8.0, 0.0]);
                        line([0.0, -8.0], [0.0, 8.0]);
                    }
                }
                painter.text(response.rect.center() + Vec2::new(0.0, 14.0), egui::Align2::CENTER_CENTER,
                    name, egui::FontId::proportional(13.0), color);
                let response = if page == Page::Models { response.on_hover_text("Import NAM models") } else { response };
                if response.clicked() {
                    self.page = page;
                    if !self.busy() {
                        if page == Page::Backups {
                            self.send("backups", Value::Null);
                        } else if page == Page::Audio {
                            self.send("state", Value::Null);
                        }
                    }
                }
            }
        });
    }

    fn preset_picker(&mut self, ui: &mut egui::Ui, width: f32) {
        let current = format!("[{}]  {}", slot_label(self.slot), self.draft.name);
        let mut picked = None;
        ui.scope(|ui| {
            ui.spacing_mut().interact_size.y = 34.0;
            ui.add_enabled_ui(!self.busy(), |ui| {
                egui::ComboBox::from_id_salt("preset_picker").width(width).truncate()
                    .selected_text(RichText::new(current).strong().size(15.0))
                    .show_ui(ui, |ui| {
                        let search = ui.add(egui::TextEdit::singleline(&mut self.search)
                            .hint_text("Find a name or slot").desired_width(ui.available_width()));
                        if ui.memory(|m| m.focused().is_none()) {
                            search.request_focus();
                        }
                        let query = self.search.trim().to_lowercase();
                        let connected = self.connected();
                        let mut found = false;
                        egui::ScrollArea::vertical().max_height(338.0).show(ui, |ui| {
                            for slot in 1..=PRESETS {
                                let label = slot_label(slot);
                                let name = if connected {
                                    str_at(&self.state["presets"][usize::from(slot - 1)], "name").to_owned()
                                } else {
                                    self.offline.get(&slot).cloned().unwrap_or_else(|| Draft::demo(slot)).name
                                };
                                if !query.is_empty() && !label.to_lowercase().contains(&query)
                                    && !name.to_lowercase().contains(&query) {
                                    continue;
                                }
                                found = true;
                                let name = if name.trim().is_empty() { "Unnamed preset" } else { &name };
                                if ui.selectable_label(self.slot == slot, format!("{label}    {name}")).clicked() {
                                    picked = Some(slot);
                                    ui.close_menu();
                                }
                            }
                        });
                        if !found {
                            ui.label(RichText::new("No matching presets.").color(MUTED));
                        }
                    });
            });
        });
        if let Some(slot) = picked.filter(|&slot| slot != self.slot) {
            self.search.clear();
            self.select(slot);
        }
    }

    fn devices(&mut self, ui: &mut egui::Ui) {
        ui.add_space((ui.available_height()/2.0-80.0).max(0.0));
        ui.vertical_centered(|ui| {
            let device = self.discovery.as_ref().unwrap();
            if self.pending {
                ui.spinner();
                ui.label("Checking USB connection…");
            } else if device.is_null() {
                ui.heading("No pedal found");
                ui.label("Connect your Tank Pro, close M-EFCS and select Refresh.");
            } else {
                ui.heading("Devices Found");
                ui.label(RichText::new("1 device found").color(MUTED));
                ui.add_space(12.0);
                let name = format!("{}     v{}       ›",str_at(device,"name"),device["firmware"]);
                let card = egui::Button::new(RichText::new(name).color(ACTIVE).size(16.0))
                    .stroke(Stroke::new(1.0_f32,ACCENT)).corner_radius(10);
                if ui.add_sized([420.0,72.0],card).clicked() {
                    if self.dirty {
                        self.confirm = Some(("connect",Value::Null,"Connect and discard unsaved offline changes?".into()));
                    } else { self.send("connect",Value::Null); }
                }
            }
            if ui.add_enabled(!self.busy(),egui::Button::new("Work offline")).clicked() {
                self.discovery = None;
                self.message(String::new(),false);
            }
        });
    }

    fn editor(&mut self, ui: &mut egui::Ui) {
        let connected = self.connected();
        let ready = !connected || self.loaded_slot == Some(self.slot);
        let editing = ready && !self.busy();
        ui.spacing_mut().item_spacing.y = 5.0;
        ui.horizontal(|ui| {
            let reload_size = Vec2::new(70.0, 34.0);
            let picker_width = ui.available_width() - reload_size.x - ui.spacing().item_spacing.x;
            self.preset_picker(ui, picker_width);
            if ui.add_enabled(!self.busy(), egui::Button::new("Reload").min_size(reload_size)).clicked() {
                if self.dirty {
                    self.confirm = Some(("select", json!(self.slot), "Reload this preset and discard unsaved changes?".into()));
                } else {
                    self.open(self.slot);
                }
            }
        });
        ui.horizontal_wrapped(|ui| {
            let can_save = editing && (!connected || self.writable());
            if ui.add_enabled(can_save && self.dirty, egui::Button::new("Save").min_size(Vec2::new(60.0, 28.0))).clicked() {
                if connected {
                    self.send("save", self.patch());
                } else if self.store_offline(self.slot) {
                    self.dirty = false;
                    self.message("Preset saved to the offline library.".into(), false);
                }
            }
            if ui.add_enabled(can_save, egui::Button::new("Save to").min_size(Vec2::new(70.0, 28.0))).clicked() {
                self.save_to = Some(if self.slot == PRESETS { 1 } else { self.slot + 1 });
            }
            if connected && ui.add_enabled(editing && self.writable(), egui::Button::new("Apply to pedal")).clicked() {
                self.send("apply", self.patch());
            }
            ui.add_enabled_ui(editing, |ui| self.preset_menu(ui));
            if self.dirty {
                ui.label(RichText::new("Unsaved changes").color(ACCENT));
            }
        });
        if !ready {
            ui.label(RichText::new(if self.pending { "Reading the preset…" } else { "Reload to read this slot from the pedal." }).color(MUTED));
            return;
        }

        ui.add_enabled_ui(editing, |ui| {
            self.preset_levels(ui);
            self.chain(ui);
            self.effect_details(ui);
        });
    }

    fn preset_menu(&mut self, ui: &mut egui::Ui) {
        ui.spacing_mut().button_padding.x = 17.0;
        let mut file_action = None;
        ui.menu_button("More", |ui| {
            ui.label("Preset name");
            self.dirty |= ui.add(egui::TextEdit::singleline(&mut self.draft.name)
                .char_limit(16).desired_width(185.0)).changed();
            ui.separator();
            if ui.button("Copy preset").clicked() {
                if self.connected() {
                    self.send("copy", self.patch());
                } else {
                    self.offline_copy = Some((self.draft.clone(), self.draft_raw.clone()));
                    self.message("Offline preset copied.".into(), false);
                }
                ui.close_menu();
            }
            let can_paste = if self.connected() { self.writable() && self.copied } else { self.offline_copy.is_some() };
            if ui.add_enabled(can_paste, egui::Button::new("Paste preset")).clicked() {
                if self.connected() {
                    self.confirm = Some(("paste", json!({"slot": self.slot}),
                        format!("Replace preset {} with the copied preset?", slot_label(self.slot))));
                } else if let Some((copied, record)) = self.offline_copy.clone() {
                    self.draft = copied;
                    self.draft_raw = record;
                    self.dirty = true;
                }
                ui.close_menu();
            }
            if ui.add_enabled(!self.connected() || self.writable(), egui::Button::new("Swap preset slots…")).clicked() {
                self.swap_to = Some(if self.slot < PRESETS { self.slot + 1 } else { 1 });
                ui.close_menu();
            }
            ui.separator();
            let connected = self.connected();
            let can_import = !connected || self.writable();
            let full_offline_bank = (1..=PRESETS).all(|slot| self.offline_raw.contains_key(&slot));
            for (id, label, enabled) in [
                ("import_one", "Import preset…", can_import),
                ("import_bank", "Import all presets…", can_import),
                ("export_one", "Export preset…", connected || self.draft_raw.is_some()),
                ("export_bank", "Export all presets…", connected || full_offline_bank),
                ("factory", "Restore factory presets…", can_import),
            ] {
                if ui.add_enabled(enabled, egui::Button::new(label)).clicked() {
                    file_action = Some(id);
                    ui.close_menu();
                }
            }
        }).response.on_hover_text("Show preset options");
        if let Some(action) = file_action {
            self.preset_file_action(action);
        }
    }

    fn preset_file_action(&mut self, action: &'static str) {
        let connected = self.connected();
        match action {
            "import_one" | "import_bank" | "factory" => {
                let factory_bank = PathBuf::from(preset_files::FACTORY_BANK);
                let path = if action == "factory" && factory_bank.is_file() {
                    Some(factory_bank)
                } else {
                    rfd::FileDialog::new().add_filter("Tank Pro preset file", &["bin"]).pick_file()
                };
                if let Some(path) = path {
                    let name = path.file_name().and_then(|name| name.to_str()).unwrap_or("the selected file");
                    let destination = if action == "import_one" {
                        format!("preset {}", slot_label(self.slot))
                    } else {
                        format!("all {PRESETS} preset slots")
                    };
                    let (op, question) = if connected {
                        let op = if action == "import_one" { "import_one" } else { "import_bank" };
                        (op, format!("Replace {destination} using {name}? The current presets will be backed up."))
                    } else {
                        let op = if action == "import_one" { "offline_import_one" } else { "offline_import_bank" };
                        (op, format!("Replace {destination} in the offline library using {name}?"))
                    };
                    self.confirm = Some((op, json!({"slot": self.slot, "path": path}), question));
                }
            }
            "export_one" | "export_bank" => {
                let name = if action == "export_one" { format!("preset-{}.bin", slot_label(self.slot)) } else { "preset-bank.bin".into() };
                if let Some(path) = rfd::FileDialog::new().add_filter("Tank Pro preset file", &["bin"]).set_file_name(name).save_file() {
                    if connected {
                        let mut body = self.patch();
                        body["path"] = json!(path);
                        self.send(action, body);
                    } else {
                        self.export_offline(&path, action == "export_bank");
                    }
                }
            }
            _ => {}
        }
    }

    fn dialogs(&mut self, ctx: &egui::Context) {
        if let Some(mut dest) = self.save_to {
            egui::Modal::new(egui::Id::new("save_copy")).show(ctx, |ui| {
                    ui.heading("Save a preset copy");
                    let enabled = self.connected();
                    ui.label("Choose a destination. Saving replaces the preset in that slot.");
                    ui.horizontal(|ui| {
                        ui.label("Slot");
                        ui.add(egui::DragValue::new(&mut dest).range(1..=PRESETS));
                        ui.label(slot_label(dest));
                    });
                    self.save_to = Some(dest);
                    ui.horizontal(|ui| {
                        if ui.add_enabled(dest != self.slot, egui::Button::new("Save copy")).clicked() {
                            if enabled {
                                let mut body = self.patch();
                                body["destination"] = json!(dest);
                                self.send("save_as", body);
                            } else if self.store_offline(dest) {
                                self.message(format!("Copy saved to offline slot {}.", slot_label(dest)), false);
                            }
                            self.save_to = None;
                        }
                        if ui.button("Cancel").clicked() {
                            self.save_to = None;
                        }
                    });
                });
        }
        if let Some(mut destination) = self.swap_to {
            egui::Modal::new(egui::Id::new("swap_preset")).show(ctx, |ui| {
                ui.heading(format!("Swap preset {}", slot_label(self.slot)));
                ui.horizontal(|ui| {
                    ui.label("With slot");
                    ui.add(egui::DragValue::new(&mut destination).range(1..=PRESETS));
                    ui.label(slot_label(destination));
                });
                self.swap_to = Some(destination);
                ui.horizontal(|ui| {
                    if ui.add_enabled(destination != self.slot, egui::Button::new("Swap")).clicked() {
                        if self.connected() {
                            self.confirm = Some(("swap", json!({"slot": self.slot, "destination": destination}),
                                format!("Swap stored presets {} and {}? Both will be backed up.",
                                    slot_label(self.slot), slot_label(destination))));
                        } else if self.dirty {
                            self.confirm = Some(("offline_swap", json!(destination),
                                "Swap the saved offline presets and discard unsaved edits?".into()));
                        } else {
                            self.swap_offline(destination);
                        }
                        self.swap_to = None;
                    }
                    if ui.button("Cancel").clicked() {
                        self.swap_to = None;
                    }
                });
            });
        }
        if let Some((op, args, question)) = self.confirm.clone() {
            egui::Modal::new(egui::Id::new("confirm_action")).show(ctx, |ui| {
                    ui.heading("Confirm action");
                    ui.label(question);
                    ui.horizontal(|ui| {
                        if ui.button("Continue").clicked() {
                            self.confirm = None;
                            match op {
                                "select" => self.open(args.as_u64().unwrap_or(u64::from(self.slot)) as u16),
                                "offline_import_one" | "offline_import_bank" => {
                                    if let Some(path) = args["path"].as_str() {
                                        self.import_offline(std::path::Path::new(path), op == "offline_import_bank");
                                    }
                                }
                                "offline_swap" => {
                                    if let Some(destination) = args.as_u64() {
                                        self.swap_offline(destination as u16);
                                    }
                                }
                                _ => self.send(op, args),
                            }
                        }
                        if ui.button("Cancel").clicked() {
                            self.confirm = None;
                        }
                    });
                });
        }
    }

    fn screenshot(&mut self, ctx: &egui::Context) {
        if self.pending {
            return;
        }
        let Some((path, frames)) = &mut self.shot else { return };
        *frames += 1;
        if *frames == 120 {
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::UserData::default()));
        }
        let captured = ctx.input(|input| input.events.iter().find_map(|event| {
            if let egui::Event::Screenshot { image, .. } = event { Some(image.clone()) } else { None }
        }));
        if let Some(picture) = captured {
            let result = (|| {
                if let Some(parent) = path.parent().filter(|parent| !parent.as_os_str().is_empty()) {
                    std::fs::create_dir_all(parent)?;
                }
                let [width, height] = picture.size;
                let bytes: Vec<u8> = picture.pixels.iter().flat_map(|pixel| pixel.to_array()).collect();
                image::save_buffer_with_format(&*path, &bytes, width as u32, height as u32, image::ColorType::Rgba8, image::ImageFormat::Png)?;
                Ok::<(), Box<dyn std::error::Error>>(())
            })();
            if let Err(error) = result {
                eprintln!("Saving screenshot failed: {error}");
                std::process::exit(1);
            }
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            self.shot = None;
        } else {
            ctx.request_repaint_after(Duration::from_millis(16));
        }
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // Scale the work surface on large displays while respecting manual zoom.
        if (ctx.zoom_factor() - self.auto_zoom).abs() < 0.001 {
            let size = ctx.screen_rect().size() * self.auto_zoom;
            let zoom = ((size.x / 1450.0).min(size.y / 840.0) * 8.0).round().clamp(8.0, 13.0) / 8.0;
            if zoom != self.auto_zoom {
                self.auto_zoom = zoom;
                ctx.set_zoom_factor(zoom);
            }
        }
        self.replies();
        if self.state["job"]["state"] == "running" {
            if !self.pending && self.toolbox.last_poll.elapsed() >= Duration::from_millis(500) {
                self.toolbox.last_poll = std::time::Instant::now();
                self.send("state", Value::Null);
            }
            ctx.request_repaint_after(Duration::from_millis(500));
        }

        if self.busy() && ctx.input(|input| input.viewport().close_requested()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.message("Wait for the current device operation to finish before closing.".into(), false);
        }
        self.header(ctx);
        self.footer(ctx);
        self.navigation(ctx);
        egui::CentralPanel::default()
            .frame(Frame::new().fill(BACKGROUND).inner_margin(egui::Margin::symmetric(16, 8)))
            .show(ctx, |ui| {
                let editing = self.page == Page::Presets && self.params.tab == 0;
                let width = ui.available_width().min(if editing { 1440.0 } else { 1000.0 });
                let left = ui.max_rect().center().x - width / 2.0;
                let area = egui::Rect::from_min_size(egui::pos2(left, ui.max_rect().top()), Vec2::new(width, ui.available_height()));
                ui.scope_builder(egui::UiBuilder::new().max_rect(area), |ui| {
                    egui::ScrollArea::vertical().id_salt((self.page as usize, self.params.tab)).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        if self.page == Page::Presets {
                            if self.discovery.is_some() { self.devices(ui); } else { self.parameter_page(ui); }
                        } else {
                            self.show_tools(ui);
                        }
                    });
                });
            });
        self.dialogs(ctx);
        if self.live_requested && !self.busy() {
            self.live_requested = false;
            self.send("preview", self.patch());
        }
        #[cfg(target_os = "windows")]
        window::resize_from_edge(ctx);
        self.screenshot(ctx);
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        if !self.offline.is_empty() {
            eframe::set_value(storage, "offline_presets", &self.offline);
            eframe::set_value(storage, "offline_preset_records", &self.offline_raw);
        }
    }
}

fn primary(label: &str) -> egui::Button<'_> {
    egui::Button::new(RichText::new(label).color(BACKGROUND).strong())
        .fill(ACCENT).min_size(Vec2::new(112.0, 34.0))
}

fn section_title(ui: &mut egui::Ui, title: &str, description: &str) {
    ui.add_space(12.0);
    ui.label(RichText::new(title).size(PAGE_TITLE_SIZE).strong());
    ui.label(RichText::new(description).color(MUTED));
    ui.add_space(6.0);
}

fn file_row(ui: &mut egui::Ui, enabled: bool, action: &str, description: &str) -> bool {
    Frame::new().fill(SHELL).inner_margin(16).corner_radius(6).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal_wrapped(|ui| {
            let clicked = ui.add_enabled(enabled, primary(action)).clicked();
            ui.add_space(6.0);
            ui.label(description);
            clicked
        }).inner
    }).inner
}

fn group_title(ui: &mut egui::Ui, title: &str) {
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        ui.label(RichText::new(title).color(ACCENT).size(16.0).strong());
        let rect = ui.available_rect_before_wrap();
        ui.painter().hline(rect.x_range(), ui.cursor().top() + 10.0, ui.visuals().widgets.noninteractive.bg_stroke);
    });
}

fn str_at<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key].as_str().unwrap_or_default()
}

fn rows(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], |array| array.as_slice())
}

fn model_name(names: &[Value], model: u8) -> String {
    let label = names.get(usize::from(model)).and_then(Value::as_str).unwrap_or_default();
    if label.is_empty() { format!("{:02}   Empty slot", u16::from(model) + 1) }
    else { format!("{:02}   {label}", u16::from(model) + 1) }
}

fn slot_label(slot: u16) -> String {
    let index = slot.saturating_sub(1);
    let letter = char::from(b"ABCD"[usize::from(index % 4)]);
    format!("{:02}{letter}", index / 4 + 1)
}

fn main() -> eframe::Result<()> {
    let mut args = std::env::args_os().skip(1);
    let mut shot = None;
    while let Some(arg) = args.next() {
        if arg == "--screenshot" {
            let Some(path) = args.next() else { std::process::exit(2) };
            shot = Some(PathBuf::from(path));
        }
    }

    let mut viewport = egui::ViewportBuilder::default()
        .with_inner_size([1250.0, 780.0]).with_min_inner_size([820.0, 550.0]);
    #[cfg(target_os = "windows")]
    {
        viewport = viewport.with_decorations(false);
    }
    if shot.is_some() {
        viewport = viewport.with_active(false);
        #[cfg(target_os = "windows")]
        {
            viewport = viewport.with_window_level(egui::WindowLevel::AlwaysOnBottom);
        }
    }
    let options = eframe::NativeOptions {
        viewport,
        persist_window: shot.is_none(),
        #[cfg(target_os = "macos")]
        event_loop_builder: if shot.is_some() {
            Some(Box::new(|builder| {
                use winit::platform::macos::EventLoopBuilderExtMacOS;
                builder.with_activate_ignoring_other_apps(false);
            }))
        } else {
            None
        },
        ..Default::default()
    };
    eframe::run_native("Pedal Workbench", options, Box::new(move |cc| Ok(Box::new(App::new(cc, shot)))))
}
