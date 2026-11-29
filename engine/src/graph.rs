use crate::devices::{self, DeviceKind, PortKind};

// Rack model (UI side) and the compiled audio graph that gets swapped onto
// the audio thread. Compilation happens on the UI thread on every topology
// edit; the audio thread only ever moves Boxes around (no allocation).

pub type DeviceId = u64;

/// The Hardware Interface: the fixed device at the top of the rack. Its
/// inputs are the Main Mixer channels (8 stereo pairs) summed to the
/// speakers through the mixer strips.
pub const HARDWARE_ID: DeviceId = 0;
pub const MIXER_CHANNELS: usize = 8;
pub const HW_INPUTS: usize = MIXER_CHANNELS * 2;
pub const MAX_BLOCK: usize = 4096;

pub static HW_INPUT_SPECS: [devices::PortSpec; HW_INPUTS] = {
    use devices::{PortKind, PortSpec};
    macro_rules! p {
        ($n:literal) => {
            PortSpec {
                name: $n,
                kind: PortKind::Audio,
            }
        };
    }
    [
        p!("1 L"), p!("1 R"), p!("2 L"), p!("2 R"), p!("3 L"), p!("3 R"), p!("4 L"), p!("4 R"),
        p!("5 L"), p!("5 R"), p!("6 L"), p!("6 R"), p!("7 L"), p!("7 R"), p!("8 L"), p!("8 R"),
    ]
};

#[derive(Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct RackDevice {
    pub id: DeviceId,
    pub kind: DeviceKind,
    pub params: Vec<f32>,
    /// Sample file references, one per device sample slot (paths persist in
    /// the project like Reason patches; audio data lives in the SampleCache).
    #[serde(default)]
    pub samples: Vec<Option<std::path::PathBuf>>,
    /// Bumped whenever the device's content identity changes (sample slot
    /// edits, patch loads). A recompile only adopts a node's previous DSP
    /// state when id, kind AND revision match - otherwise the fresh DSP
    /// (with the new sample/patch) wins.
    #[serde(skip)]
    pub revision: u64,
    /// Name of the last patch/drumset loaded or saved, shown on the
    /// faceplate's patch display. Persists in projects.
    #[serde(default)]
    pub patch_name: Option<String>,
    /// True once settings have drifted from the loaded patch (any knob or
    /// sample edit). Shown as an asterisk on the patch display.
    #[serde(default)]
    pub patch_dirty: bool,
    /// Folded to a 1U strip (name + patch display only, front and rear) via
    /// the faceplate's fold arrow - lets a large panel (Multi Sampler, Dr.
    /// Octo Rex, Plugin Host, ...) get out of the way without deleting it.
    /// Persists in projects; old files default to false (fully expanded).
    #[serde(default)]
    pub collapsed: bool,
    /// VST3 plugin internal state for Plugin Host devices: base64 of the
    /// plugin's own opaque blob, captured at project/patch save time.
    /// Authoritative over `params` when restoring - a plugin's full state
    /// (loaded preset, wavetables, ...) is more than its exposed
    /// parameters. `None` for other device kinds and pre-blob files.
    #[serde(default)]
    pub plugin_state: Option<String>,
    /// User-given device name (right-click → Rename Device...), shown on
    /// the faceplate, track header, mixer strip, exports and plugin-editor
    /// window titles instead of the kind's stock name. Project-level
    /// identity, deliberately NOT part of patches. `None` = stock name.
    #[serde(default)]
    pub custom_name: Option<String>,
}

impl RackDevice {
    /// The name this device shows everywhere user-facing: the user's
    /// custom name if set, else the device kind's stock name.
    pub fn display_name(&self) -> &str {
        self.custom_name
            .as_deref()
            .filter(|n| !n.trim().is_empty())
            .unwrap_or_else(|| devices::name(self.kind))
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, serde::Serialize, serde::Deserialize)]
pub struct OutPort {
    pub device: DeviceId,
    pub port: usize,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, serde::Serialize, serde::Deserialize)]
pub struct InPort {
    pub device: DeviceId,
    pub port: usize,
}

#[derive(Clone, Copy, PartialEq, Debug, serde::Serialize, serde::Deserialize)]
pub struct Connection {
    pub from: OutPort,
    pub to: InPort,
}

#[derive(Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Rack {
    pub devices: Vec<RackDevice>,
    pub connections: Vec<Connection>,
    next_id: DeviceId,
}

