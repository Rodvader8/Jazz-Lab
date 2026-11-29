use super::{PortKind, PortSpec, cv_to_note};
use crate::graph::{DeviceDsp, DeviceId, MAX_BLOCK, ProcessCtx};
use crate::plugin_host::{self, ParamInfo};
use crate::widgets;
use egui::{RichText, Ui};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use vst3_host::{AudioBuffers, MidiChannel, Plugin};

// Plugin Host: runs a VST3 instrument as a rack device with a generic
// parameter panel, plus an EDITOR button that opens the plugin's own GUI
// in a floating window (editor.rs). Notes come from the QWERTY keyboard /
// piano roll like any instrument; audio goes to the mixer like any device.
//
// Params: dynamic - one normalized 0..1 value per plugin parameter, in the
// plugin's parameter order (see plugin_host::param_info). Sample slot 0
// holds the .vst3 path (reusing sample-slot persistence).
//
// The DSP shares its instance with the UI (`Arc<Mutex<Plugin>>` from
// plugin_host's registry) so the editor can attach to the live plugin. The
// audio thread only ever `try_lock`s: if the UI holds the lock (opening or
// closing an editor can take a while), the block renders silent and a
// set_param/note event that lands in that window is dropped rather than
// stalling the audio thread.
//
// Rear panel: SEQ CV + SEQ GATE (see synth.rs's header comment) - forwards
// to the plugin exactly like a keyboard/sequencer note would.

pub const INPUTS: [PortSpec; 2] = [
    PortSpec { name: "SEQ CV", kind: PortKind::Cv },
    PortSpec { name: "SEQ GATE", kind: PortKind::Cv },
];

pub fn default_params() -> Vec<f32> {
    Vec::new()
}

/// The panel shows at most this many knobs; deep synths expose hundreds of
/// params and the plugin's own preset defaults cover the rest.
const MAX_KNOBS: usize = 64;

pub fn front_ui(
    id: DeviceId,
    custom_label: Option<&str>,
    params: &mut [f32],
    samples: &mut [Option<PathBuf>],
    ui: &mut Ui,
    changes: &mut Vec<(usize, f32)>,
) -> bool {
    let mut plugin_changed = false;
    ui.vertical(|ui| {
        ui.add_space(2.0);
        ui.horizontal(|ui| {
            let current = samples[0]
                .as_ref()
                .and_then(|p| p.file_stem())
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| "select plugin...".into());
            let display_name = current.clone();
            egui::ComboBox::from_id_salt("vst3_picker")
                .selected_text(RichText::new(current).size(10.0))
                .width(220.0)
                .show_ui(ui, |ui| {
                    for choice in plugin_host::discovered() {
                        let label = format!(
                            "{}{} - {}",
                            if choice.is_instrument { "" } else { "[fx] " },
                            choice.name,
                            choice.vendor
                        );
                        if ui
                            .selectable_label(samples[0].as_deref() == Some(&choice.path), label)
                            .clicked()
                        {
                            samples[0] = Some(choice.path.clone());
                            plugin_changed = true;
                        }
                    }
                    if plugin_host::discovered().is_empty() {
                        ui.label(
                            RichText::new("no .vst3 found in ~/.vst3 or /usr/lib/vst3")
                                .size(9.0)
                                .color(crate::theme::TEXT_DIM),
                        );
                    }
                });
            if let Some(path) = samples[0].clone() {
                if plugin_host::has_editor(&path) {
                    let mut open = crate::editor::is_open(id);
                    if widgets::toggle_button(ui, &mut open, "EDITOR")
                        .on_hover_text("Open the plugin's own interface in its own window")
                        .clicked()
                    {
                        // Several Plugin Hosts can run the same plugin -
                        // title each window by the device's custom name
                        // (Rename Device...), or its id as a tiebreak.
                        let title = match custom_label {
                            Some(label) => format!("{display_name} \u{00b7} {label}"),
                            None => format!("{display_name} #{id}"),
                        };
                        crate::editor::toggle(id, &title, &path);
                    }
                }
                if ui
                    .button(RichText::new("EJECT").size(9.0))
                    .on_hover_text("Unload the plugin")
                    .clicked()
                {
                    samples[0] = None;
                    plugin_changed = true;
                }
            }
        });

        // Generic knob panel from the plugin's parameter metadata.
        let info = samples[0].as_ref().and_then(|p| plugin_host::param_info(p));
        match info {
            Some(info) if !info.is_empty() => {
                egui::ScrollArea::vertical()
                    .id_salt("vst3_params")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            let count = info.len().min(params.len()).min(MAX_KNOBS);
                            for i in 0..count {
                                let ParamInfo { name, default, .. } = &info[i];
                                let label: String = name.chars().take(8).collect();
                                let response = widgets::knob_small(
                                    ui,
                                    &mut params[i],
                                    0.0..=1.0,
                                    *default,
                                    &label,
                                );
                                if response.changed() {
                                    changes.push((i, params[i]));
                                }
                            }
                        });
                        if info.len() > MAX_KNOBS {
                            ui.label(
                                RichText::new(format!(
                                    "showing {MAX_KNOBS} of {} parameters",
                                    info.len()
                                ))
                                .size(8.0)
                                .color(crate::theme::TEXT_DIM),
                            );
                        }
                    });
            }
            _ => {
                ui.add_space(10.0);
                ui.label(
                    RichText::new(if samples[0].is_some() {
                        "loading parameters... (they appear after the graph picks up the plugin)"
                    } else {
                        "pick a VST3 instrument above - it becomes playable from the keyboard and piano roll"
                    })
                    .size(10.0)
                    .color(crate::theme::TEXT_DIM),
                );
            }
        }
    });
    plugin_changed
}

