use super::{Adsr, EnvStage, PortKind, PortSpec, Smoothed, Svf, cv_to_note, sample_slot_button};
use crate::graph::{DeviceDsp, ProcessCtx};
use crate::sample::{SampleCache, SampleData};
use crate::widgets;
use egui::{RichText, Ui};
use std::path::PathBuf;
use std::sync::Arc;

// Multi Sampler: NN-XT-style zone engine. Up to 16 zones, each with its own
// sample, key range, root key, velocity range and gain. A note plays EVERY
// matching zone, so multisampled instruments (one sample per few keys) and
// velocity layers (soft/hard samples on the same keys) both work - and can
// be combined. Global amp ADSR, lowpass filter and level.
//
// Params (per zone i at i*6):
//   +0 key lo   +1 key hi   +2 root key   +3 vel lo   +4 vel hi   +5 gain
// Globals at 96: 96 cutoff, 97 res, 98 A, 99 D, 100 S, 101 R, 102 level
//
// Sample slots: 0..15 = zone primary samples; 16..47 = round-robin
// alternates appended for compatibility (zone z alts at 16+z*2 and
// 16+z*2+1). Each zone strict-cycles its loaded alternates per note.

pub const ZONES: usize = 16;
/// 3 round-robin samples per zone (primary + 2 alternates).
pub const SLOTS: usize = ZONES * 3;
const GLOBAL: usize = ZONES * 6;
const VOICES: usize = 16;

// Rear panel: SEQ CV + SEQ GATE (see synth.rs's header comment for the full
// explanation of this mechanism - same pattern, block-quantized edges).
pub const INPUTS: [PortSpec; 2] = [
    PortSpec { name: "SEQ CV", kind: PortKind::Cv },
    PortSpec { name: "SEQ GATE", kind: PortKind::Cv },
];

/// Sample-slot index of a zone's round-robin alternate (alt 0 = primary).
fn zone_slot(zone: usize, alt: usize) -> usize {
    if alt == 0 {
        zone
    } else {
        ZONES + zone * 2 + alt - 1
    }
}

pub fn default_params() -> Vec<f32> {
    let mut p = Vec::with_capacity(GLOBAL + 7);
    for _ in 0..ZONES {
        p.extend([0.0, 127.0, 60.0, 1.0, 127.0, 1.0]);
    }
    p.extend([16000.0, 0.05, 0.002, 0.3, 1.0, 0.3, 0.8]);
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
        // Global controls row.
        ui.horizontal(|ui| {
            let mut knob = |ui: &mut Ui, idx: usize, range: std::ops::RangeInclusive<f32>, default: f32, label: &str| {
                if widgets::knob_small(ui, &mut params[idx], range, default, label).changed() {
                    changes.push((idx, params[idx]));
                }
            };
            knob(ui, GLOBAL, 40.0..=16000.0, 16000.0, "CUT");
            knob(ui, GLOBAL + 1, 0.0..=1.0, 0.05, "RES");
            knob(ui, GLOBAL + 2, 0.001..=2.0, 0.002, "ATK");
            knob(ui, GLOBAL + 3, 0.01..=3.0, 0.3, "DEC");
            knob(ui, GLOBAL + 4, 0.0..=1.0, 1.0, "SUS");
            knob(ui, GLOBAL + 5, 0.01..=4.0, 0.3, "REL");
            knob(ui, GLOBAL + 6, 0.0..=1.0, 0.8, "LVL");
            ui.label(
                RichText::new("zones: sample + KEY range + ROOT + VEL range + RR 2/3 alternates. Overlapping zones layer.")
                    .size(8.0)
                    .color(crate::theme::TEXT_DIM),
            );
        });
        widgets::divider_h(ui, ui.available_width());

        // Zone table.
        ui.horizontal(|ui| {
            ui.add_space(2.0);
            for (text, w) in [("SAMPLE", 96.0), ("KEY LO-HI", 76.0), ("ROOT", 40.0), ("VEL LO-HI", 76.0), ("GAIN", 34.0), ("RR 2", 60.0), ("RR 3", 60.0)] {
                ui.add_sized(
                    [w, 12.0],
                    egui::Label::new(RichText::new(text).size(8.0).color(crate::theme::TEXT_DIM)),
                );
            }
        });
        egui::ScrollArea::vertical()
            .id_salt("zones")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for zone in 0..ZONES {
                    let base = zone * 6;
                    ui.horizontal(|ui| {
                        samples_changed |=
                            sample_slot_button(ui, &mut samples[zone], cache, 94.0);
                        let mut int_drag = |ui: &mut Ui, idx: usize, width: f32| {
                            let mut v = params[idx] as i32;
                            let changed = widgets::light_field(ui, |ui| {
                                ui.add_sized(
                                    [width, 18.0],
                                    egui::DragValue::new(&mut v).range(0..=127).speed(0.2),
                                )
                                .changed()
                            });
                            if changed {
                                params[idx] = v as f32;
                                changes.push((idx, params[idx]));
                            }
                        };
                        int_drag(ui, base, 36.0);
                        int_drag(ui, base + 1, 36.0);
                        int_drag(ui, base + 2, 40.0);
                        int_drag(ui, base + 3, 36.0);
                        int_drag(ui, base + 4, 36.0);
                        if widgets::knob_small(ui, &mut params[base + 5], 0.0..=2.0, 1.0, "")
                            .changed()
                        {
                            changes.push((base + 5, params[base + 5]));
                        }
                        for alt in 1..3 {
                            samples_changed |= sample_slot_button(
                                ui,
                                &mut samples[zone_slot(zone, alt)],
                                cache,
                                58.0,
                            );
                        }
                    });
                }
            });
    });
    samples_changed
}