impl Rack {
    pub fn new() -> Self {
        Self {
            devices: Vec::new(),
            connections: Vec::new(),
            next_id: HARDWARE_ID + 1,
        }
    }

    pub fn device(&self, id: DeviceId) -> Option<&RackDevice> {
        self.devices.iter().find(|d| d.id == id)
    }

    /// Repair devices loaded from older project files: pad params that
    /// gained new entries with their defaults, and size sample slot lists.
    pub fn normalize(&mut self) {
        for device in &mut self.devices {
            let defaults = devices::default_params(device.kind);
            if device.params.len() < defaults.len() {
                device
                    .params
                    .extend_from_slice(&defaults[device.params.len()..]);
            }
            device.samples.resize(devices::sample_slots(device.kind), None);
        }
    }

    fn port_kind_out(&self, port: OutPort) -> Option<PortKind> {
        let device = self.device(port.device)?;
        devices::outputs(device.kind).get(port.port).map(|s| s.kind)
    }

    fn port_kind_in(&self, port: InPort) -> Option<PortKind> {
        if port.device == HARDWARE_ID {
            return (port.port < HW_INPUTS).then_some(PortKind::Audio);
        }
        let device = self.device(port.device)?;
        devices::inputs(device.kind).get(port.port).map(|s| s.kind)
    }

    /// Creates the device and auto-routes its audio outputs to the first
    /// free Hardware Interface inputs, like Reason's auto-patching.
    pub fn add_device(&mut self, kind: DeviceKind) -> DeviceId {
        let id = self.next_id;
        self.next_id += 1;
        self.devices.push(RackDevice {
            id,
            kind,
            params: devices::default_params(kind),
            samples: vec![None; devices::sample_slots(kind)],
            revision: 0,
            patch_name: None,
            patch_dirty: false,
            collapsed: false,
            plugin_state: None,
            custom_name: None,
        });

        // Auto-route to the first completely free mixer channel pair.
        let outs = devices::outputs(kind);
        let has_stereo_audio = outs.len() >= 2
            && outs[0].kind == PortKind::Audio
            && outs[1].kind == PortKind::Audio;
        if has_stereo_audio {
            for channel in 0..MIXER_CHANNELS {
                let pair = [channel * 2, channel * 2 + 1];
                let free = pair.iter().all(|&p| {
                    !self.connections.iter().any(|c| {
                        c.to == InPort {
                            device: HARDWARE_ID,
                            port: p,
                        }
                    })
                });
                if free {
                    for (out_idx, &p) in pair.iter().enumerate() {
                        self.connections.push(Connection {
                            from: OutPort {
                                device: id,
                                port: out_idx,
                            },
                            to: InPort {
                                device: HARDWARE_ID,
                                port: p,
                            },
                        });
                    }
                    break;
                }
            }
        }
        id
    }

    pub fn remove_device(&mut self, id: DeviceId) {
        self.devices.retain(|d| d.id != id);
        self.connections
            .retain(|c| c.from.device != id && c.to.device != id);
    }

    /// Connects if the port kinds match and no cycle results. An input can
    /// only have one source; connecting replaces its existing cable.
    pub fn connect(&mut self, from: OutPort, to: InPort) -> bool {
        let (Some(out_kind), Some(in_kind)) = (self.port_kind_out(from), self.port_kind_in(to))
        else {
            return false;
        };
        if out_kind != in_kind || from.device == to.device {
            return false;
        }
        if self.would_cycle(from.device, to.device) {
            return false;
        }
        self.connections.retain(|c| c.to != to);
        self.connections.push(Connection { from, to });
        true
    }

    /// Removes every cable touching the given jack.
    pub fn disconnect_jack(&mut self, device: DeviceId, is_input: bool, port: usize) {
        self.connections.retain(|c| {
            if is_input {
                !(c.to.device == device && c.to.port == port)
            } else {
                !(c.from.device == device && c.from.port == port)
            }
        });
    }

    /// True if adding an edge from `from_dev` to `to_dev` would close a loop
    /// (i.e. `from_dev` is already reachable downstream of `to_dev`).
    fn would_cycle(&self, from_dev: DeviceId, to_dev: DeviceId) -> bool {
        let mut stack = vec![to_dev];
        let mut seen = vec![to_dev];
        while let Some(dev) = stack.pop() {
            if dev == from_dev {
                return true;
            }
            for c in &self.connections {
                if c.from.device == dev && !seen.contains(&c.to.device) {
                    seen.push(c.to.device);
                    stack.push(c.to.device);
                }
            }
        }
        false
    }

