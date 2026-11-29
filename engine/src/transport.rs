use crate::engine::{Command, EngineHandle};
use crate::graph::DeviceId;
use crate::seq_ui::GRID_OPTIONS;
use crate::song::Song;
use crate::theme;
use egui::{Color32, RichText, Ui};

pub struct Transport {
    /// Audio engine handle. `None` if the audio device failed to open; the
    /// transport then falls back to a UI-thread clock so the app stays usable.
    engine: Option<EngineHandle>,
    pub playing: bool,
    pub record_armed: bool,
    pub tempo_bpm: f64,
    pub time_sig: (u32, u32),
    /// Song position in quarter-note beats (mirrored from the engine).
    pub position_beats: f64,
    pub loop_enabled: bool,
    pub loop_start_beats: f64,
    pub loop_end_beats: f64,
    pub click_enabled: bool,
}

impl Transport {
    pub fn new(engine: Option<EngineHandle>) -> Self {
        Self {
            engine,
            playing: false,
            record_armed: false,
            tempo_bpm: 120.0,
            time_sig: (4, 4),
            position_beats: 0.0,
            loop_enabled: true,
            loop_start_beats: 0.0,
            loop_end_beats: 32.0,
            click_enabled: true,
        }
    }

    pub fn has_engine(&self) -> bool {
        self.engine.is_some()
    }

    /// Engine access for other UI areas (rack params, graph pushes).
    pub fn engine_mut(&mut self) -> Option<&mut EngineHandle> {
        self.engine.as_mut()
    }

    /// Mirror engine state into the UI model. Call once per frame.
    pub fn sync_from_engine(&mut self) {
        if let Some(engine) = &self.engine {
            self.playing = engine.is_playing();
            self.position_beats = engine.position_beats();
        }
    }

    pub fn play_stop(&mut self) {
        if let Some(engine) = &mut self.engine {
            engine.send(if engine.is_playing() {
                Command::Stop
            } else {
                Command::Play
            });
        } else {
            self.playing = !self.playing;
        }
    }

    pub fn stop(&mut self) {
        if self.playing {
            if let Some(engine) = &mut self.engine {
                engine.send(Command::Stop);
            } else {
                self.playing = false;
            }
        } else {
            // Second stop returns to song start, like Reason.
            self.seek(0.0);
        }
    }

    pub fn seek(&mut self, beats: f64) {
        let beats = beats.max(0.0);
        self.position_beats = beats;
        if let Some(engine) = &mut self.engine {
            engine.send(Command::SetPosition(beats));
        }
    }

    pub fn toggle_loop(&mut self) {
        self.loop_enabled = !self.loop_enabled;
        self.push_loop();
    }

    /// Push the current loop enabled/start/end to the engine. `pub(crate)`
    /// so `seq_ui.rs` can call it after a live drag of the loop region.
    pub(crate) fn push_loop(&mut self) {
        if let Some(engine) = &mut self.engine {
            engine.send(Command::SetLoop {
                enabled: self.loop_enabled,
                start: self.loop_start_beats,
                end: self.loop_end_beats,
            });
        }
    }

    /// Restore transport settings from a loaded project and sync the engine.
    #[allow(clippy::too_many_arguments)]
    pub fn apply_loaded(
        &mut self,
        tempo: f64,
        loop_enabled: bool,
        loop_start: f64,
        loop_end: f64,
        click: bool,
        time_sig: (u32, u32),
    ) {
        self.tempo_bpm = tempo;
        self.loop_enabled = loop_enabled;
        self.loop_start_beats = loop_start;
        self.loop_end_beats = loop_end;
        self.click_enabled = click;
        self.time_sig = time_sig;
        self.playing = false;
        self.position_beats = 0.0;
        self.record_armed = false;
        if let Some(engine) = &mut self.engine {
            engine.send(Command::Stop);
            engine.send(Command::SetTempo(tempo));
            engine.send(Command::SetLoop {
                enabled: loop_enabled,
                start: loop_start,
                end: loop_end,
            });
            engine.send(Command::SetClick(click));
            engine.send(Command::SetPosition(0.0));
        }
        self.push_time_sig();
    }

