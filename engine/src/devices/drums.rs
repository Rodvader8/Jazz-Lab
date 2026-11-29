use super::{Noise, PortKind, PortSpec, Smoothed, cv_to_note};
use crate::graph::{DeviceDsp, ProcessCtx};
use crate::widgets;
use egui::{RichText, Ui};

// Drum Machine: 4 synthesized channels (kick, snare, hat, clap) with a
// 16-step pattern sequencer that runs with the transport (16th notes).
// Channels can also be triggered by notes: 36 kick, 38 snare, 42 hat, 39 clap.
//
// Params:
//   0..63   steps, ch*16+step (0 off / 1 on)
//   64..67  channel levels 0..1
//
// Rear panel: SEQ CV + SEQ GATE (see synth.rs's header comment) - a
// rising edge maps cv_to_note's output against CHANNEL_NOTES exactly like
// a keyboard hit would.

pub const CHANNELS: usize = 4;
pub const STEPS: usize = 16;
const CHANNEL_NAMES: [&str; CHANNELS] = ["KICK", "SNARE", "HAT", "CLAP"];
const CHANNEL_NOTES: [u8; CHANNELS] = [36, 38, 42, 39];

pub const INPUTS: [PortSpec; 2] = [
    PortSpec { name: "SEQ CV", kind: PortKind::Cv },
    PortSpec { name: "SEQ GATE", kind: PortKind::Cv },
];

pub fn default_params() -> Vec<f32> {
    let mut p = vec![0.0; CHANNELS * STEPS];
    p.extend([0.9, 0.8, 0.6, 0.8]);
    p
}

pub fn front_ui(params: &mut [f32], ui: &mut Ui, changes: &mut Vec<(usize, f32)>) {
    ui.vertical(|ui| {
        ui.add_space(4.0);
        for (ch, name) in CHANNEL_NAMES.iter().enumerate() {
            ui.horizontal(|ui| {
                ui.add_sized(
                    [42.0, 20.0],
                    egui::Label::new(
                        RichText::new(*name).size(9.0).color(crate::theme::TEXT_DIM),
                    ),
                );
                for step in 0..STEPS {
                    let idx = ch * STEPS + step;
                    let on = params[idx] >= 0.5;
                    let accent_group = (step / 4) % 2 == 0;
                    // Unlit steps need to read as a grid of buttons, not
                    // vanish into the panel: the old (46,48,52)/(38,40,44)
                    // measured ~1.2:1 contrast against this panel colour -
                    // below even the 3:1 WCAG floor for UI components.
                    let fill = match (on, accent_group) {
                        (true, _) => crate::theme::ACCENT,
                        (false, true) => egui::Color32::from_rgb(172, 172, 176),
                        (false, false) => egui::Color32::from_rgb(148, 148, 148),
                    };
                    let response = ui.add(
                        egui::Button::new("")
                            .fill(fill)
                            .min_size(egui::vec2(20.0, 20.0)),
                    );
                    if response.clicked() {
                        params[idx] = if on { 0.0 } else { 1.0 };
                        changes.push((idx, params[idx]));
                    }
                }
                ui.add_space(10.0);
                let level_idx = CHANNELS * STEPS + ch;
                if widgets::knob_small(ui, &mut params[level_idx], 0.0..=1.0, 0.8, "LVL")
                    .changed()
                {
                    changes.push((level_idx, params[level_idx]));
                }
            });
        }
    });
}

/// One-shot drum voice, rendered procedurally from its age in seconds.
#[derive(Clone, Copy)]
struct DrumVoice {
    age: f64,
    active: bool,
    phase: f64,
    velocity: f32,
    hp_state: f32,
}

impl DrumVoice {
    fn new() -> Self {
        Self {
            age: 1.0,
            active: false,
            phase: 0.0,
            velocity: 1.0,
            hp_state: 0.0,
        }
    }

    fn trigger(&mut self, velocity: f32) {
        self.age = 0.0;
        self.active = true;
        self.phase = 0.0;
        self.velocity = velocity;
    }