pub struct Dsp {
    plugin: Option<Arc<Mutex<Plugin>>>,
    param_ids: Vec<u32>,
    buffers: AudioBuffers,
    last_tempo: f64,
    last_playing: bool,
    seq_gate_on: bool,
    seq_gate_note: u8,
}

impl Dsp {
    pub fn new(
        id: DeviceId,
        params: &[f32],
        path: Option<&PathBuf>,
        state_b64: Option<&str>,
        sample_rate: f64,
    ) -> Self {
        let plugin = path.and_then(|p| plugin_host::load(id, p, sample_rate, params, state_b64));
        let param_ids = path
            .and_then(|p| plugin_host::param_info(p))
            .map(|info| info.iter().map(|p| p.id).collect())
            .unwrap_or_default();
        Self {
            plugin,
            param_ids,
            buffers: AudioBuffers::new(2, 2, MAX_BLOCK, sample_rate),
            last_tempo: 0.0,
            last_playing: false,
            seq_gate_on: false,
            seq_gate_note: 0,
        }
    }
}

impl DeviceDsp for Dsp {
    fn set_param(&mut self, index: usize, value: f32) {
        if let (Some(plugin), Some(id)) = (&self.plugin, self.param_ids.get(index))
            && let Ok(mut plugin) = plugin.try_lock()
        {
            let _ = plugin.set_parameter(*id, value as f64);
        }
    }

    fn note_on(&mut self, note: u8, velocity: f32) {
        if let Some(plugin) = &self.plugin
            && let Ok(mut plugin) = plugin.try_lock()
        {
            let velocity = (velocity.clamp(0.0, 1.0) * 127.0).round() as u8;
            let _ = plugin.send_midi_note(note.min(127), velocity.max(1), MidiChannel::Ch1);
        }
    }

    fn note_off(&mut self, note: u8) {
        if let Some(plugin) = &self.plugin
            && let Ok(mut plugin) = plugin.try_lock()
        {
            let _ = plugin.send_midi_note_off(note.min(127), MidiChannel::Ch1);
        }
    }

    fn all_notes_off(&mut self) {
        if let Some(plugin) = &self.plugin
            && let Ok(mut plugin) = plugin.try_lock()
        {
            // MIDI CC 123: all notes off.
            let _ = plugin.send_midi_cc(123, 0, MidiChannel::Ch1);
        }
    }