    /// Fallback UI-thread clock, used only when the audio engine is absent.
    pub fn advance_fallback(&mut self, dt_seconds: f64) {
        if !self.playing || self.engine.is_some() {
            return;
        }
        self.position_beats += dt_seconds * self.tempo_bpm / 60.0;
        if self.loop_enabled && self.position_beats >= self.loop_end_beats {
            let len = (self.loop_end_beats - self.loop_start_beats).max(0.001);
            self.position_beats =
                self.loop_start_beats + (self.position_beats - self.loop_start_beats) % len;
        }
    }

    /// Bar length in quarter-note beats for the current time signature.
    pub fn bar_beats(&self) -> f64 {
        self.time_sig.0 as f64 * 4.0 / self.time_sig.1 as f64
    }

    /// bar.beat.sixteenth from a beat position, 1-based like Reason.
    /// "beat" counts the signature's beat unit (an eighth in 6/8).
    fn format_pos(&self, beats: f64) -> String {
        let unit = 4.0 / self.time_sig.1 as f64;
        let beats_per_bar = self.bar_beats();
        let bar = (beats / beats_per_bar).floor();
        let in_bar = beats - bar * beats_per_bar;
        let beat = (in_bar / unit).floor();
        let in_beat = in_bar - beat * unit;
        let sixteenth = (in_beat * 4.0).floor();
        format!(
            "{}.{}.{}",
            bar as u64 + 1,
            beat as u64 + 1,
            sixteenth as u64 + 1
        )
    }

    fn push_time_sig(&mut self) {
        if let Some(engine) = &mut self.engine {
            engine.send(Command::SetTimeSig {
                num: self.time_sig.0,
                denom: self.time_sig.1,
            });
        }
    }

