use crate::devices;
use crate::graph::{DeviceId, Rack};

// Song model (UI side) and its compiled form for the audio thread. Tracks
// mirror the rack: every playable device gets one. The compiled song is a
// flat, beat-sorted note event list the engine walks with a cursor.

#[derive(Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Note {
    pub key: u8,
    /// Beats from clip start.
    pub start: f64,
    pub length: f64,
    pub velocity: f32,
}

#[derive(Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Clip {
    /// Absolute song position in beats.
    pub start: f64,
    pub length: f64,
    pub notes: Vec<Note>,
}

#[derive(Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Track {
    pub device: DeviceId,
    pub clips: Vec<Clip>,
    /// Snap/grid division for editing this track, in quarter-note beats
    /// (0.25 = 1/16). UI-only; doesn't affect playback.
    #[serde(default = "default_snap")]
    pub snap: f64,
    /// Deliver this track's notes as a SEQ CV/GATE injection into the
    /// target device's rear input (see devices::cv_to_note) instead of
    /// calling note_on/note_off on it directly. Off by default - direct
    /// dispatch is fully polyphonic; CV/Gate is a single pitch+gate pair
    /// and therefore monophonic (last note wins), same as real analog
    /// CV/Gate patching. Turn this on to test/use a Player (once one
    /// exists): re-point this track to the Player's device id instead of
    /// the instrument's, cable the Player's output to the instrument's SEQ
    /// CV/GATE input, and this track's notes flow in at the Player's own
    /// input. If the target device's SEQ CV/GATE input is already cabled
    /// to something (e.g. Matrix, for testing), that cable wins and this
    /// track's notes are simply not delivered to it - matching real
    /// hardware, where patching something into an input jack stops
    /// whatever implicitly drove it before.
    #[serde(default)]
    pub via_cv: bool,
}

pub fn default_snap() -> f64 {
    0.25 // 1/16
}

#[derive(Default, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Song {
    pub tracks: Vec<Track>,
}

impl Song {
    /// Mirror the rack: add tracks for new playable devices, drop tracks
    /// whose device is gone. Returns true if anything changed.
    pub fn sync_tracks(&mut self, rack: &Rack) -> bool {
        let mut changed = false;
        let playable: Vec<DeviceId> = rack
            .devices
            .iter()
            .filter(|d| devices::playable(d.kind))
            .map(|d| d.id)
            .collect();
        let before = self.tracks.len();
        self.tracks.retain(|t| playable.contains(&t.device));
        changed |= self.tracks.len() != before;
        for id in playable {
            if !self.tracks.iter().any(|t| t.device == id) {
                self.tracks.push(Track {
                    device: id,
                    clips: Vec::new(),
                    snap: default_snap(),
                    via_cv: false,
                });
                changed = true;
            }
        }
        changed
    }

    pub fn track_mut(&mut self, device: DeviceId) -> Option<&mut Track> {
        self.tracks.iter_mut().find(|t| t.device == device)
    }

    /// Flatten to a beat-sorted event list.
    pub fn compile(&self) -> Box<CompiledSong> {
        let mut events = Vec::new();
        for track in &self.tracks {
            for clip in &track.clips {
                for note in &clip.notes {
                    // Notes past the clip's (possibly shortened) end are
                    // kept in the data but don't play.
                    if note.start >= clip.length {
                        continue;
                    }
                    let on_beat = clip.start + note.start;
                    // Clamp note tails to the clip end.
                    let off_beat = (on_beat + note.length).min(clip.start + clip.length);
                    events.push(NoteEvent {
                        beat: on_beat,
                        device: track.device,
                        key: note.key,
                        velocity: note.velocity,
                        on: true,
                        via_cv: track.via_cv,
                    });
                    events.push(NoteEvent {
                        beat: off_beat,
                        device: track.device,
                        key: note.key,
                        velocity: 0.0,
                        on: false,
                        via_cv: track.via_cv,
                    });
                }
            }
        }
        events.sort_by(|a, b| a.beat.partial_cmp(&b.beat).unwrap());
        Box::new(CompiledSong { events })
    }
}

pub struct NoteEvent {
    pub beat: f64,
    pub device: DeviceId,
    pub key: u8,
    pub velocity: f32,
    pub on: bool,
    /// See `Track::via_cv`.
    pub via_cv: bool,
}

pub struct CompiledSong {
    pub events: Vec<NoteEvent>,
}