    /// Compiles the rack into a processable graph (topological order,
    /// preallocated buffers, fresh DSP initialised from current params).
    /// Sample-using devices resolve their slots through the cache (cached
    /// loads are cheap; first loads happen here on the UI thread).
    pub fn compile(
        &self,
        sample_rate: f64,
        cache: &mut crate::sample::SampleCache,
    ) -> Box<CompiledGraph> {
        // Kahn topological sort over real devices.
        let ids: Vec<DeviceId> = self.devices.iter().map(|d| d.id).collect();
        let mut in_degree: Vec<usize> = ids
            .iter()
            .map(|&id| {
                self.connections
                    .iter()
                    .filter(|c| c.to.device == id && c.from.device != c.to.device)
                    .count()
            })
            .collect();
        let mut queue: Vec<usize> = (0..ids.len()).filter(|&i| in_degree[i] == 0).collect();
        let mut order: Vec<usize> = Vec::with_capacity(ids.len());
        while let Some(i) = queue.pop() {
            order.push(i);
            for c in &self.connections {
                if c.from.device == ids[i]
                    && let Some(j) = ids.iter().position(|&id| id == c.to.device)
                {
                    in_degree[j] -= 1;
                    if in_degree[j] == 0 {
                        queue.push(j);
                    }
                }
            }
        }

        // Arena: one buffer per output port, in topo order.
        let mut arena: Vec<Vec<f32>> = Vec::new();
        let mut arena_of: Vec<(OutPort, usize)> = Vec::new();
        let mut nodes: Vec<CompiledNode> = Vec::new();
        for &i in &order {
            let device = &self.devices[i];
            let out_specs = devices::outputs(device.kind);
            let mut out_arena = Vec::with_capacity(out_specs.len());
            for port in 0..out_specs.len() {
                arena.push(vec![0.0; MAX_BLOCK]);
                let idx = arena.len() - 1;
                arena_of.push((
                    OutPort {
                        device: device.id,
                        port,
                    },
                    idx,
                ));
                out_arena.push(idx);
            }
            let in_specs = devices::inputs(device.kind);
            let in_arena = (0..in_specs.len())
                .map(|port| {
                    let to = InPort {
                        device: device.id,
                        port,
                    };
                    self.connections.iter().find(|c| c.to == to).and_then(|c| {
                        arena_of
                            .iter()
                            .find(|(p, _)| *p == c.from)
                            .map(|(_, idx)| *idx)
                    })
                })
                .collect();
            nodes.push(CompiledNode {
                id: device.id,
                kind: device.kind,
                revision: device.revision,
                dsp: devices::make_dsp(
                    device.kind,
                    device.id,
                    &device.params,
                    &device.samples,
                    device.plugin_state.as_deref(),
                    cache,
                    sample_rate,
                ),
                in_arena,
                in_scratch: vec![vec![0.0; MAX_BLOCK]; in_specs.len()],
                out_scratch: vec![vec![0.0; MAX_BLOCK]; out_specs.len()],
                out_arena,
                seq_override: None,
                output_peak: (0.0, 0.0),
            });
        }

        let master = std::array::from_fn(|port| {
            let to = InPort {
                device: HARDWARE_ID,
                port,
            };
            self.connections.iter().find(|c| c.to == to).and_then(|c| {
                arena_of
                    .iter()
                    .find(|(p, _)| *p == c.from)
                    .map(|(_, idx)| *idx)
            })
        });

        Box::new(CompiledGraph {
            nodes,
            arena,
            master,
        })
    }
}

// --- Compiled graph (audio thread) ---------------------------------------

/// Per-block context handed to every device (transport-synced devices need
/// tempo and position; `start_beats` is the position of the block's first
/// frame).
pub struct ProcessCtx {
    pub sample_rate: f64,
    pub tempo_bpm: f64,
    pub playing: bool,
    pub start_beats: f64,
}

pub trait DeviceDsp: Send {
    fn set_param(&mut self, index: usize, value: f32);
    fn note_on(&mut self, _note: u8, _velocity: f32) {}
    fn note_off(&mut self, _note: u8) {}
    /// Called when the transport stops - release everything held.
    fn all_notes_off(&mut self) {}
    /// Live pitch bend in semitones (bipolar, 0 = center). Instruments
    /// that can retune do; the default ignores it.
    fn pitch_bend(&mut self, _semitones: f32) {}
    /// Live MIDI controller, normalized 0..1 (cc 1 = mod wheel). The
    /// Plugin Host forwards every cc; native devices pick what they use.
    fn control(&mut self, _cc: u8, _value: f32) {}
    /// `inputs[p][0..frames]` are already filled (silent if unpatched);
    /// write `outputs[p][0..frames]`.
    fn process(
        &mut self,
        inputs: &[Vec<f32>],
        outputs: &mut [Vec<f32>],
        frames: usize,
        ctx: &ProcessCtx,
    );
}

