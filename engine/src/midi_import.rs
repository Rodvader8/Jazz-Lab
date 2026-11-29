use crate::song::Note;
use midly::{MetaMessage, MidiMessage, Smf, Timing, TrackEventKind};
use std::collections::HashMap;

// MIDI import: the read-side counterpart to midi_export.rs, reusing the
// same `midly` crate. Parsing is pure data (no UI/Rack/Song mutation here -
// see app.rs's MidiImportDialog for the per-track device-assignment step
// this feeds into).

pub struct ImportedTrack {
    pub name: String,
    pub notes: Vec<Note>,
    /// Whole-bar length (using the file's time signature if it has one,
    /// else 4/4) covering every note, so the resulting clip doesn't cut
    /// off mid-bar.
    pub length_beats: f64,
}

pub struct ImportedMidi {
    pub tracks: Vec<ImportedTrack>,
    /// First tempo/time-signature meta event found, if any (across any
    /// track - conventionally track 0 in a `Format::Parallel` file).
    /// Pengo has no tempo/time-sig automation, so later changes in a
    /// multi-tempo file are ignored - the file is imported at one fixed
    /// tempo throughout, same limitation as playback.
    pub tempo_bpm: Option<f64>,
    pub time_sig: Option<(u32, u32)>,
}

pub fn parse(bytes: &[u8]) -> Result<ImportedMidi, String> {
    let smf = Smf::parse(bytes).map_err(|e| e.to_string())?;
    let ppq = match smf.header.timing {
        Timing::Metrical(t) => t.as_int() as f64,
        Timing::Timecode(..) => {
            return Err(
                "SMPTE-timecode MIDI files aren't supported (no musical tempo grid to import beats against)"
                    .into(),
            );
        }
    };

    let mut tempo_bpm = None;
    let mut time_sig = None;
    let mut tracks = Vec::new();

    for raw_track in &smf.tracks {
        let mut tick: i64 = 0;
        let mut name = None;
        let mut open: HashMap<u8, (i64, f32)> = HashMap::new();
        let mut notes = Vec::new();
        let mut max_end_tick: i64 = 0;
        // Sustain-pedal (CC64) baking: Pengo stores notes only, so the
        // pedal is folded into note lengths instead of being dropped - a
        // note released while the pedal is down keeps sounding (parked
        // here) until the pedal lifts or the same key is re-struck, which
        // is what a real piano does. Pedal state is per MIDI channel.
        let mut pedal_down = [false; 16];
        let mut sustained: HashMap<u8, (i64, f32, u8)> = HashMap::new();

        for ev in raw_track {
            tick += ev.delta.as_int() as i64;
            match ev.kind {
                TrackEventKind::Meta(MetaMessage::Tempo(us)) => {
                    if tempo_bpm.is_none() {
                        tempo_bpm = Some(60_000_000.0 / (us.as_int().max(1) as f64));
                    }
                }
                TrackEventKind::Meta(MetaMessage::TimeSignature(num, denom_pow2, ..)) => {
                    if time_sig.is_none() {
                        time_sig = Some((num as u32, 1u32 << denom_pow2));
                    }
                }
                TrackEventKind::Meta(MetaMessage::TrackName(bytes)) => {
                    let n = String::from_utf8_lossy(bytes).trim().to_string();
                    if !n.is_empty() {
                        name = Some(n);
                    }
                }
                TrackEventKind::Midi { channel, message } => match message {
                    MidiMessage::NoteOn { key, vel } if vel.as_int() > 0 => {
                        // Re-striking a key that's still ringing under the
                        // pedal ends that ring now (piano behaviour).
                        if let Some((start, velocity, _)) = sustained.remove(&key.as_int()) {
                            push_note(&mut notes, &mut max_end_tick, key.as_int(), start, tick, velocity, ppq);
                        }
                        // A second NoteOn on an already-held key implicitly
                        // ends the previous one here (standard MIDI
                        // semantics) rather than leaking an orphaned note.
                        if let Some((start, velocity)) = open.insert(key.as_int(), (tick, vel.as_int() as f32 / 127.0)) {
                            push_note(&mut notes, &mut max_end_tick, key.as_int(), start, tick, velocity, ppq);
                        }
                    }
                    MidiMessage::NoteOn { key, .. } | MidiMessage::NoteOff { key, .. } => {
                        if let Some((start, velocity)) = open.remove(&key.as_int()) {
                            if pedal_down[channel.as_int() as usize] {
                                sustained.insert(key.as_int(), (start, velocity, channel.as_int()));
                            } else {
                                push_note(&mut notes, &mut max_end_tick, key.as_int(), start, tick, velocity, ppq);
                            }
                        }
                    }
                    // CC64 sustain: >= 64 is down, < 64 is up (the MIDI
                    // convention; half-pedal values bake as full sustain).
                    MidiMessage::Controller { controller, value } if controller.as_int() == 64 => {
                        let ch = channel.as_int();
                        if value.as_int() >= 64 {
                            pedal_down[ch as usize] = true;
                        } else {
                            pedal_down[ch as usize] = false;
                            sustained.retain(|&key, &mut (start, velocity, note_ch)| {
                                if note_ch == ch {
                                    push_note(&mut notes, &mut max_end_tick, key, start, tick, velocity, ppq);
                                    false
                                } else {
                                    true
                                }
                            });
                        }
                    }
                    _ => {}
                },
                _ => {}
            }
        }
        // Safety net for a malformed file with unmatched note-ons (or a
        // pedal that never lifts): close them at the track's last tick
        // rather than silently dropping them.
        for (key, (start, velocity)) in open {
            push_note(&mut notes, &mut max_end_tick, key, start, tick, velocity, ppq);
        }
        for (key, (start, velocity, _)) in sustained {
            push_note(&mut notes, &mut max_end_tick, key, start, tick, velocity, ppq);
        }
        if notes.is_empty() {
            continue;
        }
        notes.sort_by(|a, b| a.start.partial_cmp(&b.start).unwrap());

        let (num, den) = time_sig.unwrap_or((4, 4));
        let bar_beats = num as f64 * 4.0 / den.max(1) as f64;
        let raw_len = max_end_tick as f64 / ppq;
        let length_beats = (raw_len / bar_beats).ceil().max(1.0) * bar_beats;
        let track_number = tracks.len() + 1;
        tracks.push(ImportedTrack {
            name: name.unwrap_or_else(|| format!("Track {track_number}")),
            notes,
            length_beats,
        });
    }

    if tracks.is_empty() {
        return Err("no notes found in this MIDI file".into());
    }
    Ok(ImportedMidi { tracks, tempo_bpm, time_sig })
}

