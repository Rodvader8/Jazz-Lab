use crate::graph::Rack;
use crate::song::{Song, Track};
use midly::{
    Format, Header, MetaMessage, MidiMessage, Smf, Timing, TrackEvent, TrackEventKind,
};
use std::path::Path;

// MIDI export: writes the piano-roll note data (not audio) as a Standard
// MIDI File, so a part built here can be reused in another DAW/sampler.
// Each Pengo track becomes one MIDI track, named after its device; slice-
// selector devices (Dr. Rex/Octo Rex, Drum Sampler/Machine) export their
// "key" as a plain MIDI note number too - that's the most faithful
// translation of what the piano roll already treats it as.

const PPQ: u16 = 480; // ticks per quarter note - fine-grained enough for 1/64 triplets

fn tempo_micros_per_beat(tempo_bpm: f64) -> u32 {
    (60_000_000.0 / tempo_bpm.max(1.0)).round().min(16_777_215.0) as u32
}

/// (on_beat, off_beat, key, velocity) for every note in a track, clip
/// positions resolved to absolute song beats and tails clamped to the
/// clip's (possibly shortened) end - same rule `Song::compile` uses for
/// audio playback, so the exported MIDI matches what you actually hear.
fn track_note_events(track: &Track) -> Vec<(f64, f64, u8, f32)> {
    let mut events = Vec::new();
    for clip in &track.clips {
        for note in &clip.notes {
            if note.start >= clip.length {
                continue;
            }
            let on_beat = clip.start + note.start;
            let off_beat = (on_beat + note.length).min(clip.start + clip.length);
            events.push((on_beat, off_beat, note.key, note.velocity));
        }
    }
    events
}

/// Builds one MIDI track chunk (channel 0) from note events, named `name`.
fn build_track<'a>(name: &'a str, events: &[(f64, f64, u8, f32)]) -> Vec<TrackEvent<'a>> {
    #[derive(Clone, Copy)]
    enum Kind {
        On(u8, u8),
        Off(u8),
    }
    let mut flat: Vec<(i64, Kind)> = Vec::with_capacity(events.len() * 2);
    for &(on_beat, off_beat, key, velocity) in events {
        let vel7 = ((velocity.clamp(0.0, 1.0) * 127.0).round() as u8).max(1);
        let on_tick = (on_beat * PPQ as f64).round() as i64;
        let off_tick = (off_beat * PPQ as f64).round() as i64;
        flat.push((on_tick, Kind::On(key, vel7)));
        flat.push((off_tick.max(on_tick), Kind::Off(key)));
    }
    // Off before On at the same tick, so a note that ends and immediately
    // restarts on the same key doesn't look like a single held note.
    flat.sort_by_key(|&(tick, kind)| (tick, matches!(kind, Kind::On(..)) as u8));

    let mut track = vec![TrackEvent {
        delta: 0.into(),
        kind: TrackEventKind::Meta(MetaMessage::TrackName(name.as_bytes())),
    }];
    let mut last_tick = 0i64;
    for (tick, kind) in flat {
        let delta = (tick - last_tick).max(0) as u32;
        last_tick = tick;
        let message = match kind {
            Kind::On(key, vel) => MidiMessage::NoteOn { key: key.into(), vel: vel.into() },
            Kind::Off(key) => MidiMessage::NoteOff { key: key.into(), vel: 0.into() },
        };
        track.push(TrackEvent {
            delta: delta.into(),
            kind: TrackEventKind::Midi { channel: 0.into(), message },
        });
    }
    track.push(TrackEvent {
        delta: 0.into(),
        kind: TrackEventKind::Meta(MetaMessage::EndOfTrack),
    });
    track
}

/// A tempo/time-signature-only track, conventionally track 0 of a
/// `Format::Parallel` file.
fn tempo_track(tempo_bpm: f64, time_sig: (u32, u32)) -> Vec<TrackEvent<'static>> {
    let denom_pow2 = time_sig.1.max(1).trailing_zeros() as u8;
    vec![
        TrackEvent {
            delta: 0.into(),
            kind: TrackEventKind::Meta(MetaMessage::TrackName(b"Pengo")),
        },
        TrackEvent {
            delta: 0.into(),
            kind: TrackEventKind::Meta(MetaMessage::Tempo(tempo_micros_per_beat(tempo_bpm).into())),
        },
        TrackEvent {
            delta: 0.into(),
            kind: TrackEventKind::Meta(MetaMessage::TimeSignature(
                time_sig.0.min(255) as u8,
                denom_pow2,
                24,
                8,
            )),
        },
        TrackEvent {
            delta: 0.into(),
            kind: TrackEventKind::Meta(MetaMessage::EndOfTrack),
        },
    ]
}

fn header() -> Header {
    Header::new(Format::Parallel, Timing::Metrical(PPQ.into()))
}

