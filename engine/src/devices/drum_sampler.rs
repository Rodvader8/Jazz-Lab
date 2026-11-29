use super::{PortKind, PortSpec, Smoothed, cv_to_note, sample_slot_button};
use crate::graph::{DeviceDsp, ProcessCtx};
use crate::sample::{SampleCache, SampleData};
use crate::widgets;
use egui::{RichText, Ui};
use std::path::PathBuf;
use std::sync::Arc;

// Drum Sampler: 8 one-shot sample channels with a 32-step pattern
// sequencer. RES switches the step length between 1/16 (32 steps = 2 bars)
// and 1/32 (32 steps = 1 bar). Channels trigger from notes 36..43 too.
// Per channel: level, pitch (semitones), decay, choke group membership
// (choked channels cut each other - classic open/closed hats).
//
// Params:
//   0..255    steps, ch*32+step (0 off / 1 on)
//   256..287  per channel ch*4: +0 level, +1 pitch semis, +2 decay s, +3 choke
//   288       resolution (0 = 1/16, 1 = 1/32)
//   289       pattern length in steps (1..=32) - lets patterns fit odd
//             meters, e.g. 12 steps for a bar of 3/4 at 1/16
//
// Sample slots: 0..7 = channel primary samples; 8..23 = round-robin
// alternates appended for compatibility (channel ch alts at 8+ch*2 and
// 8+ch*2+1). Each channel strict-cycles its loaded alternates per trigger,
// same scheme as Sampler/Multi Sampler.

pub const CHANNELS: usize = 8;
pub const STEPS: usize = 32;
/// 3 round-robin samples per channel (primary + 2 alternates).
pub const SLOTS: usize = CHANNELS * 3;

// Rear panel: SEQ CV + SEQ GATE (see synth.rs's header comment). A GATE
// falling edge calls note_off, which is a no-op here (one-shots, no
// override) - kept for consistency with every other instrument's wiring
// rather than special-cased away.
pub const INPUTS: [PortSpec; 2] = [
    PortSpec { name: "SEQ CV", kind: PortKind::Cv },
    PortSpec { name: "SEQ GATE", kind: PortKind::Cv },
];
const CTRL_BASE: usize = CHANNELS * STEPS;
const P_RES: usize = CTRL_BASE + CHANNELS * 4;
const P_LEN: usize = P_RES + 1;
const TRIGGER_NOTE_BASE: u8 = 36;

/// Sample-slot index of a channel's round-robin alternate (alt 0 = primary).
fn channel_slot(ch: usize, alt: usize) -> usize {
    if alt == 0 {
        ch
    } else {
        CHANNELS + ch * 2 + alt - 1
    }
}

pub fn default_params() -> Vec<f32> {
    let mut p = vec![0.0; CHANNELS * STEPS];
    for _ in 0..CHANNELS {
        p.extend([0.8, 0.0, 2.0, 0.0]); // level, pitch, decay (2 s ~ natural), choke
    }
    p.push(0.0); // resolution 1/16
    p.push(32.0); // pattern length
    p
}