    #[inline]
    fn next(&mut self, channel: usize, noise: &mut Noise, sr: f64) -> f32 {
        if !self.active {
            return 0.0;
        }
        let t = self.age;
        self.age += 1.0 / sr;
        let v = match channel {
            // Kick: falling-pitch sine plus attack click.
            0 => {
                let freq = 48.0 + 120.0 * (-t * 32.0).exp();
                self.phase += freq / sr;
                let body = (self.phase * std::f64::consts::TAU).sin() * (-t * 16.0).exp();
                let click = (-t * 500.0).exp() * 0.4;
                (body * 1.3 + click) as f32
            }
            // Snare: 190 Hz tone plus noise burst.
            1 => {
                self.phase += 190.0 / sr;
                let tone = (self.phase * std::f64::consts::TAU).sin() * (-t * 22.0).exp() * 0.5;
                let hiss = noise.next() as f64 * (-t * 26.0).exp() * 0.7;
                (tone + hiss) as f32
            }
            // Hat: high-passed noise, short decay.
            2 => {
                let n = noise.next() * (-t * 70.0).exp() as f32;
                let hp = n - self.hp_state;
                self.hp_state += (n - self.hp_state) * 0.25;
                hp * 0.8
            }
            // Clap: noise with a fluttering multi-burst envelope.
            _ => {
                let flutter = 0.55 + 0.45 * (t * 280.0).cos();
                (noise.next() as f64 * (-t * 24.0).exp() * flutter * 0.8) as f32
            }
        };
        if t > 1.5 {
            self.active = false;
        }
        v * self.velocity
    }
}

pub struct Dsp {
    steps: [f32; CHANNELS * STEPS],
    levels: [Smoothed; CHANNELS],
    voices: [DrumVoice; CHANNELS],
    noise: Noise,
    last_step: i64,
    seq_gate_on: bool,
    seq_gate_note: u8,
}

impl Dsp {
    pub fn new(params: &[f32]) -> Self {
        let mut steps = [0.0; CHANNELS * STEPS];
        steps.copy_from_slice(&params[..CHANNELS * STEPS]);
        Self {
            steps,
            levels: std::array::from_fn(|ch| Smoothed::new(params[CHANNELS * STEPS + ch])),
            voices: [DrumVoice::new(); CHANNELS],
            noise: Noise::new(),
            last_step: -1,
            seq_gate_on: false,
            seq_gate_note: 0,
        }
    }
}

impl DeviceDsp for Dsp {
    fn set_param(&mut self, index: usize, value: f32) {
        if index < CHANNELS * STEPS {
            self.steps[index] = value;
        } else if index < CHANNELS * STEPS + CHANNELS {
            self.levels[index - CHANNELS * STEPS].target = value;
        }
    }

    fn note_on(&mut self, note: u8, velocity: f32) {
        if let Some(ch) = CHANNEL_NOTES.iter().position(|&n| n == note) {
            self.voices[ch].trigger(velocity);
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
        let (left, right) = outputs.split_at_mut(1);
        let has_seq_input = inputs.len() >= 2;

        for (i, out) in left[0][..frames].iter_mut().enumerate() {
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

            // Pattern clock: trigger channels on 16th-note boundaries.
            if ctx.playing {
                let beat = ctx.start_beats + i as f64 * beats_per_sample;
                let step = (beat * 4.0).floor() as i64;
                if step != self.last_step {
                    self.last_step = step;
                    let step_in_pattern = (step % STEPS as i64) as usize;
                    for ch in 0..CHANNELS {
                        if self.steps[ch * STEPS + step_in_pattern] >= 0.5 {
                            self.voices[ch].trigger(1.0);
                        }
                    }
                }
            }

            let mut sum = 0.0;
            for ch in 0..CHANNELS {
                let level = self.levels[ch].next(sr);
                sum += self.voices[ch].next(ch, &mut self.noise, sr) * level;
            }
            *out = sum * 0.8;
        }
        right[0][..frames].copy_from_slice(&left[0][..frames]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ctx() -> ProcessCtx {
        ProcessCtx { sample_rate: 44100.0, tempo_bpm: 120.0, playing: false, start_beats: 0.0 }
    }

    #[test]
    fn a_seq_gate_rising_edge_triggers_the_kick_at_note_36() {
        let mut dsp = Dsp::new(&default_params());
        let frames = 64;
        // cv_to_note(-0.4) == 36 == CHANNEL_NOTES[0] (kick).
        let mut inputs = vec![vec![-0.4f32; frames], vec![0.0f32; frames]];
        inputs[1][32] = 1.0;
        let mut outputs = vec![vec![0.0f32; frames], vec![0.0f32; frames]];
        // Transport stopped, so only the SEQ GATE path can trigger anything.
        dsp.process(&inputs, &mut outputs, frames, &ctx());
        assert_eq!(cv_to_note(-0.4), 36);
        assert!(dsp.voices[0].active, "SEQ GATE rising edge should have triggered the kick");
    }
}
