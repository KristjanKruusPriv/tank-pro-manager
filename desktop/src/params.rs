use super::*;
use egui::{pos2, vec2, Align2, FontId, Sense};
use hardware::bar;

#[derive(Serialize, Deserialize)]
pub(super) struct Params {
    #[serde(skip)]
    original: Value,
    #[serde(skip)]
    pub tab: usize,
    output: usize,
    usb: usize,
    volume: [i16; 2],
    tails: [usize; 2],
    looper: [i16; 2],
    auto: usize,
    position: usize,
    sync: usize,
    drum: i16,
    tempo: i16,
    linked: bool,
    #[serde(skip)]
    pub playing: bool,
    #[serde(skip)]
    tap: Option<std::time::Instant>,
    eq: Equalizer,
}

#[derive(Serialize, Deserialize)]
struct Equalizer {
    enabled: bool,
    freq: [i16; 4],
    q: [i16; 4],
    gain: [i16; 4],
    low_cut: u16,
    high_cut: u16,
}

impl Default for Params {
    fn default() -> Self {
        Self {
            original: Value::Null,
            tab: 0,
            output: 0,
            usb: 0,
            volume: [50; 2],
            tails: [0; 2],
            looper: [100; 2],
            auto: 0,
            position: 0,
            sync: 0,
            drum: 50,
            tempo: 120,
            linked: false,
            playing: false,
            tap: None,
            eq: Equalizer {
                enabled: false,
                freq: [100, 750, 1600, 4000],
                q: [7; 4],
                gain: [0; 4],
                low_cut: 19,
                high_cut: 20500,
            },
        }
    }
}

fn options(ui: &mut egui::Ui, name: &str, choice: &mut usize, labels: &[&str]) {
    ui.horizontal(|ui| {
        ui.add_sized([110.0, 34.0], egui::Label::new(RichText::new(name).strong()));
        for (i, label) in labels.iter().enumerate() {
            if ui.add_sized([80.0, 34.0], egui::Button::new(*label).selected(*choice == i)).clicked() {
                *choice = i;
            }
        }
    });
}

fn heading(ui: &mut egui::Ui, title: &str) {
    ui.add_space(12.0);
    ui.label(RichText::new(title).color(ACCENT).strong());
}

impl Params {
    pub fn read_settings(&mut self, data: &Value) {
        self.original = Value::Null;
        let Some(fields) = data.as_object() else { return };
        let mut values = json!(self);
        for (key, value) in fields {
            let path = format!("/{}", key.replace('.', "/"));
            let Some(field) = values.pointer_mut(&path) else { return };
            *field = value.clone();
        }
        if let Ok(mut next) = serde_json::from_value::<Self>(values) {
            next.original = data.clone();
            next.tab = self.tab;
            next.playing = self.playing;
            *self = next;
        }
    }

    fn edits(&self) -> Value {
        let values = json!(self);
        let mut edits = json!({});
        if let Some(fields) = self.original.as_object() {
            for (key, old) in fields {
                if key == "tempo" && self.linked { continue; }
                let path = format!("/{}", key.replace('.', "/"));
                if let Some(value) = values.pointer(&path).filter(|v| *v != old) {
                    edits[key] = json!([old, value]);
                }
            }
        }
        edits
    }

    fn global(&mut self, ui: &mut egui::Ui) {
        heading(ui, "OUTPUT");
        options(ui, "RCH", &mut self.output, &["Nor", "Dry", "NoCAB"]);
        options(ui, "USB Audio", &mut self.usb, &["NOR", "NO", "Resample", "Dry"]);
        heading(ui, "VOLUME");
        for (i, label) in ["BT & USB Vol", "USB Rec Vol"].iter().enumerate() {
            bar(ui, label, &mut self.volume[i], 0, 100, ui.available_width());
        }
        heading(ui, "TAIL");
        for (i, label) in ["Delay", "Reverb"].iter().enumerate() {
            options(ui, label, &mut self.tails[i], &["OFF", "Auto", "Force"]);
        }
    }

    fn looper(&mut self, ui: &mut egui::Ui) {
        heading(ui, "LOOPER");
        for (i, label) in ["Rec Vol", "Play Vol"].iter().enumerate() {
            bar(ui, label, &mut self.looper[i], 0, 100, ui.available_width());
        }
        options(ui, "Auto Rec dB", &mut self.auto, &["OFF", "HIGH", "MID", "LOW"]);
        options(ui, "Position", &mut self.position, &["HEAD", "TAIL"]);
        options(ui, "Sync", &mut self.sync, &["OFF", "ON-1", "ON-2"]);
    }

