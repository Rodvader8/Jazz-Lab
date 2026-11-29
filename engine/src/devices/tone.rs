use super::{PortKind, PortSpec, Smoothed, polyblep};
use crate::graph::{DeviceDsp, ProcessCtx};
use crate::widgets;
use egui::Ui;

// Tone Generator: framework test source.
// Params: 0 wave (0 sine / 1 saw), 1 freq Hz, 2 level
//
// PITCH CV input: bipolar -1..1, shifts frequency by up to +/-1 octave at
// +/-1 (2^cv), 0 = no shift. Unpatched reads as silence (0.0, no shift) -
// the rack's existing unconnected-port behaviour, confirmed in graph.rs.
// First device to actually read a CV input rather than just declare the
// jack; pairs with `pulsar.rs` (Dual LFO), the first device to write one.

pub const INPUTS: &[PortSpec] = &[PortSpec {
    name: "PITCH CV",
    kind: PortKind::Cv,
}];

pub fn default_params() -> Vec<f32> {
    vec![0.0, 220.0, 0.25]
}

pub fn front_ui(params: &mut [f32], ui: &mut Ui, changes: &mut Vec<(usize, f32)>) {
    ui.horizontal_centered(|ui| {
        let mut saw = params[0] >= 0.5;
        let label = if saw { "SAW" } else { "SINE" };
        if widgets::toggle_button(ui, &mut saw, label).changed() {
            params[0] = if saw { 1.0 } else { 0.0 };
            changes.push((0, params[0]));
        }
        ui.add_space(10.0);
        if widgets::knob(ui, &mut params[1], 55.0..=1760.0, 220.0, true, "FREQ").changed() {
            changes.push((1, params[1]));
        }
        if widgets::knob(ui, &mut params[2], 0.0..=1.0, 0.25, false, "LEVEL").changed() {
            changes.push((2, params[2]));
        }
    });
}

pub struct Dsp {
    phase: f64,
    saw: bool,
    freq: Smoothed,
    level: Smoothed,
}

impl Dsp {
    pub fn new(params: &[f32]) -> Self {
        Self {
            phase: 0.0,
            saw: params[0] >= 0.5,
            freq: Smoothed::new(params[1]),
            level: Smoothed::new(params[2]),
        }
    }
}

impl DeviceDsp for Dsp {
    fn set_param(&mut self, index: usize, value: f32) {
        match index {
            0 => self.saw = value >= 0.5,
            1 => self.freq.target = value,
            2 => self.level.target = value,
            _ => {}
        }
    }

    fn process(
        &mut self,
        inputs: &[Vec<f32>],
        outputs: &mut [Vec<f32>],
        frames: usize,
        ctx: &ProcessCtx,
    ) {
        let (left, right) = outputs.split_at_mut(1);
        for (i, out) in left[0][..frames].iter_mut().enumerate() {
            let base_freq = self.freq.next(ctx.sample_rate) as f64;
            let cv = inputs[0][i] as f64;
            let freq = base_freq * 2f64.powf(cv);
            let level = self.level.next(ctx.sample_rate);
            let dt = freq / ctx.sample_rate;
            let v = if self.saw {
                2.0 * self.phase - 1.0 - polyblep(self.phase, dt)
            } else {
                (self.phase * std::f64::consts::TAU).sin()
            };
            *out = v as f32 * level;
            self.phase += dt;
            if self.phase >= 1.0 {
                self.phase -= 1.0;
            }
        }
        right[0][..frames].copy_from_slice(&left[0][..frames]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ctx() -> ProcessCtx {
        ProcessCtx { sample_rate: 44100.0, tempo_bpm: 120.0, playing: true, start_beats: 0.0 }
    }

    fn estimate_freq(signal: &[f32], sr: f64) -> f64 {
        let mut crossings = 0usize;
        for w in signal.windows(2) {
            if (w[0] <= 0.0) != (w[1] <= 0.0) {
                crossings += 1;
            }
        }
        crossings as f64 / 2.0 / (signal.len() as f64 / sr)
    }

    #[test]
    fn zero_cv_leaves_frequency_unchanged() {
        let params = default_params(); // freq 220Hz
        let mut dsp = Dsp::new(&params);
        let frames = 4096;
        let inputs = vec![vec![0.0f32; frames]; 1];
        let mut outputs = vec![vec![0.0f32; frames], vec![0.0f32; frames]];
        dsp.process(&inputs, &mut outputs, frames, &ctx());
        let freq = estimate_freq(&outputs[0][200..], 44100.0);
        assert!((freq - 220.0).abs() < 220.0 * 0.05, "unpatched CV should leave freq at 220Hz, measured {freq}");
    }

    #[test]
    fn positive_one_cv_shifts_up_one_octave() {
        let params = default_params(); // freq 220Hz
        let mut dsp = Dsp::new(&params);
        let frames = 4096;
        let inputs = vec![vec![1.0f32; frames]; 1];
        let mut outputs = vec![vec![0.0f32; frames], vec![0.0f32; frames]];
        dsp.process(&inputs, &mut outputs, frames, &ctx());
        let freq = estimate_freq(&outputs[0][200..], 44100.0);
        assert!((freq - 440.0).abs() < 440.0 * 0.05, "CV=+1 should double the frequency to ~440Hz, measured {freq}");
    }

    #[test]
    fn negative_one_cv_shifts_down_one_octave() {
        let params = default_params(); // freq 220Hz
        let mut dsp = Dsp::new(&params);
        let frames = 4096;
        let inputs = vec![vec![-1.0f32; frames]; 1];
        let mut outputs = vec![vec![0.0f32; frames], vec![0.0f32; frames]];
        dsp.process(&inputs, &mut outputs, frames, &ctx());
        let freq = estimate_freq(&outputs[0][200..], 44100.0);
        assert!((freq - 110.0).abs() < 110.0 * 0.05, "CV=-1 should halve the frequency to ~110Hz, measured {freq}");
    }
}
