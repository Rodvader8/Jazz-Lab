use crate::devices::{PortSpec, STEREO_IN};
use crate::graph::{DeviceDsp, ProcessCtx};
use crate::widgets;
use egui::Ui;

// Compressor: feed-forward, peak-detecting, stereo-linked.
// Params: 0 threshold dB, 1 ratio, 2 attack ms, 3 release ms, 4 makeup dB.
// Items 5-7 appended after the original 5 (format-stability: never insert
// in the middle) with defaults that reproduce the pre-upgrade sound exactly:
//   5 knee dB (0..24, default 0 = hard knee, same corner as before)
//   6 sidechain enable (0/1, default 0 = detect from the main input)
//   7 mix / dry-wet (0..1, default 1.0 = fully compressed, same as before)
//
// Inputs: 0/1 main L/R, 2/3 sidechain L/R (unconnected = silence, so
// "sidechain on with nothing patched" correctly means no gain reduction at
// all - matching real hardware with an unpatched key input).

pub static INPUTS: [PortSpec; 4] = [
    PortSpec { name: "IN L", kind: STEREO_IN[0].kind },
    PortSpec { name: "IN R", kind: STEREO_IN[1].kind },
    PortSpec { name: "SC L", kind: STEREO_IN[0].kind },
    PortSpec { name: "SC R", kind: STEREO_IN[1].kind },
];

pub fn default_params() -> Vec<f32> {
    vec![-18.0, 4.0, 10.0, 200.0, 0.0, 0.0, 0.0, 1.0]
}

pub fn front_ui(params: &mut [f32], ui: &mut Ui, changes: &mut Vec<(usize, f32)>) {
    ui.horizontal_centered(|ui| {
        let mut knob = |ui: &mut Ui, idx: usize, range: std::ops::RangeInclusive<f32>, default: f32, log: bool, label: &str| {
            if widgets::knob(ui, &mut params[idx], range, default, log, label).changed() {
                changes.push((idx, params[idx]));
            }
        };
        knob(ui, 0, -40.0..=0.0, -18.0, false, "THRESH");
        knob(ui, 1, 1.0..=10.0, 4.0, false, "RATIO");
        knob(ui, 5, 0.0..=24.0, 0.0, false, "KNEE");
        knob(ui, 2, 1.0..=100.0, 10.0, true, "ATTACK");
        knob(ui, 3, 20.0..=1000.0, 200.0, true, "RELEASE");
        widgets::divider_v(ui, 62.0);
        widgets::section_label(ui, "OUT", 62.0);
        knob(ui, 4, 0.0..=24.0, 0.0, false, "MAKEUP");
        knob(ui, 7, 0.0..=1.0, 1.0, false, "MIX");
        widgets::divider_v(ui, 62.0);
        let mut sidechain = params[6] >= 0.5;
        if widgets::toggle_button(ui, &mut sidechain, "SC")
            .on_hover_text("Detect gain reduction from the SC L/R rear inputs instead of the main signal")
            .changed()
        {
            params[6] = if sidechain { 1.0 } else { 0.0 };
            changes.push((6, params[6]));
        }
    });
}

pub struct Dsp {
    params: [f32; 8],
    envelope: f32,
    gain: f32,
}

impl Dsp {
    pub fn new(params: &[f32]) -> Self {
        let mut p = [0.0; 8];
        for (i, slot) in p.iter_mut().enumerate() {
            // MIX (7) falls back to fully wet, not 0.0, so a params slice
            // shorter than 8 (an old patch/project not yet padded) sounds
            // identical to the pre-upgrade compressor instead of silent.
            *slot = params.get(i).copied().unwrap_or(if i == 7 { 1.0 } else { 0.0 });
        }
        Self {
            params: p,
            envelope: 0.0,
            gain: 1.0,
        }
    }
}

impl DeviceDsp for Dsp {
    fn set_param(&mut self, index: usize, value: f32) {
        if index < 8 {
            self.params[index] = value;
        }
    }

