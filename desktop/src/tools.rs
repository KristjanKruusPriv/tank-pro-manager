use super::*;

pub struct Toolbox {
    pub last_poll: std::time::Instant,
    plan: Value,
    backups: Vec<Value>,
    destination: u16,
    make_presets: bool,
    template: u16,
    preset_start: u16,
    first: u16,
    last: u16,
    search: String,
    rename: Option<(String, String)>,
    backup_result: Vec<String>,
}

impl Default for Toolbox {
    fn default() -> Self {
        Self {
            last_poll: std::time::Instant::now(), plan: Value::Null, backups: Vec::new(),
            destination: 1, make_presets: false, template: 1, preset_start: 1,
            first: 1, last: 4, search: String::new(), rename: None, backup_result: Vec::new(),
        }
    }
}

impl Toolbox {
    pub fn receive(&mut self, op: &str, data: &Value) {
        match op {
            "plan" => self.plan = data.clone(),
            "add" | "rename" | "remove" | "connect" | "disconnect" | "run" => self.plan = Value::Null,
            "import_backup" => self.backups = rows(&data["backups"]).to_vec(),
            "backups" => self.backups = rows(data).to_vec(),
            "verify" => {
                let damaged = rows(&data["damaged"]);
                self.backup_result = if damaged.is_empty() {
                    vec!["All files match the backup manifest.".into()]
                } else {
                    damaged.iter().filter_map(Value::as_str).map(|file| format!("Missing or changed: {file}")).collect()
                };
            }
            "restore" => self.backup_result = rows(&data["notes"]).iter().filter_map(Value::as_str).map(str::to_owned).collect(),
            _ => {}
        }
    }
}

impl App {
    pub(super) fn show_tools(&mut self, ui: &mut egui::Ui) {
        match self.page {
            Page::Models => self.nam_loader(ui),
            Page::Levels => self.level_match(ui),
            Page::Backups => self.backups(ui),
            Page::Audio => self.audio_screen(ui),
            Page::Online => self.online_screen(ui),
            Page::Presets => {}
        }
    }