pub struct CompiledNode {
    pub id: DeviceId,
    pub kind: DeviceKind,
    pub revision: u64,
    pub dsp: Box<dyn DeviceDsp>,
    in_arena: Vec<Option<usize>>,
    in_scratch: Vec<Vec<f32>>,
    out_scratch: Vec<Vec<f32>>,
    out_arena: Vec<usize>,
    /// A note currently held via `Track::via_cv` delivery (note, velocity),
    /// or `None` if no such note is held. Injected into this node's own
    /// SEQ CV/GATE input (ports 0/1) each block by `CompiledGraph::process`,
    /// but only when nothing is actually cabled into those ports; a real
    /// cable always wins, same as patching something into a hardware input
    /// jack. Set via `CompiledGraph::seq_note_on`/`seq_note_off`, never
    /// touched directly.
    seq_override: Option<(u8, f32)>,
    /// Peak of this node's own output ports 0/1 over the last block
    /// processed - only computed for kinds a rack faceplate wants to show a
    /// meter for (currently the two Line Mixers). Read via
    /// `CompiledGraph::nth_kind_output_peak`.
    output_peak: (f32, f32),
}

pub struct CompiledGraph {
    pub nodes: Vec<CompiledNode>,
    arena: Vec<Vec<f32>>,
    master: [Option<usize>; HW_INPUTS],
}

impl CompiledGraph {
    /// Migrate DSP state from the previous graph for devices that survived
    /// the edit (box swap only - RT-safe).
    pub fn adopt_state(&mut self, old: &mut CompiledGraph) {
        for node in &mut self.nodes {
            if let Some(prev) = old.nodes.iter_mut().find(|n| {
                n.id == node.id && n.kind == node.kind && n.revision == node.revision
            }) {
                std::mem::swap(&mut node.dsp, &mut prev.dsp);
            }
        }
    }

    /// Renders `frames` (<= MAX_BLOCK) into the arena. RT-safe.
    pub fn process(&mut self, frames: usize, ctx: &ProcessCtx) {
        for node in &mut self.nodes {
            for (port, src) in node.in_arena.iter().enumerate() {
                match src {
                    Some(idx) => node.in_scratch[port][..frames]
                        .copy_from_slice(&self.arena[*idx][..frames]),
                    None => node.in_scratch[port][..frames].fill(0.0),
                }
            }
            // `Track::via_cv` delivery: inject a held note as SEQ CV/GATE
            // (ports 0/1), but only if nothing is really cabled into them -
            // an actual cable (e.g. a Player, once one exists, or Matrix
            // for testing) always wins over this injection.
            if node.in_arena.len() >= 2 && node.in_arena[0].is_none() && node.in_arena[1].is_none()
            {
                let (cv, gate) = match node.seq_override {
                    Some((note, velocity)) => (devices::note_to_cv(note), velocity),
                    None => (0.0, 0.0),
                };
                node.in_scratch[0][..frames].fill(cv);
                node.in_scratch[1][..frames].fill(gate);
            }
            node.dsp
                .process(&node.in_scratch, &mut node.out_scratch, frames, ctx);
            if matches!(node.kind, DeviceKind::LineMixer | DeviceKind::LineMixer12)
                && node.out_scratch.len() >= 2
            {
                let peak = |ch: &[f32]| ch[..frames].iter().fold(0.0f32, |m, &s| m.max(s.abs()));
                node.output_peak = (peak(&node.out_scratch[0]), peak(&node.out_scratch[1]));
            }
            for (port, idx) in node.out_arena.iter().enumerate() {
                self.arena[*idx][..frames].copy_from_slice(&node.out_scratch[port][..frames]);
            }
        }
    }

    /// Holds this device's SEQ CV/GATE input at `note`'s pitch via
    /// `Track::via_cv` delivery (see `process`) - velocity doubles as the
    /// gate's level, same convention every SEQ CV/GATE-reading device
    /// already uses. A single (cv, gate) pair is inherently monophonic:
    /// a newer note simply replaces whatever was held (last-note
    /// priority), same as real analog CV/Gate hardware.
    pub fn seq_note_on(&mut self, device: DeviceId, note: u8, velocity: f32) {
        if let Some(node) = self.nodes.iter_mut().find(|n| n.id == device) {
            node.seq_override = Some((note, velocity.clamp(0.0, 1.0)));
        }
    }

