use super::{Smoothed, Svf};
use crate::graph::{DeviceDsp, ProcessCtx};
use crate::widgets;
use egui::Ui;

// Reverb: Freeverb topology - 8 parallel damped combs into 4 series
// allpasses per channel, right channel detuned by the stereo spread.
// Params: 0 size 0..1, 1 damp 0..1, 2 dry/wet 0..1, 3 predelay ms 0..100,
// 4 width 0..1, 5 high cut Hz 200..16000. Items 3-5 appended after the
// original 3 (format-stability: never insert in the middle) with defaults
// that reproduce the pre-item-41 sound exactly - predelay 0 (none), width
// 1.0 (the old fixed full stereo spread), high cut 16000 (fully open) - so
// old saved patches/projects sound identical once padded.

const COMB_TUNING: [usize; 8] = [1116, 1188, 1277, 1356, 1422, 1491, 1557, 1617];
const ALLPASS_TUNING: [usize; 4] = [556, 441, 341, 225];
const SPREAD: usize = 23;
const MAX_PREDELAY_MS: f64 = 100.0;

pub fn default_params() -> Vec<f32> {
    vec![0.5, 0.4, 0.3, 0.0, 1.0, 16000.0]
}

pub fn front_ui(params: &mut [f32], ui: &mut Ui, changes: &mut Vec<(usize, f32)>) {
    ui.horizontal_centered(|ui| {
        if widgets::knob(ui, &mut params[0], 0.0..=1.0, 0.5, false, "SIZE").changed() {
            changes.push((0, params[0]));
        }
        if widgets::knob(ui, &mut params[1], 0.0..=1.0, 0.4, false, "DAMP").changed() {
            changes.push((1, params[1]));
        }
        if widgets::knob(ui, &mut params[2], 0.0..=1.0, 0.3, false, "WET").changed() {
            changes.push((2, params[2]));
        }
        widgets::divider_v(ui, 62.0);
        widgets::section_label(ui, "TONE", 62.0);
        if widgets::knob(ui, &mut params[3], 0.0..=MAX_PREDELAY_MS as f32, 0.0, false, "PREDLY").changed() {
            changes.push((3, params[3]));
        }
        if widgets::knob(ui, &mut params[4], 0.0..=1.0, 1.0, false, "WIDTH").changed() {
            changes.push((4, params[4]));
        }
        if widgets::knob(ui, &mut params[5], 200.0..=16000.0, 16000.0, true, "HICUT").changed() {
            changes.push((5, params[5]));
        }
    });
}

struct Comb {
    buf: Vec<f32>,
    idx: usize,
    filter_state: f32,
}

impl Comb {
    fn new(len: usize) -> Self {
        Self {
            buf: vec![0.0; len],
            idx: 0,
            filter_state: 0.0,
        }
    }

    #[inline]
    fn next(&mut self, x: f32, feedback: f32, damp: f32) -> f32 {
        let y = self.buf[self.idx];
        self.filter_state = y * (1.0 - damp) + self.filter_state * damp;
        self.buf[self.idx] = x + self.filter_state * feedback;
        self.idx = (self.idx + 1) % self.buf.len();
        y
    }
}

struct Allpass {
    buf: Vec<f32>,
    idx: usize,
}

impl Allpass {
    fn new(len: usize) -> Self {
        Self {
            buf: vec![0.0; len],
            idx: 0,
        }
    }

    #[inline]
    fn next(&mut self, x: f32) -> f32 {
        let bufout = self.buf[self.idx];
        self.buf[self.idx] = x + bufout * 0.5;
        self.idx = (self.idx + 1) % self.buf.len();
        bufout - x
    }
}

pub struct Dsp {
    combs: [Vec<Comb>; 2],
    allpasses: [Vec<Allpass>; 2],
    size: Smoothed,
    damp: Smoothed,
    wet: Smoothed,
    predelay_ms: Smoothed,
    width: Smoothed,
    highcut: Smoothed,
    /// Mono predelay line (input is already summed to mono before feeding
    /// the combs) - sized for the max predelay at this sample rate.
    predelay_buf: Vec<f32>,
    predelay_write: usize,
    highcut_l: Svf,
    highcut_r: Svf,
    sample_rate: f64,
}

