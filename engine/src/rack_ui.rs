use crate::devices::{self, DeviceKind, PortKind};
use crate::engine::EngineHandle;
use crate::graph::{DeviceId, HARDWARE_ID, InPort, OutPort, Rack};
use crate::sample::SampleCache;
use crate::theme;
use crate::widgets;
use egui::{Color32, Pos2, Rect, RichText, Sense, Stroke, Ui, UiBuilder, vec2};
use std::collections::HashMap;

pub const RACK_UNIT: f32 = 70.0;
const RAIL_WIDTH: f32 = 28.0;
const JACK_HIT_RADIUS: f32 = 17.0;

#[derive(Clone, Copy)]
enum DragSource {
    Out(OutPort, PortKind),
    In(InPort, PortKind),
}

#[derive(Clone, Copy)]
struct JackInfo {
    device: DeviceId,
    is_input: bool,
    port: usize,
    kind: PortKind,
    center: Pos2,
}

#[derive(Default)]
pub struct RackUi {
    pub rear: bool,
    /// Device holding Master Keyboard Input (click a faceplate to select).
    pub selected: Option<DeviceId>,
    drag_from: Option<DragSource>,
    jacks: Vec<JackInfo>,
    /// Pengo logo texture, lazily uploaded once on the first frame.
    logo: Option<egui::TextureHandle>,
    /// Hardware Interface's stereo output meter (fall ballistics), reusing
    /// the Main Mixer's post-master-fader peak - "what's ultimately coming
    /// out of the rack", visible without switching to the Mixer view.
    hw_meter: [f32; 2],
    /// Same ballistics, per Line Mixer 6:2/12:2 device id in the rack.
    mixer_meters: HashMap<DeviceId, [f32; 2]>,
    /// Open while browsing a device's `presets/<slug>/` folder (right-click
    /// a faceplate -> Browse Presets...); `None` otherwise.
    preset_browser: Option<PresetBrowser>,
    /// Open while the user is renaming a device (right-click → Rename
    /// Device...); `None` otherwise.
    rename: Option<RenameDialog>,
}

struct RenameDialog {
    device: DeviceId,
    name: String,
}

struct PresetBrowser {
    device: DeviceId,
    kind: DeviceKind,
    filter: String,
}

/// One `.orpt` found in a device's preset folder, with its metadata for
/// display (loaded fully up front - these are tiny JSON files, and we need
/// the params/samples anyway the moment the user clicks one).
struct PresetEntry {
    path: std::path::PathBuf,
    name: String,
    category: String,
    description: String,
}

#[derive(Default)]
pub struct RackOutput {
    pub topology_changed: bool,
    pub param_changes: Vec<(DeviceId, usize, f32)>,
    /// Set by the FILE toolbar menu; the app runs it after the frame's
    /// rack pass (the dialogs block).
    pub file_action: Option<crate::app::FileAction>,
    /// Set by the MIDI toolbar menu; the app owns the actual `midir`
    /// connection so it has to run this too.
    pub midi_action: Option<crate::midi_input::MidiAction>,
}

