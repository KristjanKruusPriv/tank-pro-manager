use super::*;
use egui::{pos2, vec2, Align2, FontId, Sense};
use hardware::bar;
use crate::rhythm::Rhythm;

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
    rhythm: Rhythm,
    #[serde(skip)]
    preview_dirty: bool,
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
            rhythm: Rhythm::default(),
            preview_dirty: false,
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
    ui.horizontal_wrapped(|ui| {
        ui.allocate_ui(vec2(180.0, 32.0), |ui| { ui.set_min_width(180.0); ui.label(name); });
        for (i, label) in labels.iter().enumerate() {
            if ui.add(egui::Button::new(*label).min_size(vec2(100.0, 32.0)).selected(*choice == i)).clicked() {
                *choice = i;
            }
        }
    });
}

fn levels(ui: &mut egui::Ui, values: &mut [i16; 2], labels: [&str; 2]) {
    for (value, label) in values.iter_mut().zip(labels) {
        ui.horizontal(|ui| {
            ui.allocate_ui(vec2(180.0, 30.0), |ui| { ui.set_min_width(180.0); ui.label(label); });
            ui.spacing_mut().slider_width = ui.available_width() - 70.0;
            ui.add(egui::Slider::new(value, 0..=100).trailing_fill(true));
        });
    }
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
            next.rhythm = self.rhythm.clone();
            next.preview_dirty = self.playing && (next.tempo != self.tempo || next.drum != self.drum);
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
        group_title(ui, "Output routing");
        options(ui, "Right channel", &mut self.output, &["Normal", "Dry guitar", "No cabinet"]);
        options(ui, "USB audio", &mut self.usb, &["Normal", "No loopback", "Re-amp", "Dry guitar"]);
        ui.label(RichText::new(match self.usb {
            0 => "USB recording includes guitar and backing audio from Bluetooth or USB.",
            1 => "USB recording excludes backing audio.",
            2 => "Re-amp (Resample) sends computer audio through the effects and disables the guitar input.",
            _ => "Record a dry guitar track while listening with effects.",
        }).color(MUTED));
        group_title(ui, "Volume");
        levels(ui, &mut self.volume, ["Bluetooth & USB playback", "USB recording"]);
        group_title(ui, "Effect tails");
        for (i, label) in ["Delay", "Reverb"].iter().enumerate() {
            options(ui, label, &mut self.tails[i], &["Off", "Automatic", "Always on"]);
        }
    }

    fn looper(&mut self, ui: &mut egui::Ui) {
        group_title(ui, "Loop volume");
        levels(ui, &mut self.looper, ["Recording", "Playback"]);
        group_title(ui, "Recording");
        options(ui, "Auto-record sensitivity", &mut self.auto, &["Off", "High", "Medium", "Low"]);
        ui.label(RichText::new("High sensitivity starts recording with a light touch. Low requires a stronger attack.").color(MUTED));
        options(ui, "Signal chain position", &mut self.position, &["Before effects", "After effects"]);
        group_title(ui, "Drum sync");
        options(ui, "When the loop pauses", &mut self.sync, &["Sync off", "Keep drums playing", "Pause drums too"]);
        ui.label(RichText::new(match self.sync {
            1 => "ON-1 starts the drums with the loop. Pausing the loop keeps the beat going.",
            2 => "ON-2 starts and pauses the drums with the loop.",
            _ => "Off lets you control the drums independently. ON-1 keeps the beat going during a pause. ON-2 pauses both.",
        }).color(MUTED));
        ui.label(RichText::new("Choose a sync mode before recording the first layer to align the downbeat.").color(MUTED));
    }

    fn drums(&mut self, ui: &mut egui::Ui, preset: i16) -> Result<Option<Value>, String> {
        group_title(ui, "Shared tempo and volume");
        if !self.original.is_null() {
            ui.label(RichText::new("Preview changes immediately on the computer. Use Apply settings to update the pedal.").color(MUTED));
        }
        let mut changed = bar(ui, "Drum volume", &mut self.drum, 0, 100, ui.available_width());
        ui.add_enabled_ui(!self.linked, |ui| {
            ui.horizontal(|ui| {
                changed |= bar(ui, "Tempo (BPM)", &mut self.tempo, 40, 240, ui.available_width() - 62.0);
                changed |= hardware::tap_tempo(ui, &mut self.tap, &mut self.tempo);
            })
        });
        changed |= ui.checkbox(&mut self.linked, "Follow preset tempo").changed();
        if self.linked && self.tempo != preset.clamp(40, 240) {
            self.tempo = preset.clamp(40, 240);
            changed = true;
        }
        self.preview_dirty |= changed && self.playing;
        let refresh = !ui.input(|i| i.pointer.any_down()) && std::mem::take(&mut self.preview_dirty);
        self.rhythm.show(ui, self.playing, refresh, self.tempo, self.drum)
    }
}

