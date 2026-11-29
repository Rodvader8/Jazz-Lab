use crate::graph::{DeviceDsp, ProcessCtx};
use crate::widgets;
use egui::Ui;

// 4-Band EQ: four identical RBJ peaking filters, each with its own Q.
// Params: 0 freq A Hz, 1 gain A dB, 2 freq B Hz, 3 gain B dB - the original
// 2-band layout, untouched. Items 4-11 appended after it (format-stability:
// never insert in the middle): 4 Q A, 5 Q B, 6 freq C, 7 gain C, 8 Q C,
// 9 freq D, 10 gain D, 11 Q D. Q defaults to 0.9 (the old fixed value) so a
// padded old project/patch sounds identical; bands C/D default to 0 dB gain
// so they're inert until touched.

const BANDS: usize = 4;
// (freq_idx, gain_idx, q_idx) per band.
const BAND_IDX: [(usize, usize, usize); BANDS] = [(0, 1, 4), (2, 3, 5), (6, 7, 8), (9, 10, 11)];
const DEFAULT_Q: f32 = 0.9;

pub fn default_params() -> Vec<f32> {
    vec![
        250.0, 0.0, // A
        3000.0, 0.0, // B
        DEFAULT_Q, DEFAULT_Q, // Q A, Q B
        80.0, 0.0, DEFAULT_Q, // C
        8000.0, 0.0, DEFAULT_Q, // D
    ]
}

pub fn front_ui(params: &mut [f32], ui: &mut Ui, changes: &mut Vec<(usize, f32)>) {
    ui.horizontal_centered(|ui| {
        for (band, &(freq_i, gain_i, q_i)) in BAND_IDX.iter().enumerate() {
            let label = ["A", "B", "C", "D"][band];
            widgets::section_label(ui, label, 62.0);
            if widgets::knob(ui, &mut params[freq_i], 40.0..=16000.0, 250.0, true, "FREQ").changed() {
                changes.push((freq_i, params[freq_i]));
            }
            if widgets::knob(ui, &mut params[gain_i], -15.0..=15.0, 0.0, false, "GAIN").changed() {
                changes.push((gain_i, params[gain_i]));
            }
            if widgets::knob(ui, &mut params[q_i], 0.1..=10.0, DEFAULT_Q, false, "Q").changed() {
                changes.push((q_i, params[q_i]));
            }
            if band + 1 < BANDS {
                widgets::divider_v(ui, 62.0);
            }
        }
    });
}

/// RBJ peaking biquad (per channel state, shared coefficients).
#[derive(Clone, Copy, Default)]
struct BiquadState {
    x1: f32,
    x2: f32,
    y1: f32,
    y2: f32,
}

#[derive(Clone, Copy)]
struct Coeffs {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
}

impl Coeffs {
    fn peaking(freq: f64, gain_db: f64, q: f64, sample_rate: f64) -> Self {
        let a = 10f64.powf(gain_db / 40.0);
        let w0 = std::f64::consts::TAU * freq.clamp(20.0, sample_rate * 0.45) / sample_rate;
        let alpha = w0.sin() / (2.0 * q.max(0.01));
        let a0 = 1.0 + alpha / a;
        Self {
            b0: ((1.0 + alpha * a) / a0) as f32,
            b1: ((-2.0 * w0.cos()) / a0) as f32,
            b2: ((1.0 - alpha * a) / a0) as f32,
            a1: ((-2.0 * w0.cos()) / a0) as f32,
            a2: ((1.0 - alpha / a) / a0) as f32,
        }
    }
}

#[inline]
fn biquad(state: &mut BiquadState, c: &Coeffs, x: f32) -> f32 {
    let y = c.b0 * x + c.b1 * state.x1 + c.b2 * state.x2 - c.a1 * state.y1 - c.a2 * state.y2;
    state.x2 = state.x1;
    state.x1 = x;
    state.y2 = state.y1;
    state.y1 = y;
    y
}

pub struct Dsp {
    params: [f32; 12],
    dirty: bool,
    coeffs: [Coeffs; BANDS],
    states: [[BiquadState; 2]; BANDS], // [band][channel]
}

impl Dsp {
    pub fn new(params: &[f32]) -> Self {
        let mut p = [0.0; 12];
        for (i, slot) in p.iter_mut().enumerate() {
            *slot = params.get(i).copied().unwrap_or(0.0);
        }
        if params.len() <= 4 {
            // Old 2-band patches/projects: pad in the fixed Q, inert C/D.
            let defaults = default_params();
            p[4..12].copy_from_slice(&defaults[4..12]);
        }
        Self {
            params: p,
            dirty: true,
            coeffs: [Coeffs::peaking(250.0, 0.0, DEFAULT_Q as f64, 48000.0); BANDS],
            states: Default::default(),
        }
    }
}

impl DeviceDsp for Dsp {
    fn set_param(&mut self, index: usize, value: f32) {
        if index < 12 {
            self.params[index] = value;
            self.dirty = true;
        }
    }