impl RackUi {
    pub fn ui(
        &mut self,
        rack: &mut Rack,
        cache: &mut SampleCache,
        engine: Option<&mut EngineHandle>,
        undo: &crate::undo::UndoHistory,
        midi_port_name: Option<&str>,
        ui: &mut Ui,
    ) -> RackOutput {
        let mut out = RackOutput::default();

        // Meter ballistics: jump up, fall smoothly - same pattern as the
        // Main Mixer's own meters (mixer_ui.rs).
        if let Some(engine) = &engine {
            self.hw_meter[0] = engine.master_peak(0).max(self.hw_meter[0] * 0.92);
            self.hw_meter[1] = engine.master_peak(1).max(self.hw_meter[1] * 0.92);
            for device in &rack.devices {
                let fresh = match device.kind {
                    DeviceKind::LineMixer => {
                        Some((engine.mixer6_peak(device.id, 0), engine.mixer6_peak(device.id, 1)))
                    }
                    DeviceKind::LineMixer12 => Some((
                        engine.mixer12_peak(device.id, 0),
                        engine.mixer12_peak(device.id, 1),
                    )),
                    _ => None,
                };
                if let Some((l, r)) = fresh {
                    let entry = self.mixer_meters.entry(device.id).or_insert([0.0, 0.0]);
                    entry[0] = l.max(entry[0] * 0.92);
                    entry[1] = r.max(entry[1] * 0.92);
                }
            }
            self.mixer_meters.retain(|id, _| rack.devices.iter().any(|d| d.id == *id));
        }

        // -- Toolbar --
        // The logo itself now lives on the Hardware Interface panel below
        // (bigger, with an orange glow once the rack isn't empty) rather
        // than here - lazy-load it here regardless, since this runs before
        // that panel every frame and the texture only needs uploading once.
        self.logo.get_or_insert_with(|| {
            let img = crate::load_logo();
            let color_image = egui::ColorImage::from_rgba_unmultiplied(
                [img.width() as usize, img.height() as usize],
                img.as_raw(),
            );
            ui.ctx()
                .load_texture("pengo-logo", color_image, egui::TextureOptions::LINEAR)
        });
        ui.horizontal(|ui| {
            ui.add_space(6.0);
            ui.label(RichText::new("PENGO").size(13.0).strong().color(theme::TEXT));
            ui.add_space(10.0);
            ui.menu_button(RichText::new("FILE").color(theme::ACCENT), |ui| {
                use crate::app::FileAction;
                for (label, action) in [
                    ("New (Ctrl+N)", FileAction::New),
                    ("Open... (Ctrl+O)", FileAction::Open),
                    ("Save (Ctrl+S)", FileAction::Save),
                    ("Save As... (Ctrl+Shift+S)", FileAction::SaveAs),
                    ("Export Mix... (Ctrl+E)", FileAction::Export),
                    ("Export Stems... (Ctrl+Shift+E)", FileAction::ExportStems),
                    ("Export MIDI - Song... (Ctrl+M)", FileAction::ExportMidiSong),
                    ("Export MIDI - Selected Track... (Ctrl+Shift+M)", FileAction::ExportMidiTrack),
                    ("Import MIDI... (Ctrl+I)", FileAction::ImportMidi),
                ] {
                    if ui.button(label).clicked() {
                        out.file_action = Some(action);
                        ui.close();
                    }
                }
            });
            ui.menu_button(RichText::new("EDIT").color(theme::ACCENT), |ui| {
                use crate::app::FileAction;
                for (label, action, enabled) in [
                    ("Undo (Ctrl+Z)", FileAction::Undo, undo.can_undo()),
                    ("Redo (Ctrl+Shift+Z)", FileAction::Redo, undo.can_redo()),
                ] {
                    ui.add_enabled_ui(enabled, |ui| {
                        if ui.button(label).clicked() {
                            out.file_action = Some(action);
                            ui.close();
                        }
                    });
                }
            });
            ui.menu_button(RichText::new("CREATE").color(theme::ACCENT), |ui| {
                for &kind in devices::ALL_KINDS {
                    if ui.button(devices::name(kind)).clicked() {
                        let id = rack.add_device(kind);
                        if devices::playable(kind) {
                            self.selected = Some(id);
                        }
                        out.topology_changed = true;
                        ui.close();
                    }
                }
            });
            let midi_label = match midi_port_name {
                Some(name) => format!("MIDI: {name}"),
                None => "MIDI: none".to_string(),
            };
            ui.menu_button(RichText::new(midi_label).color(theme::ACCENT), |ui| {
                use crate::midi_input::MidiAction;
                let ports = crate::midi_input::list_ports();
                if ports.is_empty() {
                    ui.label(RichText::new("No MIDI inputs detected").color(theme::TEXT_DIM));
                }
                for port in ports {
                    let connected = midi_port_name == Some(port.name.as_str());
                    if ui.selectable_label(connected, &port.name).clicked() {
                        out.midi_action = Some(MidiAction::Connect(port.id));
                        ui.close();
                    }
                }
                if midi_port_name.is_some() {
                    ui.separator();
                    if ui.button("Disconnect").clicked() {
                        out.midi_action = Some(MidiAction::Disconnect);
                        ui.close();
                    }
                }
            });
            ui.label(
                RichText::new("click a device to give it keyboard input")
                    .size(9.0)
                    .color(theme::TEXT_DIM),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.add_space(6.0);
                let side = if self.rear { "REAR" } else { "FRONT" };
                if ui
                    .button(RichText::new(side).color(theme::ACCENT))
                    .on_hover_text("Flip the rack (Tab)")
                    .clicked()
                {
                    self.rear = !self.rear;
                }
            });
        });
        ui.separator();

        self.jacks.clear();
        let mut deferred_delete: Option<DeviceId> = None;

        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let full_width = ui.available_width();
                let left = ui.min_rect().left();

                // Hardware Interface (always first, not deletable).
                self.device_panel(ui, rack, None, cache, left, full_width, &mut out);

