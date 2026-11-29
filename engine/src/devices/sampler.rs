use super::{Adsr, EnvStage, PortKind, PortSpec, Smoothed, Svf, cv_to_note, sample_slot_button};
use crate::graph::{DeviceDsp, ProcessCtx};
use crate::sample::{SampleCache, SampleData};
use crate::widgets;
use egui::Ui;
use std::path::PathBuf;
use std::sync::Arc;

// Sampler: NN-19-style pitched sample playback. One sample spread across
// the keyboard from a root key, 8 voices, ADSR amp envelope + lowpass.
//
// Params:
//   0 root key (36..84)   1 cutoff Hz   2 resonance
//   3 attack s  4 decay s  5 sustain  6 release s
//   7 level 0..1
//
// Sample slots: 0..2 = round-robin alternates (strict cycle, empty slots
// skipped; slot 0 alone behaves like the original single-sample Sampler).
//
// Rear panel: SEQ CV + SEQ GATE inputs (Reason's "Sequencer Control" jack -
// see `devices::cv_to_note`), same mechanism as Poly Synth's - a rising
// edge triggers a note at the CV's pitch (gate level = velocity), a
// falling edge releases it. Edge detection runs once per sample in its own
// pass before the per-voice loop below, so multiple triggers within one
// audio block are block-quantized rather than sample-accurate (fine for
// anything at musical tempo - Matrix's fastest practical rate is nowhere
// close to one audio block).

pub const SLOTS: usize = 3;
const VOICES: usize = 8;

pub const INPUTS: [PortSpec; 2] = [
    PortSpec { name: "SEQ CV", kind: PortKind::Cv },
    PortSpec { name: "SEQ GATE", kind: PortKind::Cv },
];
const NOTE_NAMES: [&str; 12] = [
    "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
];

pub fn default_params() -> Vec<f32> {
    vec![60.0, 12000.0, 0.1, 0.002, 0.3, 1.0, 0.3, 0.8]
}

fn note_name(key: u8) -> String {
    format!("{}{}", NOTE_NAMES[(key % 12) as usize], key / 12 - 1)
}

pub fn front_ui(
    params: &mut [f32],
    samples: &mut [Option<PathBuf>],
    cache: &mut SampleCache,
    ui: &mut Ui,
    changes: &mut Vec<(usize, f32)>,
) -> bool {
    let mut samples_changed = false;
    ui.horizontal_centered(|ui| {
        ui.vertical(|ui| {
            ui.add_space(6.0);
            samples_changed = sample_slot_button(ui, &mut samples[0], cache, 120.0);
            // Waveform preview (first loaded slot).
            let (rect, _) =
                ui.allocate_exact_size(egui::vec2(120.0, 44.0), egui::Sense::hover());
            let painter = ui.painter();
            painter.rect_filled(rect, 2.0, crate::theme::LCD_BG);
            if let Some(data) = samples
                .iter()
                .find_map(|s| s.as_ref())
                .and_then(|p| cache.get_or_load(p))
            {
                let ch = &data.channels[0];
                let mid = rect.center().y;
                let cols = rect.width() as usize;
                for x in 0..cols {
                    let a = x * ch.len() / cols;
                    let b = ((x + 1) * ch.len() / cols).max(a + 1).min(ch.len());
                    let peak = ch[a..b].iter().fold(0.0f32, |m, s| m.max(s.abs()));
                    let h = peak.min(1.0) * (rect.height() / 2.0 - 2.0);
                    let px = rect.left() + x as f32;
                    painter.line_segment(
                        [egui::pos2(px, mid - h), egui::pos2(px, mid + h)],
                        egui::Stroke::new(1.0, crate::theme::LCD_TEXT),
                    );
                }
            } else {
                painter.text(
                    rect.center(),
                    egui::Align2::CENTER_CENTER,
                    "no sample",
                    egui::FontId::proportional(9.0),
                    crate::theme::TEXT_DIM,
                );
            }
        });
        ui.add_space(6.0);
        ui.vertical(|ui| {
            ui.add_space(6.0);
            ui.label(
                egui::RichText::new("ROUND ROBIN")
                    .size(8.0)
                    .color(crate::theme::TEXT_DIM),
            );
            samples_changed |= sample_slot_button(ui, &mut samples[1], cache, 76.0);
            samples_changed |= sample_slot_button(ui, &mut samples[2], cache, 76.0);
        });
        ui.add_space(10.0);

        let root_label = note_name(params[0].round() as u8);
        let mut knob = |ui: &mut Ui, idx: usize, range: std::ops::RangeInclusive<f32>, default: f32, log: bool, label: &str| {
            if widgets::knob(ui, &mut params[idx], range, default, log, label).changed() {
                changes.push((idx, params[idx]));
            }
        };
        knob(ui, 0, 36.0..=84.0, 60.0, false, "ROOT");
        ui.label(
            egui::RichText::new(root_label)
                .size(10.0)
                .color(crate::theme::LCD_TEXT),
        );
        ui.add_space(6.0);
        widgets::divider_v(ui, 62.0);
        widgets::section_label(ui, "FILT", 62.0);
        knob(ui, 1, 40.0..=16000.0, 12000.0, true, "CUTOFF");
        knob(ui, 2, 0.0..=1.0, 0.1, false, "RES");
        widgets::divider_v(ui, 62.0);
        widgets::section_label(ui, "AMP", 62.0);
        knob(ui, 3, 0.001..=2.0, 0.002, true, "ATK");
        knob(ui, 4, 0.01..=3.0, 0.3, true, "DEC");
        knob(ui, 5, 0.0..=1.0, 1.0, false, "SUS");
        knob(ui, 6, 0.01..=4.0, 0.3, true, "REL");
        widgets::divider_v(ui, 62.0);
        knob(ui, 7, 0.0..=1.0, 0.8, false, "LEVEL");
    });
    samples_changed
}