    fn drums(&mut self, ui: &mut egui::Ui, preset: i16) -> Option<Value> {
        heading(ui, "DRUM MACHINE");
        let mut changed = bar(ui, "VOL", &mut self.drum, 0, 100, ui.available_width());
        ui.add_enabled_ui(!self.linked, |ui| {
            ui.horizontal(|ui| {
                changed |= bar(ui, "Drum BPM", &mut self.tempo, 40, 240, ui.available_width() - 62.0);
                changed |= hardware::tap_tempo(ui, &mut self.tap, &mut self.tempo);
            })
        });
        if ui.checkbox(&mut self.linked, "BPM Sync").changed() {
            changed = true;
        }
        if self.linked && self.tempo != preset.clamp(40, 240) {
            self.tempo = preset.clamp(40, 240);
            changed = true;
        }
        let label = if self.playing { "Stop local preview" } else { "Preview drums on computer" };
        let clicked = ui.add_sized([ui.available_width(), 44.0], egui::Button::new(label).selected(true)).clicked();
        if clicked && self.playing {
            return Some(Value::Null);
        }
        if clicked || (changed && self.playing && !ui.input(|i| i.pointer.any_down())) {
            return Some(json!({"volume": self.drum, "bpm": self.tempo}));
        }
        None
    }
}

impl App {
    pub(super) fn parameter_page(&mut self, ui: &mut egui::Ui) {
        ui.spacing_mut().item_spacing.y = 5.0;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            let w = (ui.available_width() - 8.0) / 5.0;
            for (i, label) in ["Effect", "Glob", "EQ", "Looper", "Drum"].iter().enumerate() {
                let selected = self.params.tab == i;
                let button = egui::Button::new(RichText::new(*label).color(if selected { ACCENT } else { MUTED }))
                    .selected(selected);
                if ui.add_sized([w, 30.0], button).clicked() {
                    self.params.tab = i;
                }
            }
        });
        if self.params.tab == 0 {
            self.editor(ui);
            return;
        }
        let hardware = self.connected() && self.state["device"]["firmware"] == 40;
        if hardware {
            ui.horizontal(|ui| {
                let edits = self.params.edits();
                let changed = edits.as_object().unwrap().len();
                if ui.add_enabled(!self.busy() && self.writable() && changed > 0, egui::Button::new("Apply settings")).clicked() {
                    self.send("apply_settings", edits);
                }
                if ui.add_enabled(!self.busy(), egui::Button::new("Reload settings")).clicked() {
                    self.send("settings", Value::Null);
                }
                if self.params.original.is_null() {
                    ui.label("Reload settings before editing.");
                } else if changed > 0 {
                    ui.label(format!("{changed} pending across all settings tabs"));
                }
            });
        } else {
            ui.label(RichText::new("Local preview   ·   Device settings require Tank Pro v40.").color(MUTED));
        }
        let busy = self.busy();
        ui.add_enabled_ui(!busy, |ui| match self.params.tab {
            1 => self.params.global(ui),
            2 => {
                if let Err(e) = self.params.eq.show(ui) {
                    self.message(e, true);
                }
            }
            3 => self.params.looper(ui),
            _ => {
                if hardware {
                    let edits = self.params.edits();
                    let pending = ["tempo", "drum", "linked"].iter().any(|key| edits.get(*key).is_some());
                    ui.add_enabled_ui(self.writable(), |ui| {
                        ui.horizontal(|ui| {
                            let w = (ui.available_width() - ui.spacing().item_spacing.x) / 2.0;
                            let play = egui::Button::new("Play Drum").selected(true).min_size(vec2(w, 40.0));
                            if ui.add_enabled(!pending && !self.params.original.is_null(), play).clicked() {
                                self.send("pedal_drum", json!({"play": true}));
                            }
                            if ui.add_sized([w, 40.0], egui::Button::new("Stop Drum")).clicked() {
                                self.send("pedal_drum", json!({"play": false}));
                            }
                        });
                    });
                    if pending {
                        ui.label("Apply drum changes before starting playback on the pedal.");
                    }
                }
                let request = self.params.drums(ui, self.draft.bpm);
                if let Some(args) = request {
                    self.send("drum", args);
                }
            }
        });
    }
}

impl Equalizer {
    fn response(&self, freq: f32) -> f32 {
        if !self.enabled {
            return 0.0;
        }
        let mut db = 0.0;
        if self.low_cut > 19 {
            db -= 10.0 * (1.0 + (self.low_cut as f32 / freq).powi(4)).log10();
        }
        if self.high_cut < 20500 {
            db -= 10.0 * (1.0 + (freq / self.high_cut as f32).powi(4)).log10();
        }
        for i in 0..4 {
            let ratio = freq / self.freq[i] as f32;
            let detune = ((ratio - ratio.recip()) * self.q[i] as f32 / 10.0).powi(2);
            let gain = 10.0f32.powf(self.gain[i] as f32 / 20.0);
            db += 10.0 * ((detune + gain) / (detune + gain.recip())).log10();
        }
        db
    }