                let ids: Vec<DeviceId> = rack.devices.iter().map(|d| d.id).collect();
                for id in ids {
                    if let Some(delete) =
                        self.device_panel(ui, rack, Some(id), cache, left, full_width, &mut out)
                    {
                        deferred_delete = Some(delete);
                    }
                }

                if rack.devices.is_empty() {
                    ui.add_space(20.0);
                    ui.vertical_centered(|ui| {
                        ui.label(
                            RichText::new("Rack is empty - use CREATE above to add a device")
                                .color(theme::TEXT_DIM),
                        );
                    });
                }

                if self.rear {
                    self.draw_cables(ui, rack);
                    self.handle_cable_drop(ui, rack, &mut out);
                }
            });

        if let Some(id) = deferred_delete {
            rack.remove_device(id);
            out.topology_changed = true;
        }
        if let Some(selected) = self.selected
            && rack.device(selected).is_none()
        {
            self.selected = None;
        }
        self.preset_browser_window(ui, rack, &mut out);
        self.rename_window(ui, rack);
        out
    }

    /// Renders the preset browser window if one is open (right-click a
    /// faceplate -> Browse Presets...). Scans `presets/<slug>/` fresh every
    /// time - no caching, so a file dropped into that folder shows up the
    /// next time this window opens without needing a rebuild or relaunch.
    /// The small "Rename Device" window. Enter or Rename applies; an empty
    /// name reverts the device to its stock kind name.
    fn rename_window(&mut self, ui: &mut Ui, rack: &mut Rack) {
        let Some(dialog) = &mut self.rename else {
            return;
        };
        let stock = rack
            .device(dialog.device)
            .map(|d| devices::name(d.kind))
            .unwrap_or("device");
        let mut apply = false;
        let mut close = false;
        egui::Window::new("Rename Device")
            .collapsible(false)
            .resizable(false)
            .show(ui.ctx(), |ui| {
                ui.label(format!("Custom name (empty = \"{stock}\"):"));
                let response = ui.text_edit_singleline(&mut dialog.name);
                response.request_focus();
                if response.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    apply = true;
                }
                ui.horizontal(|ui| {
                    if ui.button("Rename").clicked() {
                        apply = true;
                    }
                    if ui.button("Cancel").clicked() {
                        close = true;
                    }
                });
            });
        if apply {
            let trimmed = dialog.name.trim();
            let device_id = dialog.device;
            if let Some(device) = rack.devices.iter_mut().find(|d| d.id == device_id) {
                device.custom_name = (!trimmed.is_empty()).then(|| trimmed.to_string());
            }
            close = true;
        }
        if close {
            self.rename = None;
        }
    }

    fn preset_browser_window(&mut self, ui: &mut Ui, rack: &mut Rack, out: &mut RackOutput) {
        let Some(browser) = &mut self.preset_browser else {
            return;
        };
        let mut close = false;
        let mut load_path = None;
        egui::Window::new(format!("Presets - {}", devices::name(browser.kind)))
            .collapsible(false)
            .resizable(true)
            .default_size([420.0, 480.0])
            .show(ui.ctx(), |ui| {
                ui.horizontal(|ui| {
                    ui.label("Search:");
                    ui.text_edit_singleline(&mut browser.filter);
                });
                ui.separator();
                let slug = devices::preset_slug(browser.kind);
                // Anchored to where this was built (like `project.rs`'s
                // preset-bank tests), not the process's current directory -
                // otherwise a desktop launcher or a terminal opened
                // somewhere else would silently look in the wrong place.
                let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("presets").join(slug);
                let mut entries = list_presets(&dir, browser.kind);
                let filter = browser.filter.to_lowercase();
                if !filter.is_empty() {
                    entries.retain(|e| {
                        e.name.to_lowercase().contains(&filter)
                            || e.category.to_lowercase().contains(&filter)
                            || e.description.to_lowercase().contains(&filter)
                    });
                }
                entries.sort_by(|a, b| a.category.cmp(&b.category).then_with(|| a.name.cmp(&b.name)));
                if entries.is_empty() {
                    ui.label(
                        RichText::new(format!("No presets yet - drop .orpt files into presets/{slug}/"))
                            .color(theme::TEXT_DIM),
                    );
                }
                egui::ScrollArea::vertical().show(ui, |ui| {
                    let mut last_category: Option<&str> = None;
                    for entry in &entries {
                        let category =
                            if entry.category.is_empty() { "Uncategorised" } else { &entry.category };
                        if last_category != Some(category) {
                            ui.add_space(4.0);
                            ui.label(RichText::new(category).strong().color(theme::ACCENT));
                            last_category = Some(category);
                        }
                        let mut button = ui.button(&entry.name);
                        if !entry.description.is_empty() {
                            button = button.on_hover_text(&entry.description);
                        }
                        if button.clicked() {
                            load_path = Some(entry.path.clone());
                        }
                    }
                });
                ui.separator();
                if ui.button("Close").clicked() {
                    close = true;
                }
            });
        if let Some(path) = load_path {
            apply_loaded_patch(rack, browser.device, &path, out);
            close = true;
        }
        if close {
            self.preset_browser = None;
        }
    }

    /// Paints one device (or the Hardware Interface when `id` is None).
    /// Returns Some(id) if the user asked to delete it.
    #[allow(clippy::too_many_arguments)]
    fn device_panel(
        &mut self,
        ui: &mut Ui,
        rack: &mut Rack,
        id: Option<DeviceId>,
        cache: &mut SampleCache,
        left: f32,
        full_width: f32,
        out: &mut RackOutput,
    ) -> Option<DeviceId> {
        let (kind, name, collapsed, units) = match id {
            None => (None, "HARDWARE INTERFACE".to_string(), false, 1),
            Some(id) => {
                let device = rack.device(id).expect("device exists");
                let units = if device.collapsed { 1 } else { devices::height_units(device.kind) };
                // Owned: borrowing the name from `device` would hold `rack`
                // across the context-menu closure below, which needs it
                // mutably.
                (Some(device.kind), device.display_name().to_string(), device.collapsed, units)
            }
        };
        let height = units as f32 * RACK_UNIT;
        let (_, space) = ui.allocate_space(vec2(full_width, height + 3.0));
        let device_rect = Rect::from_min_size(
            Pos2::new(left + RAIL_WIDTH, space.min.y),
            vec2(full_width - 2.0 * RAIL_WIDTH, height),
        );

        self.paint_rails(ui, space.min.y, height + 3.0, left, full_width);

        // Background interaction (selection + context menu) before content.
        let mut deleted = None;
        if let Some(id) = id {
            let response = ui.interact(
                device_rect,
                egui::Id::new(("device_bg", id)),
                Sense::click(),
            );
            // Exclude the fold arrow's rect: it registers its own
            // Sense::click() inside faceplate() below, and two overlapping
            // raw interacts can both report clicked() for the same press -
            // without this, folding a device would also grab Master
            // Keyboard Input as a side effect.
            let click_pos = ui.input(|i| i.pointer.interact_pos());
            if response.clicked() && !click_pos.is_some_and(|p| widgets::fold_rect(device_rect).contains(p)) {
                self.selected = Some(id);
            }
            response.context_menu(|ui| {
                let device_kind = rack.device(id).map(|d| d.kind);
                if device_kind.is_some_and(|k| devices::kit_params(k).is_some()) {
                    if ui.button("Save Drumset...").clicked() {
                        if let Some(device) = rack.device(id)
                            && let Some(mut path) = rfd::FileDialog::new()
                                .add_filter("Pengo drumset", &[crate::project::KIT_EXTENSION])
                                .set_file_name(format!("kit.{}", crate::project::KIT_EXTENSION))
                                .save_file()
                        {
                            if path.extension().is_none() {
                                path.set_extension(crate::project::KIT_EXTENSION);
                            }
                            match crate::project::save_kit(device, &path) {
                                Ok(()) => set_patch_name(rack, id, stem_of(&path)),
                                Err(err) => widgets::error_box("Drumset save failed", &err),
                            }
                        }
                        ui.close();
                    }
                    if ui.button("Load Drumset...").clicked() {
                        if let Some(path) = rfd::FileDialog::new()
                            .add_filter("Pengo drumset", &[crate::project::KIT_EXTENSION])
                            .pick_file()
                        {
                            match crate::project::load_kit(&path) {
                                Ok(kit) => {
                                    if let Some(device) =
                                        rack.devices.iter_mut().find(|d| d.id == id)
                                    {
                                        match crate::project::apply_kit(device, kit) {
                                            Ok(()) => {
                                                device.patch_name = Some(stem_of(&path));
                                                out.topology_changed = true;
                                            }
                                            Err(err) => {
                                                widgets::error_box("Drumset not applied", &err)
                                            }
                                        }
                                    }
                                }
                                Err(err) => widgets::error_box("Drumset load failed", &err),
                            }
                        }
                        ui.close();
                    }
                    ui.separator();
                }
                if ui.button("Save Patch...").clicked() {
                    if let Some(device) = rack.device(id) {
                        let default_name = format!(
                            "{}.{}",
                            devices::name(device.kind).to_lowercase().replace(' ', "-"),
                            crate::project::PATCH_EXTENSION
                        );
                        if let Some(mut path) = rfd::FileDialog::new()
                            .add_filter("Pengo patch", &[crate::project::PATCH_EXTENSION])
                            .set_file_name(default_name)
                            .save_file()
                        {
                            if path.extension().is_none() {
                                path.set_extension(crate::project::PATCH_EXTENSION);
                            }
                            match crate::project::save_patch(device, &path) {
                                Ok(()) => set_patch_name(rack, id, stem_of(&path)),
                                Err(err) => widgets::error_box("Patch save failed", &err),
                            }
                        }
                    }
                    ui.close();
                }
                if ui.button("Load Patch...").clicked() {
                    if let Some(path) = rfd::FileDialog::new()
                        .add_filter("Pengo patch", &[crate::project::PATCH_EXTENSION])
                        .pick_file()
                    {
                        apply_loaded_patch(rack, id, &path, out);
                    }
                    ui.close();
                }
                if ui.button("Browse Presets...").clicked()
                    && let Some(kind) = device_kind
                {
                    self.preset_browser =
                        Some(PresetBrowser { device: id, kind, filter: String::new() });
                    ui.close();
                }
                ui.separator();
                if ui.button("Rename Device...").clicked() {
                    let current = rack
                        .device(id)
                        .and_then(|d| d.custom_name.clone())
                        .unwrap_or_default();
                    self.rename = Some(RenameDialog { device: id, name: current });
                    ui.close();
                }
                if ui.button("Delete Device").clicked() {
                    deleted = Some(id);
                    ui.close();
                }
            });
        }

        let base = kind.map(devices::panel_color).unwrap_or(Color32::from_rgb(40, 44, 52));
        let base = if self.rear {
            base.linear_multiply(0.55)
        } else {
            base
        };
        let (patch_name, patch_dirty) = id
            .and_then(|id| rack.device(id))
            .map(|d| (d.patch_name.clone(), d.patch_dirty))
            .unwrap_or((None, false));
        let (content, fold_clicked) = widgets::faceplate(
            ui,
            device_rect,
            base,
            &name,
            patch_name.as_deref(),
            patch_dirty,
            id.map(|_| collapsed),
        );
        if fold_clicked
            && let Some(id) = id
            && let Some(device) = rack.devices.iter_mut().find(|d| d.id == id)
        {
            device.collapsed = !device.collapsed;
        }

        // Master Keyboard Input indicator.
        if id.is_some() && id == self.selected {
            ui.painter().rect_stroke(
                device_rect.shrink(1.0),
                2.0,
                egui::Stroke::new(1.5, theme::ACCENT),
                egui::StrokeKind::Inside,
            );
        }

        // Stereo LED meter, in the empty space below the name plate/patch
        // LCD (left strip, outside `content` entirely) - deliberately NOT
        // inside the per-device content area, so it can't compete with a
        // device's own control layout for width (Line Mixer 12:2's 12
        // columns already fit the panel width with near-zero margin per
        // item 40; squeezing them for a meter would risk clipping).
        let meter = match id {
            None => Some((self.hw_meter[0], self.hw_meter[1])),
            Some(id) => self.mixer_meters.get(&id).map(|m| (m[0], m[1])),
        };
        if !self.rear
            && !collapsed
            && let Some((l, r)) = meter
        {
            let meter_top = device_rect.top() + if patch_name.is_some() { 46.0 } else { 27.0 };
            let meter_rect = Rect::from_min_max(
                Pos2::new(device_rect.left() + 18.0, meter_top),
                Pos2::new(device_rect.left() + 150.0, device_rect.bottom() - 8.0),
            );
            if meter_rect.height() > 10.0 {
                ui.new_child(UiBuilder::new().max_rect(meter_rect)).horizontal(|ui| {
                    widgets::led_meter(ui, l, meter_rect.height());
                    widgets::led_meter(ui, r, meter_rect.height());
                });
            }
        }

        let mut child = ui.new_child(UiBuilder::new().max_rect(content));
        // Hard guarantee against a device's content spilling past its own
        // faceplate into whatever's below it (happened with Dr. Octo Rex:
        // `height_units` under-estimated the 8-row list's real height, and
        // plain (non-scrolling) egui layout doesn't clip - it just keeps
        // painting past `max_rect`). This clips painting to the exact
        // content rect regardless of how a device's `front_ui`/`rear`
        // content is laid out, current or future.
        child.shrink_clip_rect(content);
        // Folding hides the front control panel only, not the rear jacks -
        // `draw_cables` positions cables from jacks painted THIS frame
        // (`self.jacks`, rebuilt in `rear_content`), so skipping rear
        // content for a folded device would make any cable to/from it
        // vanish from the rear view even though the connection (and audio)
        // is untouched. Every device's rear panel is a handful of jacks in
        // one row anyway, so it fits a folded 1U strip fine.
        if self.rear {
            self.rear_content(&mut child, rack, id, out);
        } else if !collapsed {
            let logo = self.logo.as_ref().map(|t| t.id());
            front_content(&mut child, rack, id, cache, logo, out);
        }
        deleted
    }

    fn rear_content(
        &mut self,
        ui: &mut Ui,
        rack: &mut Rack,
        id: Option<DeviceId>,
        out: &mut RackOutput,
    ) {
        let (device_id, in_specs, out_specs): (
            DeviceId,
            &[devices::PortSpec],
            &[devices::PortSpec],
        ) = match id {
            None => (HARDWARE_ID, &crate::graph::HW_INPUT_SPECS[..], &[][..]),
            Some(id) => {
                let kind = rack.device(id).expect("device exists").kind;
                (id, devices::inputs(kind), devices::outputs(kind))
            }
        };

        ui.horizontal_centered(|ui| {
            for (group, specs, is_input) in
                [("IN", in_specs, true), ("OUT", out_specs, false)]
            {
                if specs.is_empty() {
                    continue;
                }
                ui.label(RichText::new(group).size(9.0).color(theme::TEXT_DIM));
                for (port, spec) in specs.iter().enumerate() {
                    let response = widgets::jack(ui, spec.name, spec.kind == PortKind::Cv);
                    let center = widgets::jack_center(response.rect);
                    self.jacks.push(JackInfo {
                        device: device_id,
                        is_input,
                        port,
                        kind: spec.kind,
                        center,
                    });
                    if response.drag_started() {
                        self.drag_from = Some(if is_input {
                            DragSource::In(
                                InPort {
                                    device: device_id,
                                    port,
                                },
                                spec.kind,
                            )
                        } else {
                            DragSource::Out(
                                OutPort {
                                    device: device_id,
                                    port,
                                },
                                spec.kind,
                            )
                        });
                    }
                    if response.secondary_clicked() {
                        rack.disconnect_jack(device_id, is_input, port);
                        out.topology_changed = true;
                    }
                }
                ui.add_space(24.0);
            }
        });
    }

    fn draw_cables(&self, ui: &Ui, rack: &Rack) {
        let painter = ui.painter();
        let find = |device: DeviceId, is_input: bool, port: usize| -> Option<&JackInfo> {
            self.jacks
                .iter()
                .find(|j| j.device == device && j.is_input == is_input && j.port == port)
        };
        for c in &rack.connections {
            let (Some(a), Some(b)) = (
                find(c.from.device, false, c.from.port),
                find(c.to.device, true, c.to.port),
            ) else {
                continue;
            };
            draw_cable(painter, a.center, b.center, cable_color(a.kind), 1.0);
        }
        if let Some(source) = self.drag_from
            && let Some(pointer) = ui.ctx().input(|i| i.pointer.interact_pos())
        {
            let (from, kind) = match source {
                DragSource::Out(p, k) => (find(p.device, false, p.port).map(|j| j.center), k),
                DragSource::In(p, k) => (find(p.device, true, p.port).map(|j| j.center), k),
            };
            if let Some(from) = from {
                draw_cable(painter, from, pointer, cable_color(kind), 0.7);
            }
        }
    }

    fn handle_cable_drop(&mut self, ui: &Ui, rack: &mut Rack, out: &mut RackOutput) {
        let Some(source) = self.drag_from else {
            return;
        };
        let released = ui.ctx().input(|i| i.pointer.any_released());
        if !released {
            return;
        }
        if let Some(pointer) = ui.ctx().input(|i| i.pointer.interact_pos()) {
            let target = self
                .jacks
                .iter()
                .find(|j| (j.center - pointer).length() <= JACK_HIT_RADIUS);
            if let Some(target) = target {
                let connected = match source {
                    DragSource::Out(from, _) if target.is_input => rack.connect(
                        from,
                        InPort {
                            device: target.device,
                            port: target.port,
                        },
                    ),
                    DragSource::In(to, _) if !target.is_input => rack.connect(
                        OutPort {
                            device: target.device,
                            port: target.port,
                        },
                        to,
                    ),
                    _ => false,
                };
                out.topology_changed |= connected;
            }
        }
        self.drag_from = None;
    }

    fn paint_rails(&self, ui: &Ui, top: f32, height: f32, left: f32, full_width: f32) {
        let painter = ui.painter();
        for side in [left + RAIL_WIDTH / 2.0, left + full_width - RAIL_WIDTH / 2.0] {
            painter.rect_filled(
                Rect::from_min_size(Pos2::new(side - 9.0, top), vec2(18.0, height)),
                0.0,
                theme::PANEL_EDGE,
            );
            let mut y = top + 10.0;
            while y < top + height {
                painter.circle_filled(Pos2::new(side, y), 3.0, theme::PANEL_BG);
                y += 24.0;
            }
        }
    }
}