    fn process(
        &mut self,
        inputs: &[Vec<f32>],
        outputs: &mut [Vec<f32>],
        frames: usize,
        ctx: &ProcessCtx,
    ) {
        if self.dirty {
            for (band, &(freq_i, gain_i, q_i)) in BAND_IDX.iter().enumerate() {
                self.coeffs[band] = Coeffs::peaking(
                    self.params[freq_i] as f64,
                    self.params[gain_i] as f64,
                    self.params[q_i] as f64,
                    ctx.sample_rate,
                );
            }
            self.dirty = false;
        }
        for ch in 0..2 {
            for i in 0..frames {
                let mut x = inputs[ch][i];
                for band in 0..BANDS {
                    x = biquad(&mut self.states[band][ch], &self.coeffs[band], x);
                }
                outputs[ch][i] = x;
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

    #[test]
    fn old_two_band_params_pad_to_the_original_fixed_q_and_inert_bands_c_d() {
        let old = vec![250.0, 6.0, 3000.0, -4.0]; // pre-item-42 saved patch
        let dsp = Dsp::new(&old);
        assert_eq!(dsp.params[0], 250.0);
        assert_eq!(dsp.params[1], 6.0);
        assert_eq!(dsp.params[2], 3000.0);
        assert_eq!(dsp.params[3], -4.0);
        assert_eq!(dsp.params[4], DEFAULT_Q);
        assert_eq!(dsp.params[5], DEFAULT_Q);
        assert_eq!(dsp.params[7], 0.0); // gain C inert
        assert_eq!(dsp.params[10], 0.0); // gain D inert
    }

    #[test]
    fn a_band_with_zero_gain_does_not_change_the_signal() {
        let params = default_params();
        let mut dsp = Dsp::new(&params);
        let frames = 512;
        let mut inputs = vec![vec![0.0f32; frames], vec![0.0f32; frames]];
        for i in 0..frames {
            let s = (i as f32 * 0.3).sin() * 0.5;
            inputs[0][i] = s;
            inputs[1][i] = s;
        }
        let mut outputs = vec![vec![0.0f32; frames], vec![0.0f32; frames]];
        dsp.process(&inputs, &mut outputs, frames, &ctx());
        for i in 50..frames {
            assert!((outputs[0][i] - inputs[0][i]).abs() < 1e-3, "all-zero-gain EQ should be near transparent");
        }
    }

    #[test]
    fn boosting_a_band_increases_energy_near_its_frequency() {
        let mut params = default_params();
        params[0] = 1000.0; // freq A
        params[1] = 12.0; // gain A: strong boost
        params[4] = 2.0; // Q A: reasonably narrow
        let mut dsp = Dsp::new(&params);
        let frames = 2048;
        let mut inputs = vec![vec![0.0f32; frames], vec![0.0f32; frames]];
        for i in 0..frames {
            let s = (2.0 * std::f32::consts::PI * 1000.0 * i as f32 / 44100.0).sin();
            inputs[0][i] = s;
            inputs[1][i] = s;
        }
        let mut outputs = vec![vec![0.0f32; frames], vec![0.0f32; frames]];
        dsp.process(&inputs, &mut outputs, frames, &ctx());
        let in_energy: f32 = inputs[0][500..].iter().map(|s| s * s).sum();
        let out_energy: f32 = outputs[0][500..].iter().map(|s| s * s).sum();
        assert!(out_energy > in_energy * 2.0, "a +12dB boost at the test tone's frequency should clearly increase its energy");
    }

    #[test]
    fn narrower_q_affects_a_tone_an_octave_away_less_than_a_wide_q_does() {
        let base = default_params();
        let mut narrow = base.clone();
        narrow[0] = 1000.0;
        narrow[1] = 12.0;
        narrow[4] = 8.0; // narrow Q
        let mut wide = base;
        wide[0] = 1000.0;
        wide[1] = 12.0;
        wide[4] = 0.3; // wide Q

        let frames = 2048;
        let tone_hz = 2000.0; // one octave above the boosted frequency
        let mut inputs = vec![vec![0.0f32; frames], vec![0.0f32; frames]];
        for i in 0..frames {
            let s = (2.0 * std::f32::consts::PI * tone_hz * i as f32 / 44100.0).sin();
            inputs[0][i] = s;
            inputs[1][i] = s;
        }

        let mut dsp_narrow = Dsp::new(&narrow);
        let mut out_narrow = vec![vec![0.0f32; frames], vec![0.0f32; frames]];
        dsp_narrow.process(&inputs, &mut out_narrow, frames, &ctx());

        let mut dsp_wide = Dsp::new(&wide);
        let mut out_wide = vec![vec![0.0f32; frames], vec![0.0f32; frames]];
        dsp_wide.process(&inputs, &mut out_wide, frames, &ctx());

        let energy = |buf: &[f32]| -> f32 { buf[500..].iter().map(|s| s * s).sum() };
        let narrow_energy = energy(&out_narrow[0]);
        let wide_energy = energy(&out_wide[0]);
        let in_energy = energy(&inputs[0]);
        assert!(
            (narrow_energy - in_energy).abs() < (wide_energy - in_energy).abs(),
            "a narrow Q boost should leave a tone an octave away closer to unaffected than a wide Q boost does"
        );
    }
}