    fn show(&mut self, ui: &mut egui::Ui) -> Result<(), String> {
        ui.horizontal(|ui| -> Result<(), String> {
            if ui.button("Share EQ").clicked() {
                if let Some(file) = rfd::FileDialog::new().set_file_name("Workbench EQ.json").save_file() {
                    std::fs::write(file, serde_json::to_vec_pretty(self).unwrap()).map_err(|e| e.to_string())?;
                }
            }
            if ui.button("Import EQ").clicked() {
                if let Some(file) = rfd::FileDialog::new().add_filter("Workbench EQ", &["json"]).pick_file() {
                    let data = std::fs::read(file).map_err(|e| e.to_string())?;
                    let eq: Self = serde_json::from_slice(&data).map_err(|e| e.to_string())?;
                    if eq.freq.iter().any(|f| !(20..=20000).contains(f))
                        || eq.q.iter().any(|v| !(7..=100).contains(v))
                        || eq.gain.iter().any(|v| !(-18..=18).contains(v))
                        || !(19..=20000).contains(&eq.low_cut)
                        || (eq.high_cut != 20500 && !(20..=20000).contains(&eq.high_cut))
                    {
                        return Err("Invalid EQ settings".into());
                    }
                    *self = eq;
                }
            }
            ui.checkbox(&mut self.enabled, "EQ");
            ui.label("LC");
            ui.add(egui::DragValue::new(&mut self.low_cut).range(19..=20000).custom_formatter(|n, _| if n == 19.0 { "OFF".into() } else { format!("{n} Hz") }));
            ui.label("HC");
            ui.add(egui::DragValue::new(&mut self.high_cut).range(20..=20500).speed(500).custom_formatter(|n, _| if n > 20000.0 { "OFF".into() } else { format!("{n} Hz") }));
            if self.high_cut > 20000 { self.high_cut = 20500; }
            Ok(())
        })
        .inner?;
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 170.0), Sense::hover());
        let p = ui.painter();
        p.rect_filled(rect, 8, Color32::from_rgb(12, 14, 20));
        let plot = rect.shrink2(vec2(24.0, 20.0));
        for f in [20, 50, 100, 200, 500, 1000, 2000, 5000, 10000, 20000] {
            let x = plot.left() + plot.width() * (f as f32 / 20.0).log10() / 3.0;
            p.vline(x, plot.y_range(), Stroke::new(1.0_f32, SURFACE));
            p.text(
                pos2(x, plot.bottom() + 10.0),
                Align2::CENTER_CENTER,
                f.to_string(),
                FontId::proportional(11.0),
                MUTED,
            );
        }
        for db in [-20, -10, 0, 10, 20] {
            let y = plot.center().y - db as f32 * plot.height() / 40.0;
            p.hline(plot.x_range(), y, Stroke::new(1.0_f32, SURFACE));
            p.text(pos2(plot.left() - 4.0, y), Align2::RIGHT_CENTER, db.to_string(), FontId::proportional(10.0), MUTED);
        }
        let curve = (0..=512)
            .map(|i| {
                let t = i as f32 / 512.0;
                let db = self.response(20.0 * 1000.0f32.powf(t)).clamp(-20.0, 20.0);
                pos2(plot.left() + plot.width() * t, plot.center().y - db * plot.height() / 40.0)
            })
            .collect();
        p.add(egui::Shape::line(curve, Stroke::new(2.0_f32, ACCENT)));
        ui.columns(4, |cols| {
            for (i, col) in cols.iter_mut().enumerate() {
                col.vertical_centered(|ui| {
                    let color = [Color32::LIGHT_RED, ACCENT, Color32::LIGHT_GREEN, Color32::GOLD][i];
                    ui.label(RichText::new(format!("P{}", i + 1)).strong().color(color));
                    let band = format!("P{}", i + 1);
                    for (label, value, range) in [
                        ("Freq", &mut self.freq[i], (20, 20000)),
                        ("Q", &mut self.q[i], (7, 100)),
                        ("Gain", &mut self.gain[i], (-18, 18)),
                    ] {
                        let (rect, _) = ui.allocate_exact_size(Vec2::splat(88.0), Sense::hover());
                        if hardware::knob(ui, (&band, label), value, range, rect.center() - vec2(0.0, 6.0), 29.0, color)
                            .changed()
                        {
                            self.enabled = true;
                        }
                    }
                });
            }
        });
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_round_trip_and_only_send_edits() {
        let mut params = Params::default();
        params.tab = 2;
        let settings = json!({"eq.gain.2": -3, "linked": true, "volume.1": 60, "tails.0": 2});
        params.read_settings(&settings);
        assert_eq!(params.tab, 2);
        assert!(params.linked);
        assert_eq!(params.eq.gain[2], -3);
        assert_eq!(params.edits(), json!({}));
        params.volume[1] = 45;
        assert_eq!(params.edits(), json!({"volume.1": [60, 45]}));
    }

    #[test]
    fn eq_shows_gain_at_center_and_bypasses_flat() {
        let mut eq = Params::default().eq;
        eq.gain[0] = -7;
        assert_eq!(eq.response(100.0), 0.0);
        eq.enabled = true;
        assert!((eq.response(100.0) + 7.0).abs() < 0.001);
    }
}