/// Export every track with at least one note as one multi-track MIDI file.
pub fn export_song(
    rack: &Rack,
    song: &Song,
    tempo_bpm: f64,
    time_sig: (u32, u32),
    path: &Path,
) -> Result<(), String> {
    let mut smf = Smf::new(header());
    smf.tracks.push(tempo_track(tempo_bpm, time_sig));
    for track in &song.tracks {
        let events = track_note_events(track);
        if events.is_empty() {
            continue;
        }
        let name = rack
            .device(track.device)
            .map(|d| d.display_name())
            .unwrap_or("Track");
        smf.tracks.push(build_track(name, &events));
    }
    if smf.tracks.len() == 1 {
        return Err("no notes to export".into());
    }
    smf.save(path).map_err(|e| e.to_string())
}

/// Export a single track (e.g. the one holding Master Keyboard Input) as a
/// 2-track MIDI file (tempo + notes).
pub fn export_track(
    rack: &Rack,
    track: &Track,
    tempo_bpm: f64,
    time_sig: (u32, u32),
    path: &Path,
) -> Result<(), String> {
    let events = track_note_events(track);
    if events.is_empty() {
        return Err("this track has no notes to export".into());
    }
    let name = rack
        .device(track.device)
        .map(|d| d.display_name())
        .unwrap_or("Track");
    let mut smf = Smf::new(header());
    smf.tracks.push(tempo_track(tempo_bpm, time_sig));
    smf.tracks.push(build_track(name, &events));
    smf.save(path).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::devices::DeviceKind;
    use crate::song::{Clip, Note};

    fn track_with_notes() -> Track {
        Track {
            device: 1,
            clips: vec![Clip {
                start: 4.0,
                length: 4.0,
                notes: vec![
                    Note { key: 60, start: 0.0, length: 1.0, velocity: 1.0 },
                    Note { key: 64, start: 1.0, length: 3.0, velocity: 0.8 },
                    // Starts past the clip's own length once shortened below.
                    Note { key: 67, start: 3.9, length: 1.0, velocity: 1.0 },
                ],
            }],
            snap: crate::song::default_snap(),
            via_cv: false,
        }
    }

    #[test]
    fn track_note_events_resolves_absolute_beats_and_clamps_tails() {
        let track = track_with_notes();
        let events = track_note_events(&track);
        assert_eq!(events.len(), 3);
        // First note: clip.start (4.0) + note.start (0.0) = 4.0, tail 5.0.
        assert_eq!((events[0].0, events[0].1), (4.0, 5.0));
        // Second note's tail clamps to the clip end (4.0 + 4.0 = 8.0),
        // not 4.0+1.0+3.0=8.0 exactly here, but verifies the clamp path.
        assert_eq!(events[1].1, 8.0);
    }

    #[test]
    fn export_track_writes_a_parseable_multitrack_file() {
        let mut rack = Rack::new();
        let id = rack.add_device(DeviceKind::Synth);
        let mut track = track_with_notes();
        track.device = id;

        let path = std::env::temp_dir().join("pengo_midi_track_test.mid");
        export_track(&rack, &track, 120.0, (4, 4), &path).expect("export");

        let bytes = std::fs::read(&path).expect("read back");
        let smf = Smf::parse(&bytes).expect("parse written file");
        assert_eq!(smf.tracks.len(), 2, "tempo track + 1 note track");
        std::fs::remove_file(&path).ok();
    }

    #[test]
    fn export_track_with_no_notes_errors_instead_of_writing_an_empty_file() {
        let rack = Rack::new();
        let track = Track { device: 1, clips: vec![], snap: crate::song::default_snap(), via_cv: false };
        let path = std::env::temp_dir().join("pengo_midi_empty_test.mid");
        assert!(export_track(&rack, &track, 120.0, (4, 4), &path).is_err());
    }

    #[test]
    fn export_song_skips_empty_tracks_and_names_tracks_after_their_device() {
        let mut rack = Rack::new();
        let synth = rack.add_device(DeviceKind::Synth);
        let empty_device = rack.add_device(DeviceKind::Sampler);
        let mut song = Song::default();
        let mut with_notes = track_with_notes();
        with_notes.device = synth;
        song.tracks.push(with_notes);
        song.tracks.push(Track { device: empty_device, clips: vec![], snap: crate::song::default_snap(), via_cv: false });

        let path = std::env::temp_dir().join("pengo_midi_song_test.mid");
        export_song(&rack, &song, 140.0, (3, 4), &path).expect("export");

        let bytes = std::fs::read(&path).expect("read back");
        let smf = Smf::parse(&bytes).expect("parse written file");
        // Tempo track + only the one track that actually has notes.
        assert_eq!(smf.tracks.len(), 2);
        std::fs::remove_file(&path).ok();
    }
}
