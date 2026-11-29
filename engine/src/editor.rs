use crate::graph::DeviceId;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use vst3_host::{ParameterEditKind, Plugin};
use xcb::{Xid, x};

// Floating native windows for VST3 plugin editors (UI thread only).
//
// Each open editor is a top-level X11 window we own, with the plugin's view
// attached into it via the VST3 X11EmbedWindowID platform type. The plugin
// draws and handles input in its own child window through its own X
// connection; our side owns the frame: title, close button (WM_DELETE_WINDOW),
// fixed-size hints, and plugin-requested resizes.
//
// `pump()` must be called every UI frame while any editor is open. It
// - handles window-manager close events,
// - applies plugin-requested resizes (IPlugFrame::resizeView),
// - drains knob gestures made in the plugin's own GUI and hands them back
//   as (device, param index, value) so the rack's params stay the source of
//   truth for saving projects/patches. These write-backs deliberately do NOT
//   go to the engine (the plugin already has the value) and bypass undo.
//
// The host provides the VST3 Linux IRunLoop service (vendored vst3-host
// patch - see vendor/vst3-host): pump() drives each
// plugin's registered run-loop timers and fd handlers every frame, which
// is what makes VSTGUI-based editors (sfizz) paint and respond. Known
// limitation: windows are not user-resizable (plugin-driven resizes only).

struct EditorWindow {
    device: DeviceId,
    /// The plugin path this window was opened for - if the device's slot no
    /// longer matches (eject/swap), `close_stale` closes the window.
    path: PathBuf,
    plugin: Arc<Mutex<Plugin>>,
    /// plugin param id -> index in the device's params vec.
    param_index: std::collections::HashMap<u32, usize>,
    conn: xcb::Connection,
    window: x::Window,
    wm_protocols: x::Atom,
    wm_delete: x::Atom,
}

static EDITORS: Mutex<Vec<EditorWindow>> = Mutex::new(Vec::new());

pub fn is_open(device: DeviceId) -> bool {
    EDITORS.lock().unwrap().iter().any(|e| e.device == device)
}

pub fn any_open() -> bool {
    !EDITORS.lock().unwrap().is_empty()
}

/// Open the editor for a device (or close it if already open). Errors are
/// shown to the user; a plugin without a GUI is reported, not an error.
pub fn toggle(device: DeviceId, title: &str, path: &PathBuf) {
    if is_open(device) {
        close(device);
        return;
    }
    let Some(plugin) = crate::plugin_host::instance(device) else {
        crate::widgets::error_box(
            "plugin editor",
            "the plugin isn't loaded yet - it loads when the graph picks it up",
        );
        return;
    };
    let param_index = crate::plugin_host::param_info(path)
        .map(|info| info.iter().enumerate().map(|(i, p)| (p.id, i)).collect())
        .unwrap_or_default();
    match open_window(device, title, path.clone(), plugin, param_index) {
        Ok(win) => EDITORS.lock().unwrap().push(win),
        Err(err) => crate::widgets::error_box("plugin editor", &err),
    }
}

/// Close every open editor (app shutdown) so plugin views detach cleanly
/// before their instances are torn down.
pub fn close_all() {
    let mut editors = EDITORS.lock().unwrap();
    while let Some(editor) = editors.pop() {
        editor.shutdown();
    }
}

pub fn close(device: DeviceId) {
    let mut editors = EDITORS.lock().unwrap();
    if let Some(i) = editors.iter().position(|e| e.device == device) {
        editors.remove(i).shutdown();
    }
}

/// Close windows whose device is gone or whose plugin slot changed
/// (device deleted, EJECT, different plugin picked, project switch).
/// Call before `plugin_host::prune` so the editor detaches first.
pub fn close_stale(alive: &[(DeviceId, Option<PathBuf>)]) {
    let mut editors = EDITORS.lock().unwrap();
    let mut i = 0;
    while i < editors.len() {
        let keep = alive
            .iter()
            .any(|(id, path)| *id == editors[i].device && path.as_ref() == Some(&editors[i].path));
        if keep {
            i += 1;
        } else {
            editors.remove(i).shutdown();
        }
    }
}