    fn pitch_bend(&mut self, semitones: f32) {
        if let Some(plugin) = &self.plugin
            && let Ok(mut plugin) = plugin.try_lock()
        {
            // Back to 14-bit wire format at the app's ±2 semitone range.
            let normalized = (semitones / crate::app::PengoApp::BEND_RANGE_SEMITONES).clamp(-1.0, 1.0);
            let value = (8192.0 + normalized * 8191.0).round().clamp(0.0, 16383.0) as u16;
            let _ = plugin.send_midi_event(vst3_host::MidiEvent::PitchBend {
                channel: MidiChannel::Ch1,
                value,
            });
        }
    }

    fn control(&mut self, cc: u8, value: f32) {
        if let Some(plugin) = &self.plugin
            && let Ok(mut plugin) = plugin.try_lock()
        {
            let value = (value.clamp(0.0, 1.0) * 127.0).round() as u8;
            let _ = plugin.send_midi_cc(cc.min(127), value, MidiChannel::Ch1);
        }
    }

    fn process(
        &mut self,
        inputs: &[Vec<f32>],
        outputs: &mut [Vec<f32>],
        frames: usize,
        ctx: &ProcessCtx,
    ) {
        if inputs.len() >= 2 {
            for (&cv, &gate) in inputs[0][..frames].iter().zip(inputs[1][..frames].iter()) {
                let gate_on = gate >= 0.5;
                if gate_on && !self.seq_gate_on {
                    let note = cv_to_note(cv);
                    self.seq_gate_note = note;
                    self.note_on(note, gate.clamp(0.0, 1.0));
                } else if !gate_on && self.seq_gate_on {
                    self.note_off(self.seq_gate_note);
                }
                self.seq_gate_on = gate_on;
            }
        }

        // try_lock: never stall the audio thread on UI editor work. A missed
        // block (editor opening/closing) renders silent - a brief dropout
        // beats a stream underrun.
        let Some(Ok(mut plugin)) = self.plugin.as_ref().map(|p| p.try_lock()) else {
            outputs[0][..frames].fill(0.0);
            outputs[1][..frames].fill(0.0);
            return;
        };

        if ctx.tempo_bpm != self.last_tempo {
            self.last_tempo = ctx.tempo_bpm;
            let _ = plugin.set_tempo(ctx.tempo_bpm);
        }
        if ctx.playing != self.last_playing {
            self.last_playing = ctx.playing;
            let _ = plugin.set_playing(ctx.playing);
        }

        // The crate derives the block length from the channel Vec lengths;
        // capacity is MAX_BLOCK, so this resize never allocates.
        for ch in self.buffers.outputs.iter_mut() {
            ch.resize(frames, 0.0);
            ch[..frames].fill(0.0);
        }
        for ch in self.buffers.inputs.iter_mut() {
            ch.resize(frames, 0.0);
            ch[..frames].fill(0.0);
        }

        if plugin.process_audio(&mut self.buffers).is_ok() {
            for (out, plug) in outputs.iter_mut().zip(self.buffers.outputs.iter()) {
                out[..frames].copy_from_slice(&plug[..frames]);
            }
        } else {
            outputs[0][..frames].fill(0.0);
            outputs[1][..frames].fill(0.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ctx() -> ProcessCtx {
        ProcessCtx { sample_rate: 44100.0, tempo_bpm: 120.0, playing: true, start_beats: 0.0 }
    }

    #[test]
    fn a_seq_gate_rising_edge_updates_edge_state_even_with_no_plugin_loaded() {
        // No .vst3 installed in this sandbox (see plugin_host's own notes) -
        // this verifies the edge-detection bookkeeping itself, independent
        // of whether a real plugin is loaded to actually receive the note.
        let mut dsp = Dsp::new(1, &[], None, None, 44100.0);
        let frames = 64;
        let mut inputs = vec![vec![0.5f32; frames], vec![0.0f32; frames]];
        for i in 32..frames {
            inputs[1][i] = 1.0; // gate rises partway through the block and stays high
        }
        let mut outputs = vec![vec![0.0f32; frames], vec![0.0f32; frames]];
        dsp.process(&inputs, &mut outputs, frames, &ctx());
        assert!(dsp.seq_gate_on);
        assert_eq!(dsp.seq_gate_note, cv_to_note(0.5));
    }
}