pub fn front_ui(
    params: &mut [f32],
    samples: &mut [Option<PathBuf>],
    cache: &mut SampleCache,
    ui: &mut Ui,
    changes: &mut Vec<(usize, f32)>,
) -> bool {
    let mut samples_changed = false;
    ui.vertical(|ui| {
        ui.add_space(2.0);
        ui.horizontal(|ui| {
            let mut is_32 = params[P_RES] >= 0.5;
            let label = if is_32 { "RES: 1/32" } else { "RES: 1/16" };
            if widgets::toggle_button(ui, &mut is_32, label).changed() {
                params[P_RES] = if is_32 { 1.0 } else { 0.0 };
                changes.push((P_RES, params[P_RES]));
            }
            ui.add_space(8.0);
            ui.label(RichText::new("STEPS").size(9.0).color(crate::theme::TEXT_DIM));
            let mut len = params[P_LEN].round() as u32;
            let changed = widgets::light_field(ui, |ui| {
                ui.add(egui::DragValue::new(&mut len).range(1..=STEPS as u32).speed(0.1))
                    .on_hover_text("Pattern length in steps (12 = one bar of 3/4 at 1/16)")
                    .changed()
            });
            if changed {
                params[P_LEN] = len as f32;
                changes.push((P_LEN, params[P_LEN]));
            }
            ui.label(
                RichText::new("keys C2..G2 audition channels")
                    .size(8.0)
                    .color(crate::theme::TEXT_DIM),
            );
        });
        widgets::divider_h(ui, ui.available_width());
        let pattern_len = params[P_LEN].round().clamp(1.0, STEPS as f32) as usize;
        // Scrolls internally rather than risking an overflow past the
        // faceplate if a row ever runs taller than height_units budgets
        // for (happened to Dr. Octo Rex's loop list - see rack_ui.rs's
        // device_panel for the accompanying hard clip-rect guard).
        egui::ScrollArea::vertical()
            .id_salt("drum_sampler_channels")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for ch in 0..CHANNELS {
                    ui.horizontal(|ui| {
                        samples_changed |= sample_slot_button(ui, &mut samples[channel_slot(ch, 0)], cache, 70.0);
                        for alt in 1..3 {
                            samples_changed |=
                                sample_slot_button(ui, &mut samples[channel_slot(ch, alt)], cache, 34.0);
                        }
                        for step in 0..STEPS {
                            let idx = ch * STEPS + step;
                            let on = params[idx] >= 0.5;
                            let accent_group = (step / 4) % 2 == 0;
                            // Same fix as Drum Machine: the old dark fills measured
                            // ~1.2:1 contrast against this panel colour (invisible).
                            let mut fill = match (on, accent_group) {
                                (true, _) => crate::theme::ACCENT,
                                (false, true) => egui::Color32::from_rgb(172, 172, 176),
                                (false, false) => egui::Color32::from_rgb(148, 148, 148),
                            };
                            // Steps beyond the pattern length don't play - dim them.
                            if step >= pattern_len {
                                fill = fill.linear_multiply(0.35);
                            }
                            let response = ui.add(
                                egui::Button::new("")
                                    .fill(fill)
                                    .min_size(egui::vec2(15.0, 18.0)),
                            );
                            if response.clicked() {
                                params[idx] = if on { 0.0 } else { 1.0 };
                                changes.push((idx, params[idx]));
                            }
                        }
                        ui.add_space(4.0);
                        let base = CTRL_BASE + ch * 4;
                        if widgets::knob_small(ui, &mut params[base], 0.0..=1.0, 0.8, "LVL").changed() {
                            changes.push((base, params[base]));
                        }
                        if widgets::knob_small(ui, &mut params[base + 1], -12.0..=12.0, 0.0, "PIT")
                            .changed()
                        {
                            changes.push((base + 1, params[base + 1]));
                        }
                        if widgets::knob_small(ui, &mut params[base + 2], 0.02..=2.0, 2.0, "DEC")
                            .changed()
                        {
                            changes.push((base + 2, params[base + 2]));
                        }
                        let mut choke = params[base + 3] >= 0.5;
                        if widgets::toggle_button(ui, &mut choke, "CHK").changed() {
                            params[base + 3] = if choke { 1.0 } else { 0.0 };
                            changes.push((base + 3, params[base + 3]));
                        }
                    });
                }
            });
    });
    samples_changed
}

#[derive(Clone, Copy)]
struct DrumVoice {
    active: bool,
    slot: usize,
    pos: f64,
    age_seconds: f64,
    velocity: f32,
}

impl DrumVoice {
    fn new() -> Self {
        Self {
            active: false,
            slot: 0,
            pos: 0.0,
            age_seconds: 0.0,
            velocity: 1.0,
        }
    }

    fn trigger(&mut self, slot: usize, velocity: f32) {
        self.active = true;
        self.slot = slot;
        self.pos = 0.0;
        self.age_seconds = 0.0;
        self.velocity = velocity;
    }
}