/// Per-frame service for every open editor. Returns knob edits made in the
/// plugins' own GUIs as (device, param index in panel order, value).
pub fn pump() -> Vec<(DeviceId, usize, f32)> {
    let mut edits = Vec::new();
    let mut editors = EDITORS.lock().unwrap();
    let mut i = 0;
    while i < editors.len() {
        let e = &mut editors[i];
        if e.service(&mut edits) {
            i += 1;
        } else {
            editors.remove(i).shutdown();
        }
    }
    edits
}

impl EditorWindow {
    /// One frame of window upkeep. Returns false when the window should close.
    fn service(&mut self, edits: &mut Vec<(DeviceId, usize, f32)>) -> bool {
        loop {
            match self.conn.poll_for_event() {
                Ok(Some(xcb::Event::X(x::Event::ClientMessage(ev)))) => {
                    if ev.r#type() == self.wm_protocols
                        && let x::ClientMessageData::Data32(data) = ev.data()
                        && data[0] == self.wm_delete.resource_id()
                    {
                        return false;
                    }
                }
                Ok(Some(xcb::Event::X(x::Event::DestroyNotify(_)))) => return false,
                Ok(Some(_)) => {}
                Ok(None) => break,
                // Connection broken - drop the window state.
                Err(_) => return false,
            }
        }

        let Ok(mut plugin) = self.plugin.lock() else {
            return false;
        };
        // Drive the plugin's registered IRunLoop timers/fd-handlers -
        // VSTGUI-based editors (sfizz) paint and take input ONLY via this.
        plugin.service_run_loop();
        if let Some((w, h)) = plugin.take_editor_resize_request() {
            let (w, h) = (w.max(1) as u32, h.max(1) as u32);
            self.conn.send_request(&x::ConfigureWindow {
                window: self.window,
                value_list: &[x::ConfigWindow::Width(w), x::ConfigWindow::Height(h)],
            });
            set_fixed_size(&self.conn, self.window, w, h);
            let _ = self.conn.flush();
        }
        for edit in plugin.take_parameter_edits() {
            if edit.kind == ParameterEditKind::ValueChange
                && let (Some(&index), Some(value)) = (self.param_index.get(&edit.id), edit.value)
            {
                edits.push((self.device, index, value as f32));
            }
        }
        true
    }

    fn shutdown(self) {
        if let Ok(mut plugin) = self.plugin.lock() {
            let _ = plugin.close_editor();
        }
        self.conn.send_request(&x::UnmapWindow {
            window: self.window,
        });
        self.conn.send_request(&x::DestroyWindow {
            window: self.window,
        });
        let _ = self.conn.flush();
    }
}

