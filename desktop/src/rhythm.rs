use super::*;

// One bit per sixteenth note, first step in the least significant bit.
const PATTERNS: [(&str, [u16; 3]); 5] = [
    ("Straight", [0x0101, 0x1010, 0x5555]),
    ("Rock", [0x0541, 0x1010, 0x5555]),
    ("Four on the floor", [0x1111, 0x1010, 0x4444]),
    ("Half-time", [0x0441, 0x0100, 0xFFFF]),
    ("Offbeat", [0x4141, 0x1010, 0xCCCC]),
];

#[derive(Clone, Serialize, Deserialize, PartialEq, Debug)]
pub(super) struct Rhythm {
    kick: u16,
    snare: u16,
    hats: u16,
}

impl Default for Rhythm {
    fn default() -> Self {
        Self::from_steps(PATTERNS[0].1)
    }
}

impl Rhythm {
    fn from_steps([kick, snare, hats]: [u16; 3]) -> Self {
        Self { kick, snare, hats }
    }

    pub fn show(&mut self, ui: &mut egui::Ui, playing: bool, changed: bool, bpm: i16, volume: i16)
        -> Result<Option<Value>, String> {
        group_title(ui, "Computer loop");
        ui.label(RichText::new("One bar in 4/4. Click steps to edit. These patterns play on your computer only.").color(MUTED));
        let before = self.clone();
        ui.horizontal_wrapped(|ui| {
            for (name, steps) in PATTERNS {
                let pattern = Self::from_steps(steps);
                if ui.selectable_label(*self == pattern, name).clicked() {
                    *self = pattern;
                }
            }
        });
        let width = ((ui.available_width() - 88.0) / 16.0).floor();
        for (name, mask) in [("Kick", &mut self.kick), ("Snare", &mut self.snare), ("Hi-hat", &mut self.hats)] {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                ui.add_sized([80.0, 27.0], egui::Label::new(name));
                for i in 0..16 {
                    let gap = if i % 4 == 0 { 9.0 } else { 3.0 };
                    ui.add_space(gap);
                    let on = *mask & (1 << i) != 0;
                    let button = egui::Button::new("").fill(if on { ACCENT } else if i % 4 == 0 {
                        Color32::from_rgb(73, 89, 94)
                    } else { SURFACE }).corner_radius(3);
                    let step = ui.add_sized([width-gap, 27.0], button);
                    step.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Checkbox,
                        ui.is_enabled(), on, format!("{name} step {}", i+1)));
                    if step.hovered() || step.has_focus() {
                        ui.painter().rect_stroke(step.rect, 3, Stroke::new(1.5_f32, TEXT), egui::StrokeKind::Inside);
                    }
                    if step.clicked() { *mask ^= 1 << i; }
                }
            });
        }
        ui.add_space(4.0);
        let mut export = None;
        let mut play = false;
        ui.horizontal_wrapped(|ui| -> Result<(), String> {
            play = ui.add(primary(if playing { "Stop preview" } else { "Play preview" })).clicked();
            if ui.button("Import pattern…").clicked() {
                if let Some(path) = rfd::FileDialog::new().add_filter("Workbench pattern", &["json"]).pick_file() {
                    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
                    *self = serde_json::from_slice(&bytes).map_err(|_| "Choose a Workbench drum pattern JSON file.")?;
                }
            }
            if ui.button("Export pattern…").clicked() {
                if let Some(path) = rfd::FileDialog::new().set_file_name("pattern.json").save_file() {
                    std::fs::write(path, serde_json::to_vec_pretty(self).unwrap()).map_err(|e| e.to_string())?;
                }
            }
            if ui.button("Export WAV…").clicked() {
                export = rfd::FileDialog::new().add_filter("WAV", &["wav"]).set_file_name(format!("loop-{bpm}.wav")).save_file();
            }
            Ok(())
        }).inner?;
        if play && playing { return Ok(Some(Value::Null)); }
        let refresh = playing && (before != *self || changed);
        if play || export.is_some() || refresh {
            return Ok(Some(json!({"volume": volume, "bpm": bpm, "steps": [self.kick,self.snare,self.hats], "export": export})));
        }
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn editable_pattern_round_trip() {
        let mut rhythm = Rhythm::default();
        rhythm.kick ^= 1 << 15;
        assert_eq!(serde_json::from_value::<Rhythm>(json!(rhythm)).unwrap(), rhythm);
        assert!(serde_json::from_value::<Rhythm>(json!({"kick":65536,"snare":0,"hats":0})).is_err());
    }
}