    pub fn ui(&mut self, ui: &mut Ui, song: &mut Song, selected: Option<DeviceId>) {
        ui.horizontal_centered(|ui| {
            ui.add_space(8.0);

            // -- Transport buttons --
            let btn = |label: &str, active: bool, color: Color32| {
                let text = RichText::new(label).size(20.0).color(if active {
                    color
                } else {
                    theme::TEXT_DIM
                });
                egui::Button::new(text).min_size(egui::vec2(44.0, 34.0))
            };

            if ui.add(btn("⏮", false, theme::TEXT)).on_hover_text("To start").clicked() {
                self.seek(0.0);
            }
            if ui.add(btn("◀", false, theme::TEXT)).on_hover_text("Rewind").clicked() {
                self.seek(self.position_beats - 4.0);
            }
            if ui.add(btn("▶▶", false, theme::TEXT)).on_hover_text("Fast forward").clicked() {
                self.seek(self.position_beats + 4.0);
            }
            if ui
                .add(btn("⏹", false, theme::TEXT))
                .on_hover_text("Stop (twice: to start)")
                .clicked()
            {
                self.stop();
            }
            if ui
                .add(btn("▶", self.playing, theme::PLAY_GREEN))
                .on_hover_text("Play (Space)")
                .clicked()
            {
                self.play_stop();
            }
            if ui
                .add(btn("⏺", self.record_armed, theme::REC_RED))
                .on_hover_text("Record")
                .clicked()
            {
                self.record_armed = !self.record_armed;
            }

            ui.add_space(16.0);
            ui.separator();
            ui.add_space(16.0);

            // -- Position LCD --
            lcd(ui, "POS", &self.format_pos(self.position_beats), 92.0);

            ui.add_space(12.0);

            // -- Tempo --
            ui.vertical(|ui| {
                ui.label(RichText::new("TEMPO").size(9.0).color(theme::TEXT_DIM));
                let response = ui.add(
                    egui::DragValue::new(&mut self.tempo_bpm)
                        .range(20.0..=999.0)
                        .speed(0.25)
                        .fixed_decimals(1)
                        .suffix(" BPM"),
                );
                if response.changed()
                    && let Some(engine) = &mut self.engine
                {
                    engine.send(Command::SetTempo(self.tempo_bpm));
                }
            });

            ui.add_space(12.0);

            // -- Time signature --
            ui.vertical(|ui| {
                ui.label(RichText::new("SIG").size(9.0).color(theme::TEXT_DIM));
                ui.horizontal(|ui| {
                    let mut num = self.time_sig.0;
                    if ui
                        .add(egui::DragValue::new(&mut num).range(1..=16).speed(0.1))
                        .on_hover_text("Beats per bar (drag)")
                        .changed()
                    {
                        self.time_sig.0 = num;
                        self.push_time_sig();
                    }
                    ui.label(RichText::new("/").color(theme::TEXT_DIM));
                    if ui
                        .button(RichText::new(format!("{}", self.time_sig.1)).monospace())
                        .on_hover_text("Beat unit (click cycles 2/4/8/16)")
                        .clicked()
                    {
                        self.time_sig.1 = match self.time_sig.1 {
                            2 => 4,
                            4 => 8,
                            8 => 16,
                            _ => 2,
                        };
                        self.push_time_sig();
                    }
                });
            });

            ui.add_space(16.0);
            ui.separator();
            ui.add_space(16.0);

            // -- Loop --
            let loop_text = RichText::new("LOOP").size(13.0).color(if self.loop_enabled {
                theme::ACCENT
            } else {
                theme::TEXT_DIM
            });
            if ui
                .add(egui::Button::new(loop_text).min_size(egui::vec2(52.0, 34.0)))
                .on_hover_text("Loop on/off (L)")
                .clicked()
            {
                self.toggle_loop();
            }
            lcd(ui, "L", &self.format_pos(self.loop_start_beats), 72.0);
            lcd(ui, "R", &self.format_pos(self.loop_end_beats), 72.0);

            ui.add_space(12.0);

            // -- Click --
            let click_text = RichText::new("CLICK").size(13.0).color(if self.click_enabled {
                theme::ACCENT
            } else {
                theme::TEXT_DIM
            });
            if ui
                .add(egui::Button::new(click_text).min_size(egui::vec2(56.0, 34.0)))
                .on_hover_text("Metronome click on/off")
                .clicked()
            {
                self.click_enabled = !self.click_enabled;
                if let Some(engine) = &mut self.engine {
                    engine.send(Command::SetClick(self.click_enabled));
                }
            }

            ui.add_space(12.0);

            // -- Snap: grid division for the selected track's clips/notes,
            // same options as the piano roll's GRID (kept in sync). --
            ui.vertical(|ui| {
                ui.label(RichText::new("SNAP").size(9.0).color(theme::TEXT_DIM));
                let track = selected.and_then(|id| song.track_mut(id));
                let enabled = track.is_some();
                let mut grid = track.map(|t| crate::seq_ui::grid_index(t.snap)).unwrap_or(3);
                ui.add_enabled_ui(enabled, |ui| {
                    egui::ComboBox::from_id_salt("transport_snap")
                        .selected_text(GRID_OPTIONS[grid].0)
                        .width(64.0)
                        .show_ui(ui, |ui| {
                            for (i, (label, _)) in GRID_OPTIONS.iter().enumerate() {
                                ui.selectable_value(&mut grid, i, *label);
                            }
                        });
                });
                if enabled && let Some(track) = selected.and_then(|id| song.track_mut(id)) {
                    track.snap = GRID_OPTIONS[grid].1;
                }
            })
            .response
            .on_hover_text("Grid/snap for the selected track (up to 1/64T) - shared with the piano roll's GRID");

            // -- Right side: app name + audio status --
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.add_space(10.0);
                ui.label(RichText::new("PENGO").size(11.0).color(theme::TEXT_DIM));
                if !self.has_engine() {
                    ui.label(RichText::new("NO AUDIO").size(11.0).color(theme::REC_RED))
                        .on_hover_text("Audio device failed to open - see console. Running on UI clock.");
                }
            });
        });
    }
}

/// Small labelled LCD-style readout.
fn lcd(ui: &mut Ui, label: &str, value: &str, width: f32) {
    ui.vertical(|ui| {
        ui.label(RichText::new(label).size(9.0).color(theme::TEXT_DIM));
        egui::Frame::new()
            .fill(theme::LCD_BG)
            .corner_radius(3.0)
            .inner_margin(egui::Margin::symmetric(6, 3))
            .show(ui, |ui| {
                ui.set_min_width(width);
                ui.label(RichText::new(value).monospace().size(14.0).color(theme::LCD_TEXT));
            });
    });
}