fn open_window(
    device: DeviceId,
    title: &str,
    path: PathBuf,
    plugin: Arc<Mutex<Plugin>>,
    param_index: std::collections::HashMap<u32, usize>,
) -> Result<EditorWindow, String> {
    let (has_editor, size) = {
        let p = plugin.lock().map_err(|_| "plugin lock poisoned")?;
        (p.has_editor(), p.get_editor_size().unwrap_or((800, 600)))
    };
    if !has_editor {
        return Err("this plugin has no GUI of its own - use the knob panel".into());
    }
    let (width, height) = (size.0.max(1) as u32, size.1.max(1) as u32);

    let (conn, screen_n) =
        xcb::Connection::connect(None).map_err(|e| format!("X connection failed: {e}"))?;
    let screen = conn
        .get_setup()
        .roots()
        .nth(screen_n as usize)
        .ok_or("no X screen")?;
    let root = screen.root();
    let root_visual = screen.root_visual();
    let window: x::Window = conn.generate_id();
    conn.send_and_check_request(&x::CreateWindow {
        depth: x::COPY_FROM_PARENT as u8,
        wid: window,
        parent: root,
        x: 0,
        y: 0,
        width: width as u16,
        height: height as u16,
        border_width: 0,
        class: x::WindowClass::InputOutput,
        visual: root_visual,
        value_list: &[
            x::Cw::BackPixel(screen.black_pixel()),
            x::Cw::EventMask(x::EventMask::STRUCTURE_NOTIFY),
        ],
    })
    .map_err(|e| format!("creating the editor window failed: {e}"))?;

    let atom = |name: &[u8]| -> Result<x::Atom, String> {
        let cookie = conn.send_request(&x::InternAtom {
            only_if_exists: false,
            name,
        });
        conn.wait_for_reply(cookie)
            .map(|r| r.atom())
            .map_err(|e| format!("X atom lookup failed: {e}"))
    };
    let wm_protocols = atom(b"WM_PROTOCOLS")?;
    let wm_delete = atom(b"WM_DELETE_WINDOW")?;
    conn.send_request(&x::ChangeProperty {
        mode: x::PropMode::Replace,
        window,
        property: wm_protocols,
        r#type: x::ATOM_ATOM,
        data: &[wm_delete],
    });
    let title = format!("{title} - Pengo");
    conn.send_request(&x::ChangeProperty {
        mode: x::PropMode::Replace,
        window,
        property: x::ATOM_WM_NAME,
        r#type: x::ATOM_STRING,
        data: title.as_bytes(),
    });
    set_fixed_size(&conn, window, width, height);
    conn.send_request(&x::MapWindow { window });
    conn.flush().map_err(|e| format!("X flush failed: {e}"))?;

    {
        let mut p = plugin.lock().map_err(|_| "plugin lock poisoned")?;
        if let Err(e) = p.open_editor(vst3_host::WindowHandle::from_x11(window.resource_id())) {
            conn.send_request(&x::DestroyWindow { window });
            let _ = conn.flush();
            return Err(format!("the plugin refused to open its editor: {e}"));
        }
    }

    Ok(EditorWindow {
        device,
        path,
        plugin,
        param_index,
        conn,
        window,
        wm_protocols,
        wm_delete,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Full editor lifecycle against a real installed plugin: load through
    /// the registry, open the floating window, pump it for a while (long
    /// enough for an external eye/screenshot to see it), close, and confirm
    /// the instance still renders audio afterwards. Ignored by default
    /// because it opens a window on screen; run with `cargo test -- --ignored`.
    #[test]
    #[ignore = "opens a plugin editor window on screen"]
    fn editor_open_pump_close_smoke() {
        let _guard = crate::plugin_host::tests::plugin_test_guard();
        let plugins = crate::plugin_host::discovered();
        let Some(choice) = plugins.iter().find(|p| p.is_instrument) else {
            eprintln!("SKIP: no VST3 instrument installed");
            return;
        };
        const DEV: DeviceId = 4242;
        let plugin =
            crate::plugin_host::load(DEV, &choice.path, 48000.0, &[], None).expect("plugin loads");
        assert!(
            crate::plugin_host::has_editor(&choice.path),
            "test instrument reports no editor"
        );

        toggle(DEV, &choice.name, &choice.path);
        assert!(is_open(DEV), "editor window failed to open");
        for _ in 0..60 {
            std::thread::sleep(std::time::Duration::from_millis(50));
            let _ = pump();
        }
        assert!(is_open(DEV), "editor window closed by itself while pumped");

        close(DEV);
        assert!(!is_open(DEV));

        // The plugin must still be usable after its editor detached.
        let mut p = plugin.lock().unwrap();
        let mut buffers = vst3_host::AudioBuffers::new(2, 2, 256, 48000.0);
        p.process_audio(&mut buffers).expect("still processes");
    }
}

/// WM_NORMAL_HINTS with min == max: the WM shows no resize handles. The
/// plugin stays the only source of size changes (IPlugFrame::resizeView).
fn set_fixed_size(conn: &xcb::Connection, window: x::Window, width: u32, height: u32) {
    // WM_SIZE_HINTS layout: flags, 4 legacy pad fields, min w/h, max w/h,
    // then increments/aspect/base/gravity (unused). PMinSize|PMaxSize = 48.
    let mut hints = [0u32; 18];
    hints[0] = (1 << 4) | (1 << 5);
    hints[5] = width;
    hints[6] = height;
    hints[7] = width;
    hints[8] = height;
    conn.send_request(&x::ChangeProperty {
        mode: x::PropMode::Replace,
        window,
        property: x::ATOM_WM_NORMAL_HINTS,
        r#type: x::ATOM_WM_SIZE_HINTS,
        data: &hints,
    });
}