fn stem_of(path: &std::path::Path) -> String {
    path.file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn set_patch_name(rack: &mut Rack, id: DeviceId, name: String) {
    if let Some(device) = rack.devices.iter_mut().find(|d| d.id == id) {
        device.patch_name = Some(name);
        device.patch_dirty = false;
    }
}

/// Loads a `.orpt` and applies it to `id` - shared by the raw "Load
/// Patch..." file picker and the preset browser's click-to-load.
fn apply_loaded_patch(rack: &mut Rack, id: DeviceId, path: &std::path::Path, out: &mut RackOutput) {
    match crate::project::load_patch(path) {
        Ok(patch) => {
            // Prefer the patch's metadata name (preset banks fill it); fall
            // back to the filename.
            let display = if patch.name.is_empty() { stem_of(path) } else { patch.name.clone() };
            if let Some(device) = rack.devices.iter_mut().find(|d| d.id == id) {
                match crate::project::apply_patch(device, patch) {
                    Ok(()) => {
                        device.patch_name = Some(display);
                        out.topology_changed = true;
                    }
                    Err(err) => widgets::error_box("Patch not applied", &err),
                }
            }
        }
        Err(err) => widgets::error_box("Patch load failed", &err),
    }
}

/// Every `.orpt` in `dir` whose kind matches (a stray/mismatched file is
/// skipped rather than shown broken - the folder is meant to be
/// kind-specific, but nothing stops a misplaced file). `dir` not existing
/// yet (a device with no presets built for it) is just an empty result,
/// not an error - browsing an unpopulated folder is the expected default.
fn list_presets(dir: &std::path::Path, kind: DeviceKind) -> Vec<PresetEntry> {
    let Ok(read_dir) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    read_dir
        .filter_map(|e| e.ok())
        .filter(|e| e.path().extension().is_some_and(|ext| ext == crate::project::PATCH_EXTENSION))
        .filter_map(|e| {
            let path = e.path();
            let patch = crate::project::load_patch(&path).ok()?;
            if patch.kind != kind {
                return None;
            }
            let name = if patch.name.is_empty() { stem_of(&path) } else { patch.name };
            Some(PresetEntry { path, name, category: patch.category, description: patch.description })
        })
        .collect()
}

fn front_content(
    ui: &mut Ui,
    rack: &mut Rack,
    id: Option<DeviceId>,
    cache: &mut SampleCache,
    logo: Option<egui::TextureId>,
    out: &mut RackOutput,
) {
    match id {
        None => {
            ui.horizontal_centered(|ui| {
                ui.label(
                    RichText::new("8 STEREO INPUTS -> MAIN MIXER (F5) -> SPEAKERS")
                        .size(10.0)
                        .color(theme::TEXT_DIM),
                );
                // Logo lives here rather than the toolbar (moved 2026-07-12) -
                // bigger, and it glows orange once the rack isn't empty, a
                // literal "the interface is powered up" cue.
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.add_space(12.0);
                    if let Some(logo) = logo {
                        let size = 36.0;
                        let (rect, _) = ui.allocate_exact_size(vec2(size, size), Sense::hover());
                        if !rack.devices.is_empty() {
                            // Smaller base radius than the image itself -
                            // glow()'s outer ring is 2.2x this, and the 1U
                            // Hardware Interface row only has ~58px of
                            // content height to fit it in without the
                            // faceplate's clip-rect guard (see item 36)
                            // cropping it.
                            widgets::glow(ui.painter(), rect.center(), size * 0.3, theme::ACCENT);
                        }
                        ui.painter().image(
                            logo,
                            rect,
                            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                            Color32::WHITE,
                        );
                    }
                });
            });
        }
        Some(id) => {
            let device = rack
                .devices
                .iter_mut()
                .find(|d| d.id == id)
                .expect("device exists");
            devices::sync_dynamic_params(device);
            let kind = device.kind;
            let (changes, samples_changed) = devices::front_ui(
                kind,
                id,
                device.custom_name.as_deref(),
                &mut device.params,
                &mut device.samples,
                cache,
                ui,
            );
            for (param, value) in changes {
                out.param_changes.push((id, param, value));
            }
            if samples_changed {
                // Fresh content: bump revision so the recompiled DSP (with
                // the new sample/plugin) replaces the old state instead of
                // being discarded by adopt_state.
                device.revision += 1;
                out.topology_changed = true;
            }
            // Any edit means the settings have drifted from the patch.
            if samples_changed
                || out
                    .param_changes
                    .iter()
                    .any(|(dev, _, _)| *dev == id)
            {
                device.patch_dirty = true;
            }
        }
    }
}