    fn nam_loader(&mut self, ui: &mut egui::Ui) {
        section_title(ui, "Import amp models", "Audition NAM captures and review which slots will change before writing to the pedal.");
        group_title(ui, "Model queue");
        let idle = !self.busy();
        let files = rows(&self.state["files"]).to_vec();
        let summary = if files.is_empty() { "Choose one or more .nam files".into() } else { format!("{} models in this batch", files.len()) };
        if file_row(ui, idle, "Add NAM files…", &summary) {
            if let Some(paths) = rfd::FileDialog::new().add_filter("NAM capture", &["nam"]).pick_files() {
                self.send("add", json!({"paths": paths}));
            }
        }
        if !files.is_empty() {
            ui.add(egui::TextEdit::singleline(&mut self.toolbox.search).hint_text("Search amp models").desired_width(f32::INFINITY));
        }
        let query = self.toolbox.search.trim().to_lowercase();
        egui::ScrollArea::vertical().id_salt("import_files").max_height(240.0).show(ui, |ui| {
            let mut count = 0;
            for file in &files {
                if !["name", "filename"].iter().any(|key| str_at(file,key).to_lowercase().contains(&query)) { continue; }
                count += 1;
                ui.separator();
                ui.horizontal_wrapped(|ui| {
                    let id = str_at(file, "id");
                    let name = str_at(file, "name");
                    ui.label(RichText::new(name).strong());
                    ui.label(RichText::new(str_at(file, "filename")).color(MUTED));
                    if let Some(error) = file["error"].as_str() {
                        ui.label(RichText::new(error).color(ACCENT));
                    }
                    if ui.add_enabled(idle && self.writable() && file["error"].is_null(), egui::Button::new("Audition")).clicked() {
                        self.send("audition", json!({"id": id}));
                    }
                    if ui.add_enabled(idle, egui::Button::new("Rename")).clicked() {
                        self.toolbox.rename = Some((id.to_owned(), name.to_owned()));
                    }
                    if ui.add_enabled(idle, egui::Button::new("Remove")).clicked() {
                        self.send("remove", json!({"id": id}));
                    }
                });
            }
            if count == 0 && !files.is_empty() {
                ui.label("No models match your search.");
            }
        });
        if let Some((id, mut name)) = self.toolbox.rename.clone() {
            ui.horizontal(|ui| {
                ui.label("Model name");
                ui.add(egui::TextEdit::singleline(&mut name).char_limit(13).desired_width(170.0));
                self.toolbox.rename = Some((id.clone(), name.clone()));
                if ui.add_enabled(idle && !name.trim().is_empty(), egui::Button::new("Apply name")).clicked() {
                    self.send("rename", json!({"id": id, "name": name}));
                    self.toolbox.rename = None;
                }
                if ui.button("Cancel").clicked() {
                    self.toolbox.rename = None;
                }
            });
        }
        group_title(ui, "Pedal destination");
        let mut changed = false;
        ui.add_enabled_ui(idle, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label("First amp slot");
                changed |= ui.add(egui::DragValue::new(&mut self.toolbox.destination).range(1..=90)).changed();
                changed |= ui.checkbox(&mut self.toolbox.make_presets, "Create matching presets").changed();
            });
            if self.toolbox.make_presets {
                ui.horizontal_wrapped(|ui| {
                    ui.label("Template preset");
                    changed |= preset_pick(ui, &mut self.toolbox.template);
                    ui.label("First destination preset");
                    changed |= preset_pick(ui, &mut self.toolbox.preset_start);
                });
            }
        });
        if changed {
            self.toolbox.plan = Value::Null;
        }
        let mut args = json!({
            "amp_start": self.toolbox.destination,
            "template": self.toolbox.make_presets.then_some(self.toolbox.template),
            "preset_start": self.toolbox.preset_start,
        });
        if !self.connected() {
            ui.label(RichText::new("Connect your Tank Pro to check slot names and preview replacements.").color(MUTED));
        }
        if ui.add_enabled(idle && self.connected() && !files.is_empty(), primary("Preview batch")).clicked() {
            self.send("plan", args.clone());
        }
        if !self.toolbox.plan.is_null() {
            let amps = rows(&self.toolbox.plan["amps"]);
            let presets = rows(&self.toolbox.plan["presets"]);
            ui.add_space(10.0);
            group_title(ui, &format!("Review changes   ·   {} amp slots   ·   {} presets", amps.len(), presets.len()));
            for (caption, destinations) in [("Amp", amps), ("Preset", presets)] {
                for row in destinations {
                    let slot = row["label"].as_str().map(str::to_owned).unwrap_or_else(|| row["slot"].to_string());
                    let old = str_at(row, "previous");
                    ui.label(format!("{caption} {slot}   {}  →  {}", if old.is_empty() { "Empty" } else { old }, str_at(row, "name")));
                }
            }
            for row in rows(&self.toolbox.plan["skipped"]) {
                ui.label(RichText::new(format!("Skipped {} — {}", str_at(row, "file"), str_at(row, "reason"))).color(ACCENT));
            }
            if ui.add_enabled(idle && self.writable() && !(amps.is_empty() && presets.is_empty()), primary("Write this batch…")).clicked() {
                args["confirm"] = json!(true);
                self.confirm = Some(("run", args, "Write the listed models and presets to the pedal? Destination presets are backed up first.".into()));
            }
        }
        self.job_result(ui, "batch");
    }

    fn level_match(&mut self, ui: &mut egui::Ui) {
        section_title(ui, "Level match", "Play the same dry recording through a range of presets and match their loudness.");
        let idle = !self.busy();
        group_title(ui, "Reference recording");
        let di = self.state["levels"]["di"].clone();
        let summary = di["name"].as_str().map(|name| format!("{name}    ·    {} seconds", di["seconds"]))
            .unwrap_or_else(|| "Choose a dry guitar recording in 48 kHz WAV format".into());
        if file_row(ui, idle, "Choose WAV…", &summary) {
            if let Some(path) = rfd::FileDialog::new().add_filter("WAV recording", &["wav"]).pick_file() {
                self.send("di", json!({"path": path}));
            }
        }
        group_title(ui, "Preset range");
        ui.add_enabled_ui(idle, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label("First preset");
                preset_pick(ui, &mut self.toolbox.first);
                ui.label("Last preset");
                preset_pick(ui, &mut self.toolbox.last);
            });
        });
        let valid = self.toolbox.first <= self.toolbox.last;
        if !valid {
            ui.label(RichText::new("Choose a last preset at or after the first.").color(ACCENT));
        }
        if valid {
            let count = self.toolbox.last - self.toolbox.first + 1;
            ui.label(RichText::new(format!("{count} selected   ·   Each changed preset is backed up before its volume is updated.")).color(MUTED));
            if self.connected() {
                egui::ScrollArea::vertical().id_salt("level_presets").max_height(154.0).show(ui, |ui| {
                    for slot in self.toolbox.first..=self.toolbox.last {
                        ui.horizontal(|ui| {
                            ui.monospace(slot_label(slot));
                            ui.label(str_at(&self.state["presets"][usize::from(slot - 1)], "name"));
                        });
                    }
                });
            }
        }
        group_title(ui, "Measurement");
        ui.label(if self.connected() { "In Global, set USB audio to Re-amp before starting." }
            else { "Connect the pedal, open Global and set USB audio to Re-amp." });
        if ui.add_enabled(idle && self.writable() && !di.is_null() && valid, primary("Start level match…")).clicked() {
            let args = json!({"first": self.toolbox.first, "last": self.toolbox.last, "confirm": true});
            let question = format!("Measure and update presets {} through {}? Each changed preset is backed up first.",
                slot_label(self.toolbox.first), slot_label(self.toolbox.last));
            self.confirm = Some(("levels", args, question));
        }
        self.job_result(ui, "levels");
    }

    fn backups(&mut self, ui: &mut egui::Ui) {
        section_title(ui, "Backups", "Back up the pedal or restore a saved copy.");
        let idle = !self.busy();
        ui.horizontal(|ui| {
            if ui.add_enabled(idle && self.connected(), primary("Back up entire pedal")).clicked() {
                self.send("backup", Value::Null);
            }
            if ui.add_enabled(idle, egui::Button::new("Import full backup…")).clicked() {
                if let Some(path) = rfd::FileDialog::new()
                    .set_title("Select a full backup ZIP or its manifest.json")
                    .add_filter("Tank Pro backup", &["zip", "json"]).pick_file() {
                    self.toolbox.backup_result.clear();
                    self.send("import_backup", json!({"path": path}));
                }
            }
            if ui.add_enabled(idle, egui::Button::new("Refresh list")).clicked() {
                self.send("backups", Value::Null);
            }
        });
        ui.label(RichText::new("Import a ZIP or manifest.json locally. Full restore requires firmware 40 and makes a safety backup before writing.").color(MUTED));
        self.job_result(ui, "backup");
        self.job_result(ui, "restore_full");
        group_title(ui, "Saved backups");
        if self.toolbox.backups.is_empty() && idle {
            ui.label(RichText::new("No backups listed. Create one from the pedal or import an existing backup.").color(MUTED));
        }
        for backup in self.toolbox.backups.clone() {
            ui.separator();
            ui.horizontal_wrapped(|ui| {
                let name = str_at(&backup, "name");
                ui.label(RichText::new(str_at(&backup, "created")).strong());
                let presets = rows(&backup["presets"]).len();
                let amps = rows(&backup["amps"]).len();
                ui.label(RichText::new(format!("{presets} presets · {amps} amp slots")).color(MUTED));
                if backup["kind"] == "full" {
                    ui.label(RichText::new(format!("{} DS · {} cabs · settings · {name}", backup["ds_count"], backup["cab_count"])).color(MUTED));
                }
                if backup["kind"] == "full" && ui.add_enabled(idle, egui::Button::new("Verify files")).clicked() {
                    self.toolbox.backup_result.clear();
                    self.send("verify", json!({"backup": name}));
                }
                if backup["kind"] == "full" && ui.add_enabled(idle && self.writable() && !self.dirty
                    && self.state["device"]["firmware"] == 40, egui::Button::new("Restore entire pedal…"))
                    .on_disabled_hover_text("Connect a writable firmware 40 pedal and save or discard pending edits first.")
                    .clicked() {
                    self.toolbox.backup_result.clear();
                    self.confirm = Some(("restore_full", json!({"backup": name}),
                        format!("Restore {name} to the connected Tank Pro?\n\nThis replaces 120 presets, 90 amps, 30 DS models, 90 cabs and global settings. A full safety backup will be made first.\n\nKeep USB and power connected and leave the pedal controls untouched. An interruption can leave a partial restore.")));
                }
                if ui.add_enabled(idle && self.writable() && presets > 0, egui::Button::new("Restore presets…")).clicked() {
                    self.toolbox.backup_result.clear();
                    self.confirm = Some(("restore", json!({"backup": name}),
                        format!("Replace {presets} preset slots with the copies from this backup?")));
                }
            });
        }
        for line in &self.toolbox.backup_result {
            ui.label(line);
        }
    }

    fn job_result(&self, ui: &mut egui::Ui, kind: &str) {
        let job = &self.state["job"];
        if job["kind"] != kind {
            return;
        }
        if job["state"] == "failed" {
            ui.label(RichText::new(str_at(job, "error")).color(ACCENT));
            for entry in rows(&job["completed"]) {
                if let Some(text) = entry.as_str() {
                    ui.label(text);
                }
            }
        } else if job["state"] == "done" {
            ui.add_space(12.0);
            let title = if kind == "restore_full" { "Full restore verified" } else { "Finished" };
            ui.label(RichText::new(title).strong().color(ACTIVE));
            if let Some(target) = job["target"].as_f64() {
                ui.label(format!("Target loudness {target:.1} LUFS"));
            }
            for row in rows(&job["rows"]) {
                let verified = row["verified"].as_f64().map(|x| format!("{x:.1} LUFS")).unwrap_or_else(|| "—".into());
                ui.label(format!("{}  {}   {} → {}   {}   {}", str_at(row, "label"), str_at(row, "name"),
                    row["old_vol"], row["new_vol"], verified, str_at(row, "status")));
            }
            for mismatch in rows(&job["mismatches"]) {
                if let Some(text) = mismatch.as_str() {
                    ui.label(RichText::new(text).color(ACCENT));
                }
            }
        }
        if let Some(backup) = job["backup"].as_str() {
            let label = if kind == "restore_full" { "Safety backup" } else { "Backup" };
            ui.label(RichText::new(format!("{label} {backup}")).color(MUTED));
        }
    }
}

fn preset_pick(ui: &mut egui::Ui, slot: &mut u16) -> bool {
    let old = *slot;
    egui::ComboBox::from_id_salt(ui.next_auto_id()).width(100.0)
        .selected_text(slot_label(old)).show_ui(ui, |ui| {
            for n in 1..=PRESETS {
                ui.selectable_value(slot, n, slot_label(n));
            }
        });
    *slot != old
}