impl Dsp {
    pub fn new(params: &[f32], sample_rate: f64) -> Self {
        let scale = sample_rate / 44100.0;
        let sized = |n: usize, extra: usize| ((n + extra) as f64 * scale) as usize;
        let predelay_len = (MAX_PREDELAY_MS / 1000.0 * sample_rate) as usize + 4;
        Self {
            combs: [
                COMB_TUNING.iter().map(|&n| Comb::new(sized(n, 0))).collect(),
                COMB_TUNING
                    .iter()
                    .map(|&n| Comb::new(sized(n, SPREAD)))
                    .collect(),
            ],
            allpasses: [
                ALLPASS_TUNING
                    .iter()
                    .map(|&n| Allpass::new(sized(n, 0)))
                    .collect(),
                ALLPASS_TUNING
                    .iter()
                    .map(|&n| Allpass::new(sized(n, SPREAD)))
                    .collect(),
            ],
            size: Smoothed::new(params[0]),
            damp: Smoothed::new(params[1]),
            wet: Smoothed::new(params[2]),
            predelay_ms: Smoothed::new(params.get(3).copied().unwrap_or(0.0)),
            width: Smoothed::new(params.get(4).copied().unwrap_or(1.0)),
            highcut: Smoothed::new(params.get(5).copied().unwrap_or(16000.0)),
            predelay_buf: vec![0.0; predelay_len],
            predelay_write: 0,
            highcut_l: Svf::new(),
            highcut_r: Svf::new(),
            sample_rate,
        }
    }
}