#[derive(Clone, Copy)]
struct Voice {
    slot: usize,
    note: u8,
    velocity: f32,
    gate: bool,
    age: u64,
    pos: f64,
    env: Adsr,
    svf_l: Svf,
    svf_r: Svf,
}

impl Voice {
    fn new() -> Self {
        Self {
            slot: 0,
            note: 0,
            velocity: 1.0,
            gate: false,
            age: 0,
            pos: 0.0,
            env: Adsr::new(),
            svf_l: Svf::new(),
            svf_r: Svf::new(),
        }
    }

    fn active(&self) -> bool {
        self.env.stage != EnvStage::Idle
    }
}

pub struct Dsp {
    slots: [Option<Arc<SampleData>>; SLOTS],
    params: [f32; 8],
    voices: [Voice; VOICES],
    counter: u64,
    rr: usize,
    level: Smoothed,
    seq_gate_on: bool,
    seq_gate_note: u8,
    /// Live pitch bend in semitones (performance state, not a param).
    bend: f32,
}

impl Dsp {
    pub fn new(params: &[f32], slots: [Option<Arc<SampleData>>; SLOTS]) -> Self {
        let mut p = [0.0; 8];
        p.copy_from_slice(&params[..8]);
        Self {
            slots,
            params: p,
            voices: [Voice::new(); VOICES],
            counter: 0,
            rr: 0,
            level: Smoothed::new(p[7]),
            seq_gate_on: false,
            seq_gate_note: 0,
            bend: 0.0,
        }
    }
}

impl DeviceDsp for Dsp {
    fn pitch_bend(&mut self, semitones: f32) {
        self.bend = semitones;
    }

    fn set_param(&mut self, index: usize, value: f32) {
        if index < 8 {
            self.params[index] = value;
        }
        if index == 7 {
            self.level.target = value;
        }
    }

    fn note_on(&mut self, note: u8, velocity: f32) {
        let loaded: [bool; SLOTS] = std::array::from_fn(|i| self.slots[i].is_some());
        let Some(slot) = super::next_rr(loaded, &mut self.rr) else {
            return;
        };
        self.counter += 1;
        let voice = if let Some(v) = self.voices.iter_mut().find(|v| !v.active()) {
            v
        } else {
            self.voices.iter_mut().min_by_key(|v| v.age).unwrap()
        };
        voice.slot = slot;
        voice.note = note;
        voice.velocity = velocity.clamp(0.0, 1.0);
        voice.gate = true;
        voice.age = self.counter;
        voice.pos = 0.0;
        voice.env.stage = EnvStage::Attack;
        voice.svf_l = Svf::new();
        voice.svf_r = Svf::new();
    }

    fn note_off(&mut self, note: u8) {
        for v in self.voices.iter_mut() {
            if v.gate && v.note == note {
                v.gate = false;
                v.env.stage = EnvStage::Release;
            }
        }
    }