pub struct Dsp {
    slots: [Option<Arc<SampleData>>; SLOTS],
    steps: Vec<f32>,
    levels: [Smoothed; CHANNELS],
    pitches: [f32; CHANNELS],
    decays: [f32; CHANNELS],
    chokes: [bool; CHANNELS],
    thirty_second: bool,
    pattern_len: usize,
    voices: [DrumVoice; CHANNELS],
    rr: [usize; CHANNELS],
    last_step: i64,
    seq_gate_on: bool,
    seq_gate_note: u8,
}

impl Dsp {
    pub fn new(params: &[f32], slots: [Option<Arc<SampleData>>; SLOTS]) -> Self {
        Self {
            slots,
            steps: params[..CTRL_BASE].to_vec(),
            levels: std::array::from_fn(|ch| Smoothed::new(params[CTRL_BASE + ch * 4])),
            pitches: std::array::from_fn(|ch| params[CTRL_BASE + ch * 4 + 1]),
            decays: std::array::from_fn(|ch| params[CTRL_BASE + ch * 4 + 2]),
            chokes: std::array::from_fn(|ch| params[CTRL_BASE + ch * 4 + 3] >= 0.5),
            thirty_second: params[P_RES] >= 0.5,
            pattern_len: params
                .get(P_LEN)
                .map(|v| v.round().clamp(1.0, STEPS as f32) as usize)
                .unwrap_or(STEPS),
            voices: [DrumVoice::new(); CHANNELS],
            rr: [0; CHANNELS],
            last_step: -1,
            seq_gate_on: false,
            seq_gate_note: 0,
        }
    }

    fn trigger_channel(&mut self, ch: usize, velocity: f32) {
        let loaded: [bool; 3] =
            std::array::from_fn(|alt| self.slots[channel_slot(ch, alt)].is_some());
        let Some(alt) = super::next_rr(loaded, &mut self.rr[ch]) else {
            return;
        };
        // Choke group: cut every other choked channel's ringing voice.
        if self.chokes[ch] {
            for other in 0..CHANNELS {
                if other != ch && self.chokes[other] {
                    self.voices[other].active = false;
                }
            }
        }
        self.voices[ch].trigger(channel_slot(ch, alt), velocity);
    }
}

impl DeviceDsp for Dsp {
    fn set_param(&mut self, index: usize, value: f32) {
        if index < CTRL_BASE {
            self.steps[index] = value;
        } else if index == P_RES {
            self.thirty_second = value >= 0.5;
        } else if index == P_LEN {
            self.pattern_len = value.round().clamp(1.0, STEPS as f32) as usize;
        } else if index < P_RES {
            let ch = (index - CTRL_BASE) / 4;
            match (index - CTRL_BASE) % 4 {
                0 => self.levels[ch].target = value,
                1 => self.pitches[ch] = value,
                2 => self.decays[ch] = value,
                _ => self.chokes[ch] = value >= 0.5,
            }
        }
    }

    fn note_on(&mut self, note: u8, velocity: f32) {
        let idx = note.wrapping_sub(TRIGGER_NOTE_BASE) as usize;
        if idx < CHANNELS {
            self.trigger_channel(idx, velocity);
        }
    }

