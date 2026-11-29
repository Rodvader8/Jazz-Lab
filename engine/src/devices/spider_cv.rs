use super::{PortKind, PortSpec};

// Spider CV Merger & Splitter: pure CV routing utility, no processing and
// no params - like the real hardware, it's just wiring. 2 MERGE sections
// (4 CV inputs summed into 1 CV output each) + 2 SPLIT sections (1 CV
// input duplicated to 4 CV outputs each).
//
// Inputs:  0-3 MERGE A in 1-4, 4 SPLIT A in, 5-8 MERGE B in 1-4, 9 SPLIT B in
// Outputs: 0 MERGE A out, 1-4 SPLIT A out 1-4, 5 MERGE B out, 6-9 SPLIT B out 1-4

use crate::graph::{DeviceDsp, ProcessCtx};

const fn cv(name: &'static str) -> PortSpec {
    PortSpec { name, kind: PortKind::Cv }
}

pub static INPUTS: [PortSpec; 10] = [
    cv("MERGE A 1"), cv("MERGE A 2"), cv("MERGE A 3"), cv("MERGE A 4"),
    cv("SPLIT A IN"),
    cv("MERGE B 1"), cv("MERGE B 2"), cv("MERGE B 3"), cv("MERGE B 4"),
    cv("SPLIT B IN"),
];

pub static OUTPUTS: [PortSpec; 10] = [
    cv("MERGE A OUT"),
    cv("SPLIT A 1"), cv("SPLIT A 2"), cv("SPLIT A 3"), cv("SPLIT A 4"),
    cv("MERGE B OUT"),
    cv("SPLIT B 1"), cv("SPLIT B 2"), cv("SPLIT B 3"), cv("SPLIT B 4"),
];

pub fn default_params() -> Vec<f32> {
    Vec::new()
}

pub fn front_ui(ui: &mut egui::Ui) {
    ui.vertical_centered(|ui| {
        ui.add_space(6.0);
        ui.label(
            egui::RichText::new("MERGE A/B - sum 4 CV inputs into 1")
                .size(10.0)
                .color(crate::theme::TEXT_DIM),
        );
        ui.label(
            egui::RichText::new("SPLIT A/B - duplicate 1 CV input to 4 outputs")
                .size(10.0)
                .color(crate::theme::TEXT_DIM),
        );
    });
}

pub struct Dsp;

impl Dsp {
    pub fn new() -> Self {
        Self
    }
}

impl DeviceDsp for Dsp {
    fn set_param(&mut self, _index: usize, _value: f32) {}

    fn process(
        &mut self,
        inputs: &[Vec<f32>],
        outputs: &mut [Vec<f32>],
        frames: usize,
        _ctx: &ProcessCtx,
    ) {
        for i in 0..frames {
            let merge_a = inputs[0][i] + inputs[1][i] + inputs[2][i] + inputs[3][i];
            let split_a = inputs[4][i];
            let merge_b = inputs[5][i] + inputs[6][i] + inputs[7][i] + inputs[8][i];
            let split_b = inputs[9][i];
            outputs[0][i] = merge_a;
            outputs[1][i] = split_a;
            outputs[2][i] = split_a;
            outputs[3][i] = split_a;
            outputs[4][i] = split_a;
            outputs[5][i] = merge_b;
            outputs[6][i] = split_b;
            outputs[7][i] = split_b;
            outputs[8][i] = split_b;
            outputs[9][i] = split_b;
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
    fn merge_sums_all_four_inputs() {
        let mut dsp = Dsp::new();
        let frames = 4;
        let mut inputs = vec![vec![0.0f32; frames]; 10];
        for ch in 0..4 {
            inputs[ch].fill(0.25 * (ch as f32 + 1.0)); // 0.25, 0.5, 0.75, 1.0
        }
        let mut outputs = vec![vec![0.0f32; frames]; 10];
        dsp.process(&inputs, &mut outputs, frames, &ctx());
        assert!((outputs[0][0] - 2.5).abs() < 1e-6, "MERGE A should sum to 2.5, got {}", outputs[0][0]);
    }

    #[test]
    fn split_duplicates_the_single_input_to_all_four_outputs() {
        let mut dsp = Dsp::new();
        let frames = 4;
        let mut inputs = vec![vec![0.0f32; frames]; 10];
        inputs[4].fill(0.7); // SPLIT A IN
        let mut outputs = vec![vec![0.0f32; frames]; 10];
        dsp.process(&inputs, &mut outputs, frames, &ctx());
        for out in &outputs[1..5] {
            assert!((out[0] - 0.7).abs() < 1e-6, "every SPLIT A output should match its input exactly");
        }
    }

    #[test]
    fn merge_and_split_sections_are_independent() {
        let mut dsp = Dsp::new();
        let frames = 4;
        let mut inputs = vec![vec![0.0f32; frames]; 10];
        inputs[0].fill(1.0); // only MERGE A 1
        let mut outputs = vec![vec![0.0f32; frames]; 10];
        dsp.process(&inputs, &mut outputs, frames, &ctx());
        assert!((outputs[0][0] - 1.0).abs() < 1e-6);
        for out in &outputs[5..10] {
            assert_eq!(out[0], 0.0, "section B must be untouched by section A's input");
        }
    }
}