    fn process(
        &mut self,
        inputs: &[Vec<f32>],
        outputs: &mut [Vec<f32>],
        frames: usize,
        ctx: &ProcessCtx,
    ) {
        let [threshold_db, ratio, attack_ms, release_ms, makeup_db, knee_db, sidechain, mix] =
            self.params;
        let sr = ctx.sample_rate;
        let attack = 1.0 - (-1.0 / (attack_ms as f64 / 1000.0 * sr)).exp() as f32;
        let release = 1.0 - (-1.0 / (release_ms as f64 / 1000.0 * sr)).exp() as f32;
        let makeup = 10f32.powf(makeup_db / 20.0);
        let half_knee = (knee_db * 0.5).max(0.0);
        let use_sidechain = sidechain >= 0.5;

        for i in 0..frames {
            let (det_l, det_r) = if use_sidechain {
                (inputs[2][i], inputs[3][i])
            } else {
                (inputs[0][i], inputs[1][i])
            };
            let peak = det_l.abs().max(det_r.abs());
            // Peak follower: instant-ish rise, slow fall.
            if peak > self.envelope {
                self.envelope += (peak - self.envelope) * 0.5;
            } else {
                self.envelope += (peak - self.envelope) * release;
            }

            let level_db = 20.0 * (self.envelope.max(1e-6)).log10();
            let over = level_db - threshold_db;
            // Soft-knee gain curve (Giannoulis et al.): below the knee, no
            // reduction; above it, the same hard-knee formula as before
            // (knee_db=0 collapses this branch structure to exactly the old
            // behaviour); inside the knee, a quadratic blend between the two.
            let gain_db = if half_knee <= 0.0 {
                if over > 0.0 { over * (1.0 / ratio - 1.0) } else { 0.0 }
            } else if over <= -half_knee {
                0.0
            } else if over >= half_knee {
                over * (1.0 / ratio - 1.0)
            } else {
                (1.0 / ratio - 1.0) * (over + half_knee).powi(2) / (2.0 * knee_db)
            };
            let target_gain = 10f32.powf(gain_db / 20.0);
            // Smooth gain: attack when clamping down, release when recovering.
            let coeff = if target_gain < self.gain { attack } else { release };
            self.gain += (target_gain - self.gain) * coeff;

            for ch in 0..2 {
                let dry = inputs[ch][i];
                let wet = dry * self.gain * makeup;
                outputs[ch][i] = dry * (1.0 - mix) + wet * mix;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::ProcessCtx;

    fn ctx() -> ProcessCtx {
        ProcessCtx { sample_rate: 44100.0, tempo_bpm: 120.0, playing: true, start_beats: 0.0 }
    }

    fn tone_inputs(frames: usize, amp: f32) -> Vec<Vec<f32>> {
        let mut inputs = vec![vec![0.0f32; frames], vec![0.0f32; frames], vec![0.0f32; frames], vec![0.0f32; frames]];
        for i in 0..frames {
            let s = (2.0 * std::f32::consts::PI * 200.0 * i as f32 / 44100.0).sin() * amp;
            inputs[0][i] = s;
            inputs[1][i] = s;
        }
        inputs
    }

    #[test]
    fn old_params_pad_mix_to_fully_wet() {
        let old = vec![-18.0, 4.0, 10.0, 200.0, 0.0];
        let dsp = Dsp::new(&old);
        assert_eq!(dsp.params[7], 1.0);
        assert_eq!(dsp.params[5], 0.0); // knee
        assert_eq!(dsp.params[6], 0.0); // sidechain off
    }

    #[test]
    fn knee_zero_matches_hard_knee_gain_reduction() {
        let mut params = default_params();
        params[0] = -30.0; // low threshold so a loud tone is well "over"
        params[1] = 4.0;
        let mut dsp = Dsp::new(&params);
        let frames = 4096;
        let inputs = tone_inputs(frames, 0.9);
        let mut outputs = vec![vec![0.0f32; frames], vec![0.0f32; frames]];
        dsp.process(&inputs, &mut outputs, frames, &ctx());
        let in_peak = inputs[0][frames / 2..].iter().fold(0.0f32, |m, s| m.max(s.abs()));
        let out_peak = outputs[0][frames / 2..].iter().fold(0.0f32, |m, s| m.max(s.abs()));
        assert!(out_peak < in_peak, "a tone well above threshold should be gain-reduced");
    }

    #[test]
    fn sidechain_off_ignores_sc_input_entirely() {
        let mut params = default_params();
        params[0] = -30.0;
        let mut dsp = Dsp::new(&params);
        let frames = 4096;
        let mut inputs = tone_inputs(frames, 0.01); // quiet main signal (~-40dB), under the -30dB threshold
        // Loud sidechain signal - must be ignored while SC is off.
        for i in 0..frames {
            inputs[2][i] = 0.95;
            inputs[3][i] = 0.95;
        }
        let mut outputs = vec![vec![0.0f32; frames], vec![0.0f32; frames]];
        dsp.process(&inputs, &mut outputs, frames, &ctx());
        let in_peak = inputs[0][frames / 2..].iter().fold(0.0f32, |m, s| m.max(s.abs()));
        let out_peak = outputs[0][frames / 2..].iter().fold(0.0f32, |m, s| m.max(s.abs()));
        assert!((out_peak - in_peak).abs() < 1e-3, "sidechain off must not react to the SC input");
    }

    #[test]
    fn sidechain_on_ducks_the_main_signal_from_the_sc_input() {
        let mut params = default_params();
        params[0] = -30.0;
        params[6] = 1.0; // sidechain on
        let mut dsp = Dsp::new(&params);
        let frames = 4096;
        let mut inputs = tone_inputs(frames, 0.01); // main signal alone (~-40dB) sits under the -30dB threshold
        for i in 0..frames {
            inputs[2][i] = 0.95;
            inputs[3][i] = 0.95;
        }
        let mut outputs = vec![vec![0.0f32; frames], vec![0.0f32; frames]];
        dsp.process(&inputs, &mut outputs, frames, &ctx());
        let in_peak = inputs[0][frames / 2..].iter().fold(0.0f32, |m, s| m.max(s.abs()));
        let out_peak = outputs[0][frames / 2..].iter().fold(0.0f32, |m, s| m.max(s.abs()));
        assert!(out_peak < in_peak * 0.9, "a loud sidechain signal should duck the main signal even though it's quiet");
    }

    #[test]
    fn mix_zero_is_fully_dry() {
        let mut params = default_params();
        params[0] = -30.0;
        params[7] = 0.0; // fully dry
        let mut dsp = Dsp::new(&params);
        let frames = 2048;
        let inputs = tone_inputs(frames, 0.9);
        let mut outputs = vec![vec![0.0f32; frames], vec![0.0f32; frames]];
        dsp.process(&inputs, &mut outputs, frames, &ctx());
        for i in 100..frames {
            assert!((outputs[0][i] - inputs[0][i]).abs() < 1e-5, "mix=0 should pass the dry signal through unchanged");
        }
    }
}