impl App {
    pub(super) fn parameter_page(&mut self, ui: &mut egui::Ui) {
        ui.spacing_mut().item_spacing.y = 8.0;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            let w = (ui.available_width() - 8.0) / 5.0;
            for (i, label) in ["Effects", "Global", "Equalizer", "Looper", "Drums"].iter().enumerate() {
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
        let (title, description) = match self.params.tab {
            1 => ("Global settings", "Routing and levels apply across all presets."),
            2 => ("Global equalizer", "Drag vertically to adjust a knob. The graph previews your settings even when bypassed."),
            3 => ("Looper", "Set how the pedal records and plays back your loop."),
            _ => ("Drum machine", "Use the pedal’s built-in rhythms or build a practice loop on this computer."),
        };
        section_title(ui, title, description);
        let hardware = self.connected() && self.state["device"]["firmware"] == 40;
        if hardware {
            ui.horizontal(|ui| {
                let edits = self.params.edits();
                let changed = edits.as_object().unwrap().len();
                if ui.add_enabled(!self.busy() && self.writable() && changed > 0, primary("Apply settings")).clicked() {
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
                group_title(ui, "Pedal rhythms");
                ui.label(RichText::new("Hold A to enter Drum mode. Tap A for the previous pattern or B for the next of 100 patterns.").color(MUTED));
                if hardware {
                    let edits = self.params.edits();
                    let pending = ["tempo", "drum", "linked"].iter().any(|key| edits.get(*key).is_some());
                    ui.add_enabled_ui(self.writable(), |ui| {
                        ui.horizontal(|ui| {
                            let w = 140.0;
                            let play = egui::Button::new("Play on pedal").selected(true).min_size(vec2(w, 40.0));
                            if ui.add_enabled(!pending && !self.params.original.is_null(), play).clicked() {
                                self.send("pedal_drum", json!({"play": true}));
                            }
                            if ui.add_sized([w, 40.0], egui::Button::new("Stop pedal")).clicked() {
                                self.send("pedal_drum", json!({"play": false}));
                            }
                        });
                    });
                    if pending {
                        ui.label("Apply drum changes before starting playback on the pedal.");
                    }
                }
                match self.params.drums(ui, self.draft.bpm) {
                    Ok(Some(args)) => self.send("drum", args),
                    Ok(None) => {}
                    Err(error) => self.message(error, true),
                }
            }
        });
    }
}

impl Equalizer {
    fn response(&self, freq: f32) -> f32 {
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
            ui.checkbox(&mut self.enabled, "Enable equalizer");
            ui.label(RichText::new(if self.enabled { "Enabled" } else { "Bypassed · preview only" }).color(if self.enabled { ACCENT } else { MUTED }));
            if ui.button("Export EQ…").clicked() {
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
            Ok(())
        })
        .inner?;
        let plot_height = (ui.ctx().screen_rect().height() - 570.0).clamp(100.0, 200.0);
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), plot_height), Sense::hover());
        let colors = [Color32::LIGHT_RED, ACCENT, Color32::LIGHT_GREEN, Color32::GOLD];
        ui.columns(5, |cols| {
            cols[0].vertical_centered(|ui| {
                ui.strong("Filters (Hz)");
                for (label, hz, range) in [
                    ("Low cut", &mut self.low_cut, (19, 20000)),
                    ("High cut", &mut self.high_cut, (20, 20001)),
                ] {
                    // The pedal stores high-cut Off as 20500, one knob step above 20 kHz.
                    let mut value = (*hz as i16).min(range.1);
                    let (dial, _) = ui.allocate_exact_size(Vec2::splat(88.0), Sense::hover());
                    hardware::knob(ui, ("Cuts", label), &mut value, range, dial.center() - vec2(0.0, 6.0), 29.0, ACCENT);
                    *hz = if value == 20001 { 20500 } else { value as u16 };
                }
                ui.label(RichText::new("Double-click a filter to turn it off.").small().color(MUTED));
            });
            for (i, col) in cols[1..].iter_mut().enumerate() {
                col.vertical_centered(|ui| {
                    let color = colors[i];
                    ui.label(RichText::new(format!("Band {}", i + 1)).strong().color(color));
                    let band = format!("P{}", i + 1);
                    for (label, value, range) in [
                        ("Freq", &mut self.freq[i], (20, 20000)),
                        ("Q", &mut self.q[i], (7, 100)),
                        ("Gain", &mut self.gain[i], (-18, 18)),
                    ] {
                        let (rect, _) = ui.allocate_exact_size(Vec2::splat(88.0), Sense::hover());
                        hardware::knob(ui, (&band, label), value, range, rect.center() - vec2(0.0, 6.0), 29.0, color);
                    }
                });
            }
        });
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
        for (freq, color) in self.freq.iter().zip(colors) {
            let x = plot.left() + plot.width() * (*freq as f32 / 20.0).log10() / 3.0;
            let y = plot.center().y - self.response(*freq as f32).clamp(-20.0, 20.0) * plot.height() / 40.0;
            p.circle(pos2(x, y), 4.5, color, Stroke::new(1.0_f32, BACKGROUND));
        }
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
    fn computer_pattern_survives_reload_and_never_enters_pedal_edits() {
        let mut params = Params::default();
        let data = json!({"drum": 70, "tempo": 110});
        params.read_settings(&data);
        params.rhythm = serde_json::from_value(json!({"kick": 17, "snare": 128, "hats": 1})).unwrap();
        assert_eq!(params.edits(), json!({}));
        assert!(json!(params).get("rhythm").is_none());
        let pattern = params.rhythm.clone();
        params.read_settings(&data);
        assert_eq!(params.rhythm, pattern);
    }

    #[test]
    fn eq_preview_includes_bands_and_cuts_without_enabling() {
        let mut eq = Params::default().eq;
        eq.gain[0] = -7;
        assert!(!eq.enabled);
        assert!((eq.response(100.0) + 7.0).abs() < 0.001);
        eq.low_cut = 100;
        eq.high_cut = 5000;
        assert!(eq.response(100.0) < -10.0);
        assert!(eq.response(5000.0) < -3.0);
        let preview = eq.response(100.0);
        eq.enabled = true;
        assert_eq!(eq.response(100.0), preview);
        eq.low_cut = 19;
        eq.high_cut = 20500;
        assert!((eq.response(100.0) + 7.0).abs() < 0.001);
    }
}