#[derive(Clone, Copy)]
struct Voice {
    zone: usize,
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
            zone: 0,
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
    params: Vec<f32>,
    voices: [Voice; VOICES],
    counter: u64,
    rr: [usize; ZONES],
    level: Smoothed,
    seq_gate_on: bool,
    seq_gate_note: u8,
    /// Live pitch bend in semitones (performance state, not a param).
    bend: f32,
}

impl Dsp {
    pub fn new(params: &[f32], slots: [Option<Arc<SampleData>>; SLOTS]) -> Self {
        Self {
            slots,
            params: params.to_vec(),
            voices: [Voice::new(); VOICES],
            counter: 0,
            rr: [0; ZONES],
            level: Smoothed::new(params[GLOBAL + 6]),
            seq_gate_on: false,
            seq_gate_note: 0,
            bend: 0.0,
        }
    }

    fn start_voice(&mut self, zone: usize, slot: usize, note: u8, velocity: f32) {
        self.counter += 1;
        let voice = if let Some(v) = self.voices.iter_mut().find(|v| !v.active()) {
            v
        } else {
            self.voices.iter_mut().min_by_key(|v| v.age).unwrap()
        };
        *voice = Voice {
            zone,
            slot,
            note,
            velocity,
            gate: true,
            age: self.counter,
            pos: 0.0,
            env: Adsr {
                stage: EnvStage::Attack,
                value: 0.0,
            },
            svf_l: Svf::new(),
            svf_r: Svf::new(),
        };
    }
}

impl DeviceDsp for Dsp {
    fn pitch_bend(&mut self, semitones: f32) {
        self.bend = semitones;
    }

    fn set_param(&mut self, index: usize, value: f32) {
        if let Some(p) = self.params.get_mut(index) {
            *p = value;
        }
        if index == GLOBAL + 6 {
            self.level.target = value;
        }
    }

    fn note_on(&mut self, note: u8, velocity: f32) {
        let vel127 = (velocity.clamp(0.0, 1.0) * 127.0).round().max(1.0);
        for zone in 0..ZONES {
            let loaded: [bool; 3] =
                std::array::from_fn(|alt| self.slots[zone_slot(zone, alt)].is_some());
            let base = zone * 6;
            let key_ok =
                note as f32 >= self.params[base] && note as f32 <= self.params[base + 1];
            let vel_ok =
                vel127 >= self.params[base + 3] && vel127 <= self.params[base + 4];
            if key_ok && vel_ok
                && let Some(alt) = super::next_rr(loaded, &mut self.rr[zone])
            {
                self.start_voice(zone, zone_slot(zone, alt), note, velocity);
            }
        }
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
        let cutoff = self.params[GLOBAL];
        let res = self.params[GLOBAL + 1];
        let (atk, dec, sus, rel) = (
            self.params[GLOBAL + 2],
            self.params[GLOBAL + 3],
            self.params[GLOBAL + 4],
            self.params[GLOBAL + 5],
        );
        let filter_open = cutoff >= 15900.0 && res <= 0.02;

        let (left, right) = outputs.split_at_mut(1);
        left[0][..frames].fill(0.0);
        right[0][..frames].fill(0.0);

        for v in self.voices.iter_mut() {
            if !v.active() {
                continue;
            }
            let Some(sample) = &self.slots[v.slot] else {
                v.env.stage = EnvStage::Idle;
                continue;
            };
            let base = v.zone * 6;
            let root = self.params[base + 2] as f64;
            let zone_gain = self.params[base + 5] * v.velocity;
            let rate = 2f64.powf((v.note as f64 - root + self.bend as f64) / 12.0)
                * sample.sample_rate
                / sr;
            let end = sample.frames() as f64;
            let stereo = sample.channels.len() > 1;

            for i in 0..frames {
                if v.pos >= end {
                    v.env.stage = EnvStage::Idle;
                    break;
                }
                let env = v.env.next(atk, dec, sus, rel, sr) * zone_gain;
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
    fn zones_cycle_round_robin_independently() {
        let mut slots: [Option<Arc<SampleData>>; SLOTS] = std::array::from_fn(|_| None);
        // Zone 0: primary + alt 3 (alt 2 empty). Zone 1: primary only.
        slots[zone_slot(0, 0)] = tone(0.1);
        slots[zone_slot(0, 2)] = tone(0.3);
        slots[zone_slot(1, 0)] = tone(0.5);
        // Default zone key/vel ranges are wide open, so both zones match.
        let mut dsp = Dsp::new(&default_params(), slots);

        // Zone 0 must cycle primary -> alt 3 -> primary; zone 1 always primary.
        for expected in [zone_slot(0, 0), zone_slot(0, 2), zone_slot(0, 0)] {
            dsp.note_on(60, 1.0);
            let mut latest: Vec<&Voice> =
                dsp.voices.iter().filter(|v| v.age > 0).collect();
            latest.sort_by_key(|v| v.age);
            let last_two = &latest[latest.len() - 2..];
            assert!(last_two.iter().any(|v| v.zone == 0 && v.slot == expected));
            assert!(last_two.iter().any(|v| v.zone == 1 && v.slot == zone_slot(1, 0)));
        }
    }

    #[test]
    fn a_seq_gate_rising_edge_triggers_a_voice_at_the_cv_pitch() {
        let mut slots: [Option<Arc<SampleData>>; SLOTS] = std::array::from_fn(|_| None);
        slots[zone_slot(0, 0)] = tone(0.1);
        let mut dsp = Dsp::new(&default_params(), slots);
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