impl DeviceDsp for Dsp {
    fn set_param(&mut self, index: usize, value: f32) {
        match index {
            0 => self.size.target = value,
            1 => self.damp.target = value,
            2 => self.wet.target = value,
            3 => self.predelay_ms.target = value,
            4 => self.width.target = value,
            5 => self.highcut.target = value,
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
        let plen = self.predelay_buf.len();
        for i in 0..frames {
            let feedback = 0.7 + 0.28 * self.size.next(ctx.sample_rate);
            let damp = self.damp.next(ctx.sample_rate) * 0.6;
            let wet = self.wet.next(ctx.sample_rate);
            let width = self.width.next(ctx.sample_rate);
            let highcut = self.highcut.next(ctx.sample_rate);
            let predelay_samples =
                (self.predelay_ms.next(ctx.sample_rate) as f64 / 1000.0 * self.sample_rate)
                    .clamp(0.0, (plen - 2) as f64);

            // Predelay: write this frame's mono sum, read back from
            // `predelay_samples` ago (0 = no predelay, matches pre-item-41
            // behaviour exactly).
            let raw_input = (inputs[0][i] + inputs[1][i]) * 0.015;
            self.predelay_buf[self.predelay_write] = raw_input;
            let read_pos = self.predelay_write as f64 + plen as f64 - predelay_samples;
            let read_i = read_pos.floor() as usize % plen;
            let frac = (read_pos - read_pos.floor()) as f32;
            let a = self.predelay_buf[read_i];
            let b = self.predelay_buf[(read_i + 1) % plen];
            let input = a + (b - a) * frac;
            self.predelay_write = (self.predelay_write + 1) % plen;

            let mut acc = [0.0f32; 2];
            for (ch, out) in acc.iter_mut().enumerate() {
                let mut a = 0.0;
                for comb in self.combs[ch].iter_mut() {
                    a += comb.next(input, feedback, damp);
                }
                for ap in self.allpasses[ch].iter_mut() {
                    a = ap.next(a);
                }
                *out = a;
            }
            // Width: blend each channel's distinct reverb signal towards
            // their mono sum - width=1 is the old fixed full stereo spread,
            // width=0 collapses both channels to the same (mono) tail.
            let mono = (acc[0] + acc[1]) * 0.5;
            let wet_l = mono + (acc[0] - mono) * width;
            let wet_r = mono + (acc[1] - mono) * width;
            let wet_l = if highcut < 15900.0 {
                self.highcut_l.lowpass(wet_l, highcut as f64, 0.05, ctx.sample_rate)
            } else {
                wet_l
            };
            let wet_r = if highcut < 15900.0 {
                self.highcut_r.lowpass(wet_r, highcut as f64, 0.05, ctx.sample_rate)
            } else {
                wet_r
            };
            outputs[0][i] = inputs[0][i] * (1.0 - wet) + wet_l * wet * 3.0;
            outputs[1][i] = inputs[1][i] * (1.0 - wet) + wet_r * wet * 3.0;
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

    fn impulse(dsp: &mut Dsp, frames: usize) -> (Vec<f32>, Vec<f32>) {
        let mut inputs = vec![vec![0.0f32; frames], vec![0.0f32; frames]];
        inputs[0][0] = 1.0;
        inputs[1][0] = 1.0;
        let mut outputs = vec![vec![0.0f32; frames], vec![0.0f32; frames]];
        dsp.process(&inputs, &mut outputs, frames, &ctx());
        (outputs[0].clone(), outputs[1].clone())
    }

    #[test]
    fn predelay_zero_lets_the_comb_network_respond_within_its_own_natural_delay() {
        // The comb lines themselves are 1116+ samples long (~25ms @
        // 44.1kHz) - that inherent delay exists regardless of the new
        // predelay param, so this just confirms predelay=0 doesn't ADD to
        // it (checked against the 50ms-predelay case below, which pushes
        // the onset out further by roughly the predelay amount).
        let mut params = default_params();
        params[2] = 1.0; // fully wet, so any reverb energy is visible
        let mut dsp = Dsp::new(&params, 44100.0);
        let (l, _) = impulse(&mut dsp, 2000);
        assert!(l[1..2000].iter().any(|&s| s.abs() > 1e-6), "no reverb energy without predelay");
    }

    #[test]
    fn predelay_silences_the_wet_signal_for_its_duration() {
        let mut params = default_params();
        params[2] = 1.0; // fully wet
        params[3] = 50.0; // 50ms predelay
        let mut dsp = Dsp::new(&params, 44100.0);
        let predelay_samples = (50.0 / 1000.0 * 44100.0) as usize;
        // Total window covers the predelay PLUS the comb network's own
        // ~1116-sample settle time once fed.
        let (l, r) = impulse(&mut dsp, predelay_samples + 2000);
        assert!(
            l[..predelay_samples - 10].iter().all(|&s| s.abs() < 1e-6)
                && r[..predelay_samples - 10].iter().all(|&s| s.abs() < 1e-6),
            "wet signal leaked before the predelay elapsed"
        );
        assert!(
            l[predelay_samples + 1200..].iter().any(|&s| s.abs() > 1e-6),
            "no reverb energy after the predelay + comb network's own settle time"
        );
    }

    #[test]
    fn width_zero_collapses_left_and_right_to_the_same_signal() {
        let mut params = default_params();
        params[2] = 1.0; // fully wet
        params[4] = 0.0; // width
        let mut dsp = Dsp::new(&params, 44100.0);
        let (l, r) = impulse(&mut dsp, 2000);
        for (a, b) in l.iter().zip(r.iter()) {
            assert!((a - b).abs() < 1e-6, "width=0 should make L and R identical");
        }
    }

    #[test]
    fn width_one_keeps_left_and_right_distinct() {
        let mut params = default_params(); // width defaults to 1.0
        params[2] = 1.0; // fully wet
        let mut dsp = Dsp::new(&params, 44100.0);
        let (l, r) = impulse(&mut dsp, 2000);
        assert!(
            l.iter().zip(r.iter()).any(|(a, b)| (a - b).abs() > 1e-4),
            "width=1 (the old fixed behaviour) should keep L/R distinct"
        );
    }
}