fn cable_color(kind: PortKind) -> Color32 {
    match kind {
        PortKind::Audio => Color32::from_rgb(196, 64, 60),
        PortKind::Cv => Color32::from_rgb(214, 190, 70),
    }
}

fn draw_cable(painter: &egui::Painter, a: Pos2, b: Pos2, color: Color32, alpha: f32) {
    let sag = 24.0 + (a - b).length() * 0.15;
    let c1 = a + vec2(0.0, sag);
    let c2 = b + vec2(0.0, sag);
    let color = color.linear_multiply(alpha);
    // Shadow, then cable, then plug rings.
    painter.add(egui::epaint::CubicBezierShape::from_points_stroke(
        [a + vec2(0.0, 2.0), c1 + vec2(0.0, 2.0), c2 + vec2(0.0, 2.0), b + vec2(0.0, 2.0)],
        false,
        Color32::TRANSPARENT,
        Stroke::new(4.0, Color32::from_black_alpha(90)),
    ));
    painter.add(egui::epaint::CubicBezierShape::from_points_stroke(
        [a, c1, c2, b],
        false,
        Color32::TRANSPARENT,
        Stroke::new(3.0, color),
    ));
    for p in [a, b] {
        painter.circle_filled(p, 5.0, color.linear_multiply(1.2));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_patch(dir: &std::path::Path, filename: &str, kind: DeviceKind, name: &str, category: &str) {
        let json = format!(
            r#"{{"version":1,"kind":"{:?}","name":"{name}","category":"{category}","description":"","params":[],"samples":[]}}"#,
            kind
        );
        std::fs::write(dir.join(filename), json).unwrap();
    }

    #[test]
    fn list_presets_skips_mismatched_kinds_and_non_patch_files() {
        let dir = std::env::temp_dir().join(format!("pengo_preset_test_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        write_patch(&dir, "brass.orpt", DeviceKind::Synth, "OB Brass", "Brass");
        write_patch(&dir, "pad.orpt", DeviceKind::Synth, "Glass Pad", "Pad");
        write_patch(&dir, "wrong-kind.orpt", DeviceKind::Delay, "Not A Synth Patch", "");
        std::fs::write(dir.join("notes.txt"), "not a patch").unwrap();

        let mut entries = list_presets(&dir, DeviceKind::Synth);
        entries.sort_by(|a, b| a.name.cmp(&b.name));
        assert_eq!(entries.len(), 2, "expected the 2 Synth patches only, got {:?}", entries.iter().map(|e| &e.name).collect::<Vec<_>>());
        assert_eq!(entries[0].name, "Glass Pad");
        assert_eq!(entries[0].category, "Pad");
        assert_eq!(entries[1].name, "OB Brass");
        assert_eq!(entries[1].category, "Brass");

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn list_presets_on_a_missing_directory_is_empty_not_an_error() {
        let dir = std::env::temp_dir().join("pengo_preset_test_does_not_exist_at_all");
        std::fs::remove_dir_all(&dir).ok();
        assert!(list_presets(&dir, DeviceKind::Synth).is_empty());
    }

    #[test]
    fn every_device_kind_has_a_distinct_preset_slug() {
        let mut slugs: Vec<&str> = devices::ALL_KINDS.iter().map(|&k| devices::preset_slug(k)).collect();
        let before = slugs.len();
        slugs.sort_unstable();
        slugs.dedup();
        assert_eq!(slugs.len(), before, "two device kinds share a preset_slug - they'd read/write the same folder");
    }
}