    /// Releases this device's SEQ CV/GATE input - but only if `note` is the
    /// one currently held. If a newer, still-overlapping note has since
    /// taken over (see `seq_note_on`), a stale release for the note it
    /// superseded is correctly a no-op rather than wrongly killing the
    /// newer one.
    pub fn seq_note_off(&mut self, device: DeviceId, note: u8) {
        if let Some(node) = self.nodes.iter_mut().find(|n| n.id == device)
            && node.seq_override.is_some_and(|(held, _)| held == note)
        {
            node.seq_override = None;
        }
    }

    /// Releases every device's `via_cv`-held note - the SEQ CV/GATE
    /// equivalent of calling `all_notes_off` on every node, since that
    /// trait method doesn't touch `seq_override` (separate state).
    pub fn clear_seq_notes(&mut self) {
        for node in &mut self.nodes {
            node.seq_override = None;
        }
    }

    /// Hardware input port buffer after `process` (None = unpatched).
    /// Ports pair up as mixer channels: port = channel*2 + side.
    pub fn master(&self, port: usize) -> Option<&[f32]> {
        self.master[port].map(|idx| self.arena[idx].as_slice())
    }

    /// Stereo output peak of a specific device from the last block
    /// processed - `None` if it's not currently in the graph. Only
    /// meaningful for kinds `process` actually computes it for (currently
    /// the two Line Mixers); used for their rack-panel LED meters.
    pub fn device_output_peak(&self, id: DeviceId) -> Option<(f32, f32)> {
        self.nodes.iter().find(|node| node.id == id).map(|node| node.output_peak)
    }

