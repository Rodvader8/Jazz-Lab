use crate::graph::{MIXER_CHANNELS, Rack};
use crate::mixer_ui::MixerState;
use crate::sample::SampleCache;
use crate::song::Song;
use std::path::Path;

// Offline WAV export. Renders the song through a freshly compiled graph
// (independent of the live engine) applying the Main Mixer strip settings,
// then writes 16-bit PCM. The strip math mirrors engine.rs's ChannelStrip
// sum - keep the two in sync if the mixer model changes.

const BLOCK: usize = 512;
/// Extra render time after the last event so delay/reverb tails ring out.
const TAIL_SECONDS: f64 = 2.0;

pub struct ExportSpec<'a> {
    pub rack: &'a Rack,
    pub song: &'a Song,
    pub mixer: &'a MixerState,
    pub tempo_bpm: f64,
    pub sample_rate: f64,
    /// Render from beat 0 to here (song content end, in quarter beats).
    pub end_beats: f64,
}

/// A custom device name can contain anything - keep stem filenames safe.
fn sanitize_filename(name: &str) -> String {
    name.chars()
        .map(|c| if matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') { '-' } else { c })
        .collect()
}

/// Name for a stem file: "CH3 Poly Synth 2".
fn stem_label(rack: &Rack, channel: usize) -> Option<String> {
    let to = crate::graph::InPort {
        device: crate::graph::HARDWARE_ID,
        port: channel * 2,
    };
    let conn = rack.connections.iter().find(|c| c.to == to)?;
    let device = rack.device(conn.from.device)?;
    Some(format!(
        "CH{} {} {}",
        channel + 1,
        sanitize_filename(device.display_name()),
        device.id
    ))
}

/// Render the mix to `path`. With `stems`, also writes one WAV per
/// connected mixer channel next to it (post-fader/pan/mute, pre-master -
/// standard stems), named "<base> - CH<n> <device>.wav". Returns the list
/// of files written. Everything renders in a single pass.
pub fn render_wav(
    spec: &ExportSpec,
    cache: &mut SampleCache,
    path: &Path,
    stems: bool,
) -> Result<Vec<std::path::PathBuf>, String> {
    let mut graph = spec.rack.compile(spec.sample_rate, cache);
    let compiled = spec.song.compile();

    // Static strip gains (offline render doesn't need smoothing).
    let any_solo = spec.mixer.solos.iter().any(|s| *s);
    let strip_gains: Vec<(f32, f32)> = (0..MIXER_CHANNELS)
        .map(|c| {
            let audible = !spec.mixer.mutes[c] && (!any_solo || spec.mixer.solos[c]);
            if !audible {
                return (0.0, 0.0);
            }
            // Master fader applied at the mix sum, not here, so stems are
            // pre-master (standard stem convention).
            let angle = (spec.mixer.pans[c] + 1.0) * std::f32::consts::FRAC_PI_4;
            let gain = spec.mixer.levels[c];
            (
                gain * angle.cos() * std::f32::consts::SQRT_2,
                gain * angle.sin() * std::f32::consts::SQRT_2,
            )
        })
        .collect();

    let beats_per_sample = spec.tempo_bpm / 60.0 / spec.sample_rate;
    let song_frames = (spec.end_beats / beats_per_sample).ceil() as usize;
    let tail_frames = (TAIL_SECONDS * spec.sample_rate) as usize;
    let total_frames = song_frames + tail_frames;

    let writer_spec = hound::WavSpec {
        channels: 2,
        sample_rate: spec.sample_rate as u32,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut writer =
        hound::WavWriter::create(path, writer_spec).map_err(|e| e.to_string())?;
    let mut written = vec![path.to_path_buf()];

    // One optional stem writer per connected mixer channel.
    let mut stem_writers: Vec<Option<hound::WavWriter<_>>> = Vec::new();
    if stems {
        let base = path.with_extension("");
        let base_str = base.to_string_lossy().into_owned();
        for c in 0..MIXER_CHANNELS {
            let writer = match stem_label(spec.rack, c) {
                Some(label) => {
                    let stem_path =
                        std::path::PathBuf::from(format!("{base_str} - {label}.wav"));
                    let w = hound::WavWriter::create(&stem_path, writer_spec)
                        .map_err(|e| e.to_string())?;
                    written.push(stem_path);
                    Some(w)
                }
                None => None,
            };
            stem_writers.push(writer);
        }
    }

    let mut cursor = 0usize;
    let mut frame = 0usize;
    while frame < total_frames {
        let block = BLOCK.min(total_frames - frame);
        let start_beats = frame as f64 * beats_per_sample;
        let end_of_block = (frame + block) as f64 * beats_per_sample;
        // The tail keeps processing (tails ring out) but the transport is
        // "stopped" so pattern devices fall silent.
        let in_song = frame < song_frames;

        if in_song {
            while let Some(event) = compiled.events.get(cursor) {
                if event.beat >= end_of_block {
                    break;
                }
                if let Some(node) = graph.nodes.iter_mut().find(|n| n.id == event.device) {
                    if event.on {
                        node.dsp.note_on(event.key, event.velocity);
                    } else {
                        node.dsp.note_off(event.key);
                    }
                }
                cursor += 1;
            }
        } else if frame == song_frames {
            for node in graph.nodes.iter_mut() {
                node.dsp.all_notes_off();
            }
        }

        let ctx = crate::graph::ProcessCtx {
            sample_rate: spec.sample_rate,
            tempo_bpm: spec.tempo_bpm,
            playing: in_song,
            start_beats,
        };
        graph.process(block, &ctx);

        for i in 0..block {
            let mut mix = [0.0f32; 2];
            for (c, (gl, gr)) in strip_gains.iter().enumerate() {
                let l = graph.master(c * 2).map(|b| b[i]).unwrap_or(0.0) * gl;
                let r = graph.master(c * 2 + 1).map(|b| b[i]).unwrap_or(0.0) * gr;
                mix[0] += l;
                mix[1] += r;
                if let Some(Some(stem)) = stem_writers.get_mut(c) {
                    for s in [l, r] {
                        let v = (s.clamp(-1.0, 1.0) * i16::MAX as f32) as i16;
                        stem.write_sample(v).map_err(|e| e.to_string())?;
                    }
                }
            }
            for s in mix {
                let v = (s * spec.mixer.master).clamp(-1.0, 1.0);
                writer
                    .write_sample((v * i16::MAX as f32) as i16)
                    .map_err(|e| e.to_string())?;
            }
        }
        frame += block;
    }

    writer.finalize().map_err(|e| e.to_string())?;
    for stem in stem_writers.into_iter().flatten() {
        stem.finalize().map_err(|e| e.to_string())?;
    }
    Ok(written)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::devices::DeviceKind;
    use crate::song::{Clip, Note, Track};

    #[test]
    fn export_renders_audible_wav() {
        let mut rack = Rack::new();
        let synth = rack.add_device(DeviceKind::Synth);
        let mut song = Song::default();
        song.tracks.push(Track {
            device: synth,
            clips: vec![Clip {
                start: 0.0,
                length: 4.0,
                notes: vec![Note {
                    key: 60,
                    start: 0.0,
                    length: 2.0,
                    velocity: 1.0,
                }],
            }],
            snap: crate::song::default_snap(),
            via_cv: false,
        });

        let path = std::env::temp_dir().join("pengo_export_test.wav");
        let spec = ExportSpec {
            rack: &rack,
            song: &song,
            mixer: &MixerState::default(),
            tempo_bpm: 120.0,
            sample_rate: 44100.0,
            end_beats: 4.0,
        };
        let files =
            render_wav(&spec, &mut SampleCache::default(), &path, true).expect("render");
        // Mix + one stem (the synth on channel 1).
        assert_eq!(files.len(), 2, "expected mix + 1 stem, got {files:?}");

        for file in &files {
            let mut reader = hound::WavReader::open(file).expect("open wav");
            let spec_read = reader.spec();
            assert_eq!(spec_read.channels, 2);
            assert_eq!(spec_read.sample_rate, 44100);
            let peak = reader
                .samples::<i16>()
                .map(|s| s.unwrap().unsigned_abs())
                .max()
                .unwrap_or(0);
            // 2 s note at full velocity: clearly audible in mix and stem.
            assert!(
                peak > 2000,
                "{} nearly silent (peak {peak})",
                file.display()
            );
        }
        for file in files {
            std::fs::remove_file(file).ok();
        }
    }
}