#[allow(clippy::too_many_arguments)]
fn push_note(notes: &mut Vec<Note>, max_end_tick: &mut i64, key: u8, start_tick: i64, end_tick: i64, velocity: f32, ppq: f64) {
    *max_end_tick = (*max_end_tick).max(end_tick);
    let start = start_tick as f64 / ppq;
    let end = end_tick as f64 / ppq;
    notes.push(Note {
        key,
        start,
        length: (end - start).max(1.0 / 128.0),
        velocity,
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::devices::DeviceKind;
    use crate::graph::Rack;
    use crate::song::{Clip, Song, Track};

    #[test]
    fn round_trips_through_export() {
        let mut rack = Rack::new();
        let synth = rack.add_device(DeviceKind::Synth);
        let mut song = Song::default();
        song.tracks.push(Track {
            device: synth,
            clips: vec![Clip {
                start: 4.0,
                length: 8.0,
                notes: vec![
                    Note { key: 60, start: 0.0, length: 1.0, velocity: 1.0 },
                    Note { key: 64, start: 2.0, length: 1.5, velocity: 0.6 },
                ],
            }],
            snap: crate::song::default_snap(),
            via_cv: false,
        });

        let path = std::env::temp_dir().join("pengo_midi_import_roundtrip_test.mid");
        crate::midi_export::export_song(&rack, &song, 128.0, (4, 4), &path).expect("export");
        let bytes = std::fs::read(&path).expect("read back");
        std::fs::remove_file(&path).ok();

        let imported = parse(&bytes).expect("parse");
        assert_eq!(imported.tracks.len(), 1);
        assert!((imported.tempo_bpm.unwrap() - 128.0).abs() < 0.01);
        assert_eq!(imported.time_sig, Some((4, 4)));

        let mut notes = imported.tracks[0].notes.clone();
        notes.sort_by_key(|n| n.key);
        assert_eq!(notes.len(), 2);
        // Export resolves clip-relative notes to absolute song beats
        // (clip.start=4.0 + note.start); import has no clip of its own
        // yet, so these come back as absolute positions too - the
        // eventual containing clip starts at beat 0, so numerically these
        // ARE the clip-relative positions once wrapped in that clip.
        assert_eq!(notes[0].key, 60);
        assert!((notes[0].start - 4.0).abs() < 0.01);
        assert!((notes[0].length - 1.0).abs() < 0.01);
        assert_eq!(notes[1].key, 64);
        assert!((notes[1].start - 6.0).abs() < 0.01);
        assert!((notes[1].length - 1.5).abs() < 0.01);
        assert!((notes[1].velocity - 0.6).abs() < 0.02);
    }

    /// Build a single-track SMF (480 ppq) from (delta, channel, message).
    #[cfg(test)]
    fn smf_of(events: &[(u32, u8, midly::MidiMessage)]) -> Vec<u8> {
        use midly::{Format, Header, Smf, Timing as MTiming, TrackEvent, TrackEventKind as TEK};
        let mut smf = Smf::new(Header::new(Format::SingleTrack, MTiming::Metrical(480.into())));
        let mut track: Vec<TrackEvent> = events
            .iter()
            .map(|&(delta, channel, message)| TrackEvent {
                delta: delta.into(),
                kind: TEK::Midi { channel: channel.into(), message },
            })
            .collect();
        track.push(TrackEvent {
            delta: 0.into(),
            kind: TEK::Meta(midly::MetaMessage::EndOfTrack),
        });
        smf.tracks.push(track);
        let mut bytes = Vec::new();
        smf.write(&mut bytes).unwrap();
        bytes
    }

    fn cc(controller: u8, value: u8) -> midly::MidiMessage {
        midly::MidiMessage::Controller { controller: controller.into(), value: value.into() }
    }
    fn on(key: u8, vel: u8) -> midly::MidiMessage {
        midly::MidiMessage::NoteOn { key: key.into(), vel: vel.into() }
    }
    fn off(key: u8) -> midly::MidiMessage {
        midly::MidiMessage::NoteOff { key: key.into(), vel: 0.into() }
    }

    /// 480 ppq: 480 ticks = 1 beat. Pedal down, note released after half a
    /// beat, pedal lifts at beat 2 - the note must ring the full 2 beats.
    #[test]
    fn sustain_pedal_extends_released_notes_to_pedal_lift() {
        let bytes = smf_of(&[
            (0, 0, cc(64, 127)),
            (0, 0, on(60, 100)),
            (240, 0, off(60)),
            (720, 0, cc(64, 0)),
        ]);
        let imported = parse(&bytes).expect("parse");
        let notes = &imported.tracks[0].notes;
        assert_eq!(notes.len(), 1);
        assert!((notes[0].start - 0.0).abs() < 1e-9);
        assert!((notes[0].length - 2.0).abs() < 1e-9, "length {} != 2.0 beats", notes[0].length);
    }

    /// Re-striking a key that's ringing under the pedal ends the ring at
    /// the re-strike (piano behaviour), and the new instance then rings to
    /// the pedal lift.
    #[test]
    fn restrike_under_pedal_ends_the_ringing_note() {
        let bytes = smf_of(&[
            (0, 0, cc(64, 127)),
            (0, 0, on(60, 100)),
            (240, 0, off(60)),  // rings on under pedal
            (240, 0, on(60, 90)), // re-strike at beat 1 ends the ring
            (240, 0, off(60)),  // rings again
            (240, 0, cc(64, 0)), // pedal lifts at beat 2
        ]);
        let imported = parse(&bytes).expect("parse");
        let mut notes = imported.tracks[0].notes.clone();
        notes.sort_by(|a, b| a.start.partial_cmp(&b.start).unwrap());
        assert_eq!(notes.len(), 2);
        assert!((notes[0].start - 0.0).abs() < 1e-9);
        assert!((notes[0].length - 1.0).abs() < 1e-9, "first ring ends at the re-strike");
        assert!((notes[1].start - 1.0).abs() < 1e-9);
        assert!((notes[1].length - 1.0).abs() < 1e-9, "second ring ends at pedal lift");
    }

    /// The pedal is per MIDI channel: channel 1's pedal must not extend a
    /// channel 0 note. A pedal that never lifts closes at track end.
    #[test]
    fn pedal_is_per_channel_and_unlifted_pedal_closes_at_track_end() {
        let bytes = smf_of(&[
            (0, 1, cc(64, 127)),   // pedal down on ch1 only
            (0, 0, on(60, 100)),
            (240, 0, off(60)),     // ch0 note: normal release
            (0, 1, on(64, 100)),
            (240, 1, off(64)),     // ch1 note rings under ch1 pedal...
            (480, 1, on(65, 80)),  // ...track continues to tick 960
            (0, 1, off(65)),
        ]);
        let imported = parse(&bytes).expect("parse");
        let mut notes = imported.tracks[0].notes.clone();
        notes.sort_by_key(|n| n.key);
        assert_eq!(notes.len(), 3);
        assert!((notes[0].length - 0.5).abs() < 1e-9, "ch0 note must NOT be extended by ch1's pedal");
        assert!((notes[1].length - (960.0 - 240.0) / 480.0).abs() < 1e-9, "ch1 ring closes at track end");
    }

    #[test]
    fn overlapping_note_on_for_the_same_key_closes_the_first() {
        use midly::{Header, Format, Timing as MTiming, Smf, TrackEvent, TrackEventKind as TEK, MidiMessage as MM};
        let mut smf = Smf::new(Header::new(Format::SingleTrack, MTiming::Metrical(480.into())));
        smf.tracks.push(vec![
            TrackEvent { delta: 0.into(), kind: TEK::Midi { channel: 0.into(), message: MM::NoteOn { key: 60.into(), vel: 100.into() } } },
            TrackEvent { delta: 240.into(), kind: TEK::Midi { channel: 0.into(), message: MM::NoteOn { key: 60.into(), vel: 90.into() } } },
            TrackEvent { delta: 240.into(), kind: TEK::Midi { channel: 0.into(), message: MM::NoteOff { key: 60.into(), vel: 0.into() } } },
            TrackEvent { delta: 0.into(), kind: TEK::Meta(midly::MetaMessage::EndOfTrack) },
        ]);
        let mut bytes = Vec::new();
        smf.write(&mut bytes).unwrap();

        let imported = parse(&bytes).expect("parse");
        assert_eq!(imported.tracks[0].notes.len(), 2, "the re-triggered note-on must close the first note, not merge/drop it");
    }
}
