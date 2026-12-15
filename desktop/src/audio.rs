use super::*;

const STEMS: [&str; 6] = ["Vocals", "Drums", "Bass", "Guitar", "Piano", "Other"];

pub struct AudioPage {
    song: Option<PathBuf>,
    result: String,
    gain: [f32; 6],
    muted: [bool; 6],
    solo: Option<usize>,
    start: f32,
    mix_pending: bool,
}

impl Default for AudioPage {
    fn default() -> Self {
        Self {
            song: None, result: String::new(), gain: [1.0; 6], muted: [false; 6],
            solo: None, start: 0.0, mix_pending: false,
        }
    }
}

impl AudioPage {
    fn levels(&self) -> [f32; 6] {
        std::array::from_fn(|i| {
            if self.muted[i] || self.solo.is_some_and(|solo| solo != i) { 0.0 } else { self.gain[i] }
        })
    }
}

impl App {
    pub(super) fn audio_screen(&mut self, ui: &mut egui::Ui) {
        section_title(ui, "Audio tools", "Separate a song into six tracks, adjust the mix and export a backing track.");
        let status = self.state["audio"].clone();
        let job = self.state["job"].clone();
        let job_type = str_at(&job, "kind");
        let audio_job = job_type.starts_with("audio_");
        let running = audio_job && job["state"] == "running";
        let playing = running && job_type == "audio_play";
        let idle = !self.busy();
        let ready = status["ready"].as_bool() == Some(true);

        group_title(ui, "Source recording");
        let source = self.audio.song.as_ref().map(|path| path.file_name().unwrap_or(path.as_os_str()).to_string_lossy());
        if file_row(ui, idle, "Choose media…", source.as_deref().unwrap_or("Select audio or video, including WAV, MP3, FLAC, MP4 or MOV")) {
            self.audio.song = rfd::FileDialog::new()
                .add_filter("Audio or video", &["wav", "mp3", "flac", "m4a", "aac", "ogg", "aiff", "opus", "mp4", "mov"])
                .pick_file().or_else(|| self.audio.song.clone());
        }
        group_title(ui, "Track separation");
        ui.label(RichText::new("Vocals    /    Drums    /    Bass    /    Guitar    /    Piano    /    Other").color(MUTED));
        if !ready {
            ui.label("The first setup downloads a separate audio engine. Splitting runs on this computer.");
            if ui.add_enabled(idle, egui::Button::new("Set up audio separator…")).clicked() {
                self.confirm = Some(("audio_setup", Value::Null,
                    "Download and install the audio engine for Pedal Workbench?".into()));
            }
        }

        ui.horizontal_wrapped(|ui| {
            if ui.add_enabled(idle && ready && self.audio.song.is_some(), egui::Button::new("Split into six tracks…")).clicked() {
                if let (Some(song), Some(folder)) = (&self.audio.song, rfd::FileDialog::new()
                    .set_title("Choose a folder for the separated tracks").pick_folder()) {
                    self.send("audio_split", json!({"song": song, "folder": folder}));
                }
            }
            if running && ui.add_enabled(!self.pending, egui::Button::new(if playing { "Stop playback" } else { "Cancel operation" })).clicked() {
                self.send("audio_stop", Value::Null);
            }
        });

        if audio_job {
            match job["state"].as_str() {
                Some("failed") => { ui.label(RichText::new(str_at(&job, "error")).color(ACCENT)); }
                Some("cancelled") if job_type != "audio_play" => { ui.label(RichText::new("Audio operation cancelled.").color(MUTED)); }
                Some("done") if job_type == "audio_export" => { ui.label(RichText::new("Mix exported.").color(ACTIVE)); }
                _ => {}
            }
        }

        group_title(ui, "Mixer");
        ui.horizontal_wrapped(|ui| {
            if ui.add_enabled(idle, egui::Button::new("Open separated tracks…")).clicked() {
                if let Some(folder) = rfd::FileDialog::new().set_title("Open a folder containing six WAV tracks").pick_folder() {
                    self.send("audio_open", json!({"folder": folder}));
                }
            }
            if status["folder"].is_null() {
                ui.label(RichText::new("Open an existing folder of six WAV tracks or split a recording above.").color(MUTED));
            }
        });
        let Some(folder) = status["folder"].as_str() else { return };
        let duration = status["seconds"].as_f64().unwrap_or_default().max(0.0) as f32;
        if folder != self.audio.result {
            self.audio.result = folder.to_owned();
            self.audio.start = 0.0;
            self.audio.gain = [1.0; 6];
            self.audio.muted = [false; 6];
            self.audio.solo = None;
            self.audio.mix_pending = false;
        }

        ui.spacing_mut().slider_width = (ui.available_width() - 380.0).clamp(150.0, 550.0);
        ui.heading(str_at(&status, "title"));
        ui.label(RichText::new(folder).color(MUTED));
        if playing {
            let seconds = job["seconds"].as_f64().unwrap_or_default() as f32;
            self.audio.start = seconds.min(duration);
            ui.label(format!("{} / {}", audio_time(seconds), audio_time(duration)));
        } else {
            if self.audio.start >= duration {
                self.audio.start = 0.0;
            }
            ui.add_enabled(idle, egui::Slider::new(&mut self.audio.start, 0.0..=duration).text("Start at")
                .custom_formatter(|seconds, _| audio_time(seconds as f32)));
        }

        ui.add_enabled_ui(idle || playing, |ui| {
            egui::Grid::new("stem_levels").striped(true).min_col_width(86.0).spacing([16.0, 9.0])
                .show(ui, |ui| {
                    ui.strong("Track");
                    ui.strong("Level");
                    ui.strong("Mute");
                    ui.strong("Solo");
                    ui.end_row();
                    for (i, name) in STEMS.iter().enumerate() {
                        ui.label(*name);
                        self.audio.mix_pending |= ui.add(egui::Slider::new(&mut self.audio.gain[i], 0.0..=1.0)
                            .custom_formatter(|gain, _| format!("{:.0}%", 100.0 * gain))).changed();
                        let muted = ui.checkbox(&mut self.audio.muted[i], "");
                        muted.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Checkbox,
                            muted.enabled(), self.audio.muted[i], format!("Mute {name}")));
                        self.audio.mix_pending |= muted.changed();
                        let solo = ui.selectable_label(self.audio.solo == Some(i), "Solo");
                        if solo.clicked() {
                            self.audio.solo = if self.audio.solo == Some(i) { None } else { Some(i) };
                            self.audio.mix_pending = true;
                        }
                        ui.end_row();
                    }
                });
        });
        if playing && self.audio.mix_pending && !self.pending {
            self.audio.mix_pending = false;
            self.send("audio_mix", json!({"gains": self.audio.levels()}));
        }

        ui.horizontal_wrapped(|ui| {
            if ui.add_enabled(idle, primary("Play mix")).clicked() {
                self.audio.mix_pending = false;
                self.send("audio_play", json!({"gains": self.audio.levels(), "start": self.audio.start}));
            }
            if ui.add_enabled(idle, egui::Button::new("Export mix as WAV…")).clicked() {
                if let Some(path) = rfd::FileDialog::new().add_filter("Wave audio", &["wav"])
                    .set_file_name("stem-mix.wav").save_file() {
                    self.send("audio_export", json!({"path": path, "gains": self.audio.levels()}));
                }
            }
        });
    }

    pub(super) fn online_screen(&mut self, ui: &mut egui::Ui) {
        section_title(ui, "Online sources", "Browse in your browser, then load downloaded NAM captures in Import.");
        for (site, url, description) in [
            ("TONE3000", "https://www.tone3000.com/", "Search for amp captures and download compatible NAM files."),
            ("M-VAVE community", "https://community.m-vave.com/", "Explore shared tones and discussions with other players."),
        ] {
            group_title(ui, site);
            ui.horizontal_wrapped(|ui| {
                if ui.button(format!("Open {site} ↗")).clicked() {
                    ui.ctx().open_url(egui::OpenUrl::new_tab(url));
                }
                ui.label(RichText::new(description).color(MUTED));
            });
        }
    }
}

fn audio_time(seconds: f32) -> String {
    let seconds = seconds.max(0.0) as u32;
    format!("{}:{:02}", seconds / 60, seconds % 60)
}
