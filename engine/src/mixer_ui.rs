use crate::devices;
use crate::engine::{Command, EngineHandle};
use crate::graph::{HARDWARE_ID, InPort, MIXER_CHANNELS, Rack};
use crate::theme;
use crate::widgets;
use egui::{Color32, RichText, Ui, vec2};

// Main Mixer (F5): one console strip per Hardware Interface channel pair,
// fixed Master Section on the right. Strip processing runs in the engine
// (see ChannelStrip in engine.rs); this is the control surface.

const FADER_H: f32 = 150.0;
/// Tall enough to cover every strip's contents; used to size the groove
/// divider between strips (see widgets::divider_v).
const STRIP_H: f32 = 250.0;

pub struct MixerState {
    pub levels: [f32; MIXER_CHANNELS],
    pub pans: [f32; MIXER_CHANNELS],
    pub mutes: [bool; MIXER_CHANNELS],
    pub solos: [bool; MIXER_CHANNELS],
    pub master: f32,
    /// UI meter values with fall ballistics.
    meters: [f32; MIXER_CHANNELS],
    master_meters: [f32; 2],
}

impl Default for MixerState {
    fn default() -> Self {
        Self {
            levels: [0.8; MIXER_CHANNELS],
            pans: [0.0; MIXER_CHANNELS],
            mutes: [false; MIXER_CHANNELS],
            solos: [false; MIXER_CHANNELS],
            master: 0.8,
            meters: [0.0; MIXER_CHANNELS],
            master_meters: [0.0; 2],
        }
    }
}

impl MixerState {
    /// Push every strip setting to the engine (after loading a project).
    pub fn push_all(&self, engine: &mut EngineHandle) {
        for c in 0..MIXER_CHANNELS {
            engine.send(Command::SetMixer { channel: c, param: 0, value: self.levels[c] });
            engine.send(Command::SetMixer { channel: c, param: 1, value: self.pans[c] });
            engine.send(Command::SetMixer {
                channel: c,
                param: 2,
                value: if self.mutes[c] { 1.0 } else { 0.0 },
            });
            engine.send(Command::SetMixer {
                channel: c,
                param: 3,
                value: if self.solos[c] { 1.0 } else { 0.0 },
            });
        }
        engine.send(Command::SetMixer {
            channel: MIXER_CHANNELS,
            param: 0,
            value: self.master,
        });
    }

