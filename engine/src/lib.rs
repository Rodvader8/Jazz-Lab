//! Pengo as a library.
//!
//! The crate is both a binary (the DAW) and a library, so other tools can
//! drive the same engine without duplicating it. Jazz Lab Player is the first:
//! it links this, never calls `eframe::run_native`, and is therefore headless.
//! The device modules carry their own UI code, but linking egui without
//! opening a window costs only compile time.

pub mod app;
pub mod devices;
pub mod editor;
pub mod engine;
pub mod export;
pub mod graph;
pub mod midi_export;
pub mod midi_import;
pub mod midi_input;
pub mod mixer_ui;
pub mod plugin_host;
pub mod project;
pub mod rack_ui;
pub mod sample;
pub mod seq_ui;
pub mod song;
pub mod theme;
pub mod transport;
pub mod undo;
pub mod widgets;

/// The Pengo logo, optimised to 500x500 webp - the app's one embedded
/// raster asset (everything else in the UI is painted procedurally).
const LOGO_BYTES: &[u8] = include_bytes!("../assets/pengo-logo.webp");

/// Decodes the embedded logo to RGBA8. Cheap enough to call more than
/// once (a few hundred KB, decoded on the UI thread at startup/first
/// frame - never on the audio thread).
pub fn load_logo() -> image::RgbaImage {
    image::load_from_memory(LOGO_BYTES)
        .expect("embedded logo should decode")
        .to_rgba8()
}