    fn all_notes_off(&mut self) {
        for v in self.voices.iter_mut() {
            if v.gate {
                v.gate = false;
                v.env.stage = EnvStage::Release;
            }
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

        let sr = ctx.sample_rate;
        let [root, cutoff, res, atk, dec, sus, rel, _] = self.params;
        let (left, right) = outputs.split_at_mut(1);
        left[0][..frames].fill(0.0);
        right[0][..frames].fill(0.0);

        let filter_open = cutoff >= 15900.0 && res <= 0.02;

        for v in self.voices.iter_mut() {
            if !v.active() {
                continue;
            }
            let Some(sample) = &self.slots[v.slot] else {
                v.env.stage = EnvStage::Idle;
                continue;
            };
            let end = sample.frames() as f64;
            let stereo = sample.channels.len() > 1;
            let rate = 2f64.powf((v.note as f64 - root as f64 + self.bend as f64) / 12.0)
                * sample.sample_rate
                / sr;
            for i in 0..frames {
                if v.pos >= end {
                    v.env.stage = EnvStage::Idle;
                    break;
                }
                let env = v.env.next(atk, dec, sus, rel, sr) * v.velocity;
                let mut l = sample.interp(0, v.pos) * env;
                let mut r = if stereo {
                    sample.interp(1, v.pos) * env
                } else {
                    l
                };
                if !filter_open {
                    l = v.svf_l.lowpass(l, cutoff as f64, res, sr);
                    r = v.svf_r.lowpass(r, cutoff as f64, res, sr);
                }
                left[0][i] += l;
                right[0][i] += r;
                v.pos += rate;
            }
        }

        for i in 0..frames {
            let level = self.level.next(sr) * 0.7;
            left[0][i] *= level;
            right[0][i] *= level;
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
    fn note_on_cycles_round_robin_slots() {
        // Slot 1 left empty: the cycle must go 0 -> 2 -> 0 -> 2.
        let mut dsp = Dsp::new(&default_params(), [tone(0.1), None, tone(0.3)]);
        for expected in [0, 2, 0, 2] {
            dsp.note_on(60, 1.0);
            let v = dsp.voices.iter().max_by_key(|v| v.age).unwrap();
            assert_eq!(v.slot, expected);
        }
    }

    #[test]
    fn pitch_bend_speeds_up_playback_rate() {
        let ctx = ProcessCtx { sample_rate: 44100.0, tempo_bpm: 120.0, playing: true, start_beats: 0.0 };
        let frames = 32;
        let inputs = vec![vec![0.0f32; frames], vec![0.0f32; frames]];

        // At the root note, rate is 1.0: 32 frames advance pos by ~32.
        let mut plain = Dsp::new(&default_params(), [tone(0.5), None, None]);
        plain.note_on(60, 1.0);
        let mut out = vec![vec![0.0f32; frames], vec![0.0f32; frames]];
        plain.process(&inputs, &mut out, frames, &ctx);
        let plain_pos = plain.voices.iter().map(|v| v.pos).fold(0.0, f64::max);

        // +12 semitones of bend doubles the rate.
        let mut bent = Dsp::new(&default_params(), [tone(0.5), None, None]);
        bent.note_on(60, 1.0);
        bent.pitch_bend(12.0);
        let mut out = vec![vec![0.0f32; frames], vec![0.0f32; frames]];
        bent.process(&inputs, &mut out, frames, &ctx);
        let bent_pos = bent.voices.iter().map(|v| v.pos).fold(0.0, f64::max);

        assert!(
            (bent_pos / plain_pos - 2.0).abs() < 0.1,
            "bend +12 should double the playback rate (plain {plain_pos}, bent {bent_pos})"
        );
    }

    #[test]
    fn a_seq_gate_rising_edge_triggers_a_voice_at_the_cv_pitch() {
        let mut dsp = Dsp::new(&default_params(), [tone(0.1), None, None]);
        let frames = 64;
        let mut inputs = vec![vec![0.5f32; frames], vec![0.0f32; frames]];
        for i in 32..frames {
            inputs[1][i] = 1.0; // gate rises partway through the block and stays high
        }
        let mut outputs = vec![vec![0.0f32; frames], vec![0.0f32; frames]];
        dsp.process(&inputs, &mut outputs, frames, &ProcessCtx {
            sample_rate: 44100.0,
            tempo_bpm: 120.0,
            playing: true,
            start_beats: 0.0,
        });
        let v = dsp.voices.iter().find(|v| v.gate).expect("gate rising edge should trigger a voice");
        assert_eq!(v.note, cv_to_note(0.5));
    }
}