    pub fn ui(&mut self, rack: &Rack, engine: Option<&mut EngineHandle>, ui: &mut Ui) {
        // Meter ballistics: jump up, fall smoothly.
        if let Some(engine) = &engine {
            for c in 0..MIXER_CHANNELS {
                self.meters[c] = engine.channel_peak(c).max(self.meters[c] * 0.92);
            }
            for side in 0..2 {
                self.master_meters[side] =
                    engine.master_peak(side).max(self.master_meters[side] * 0.92);
            }
        }
        let mut send: Vec<Command> = Vec::new();

        egui::ScrollArea::horizontal()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.horizontal_top(|ui| {
                    ui.add_space(6.0);
                    for c in 0..MIXER_CHANNELS {
                        self.strip(c, rack, &mut send, ui);
                        widgets::divider_v(ui, STRIP_H);
                    }
                    self.master_strip(&mut send, ui);
                });
            });

        if let Some(engine) = engine {
            for cmd in send {
                engine.send(cmd);
            }
        }
    }

    /// Name + kind of the device feeding this channel, if any. The kind
    /// drives the strip's accent colour so it visually matches its device
    /// in the Rack - the fastest way to find "which fader is my synth" at
    /// a glance across 8+ identical-looking strips.
    fn source(rack: &Rack, channel: usize) -> Option<(String, devices::DeviceKind)> {
        let to = InPort {
            device: HARDWARE_ID,
            port: channel * 2,
        };
        let conn = rack.connections.iter().find(|c| c.to == to)?;
        let device = rack.device(conn.from.device)?;
        Some((
            match &device.custom_name {
                Some(_) => device.display_name().to_string(),
                None => format!("{} {}", devices::name(device.kind), device.id),
            },
            device.kind,
        ))
    }

    fn strip(&mut self, c: usize, rack: &Rack, send: &mut Vec<Command>, ui: &mut Ui) {
        let source = Self::source(rack, c);
        // Border tints to the feeding device's own faceplate colour (the
        // same association the Rack uses), so a strip is identifiable
        // without reading its small text label. Unconnected strips get a
        // plain edge - nothing to match yet.
        let accent = source
            .as_ref()
            .map(|(_, kind)| devices::panel_color(*kind))
            .unwrap_or(theme::PANEL_EDGE);
        egui::Frame::new()
            .fill(theme::PANEL_BG)
            .corner_radius(3.0)
            .inner_margin(6)
            .stroke(egui::Stroke::new(1.5, accent))
            .show(ui, |ui| {
                ui.set_width(86.0);
                ui.vertical_centered(|ui| {
                    let connected = source.is_some();
                    let name = source.map(|(name, _)| name);
                    ui.label(
                        RichText::new(format!("CH {}", c + 1))
                            .size(11.0)
                            .strong()
                            .color(if connected { theme::TEXT } else { theme::TEXT_DIM }),
                    );
                    ui.label(
                        RichText::new(name.unwrap_or_else(|| "-".into()))
                            .size(9.0)
                            .color(if connected { theme::TEXT } else { theme::TEXT_DIM }),
                    );
                    ui.add_space(2.0);

                    if widgets::knob_small(ui, &mut self.pans[c], -1.0..=1.0, 0.0, "PAN")
                        .changed()
                    {
                        send.push(Command::SetMixer {
                            channel: c,
                            param: 1,
                            value: self.pans[c],
                        });
                    }

                    ui.horizontal(|ui| {
                        ui.add_space(8.0);
                        if widgets::fader(ui, &mut self.levels[c], FADER_H).changed() {
                            send.push(Command::SetMixer {
                                channel: c,
                                param: 0,
                                value: self.levels[c],
                            });
                        }
                        widgets::led_meter(ui, self.meters[c], FADER_H);
                    });

                    ui.horizontal(|ui| {
                        ui.add_space(4.0);
                        // Active state fills the whole button (an LED-lit
                        // hardware button), not just a text-colour change -
                        // clearer at a glance than dim-vs-bright text alone.
                        let mute = ui.add(
                            egui::Button::new(RichText::new("M").size(10.0).color(if self.mutes[c] {
                                Color32::BLACK
                            } else {
                                theme::TEXT_DIM
                            }))
                            .fill(if self.mutes[c] {
                                theme::REC_RED
                            } else {
                                theme::PANEL_BG
                            })
                            .min_size(vec2(28.0, 20.0)),
                        );
                        if mute.clicked() {
                            self.mutes[c] = !self.mutes[c];
                            send.push(Command::SetMixer {
                                channel: c,
                                param: 2,
                                value: if self.mutes[c] { 1.0 } else { 0.0 },
                            });
                        }
                        let solo = ui.add(
                            egui::Button::new(RichText::new("S").size(10.0).color(if self.solos[c] {
                                Color32::BLACK
                            } else {
                                theme::TEXT_DIM
                            }))
                            .fill(if self.solos[c] {
                                theme::ACCENT
                            } else {
                                theme::PANEL_BG
                            })
                            .min_size(vec2(28.0, 20.0)),
                        );
                        if solo.clicked() {
                            self.solos[c] = !self.solos[c];
                            send.push(Command::SetMixer {
                                channel: c,
                                param: 3,
                                value: if self.solos[c] { 1.0 } else { 0.0 },
                            });
                        }
                    });
                });
            });
        ui.add_space(2.0);
    }

    fn master_strip(&mut self, send: &mut Vec<Command>, ui: &mut Ui) {
        egui::Frame::new()
            .fill(theme::PANEL_BG.linear_multiply(1.3))
            .corner_radius(3.0)
            .inner_margin(6)
            .show(ui, |ui| {
                ui.set_width(96.0);
                ui.vertical_centered(|ui| {
                    ui.label(RichText::new("MASTER").size(10.0).color(theme::ACCENT));
                    ui.add_space(28.0);
                    ui.horizontal(|ui| {
                        ui.add_space(8.0);
                        if widgets::fader(ui, &mut self.master, FADER_H).changed() {
                            send.push(Command::SetMixer {
                                channel: MIXER_CHANNELS,
                                param: 0,
                                value: self.master,
                            });
                        }
                        widgets::led_meter(ui, self.master_meters[0], FADER_H);
                        widgets::led_meter(ui, self.master_meters[1], FADER_H);
                    });
                    ui.label(RichText::new("L  R").size(8.0).color(theme::TEXT_DIM));
                });
            });
    }
}