    /// Ids of every node of `kind`, in graph (topological) order - used to
    /// assign each Line Mixer instance a stable meter slot for the
    /// duration of one audio callback (see `engine.rs`).
    pub fn ids_of_kind(&self, kind: DeviceKind) -> impl Iterator<Item = DeviceId> + '_ {
        self.nodes.iter().filter(move |node| node.kind == kind).map(|node| node.id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sample::SampleCache;

    fn ctx() -> ProcessCtx {
        ProcessCtx { sample_rate: 44100.0, tempo_bpm: 120.0, playing: true, start_beats: 0.0 }
    }

    #[test]
    fn display_name_prefers_custom_and_survives_serde() {
        let mut rack = Rack::new();
        let id = rack.add_device(DeviceKind::Synth);
        let device = rack.devices.iter_mut().find(|d| d.id == id).unwrap();
        assert_eq!(device.display_name(), "Poly Synth");
        device.custom_name = Some("Lead Wobble".into());
        assert_eq!(device.display_name(), "Lead Wobble");
        // Whitespace-only names fall back to the stock name.
        device.custom_name = Some("   ".into());
        assert_eq!(device.display_name(), "Poly Synth");
        device.custom_name = Some("Lead Wobble".into());

        // The name is project state: it must survive the .orsn serde cycle.
        let json = serde_json::to_string(&rack).unwrap();
        let restored: Rack = serde_json::from_str(&json).unwrap();
        assert_eq!(
            restored.devices.iter().find(|d| d.id == id).unwrap().display_name(),
            "Lead Wobble"
        );
    }

    fn synth_graph() -> (CompiledGraph, DeviceId) {
        let mut rack = Rack::new();
        let synth = rack.add_device(DeviceKind::Synth);
        let mut cache = SampleCache::default();
        let graph = rack.compile(44100.0, &mut cache);
        (*graph, synth)
    }

    fn any_nonzero(buf: &[f32]) -> bool {
        buf.iter().any(|&s| s.abs() > 1e-6)
    }

    fn peak(buf: &[f32]) -> f32 {
        buf.iter().fold(0.0f32, |m, &s| m.max(s.abs()))
    }

    fn render(graph: &mut CompiledGraph, frames: usize) -> bool {
        graph.process(frames, &ctx());
        let node = graph.nodes.iter().find(|n| n.kind == DeviceKind::Synth).unwrap();
        any_nonzero(&node.out_scratch[0][..frames])
    }

    fn render_peak(graph: &mut CompiledGraph, frames: usize) -> f32 {
        graph.process(frames, &ctx());
        let node = graph.nodes.iter().find(|n| n.kind == DeviceKind::Synth).unwrap();
        peak(&node.out_scratch[0][..frames])
    }

    #[test]
    fn seq_note_on_produces_audio_with_nothing_cabled_into_seq_input() {
        let (mut graph, synth) = synth_graph();
        graph.seq_note_on(synth, 60, 1.0);
        assert!(render(&mut graph, 512), "an injected SEQ CV/GATE note should produce audio");
    }

    #[test]
    fn seq_note_off_silences_the_held_note() {
        let (mut graph, synth) = synth_graph();
        graph.seq_note_on(synth, 60, 1.0);
        for _ in 0..10 {
            render(&mut graph, 512); // let the attack settle to sustain
        }
        let held_peak = render_peak(&mut graph, 512);
        graph.seq_note_off(synth, 60);
        // Many blocks (~5s) so the release envelope's exponential decay is
        // unambiguously past its old sustain level, not just "started".
        let mut released_peak = held_peak;
        for _ in 0..430 {
            released_peak = render_peak(&mut graph, 512);
        }
        assert!(
            released_peak < held_peak * 0.01,
            "releasing the held note should decay it well below its sustain level: held={held_peak}, released={released_peak}"
        );
    }

    #[test]
    fn a_stale_note_off_does_not_kill_a_newer_overlapping_note() {
        let (mut graph, synth) = synth_graph();
        graph.seq_note_on(synth, 60, 1.0); // first note
        graph.seq_note_on(synth, 64, 1.0); // second note takes over (monophonic)
        graph.seq_note_off(synth, 60); // stale release for the first note
        assert!(render(&mut graph, 512), "the second note must still be held after a stale release of the first");
    }

    #[test]
    fn line_mixer_output_peak_reflects_its_own_summed_audio() {
        let mut rack = Rack::new();
        let synth = rack.add_device(DeviceKind::Synth);
        let mixer = rack.add_device(DeviceKind::LineMixer);
        // Synth's stereo output -> Line Mixer channel 1 L/R.
        assert!(rack.connect(OutPort { device: synth, port: 0 }, InPort { device: mixer, port: 0 }));
        assert!(rack.connect(OutPort { device: synth, port: 1 }, InPort { device: mixer, port: 1 }));
        let mut cache = SampleCache::default();
        let mut graph = rack.compile(44100.0, &mut cache);

        assert_eq!(graph.ids_of_kind(DeviceKind::LineMixer).collect::<Vec<_>>(), vec![mixer]);
        assert_eq!(graph.device_output_peak(mixer), Some((0.0, 0.0)));
        // Not computed for kinds other than the two Line Mixers - a synth
        // producing plenty of audio still reads (0.0, 0.0) here.
        assert_eq!(graph.device_output_peak(synth), Some((0.0, 0.0)));

        graph.seq_note_on(synth, 60, 1.0);
        graph.process(512, &ctx());
        let (l, r) = graph.device_output_peak(mixer).unwrap();
        assert!(l > 1e-4 && r > 1e-4, "expected audible mixer output, got ({l}, {r})");
        assert_eq!(graph.device_output_peak(synth), Some((0.0, 0.0)));
    }

    #[test]
    fn a_real_cable_on_seq_cv_wins_over_the_injection() {
        let mut rack = Rack::new();
        let synth = rack.add_device(DeviceKind::Synth);
        let pulsar = rack.add_device(DeviceKind::Pulsar);
        // Pulsar's LFO1 CV output -> Synth's SEQ CV input.
        assert!(rack.connect(OutPort { device: pulsar, port: 0 }, InPort { device: synth, port: 0 }));
        let mut cache = SampleCache::default();
        let mut graph = rack.compile(44100.0, &mut cache);

        graph.seq_note_on(synth, 90, 1.0); // cv 0.5 if injected - Pulsar's sine starts near 0.0
        graph.process(4, &ctx());
        let node = graph.nodes.iter().find(|n| n.id == synth).unwrap();
        assert!(
            (node.in_scratch[0][0] - 0.5).abs() > 0.1,
            "a real cable into SEQ CV must win over the injected note, got {}",
            node.in_scratch[0][0]
        );
    }

    #[test]
    fn clear_seq_notes_releases_every_held_note() {
        let (mut graph, synth) = synth_graph();
        graph.seq_note_on(synth, 60, 1.0);
        graph.clear_seq_notes();
        for _ in 0..20 {
            graph.process(512, &ctx());
        }
        assert!(!render(&mut graph, 512), "clear_seq_notes should release everything");
    }
}