    fn process(
        &mut self,
        inputs: &[Vec<f32>],
        outputs: &mut [Vec<f32>],
        frames: usize,
        ctx: &ProcessCtx,
    ) {
        let sr = ctx.sample_rate;
        let beats_per_sample = ctx.tempo_bpm / 60.0 / sr;
        let steps_per_beat = if self.thirty_second { 8.0 } else { 4.0 };
        let (left, right) = outputs.split_at_mut(1);
        let has_seq_input = inputs.len() >= 2;

        for i in 0..frames {
            if has_seq_input {
                let gate = inputs[1][i];
                let gate_on = gate >= 0.5;
                if gate_on && !self.seq_gate_on {
                    let note = cv_to_note(inputs[0][i]);
                    self.seq_gate_note = note;
                    self.note_on(note, gate.clamp(0.0, 1.0));
                } else if !gate_on && self.seq_gate_on {
                    self.note_off(self.seq_gate_note);
                }
                self.seq_gate_on = gate_on;
            }

            if ctx.playing {
                let beat = ctx.start_beats + i as f64 * beats_per_sample;
                let step = (beat * steps_per_beat).floor() as i64;
                if step != self.last_step {
                    self.last_step = step;
                    let step_in_pattern = (step % self.pattern_len as i64) as usize;
                    for ch in 0..CHANNELS {
                        if self.steps[ch * STEPS + step_in_pattern] >= 0.5 {
                            self.trigger_channel(ch, 1.0);
                        }
                    }
                }
            }

            let mut l = 0.0f32;
            let mut r = 0.0f32;
            for ch in 0..CHANNELS {
                let level = self.levels[ch].next(sr);
                let voice = &mut self.voices[ch];
                if !voice.active {
                    continue;
                }
                let Some(sample) = &self.slots[voice.slot] else {
                    voice.active = false;
                    continue;
                };
                if voice.pos >= sample.frames() as f64 {
                    voice.active = false;
                    continue;
                }
                // Decay envelope on top of the natural one-shot.
                let env = (-voice.age_seconds / self.decays[ch].max(0.02) as f64).exp() as f32;
                if env < 1e-3 {
                    voice.active = false;
                    continue;
                }
                let gain = level * voice.velocity * env;
                let stereo = sample.channels.len() > 1;
                l += sample.interp(0, voice.pos) * gain;
                r += if stereo {
                    sample.interp(1, voice.pos) * gain
                } else {
                    sample.interp(0, voice.pos) * gain
                };
                let rate = 2f64.powf(self.pitches[ch] as f64 / 12.0) * sample.sample_rate / sr;
                voice.pos += rate;
                voice.age_seconds += 1.0 / sr;
            }
            left[0][i] = l * 0.9;
            right[0][i] = r * 0.9;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(v: f32) -> Option<Arc<SampleData>> {
        Some(Arc::new(SampleData {
            sample_rate: 44100.0,
            channels: vec![vec![v; 64]],
        }))
    }

    #[test]
    fn trigger_cycles_round_robin_alternates_per_channel() {
        // Channel 0: primary + alt 3 (alt 2 empty) -> cycle 0 -> alt3 -> 0.
        // Channel 1: primary only -> always primary.
        let mut slots: [Option<Arc<SampleData>>; SLOTS] = std::array::from_fn(|_| None);
        slots[channel_slot(0, 0)] = tone(0.1);
        slots[channel_slot(0, 2)] = tone(0.3);
        slots[channel_slot(1, 0)] = tone(0.5);
        let mut dsp = Dsp::new(&default_params(), slots);

        for expected in [channel_slot(0, 0), channel_slot(0, 2), channel_slot(0, 0)] {
            dsp.trigger_channel(0, 1.0);
            assert_eq!(dsp.voices[0].slot, expected);
            dsp.trigger_channel(1, 1.0);
            assert_eq!(dsp.voices[1].slot, channel_slot(1, 0));
        }
    }

    #[test]
    fn trigger_with_no_loaded_slots_does_not_activate_voice() {
        let slots: [Option<Arc<SampleData>>; SLOTS] = std::array::from_fn(|_| None);
        let mut dsp = Dsp::new(&default_params(), slots);
        dsp.trigger_channel(0, 1.0);
        assert!(!dsp.voices[0].active);
    }

    #[test]
    fn a_seq_gate_rising_edge_triggers_channel_0_at_note_36() {
        let mut slots: [Option<Arc<SampleData>>; SLOTS] = std::array::from_fn(|_| None);
        slots[channel_slot(0, 0)] = tone(0.1);
        let mut dsp = Dsp::new(&default_params(), slots);
        let frames = 64;
        // cv_to_note(-0.4) == 36 == TRIGGER_NOTE_BASE == channel 0.
        let mut inputs = vec![vec![-0.4f32; frames], vec![0.0f32; frames]];
        inputs[1][32] = 1.0;
        let mut outputs = vec![vec![0.0f32; frames], vec![0.0f32; frames]];
        dsp.process(&inputs, &mut outputs, frames, &ProcessCtx {
            sample_rate: 44100.0,
            tempo_bpm: 120.0,
            playing: true,
            start_beats: 0.0,
        });
        assert_eq!(cv_to_note(-0.4), 36);
        assert!(dsp.voices[0].active, "gate rising edge should have triggered channel 0");
    }
}
