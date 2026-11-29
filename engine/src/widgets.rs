use crate::theme;
use egui::{Color32, Pos2, Rect, Response, RichText, Sense, Stroke, Ui, vec2};

// Shared hardware-style widgets. Every device panel uses these so the rack
// stays visually consistent.

// Fake-3D shading for raised circular elements (knob caps, screws, fader
// caps): egui's Painter has no gradient/blur primitive, so depth is faked
// with a couple of cheap layered, semi-transparent shapes instead of one
// flat fill - a soft shadow offset toward the lower-right, and a small
// specular highlight toward the upper-left. Light source is consistently
// upper-left everywhere these are used, so the whole rack reads as lit
// from one direction rather than each control looking lit differently.

/// Soft drop-shadow beneath a raised circular element. Draw this BEFORE
/// the element's own fill so the shadow only shows at the edges it pokes
/// out from behind.
fn circle_shadow(painter: &egui::Painter, center: Pos2, radius: f32) {
    let offset = vec2(radius * 0.16, radius * 0.24);
    painter.circle_filled(center + offset * 1.7, radius * 1.05, Color32::from_black_alpha(30));
    painter.circle_filled(center + offset, radius * 1.0, Color32::from_black_alpha(50));
}

/// Specular highlight on a raised circular cap: a soft-edged lighter patch
/// toward the light source, faking a curved-metal reflection. Draw this
/// AFTER the element's own fill (and before any dark position mark drawn
/// on top, so the mark stays legible).
fn circle_highlight(painter: &egui::Painter, center: Pos2, radius: f32) {
    let hot = center + vec2(-radius * 0.35, -radius * 0.42);
    painter.circle_filled(hot, radius * 0.62, Color32::from_white_alpha(16));
    painter.circle_filled(hot, radius * 0.34, Color32::from_white_alpha(30));
}

/// Soft radial glow/bloom around `center` - same "no blur primitive, so
/// fake it with layered circles" trick as the shading helpers above, just
/// bigger and in an arbitrary colour rather than always black/white. Paint
/// this BEFORE whatever it's glowing around (largest, faintest ring first,
/// so smaller/stronger rings layer on top and the glowing element itself
/// goes on top of all of them).
pub fn glow(painter: &egui::Painter, center: Pos2, base_radius: f32, color: Color32) {
    let (r, g, b) = (color.r(), color.g(), color.b());
    for (mult, alpha) in [(2.2f32, 16u8), (1.7, 30), (1.3, 55)] {
        painter.circle_filled(center, base_radius * mult, Color32::from_rgba_unmultiplied(r, g, b, alpha));
    }
}

/// Rotary knob: vertical drag to turn, double-click to reset.
/// `log` uses logarithmic scaling (for frequencies).
pub fn knob(
    ui: &mut Ui,
    value: &mut f32,
    range: std::ops::RangeInclusive<f32>,
    default: f32,
    log: bool,
    label: &str,
) -> Response {
    let (min, max) = (*range.start(), *range.end());
    let size = vec2(46.0, 62.0);
    let (rect, mut response) = ui.allocate_exact_size(size, Sense::click_and_drag());

    let to_frac = |v: f32| -> f32 {
        if log {
            ((v / min).ln() / (max / min).ln()).clamp(0.0, 1.0)
        } else {
            ((v - min) / (max - min)).clamp(0.0, 1.0)
        }
    };
    let from_frac = |f: f32| -> f32 {
        let f = f.clamp(0.0, 1.0);
        if log {
            min * (max / min).powf(f)
        } else {
            min + f * (max - min)
        }
    };

    if response.double_clicked() {
        *value = default;
        response.mark_changed();
    } else if response.dragged() {
        let delta = -response.drag_delta().y * 0.006;
        if delta != 0.0 {
            *value = from_frac(to_frac(*value) + delta);
            response.mark_changed();
        }
    }

    let painter = ui.painter();
    let center = Pos2::new(rect.center().x, rect.top() + 22.0);
    let radius = 16.0;

    // Brushed-metal body: the old near-black fill (52,54,58) sat almost on
    // top of the device panel colours in luminance (<1.2:1 contrast in the
    // worst case) and was nearly invisible. A light metal knob against a
    // dark panel is also the more authentic hardware look.
    circle_shadow(painter, center, radius + 1.5);
    painter.circle_filled(center, radius + 1.5, Color32::from_rgb(10, 10, 12));
    painter.circle_filled(center, radius, Color32::from_rgb(176, 179, 184));
    painter.circle_filled(center, radius * 0.55, Color32::from_rgb(132, 135, 140));
    circle_highlight(painter, center, radius);

    // Position indicator: 270 degree sweep starting bottom-left. Dark mark
    // on the now-light body (a light stroke would wash out).
    let angle = (135.0 + to_frac(*value) * 270.0).to_radians();
    let dir = vec2(angle.cos(), angle.sin());
    painter.line_segment(
        [center + dir * (radius * 0.3), center + dir * (radius * 0.95)],
        Stroke::new(2.2, Color32::from_rgb(10, 10, 12)),
    );

    painter.text(
        Pos2::new(rect.center().x, rect.bottom() - 8.0),
        egui::Align2::CENTER_CENTER,
        label,
        egui::FontId::proportional(9.0),
        theme::TEXT_DIM,
    );

    response.on_hover_text(format!("{label}: {value:.2} (double-click resets)"))
}

/// Compact knob for dense panels (mixer strips, drum rows).
pub fn knob_small(
    ui: &mut Ui,
    value: &mut f32,
    range: std::ops::RangeInclusive<f32>,
    default: f32,
    label: &str,
) -> Response {
    let (min, max) = (*range.start(), *range.end());
    let size = vec2(30.0, 42.0);
    let (rect, mut response) = ui.allocate_exact_size(size, Sense::click_and_drag());

    let to_frac = |v: f32| ((v - min) / (max - min)).clamp(0.0, 1.0);
    if response.double_clicked() {
        *value = default;
        response.mark_changed();
    } else if response.dragged() {
        let delta = -response.drag_delta().y * 0.008;
        if delta != 0.0 {
            *value = (min + (to_frac(*value) + delta).clamp(0.0, 1.0) * (max - min)).clamp(min, max);
            response.mark_changed();
        }
    }

    let painter = ui.painter();
    let center = Pos2::new(rect.center().x, rect.top() + 13.0);
    let radius = 10.0;
    circle_shadow(painter, center, radius + 1.0);
    painter.circle_filled(center, radius + 1.0, Color32::from_rgb(10, 10, 12));
    painter.circle_filled(center, radius, Color32::from_rgb(176, 179, 184));
    circle_highlight(painter, center, radius);
    let angle = (135.0 + to_frac(*value) * 270.0).to_radians();
    let dir = vec2(angle.cos(), angle.sin());
    painter.line_segment(
        [center + dir * (radius * 0.25), center + dir * (radius * 0.9)],
        Stroke::new(1.8, Color32::from_rgb(10, 10, 12)),
    );
    painter.text(
        Pos2::new(rect.center().x, rect.bottom() - 7.0),
        egui::Align2::CENTER_CENTER,
        label,
        egui::FontId::proportional(8.0),
        theme::TEXT_DIM,
    );
    response.on_hover_text(format!("{label}: {value:.2} (double-click resets)"))
}

/// Small labelled toggle button. Fills solid accent (with dark text) when
/// on - an LED-lit hardware button - instead of only recolouring the text,
/// which read as barely-there on a mid-tone panel (see widgets::knob).
pub fn toggle_button(ui: &mut Ui, on: &mut bool, label: &str) -> Response {
    let mut response = ui.add(
        egui::Button::new(RichText::new(label).size(10.0).color(if *on {
            Color32::BLACK
        } else {
            theme::TEXT_DIM
        }))
        .fill(if *on { theme::ACCENT } else { theme::PANEL_BG })
        .min_size(vec2(44.0, 20.0)),
    );
    if response.clicked() {
        *on = !*on;
        response.mark_changed();
    }
    response
}

/// Vertical console fader. Range 0..1.25 (0.8 = unity).
pub fn fader(ui: &mut Ui, value: &mut f32, height: f32) -> Response {
    let (rect, mut response) =
        ui.allocate_exact_size(vec2(34.0, height), Sense::click_and_drag());
    let max = 1.25f32;
    if response.double_clicked() {
        *value = 0.8;
        response.mark_changed();
    } else if response.dragged() {
        let delta = -response.drag_delta().y / (height - 16.0) * max;
        if delta != 0.0 {
            *value = (*value + delta).clamp(0.0, max);
            response.mark_changed();
        }
    }
    let painter = ui.painter();
    let track_x = rect.center().x;
    painter.line_segment(
        [
            Pos2::new(track_x, rect.top() + 6.0),
            Pos2::new(track_x, rect.bottom() - 6.0),
        ],
        Stroke::new(3.0, Color32::from_rgb(14, 14, 16)),
    );
    // Unity marker.
    let unity_y = rect.bottom() - 8.0 - (0.8 / max) * (height - 16.0);
    painter.line_segment(
        [Pos2::new(rect.left() + 4.0, unity_y), Pos2::new(rect.right() - 4.0, unity_y)],
        Stroke::new(1.0, Color32::from_white_alpha(30)),
    );
    // Cap: same brushed-metal tone as the knob body (see widgets::knob) so
    // faders and knobs read as one consistent control family, and the same
    // dark-on-light fix for the groove line.
    let cap_y = rect.bottom() - 8.0 - (*value / max) * (height - 16.0);
    let cap = egui::Rect::from_center_size(Pos2::new(track_x, cap_y), vec2(26.0, 13.0));
    // Same lit-from-upper-left shading as the knobs (see circle_shadow/
    // circle_highlight): an offset soft shadow behind the cap, then a thin
    // light bevel along its top edge after the fill.
    painter.rect_filled(cap.translate(vec2(1.4, 2.0)), 2.0, Color32::from_black_alpha(45));
    painter.rect_filled(cap, 2.0, Color32::from_rgb(176, 179, 184));
    painter.line_segment(
        [cap.left_top() + vec2(2.0, 1.5), cap.right_top() + vec2(-2.0, 1.5)],
        Stroke::new(1.0, Color32::from_white_alpha(70)),
    );
    painter.line_segment(
        [
            Pos2::new(cap.left() + 3.0, cap_y),
            Pos2::new(cap.right() - 3.0, cap_y),
        ],
        Stroke::new(1.5, Color32::from_rgb(10, 10, 12)),
    );
    response.on_hover_text(format!("{value:.2} (0.80 = unity, double-click resets)"))
}

/// Segmented LED level meter (green/amber/red), fed 0..1+ peak levels.
pub fn led_meter(ui: &mut Ui, level: f32, height: f32) {
    let (rect, _) = ui.allocate_exact_size(vec2(8.0, height), Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(rect, 1.0, Color32::from_rgb(12, 13, 15));
    let segments = (height / 7.0) as usize;
    let lit = (level.clamp(0.0, 1.0) * segments as f32).round() as usize;
    for s in 0..segments {
        let frac = s as f32 / segments as f32;
        let y = rect.bottom() - 3.0 - s as f32 * 7.0;
        let color = if frac > 0.88 {
            theme::REC_RED
        } else if frac > 0.7 {
            Color32::from_rgb(230, 180, 60)
        } else {
            theme::PLAY_GREEN
        };
        let color = if s < lit {
            color
        } else {
            color.linear_multiply(0.12)
        };
        painter.rect_filled(
            egui::Rect::from_center_size(Pos2::new(rect.center().x, y), vec2(6.0, 4.5)),
            0.5,
            color,
        );
    }
}

/// Runs a widget (typically `egui::DragValue`) with the ui's widget
/// backgrounds swapped for the same light brushed-metal tone as knobs and
/// `sample_slot_button`. egui's default flat-grey widget fill measured
/// within ~1.1-1.4:1 contrast of these panel colours - functionally
/// invisible, the same problem the knobs had (see `widgets::knob`).
pub fn light_field<R>(ui: &mut Ui, add_widget: impl FnOnce(&mut Ui) -> R) -> R {
    ui.scope(|ui| {
        let dark = Color32::from_rgb(10, 10, 12);
        let light = Color32::from_rgb(176, 179, 184);
        let visuals = ui.visuals_mut();
        visuals.override_text_color = Some(dark);
        for w in [
            &mut visuals.widgets.inactive,
            &mut visuals.widgets.hovered,
            &mut visuals.widgets.active,
            &mut visuals.widgets.open,
        ] {
            w.bg_fill = light;
            w.weak_bg_fill = light;
        }
        add_widget(ui)
    })
    .inner
}

/// Recessed groove divider between control sections on a faceplate - a dark
/// line + an adjacent light hairline. Both are alpha blends, so the pair
/// reads as a groove against any panel colour (an opaque grey would need
/// per-panel contrast checking, as the old knob fill did).
pub fn divider_v(ui: &mut Ui, height: f32) {
    let (rect, _) = ui.allocate_exact_size(vec2(6.0, height), Sense::hover());
    let painter = ui.painter();
    let x = rect.center().x;
    painter.line_segment(
        [Pos2::new(x - 1.0, rect.top()), Pos2::new(x - 1.0, rect.bottom())],
        Stroke::new(1.0, Color32::from_black_alpha(120)),
    );
    painter.line_segment(
        [Pos2::new(x + 1.0, rect.top()), Pos2::new(x + 1.0, rect.bottom())],
        Stroke::new(1.0, Color32::from_white_alpha(20)),
    );
}

/// Horizontal counterpart to `divider_v`, for stacked (vertical) layouts -
/// e.g. separating a device's header controls from a table/grid below.
pub fn divider_h(ui: &mut Ui, width: f32) {
    let (rect, _) = ui.allocate_exact_size(vec2(width, 6.0), Sense::hover());
    let painter = ui.painter();
    let y = rect.center().y;
    painter.line_segment(
        [Pos2::new(rect.left(), y - 1.0), Pos2::new(rect.right(), y - 1.0)],
        Stroke::new(1.0, Color32::from_black_alpha(120)),
    );
    painter.line_segment(
        [Pos2::new(rect.left(), y + 1.0), Pos2::new(rect.right(), y + 1.0)],
        Stroke::new(1.0, Color32::from_white_alpha(20)),
    );
}

/// Small chip-background section-group label (matches the faceplate name
/// plate's dark-chip + TEXT treatment, so it stays legible on every panel
/// colour), sized to sit inline with a row of knob controls of the given
/// height (42 for `knob_small`, 62 for `knob`).
pub fn section_label(ui: &mut Ui, text: &str, height: f32) -> Response {
    let size = vec2(30.0, height);
    let (rect, response) = ui.allocate_exact_size(size, Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(rect, 3.0, Color32::from_black_alpha(90));
    painter.text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        text,
        egui::FontId::proportional(9.0),
        theme::TEXT,
    );
    response
}

/// Corner screw detail.
pub fn screw(painter: &egui::Painter, pos: Pos2) {
    circle_shadow(painter, pos, 4.5);
    painter.circle_filled(pos, 4.5, Color32::from_rgb(14, 14, 16));
    painter.circle_filled(pos, 3.5, Color32::from_rgb(70, 72, 76));
    circle_highlight(painter, pos, 3.5);
    painter.line_segment(
        [pos + vec2(-2.4, -1.2), pos + vec2(2.4, 1.2)],
        Stroke::new(1.0, Color32::from_rgb(24, 24, 26)),
    );
}

/// The faceplate fold/unfold arrow's hit-rect for a given device rect -
/// exposed so `rack_ui.rs` can exclude this area from the *separate*
/// whole-device background click sense (Master Keyboard Input selection)
/// it registers before calling `faceplate` - two independently-registered
/// `Sense::click()` regions that overlap can BOTH report `clicked()` for
/// the same press in egui (there's no automatic topmost-wins occlusion
/// between raw `interact`/`allocate_rect` calls), so the overlap has to be
/// excluded explicitly rather than relying on call order.
pub fn fold_rect(device_rect: Rect) -> Rect {
    Rect::from_center_size(device_rect.right_top() + vec2(-28.0, 15.0), vec2(18.0, 18.0))
}

/// Paints a device faceplate background with corner screws, the device
/// name and an LCD-style patch-name display on the left edge. If
/// `fold` is `Some(collapsed)`, also paints a fold/unfold arrow near the
/// top-right corner and returns whether it was clicked this frame - the
/// Hardware Interface pseudo-device (no real `RackDevice` to store
/// `collapsed` in) passes `None` to skip it. Returns (content rect inside
/// the margins, fold arrow clicked).
pub fn faceplate(
    ui: &mut Ui,
    rect: Rect,
    base: Color32,
    name: &str,
    patch: Option<&str>,
    patch_dirty: bool,
    fold: Option<bool>,
) -> (Rect, bool) {
    // Interaction is registered now (order doesn't matter for hit-testing),
    // but the arrow itself is painted at the very end of this function -
    // painting it here, before the panel background fill below, would let
    // that opaque fill paint right over it. That's exactly what happened
    // to an earlier version of this arrow: it was interactive (hover/click
    // both worked - input handling doesn't care about paint order) but
    // completely invisible, painted over by `rect_filled(rect, ..., base)`.
    let mut fold_clicked = false;
    let mut fold_hovered = false;
    if let Some(collapsed) = fold {
        // `interact` (not `allocate_rect`) - this rect is tiny compared to
        // the device's full faceplate, and `allocate_rect` advances the
        // *outer* rack ui's layout cursor to sit right after whatever rect
        // it's given. That silently corrupted every device's stacking
        // position below this one (each device's Y became "previous
        // device's fold arrow bottom", not "previous device's actual
        // height") - the real cause of a whole session of "panels overlap"
        // reports that survived multiple unrelated fix attempts elsewhere.
        // `interact` only registers a hit-test region, no cursor side effect.
        let id = egui::Id::new("fold_arrow").with((rect.min.x as i32, rect.min.y as i32));
        let response = ui.interact(fold_rect(rect), id, Sense::click());
        fold_clicked = response.clicked();
        fold_hovered = response.hovered();
        if fold_hovered {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        response.on_hover_text(if collapsed { "Unfold" } else { "Fold to a strip" });
    }
    let painter = ui.painter();
    painter.rect_filled(rect, 2.0, base);
    // Subtle bevel.
    painter.rect_stroke(
        rect.shrink(0.5),
        2.0,
        Stroke::new(1.0, Color32::from_white_alpha(8)),
        egui::StrokeKind::Inside,
    );
    painter.rect_stroke(
        rect,
        2.0,
        Stroke::new(1.0, theme::PANEL_EDGE),
        egui::StrokeKind::Outside,
    );
    for corner in [
        rect.left_top() + vec2(9.0, 9.0),
        rect.right_top() + vec2(-9.0, 9.0),
        rect.left_bottom() + vec2(9.0, -9.0),
        rect.right_bottom() + vec2(-9.0, -9.0),
    ] {
        screw(painter, corner);
    }
    // Maker's mark, bottom-right of every faceplate (clear of the screw):
    // Orbitron SemiBold in cyan with a subtle purple glow. egui has no text
    // blur, so the glow is the same string layered at 1px offsets in a
    // low-alpha #b100fc before the #00dada pass on top.
    {
        let pos = rect.right_bottom() + vec2(-20.0, -3.0);
        let font = egui::FontId::new(8.0, egui::FontFamily::Name("orbitron".into()));
        let glow = Color32::from_rgba_unmultiplied(0xb1, 0x00, 0xfc, 40);
        for offset in [
            vec2(-1.0, 0.0),
            vec2(1.0, 0.0),
            vec2(0.0, -1.0),
            vec2(0.0, 1.0),
            vec2(-1.0, -1.0),
            vec2(1.0, -1.0),
            vec2(-1.0, 1.0),
            vec2(1.0, 1.0),
        ] {
            painter.text(
                pos + offset,
                egui::Align2::RIGHT_BOTTOM,
                "zeta-hybrid tech",
                font.clone(),
                glow,
            );
        }
        painter.text(
            pos,
            egui::Align2::RIGHT_BOTTOM,
            "zeta-hybrid tech",
            font,
            Color32::from_rgb(0x00, 0xda, 0xda),
        );
    }
    // Vertical device name on the left strip, Reason-style label plate.
    let label_rect = Rect::from_min_max(
        rect.left_top() + vec2(18.0, 8.0),
        Pos2::new(rect.left() + 150.0, rect.top() + 24.0),
    );
    painter.rect_filled(label_rect, 2.0, Color32::from_black_alpha(90));
    painter.text(
        label_rect.left_center() + vec2(6.0, 0.0),
        egui::Align2::LEFT_CENTER,
        name,
        egui::FontId::proportional(11.0),
        theme::TEXT,
    );
    // Patch-name LCD under the name plate (fits below on 1U devices).
    if let Some(patch) = patch {
        let lcd_rect = Rect::from_min_max(
            rect.left_top() + vec2(18.0, 28.0),
            Pos2::new(rect.left() + 150.0, rect.top() + 43.0),
        );
        painter.rect_filled(lcd_rect, 2.0, theme::LCD_BG);
        let mut text: String = patch.chars().take(18).collect();
        if text.chars().count() < patch.chars().count() {
            text.push('…');
        }
        if patch_dirty {
            // Settings have drifted from the saved patch.
            text.push_str(" *");
        }
        painter.text(
            lcd_rect.left_center() + vec2(5.0, 0.0),
            egui::Align2::LEFT_CENTER,
            text,
            egui::FontId::proportional(9.0),
            theme::LCD_TEXT,
        );
    }
    // Fold/unfold arrow, painted last so it sits on top of the panel fill
    // above (see the comment where its interaction was registered). Hand-
    // painted triangle, not a Unicode glyph: egui's bundled Proportional
    // font (Ubuntu-Light -> NotoEmoji-Regular -> emoji-icon-font) has no
    // glyph for ▾/▸ or any character in that Unicode block - text using
    // them silently renders as nothing. Also more consistent with this
    // codebase's everything-is-vector-art convention (screws, knobs, jacks
    // are all painted, not font icons).
    if let Some(collapsed) = fold {
        let c = fold_rect(rect).center();
        let points = if collapsed {
            vec![c + vec2(-3.5, -5.0), c + vec2(-3.5, 5.0), c + vec2(4.5, 0.0)] // pointing right: unfold
        } else {
            vec![c + vec2(-5.0, -3.5), c + vec2(5.0, -3.5), c + vec2(0.0, 4.5)] // pointing down: fold
        };
        let color = if fold_hovered { theme::TEXT } else { theme::TEXT_DIM };
        painter.add(egui::Shape::convex_polygon(points, color, Stroke::NONE));
    }
    let content = Rect::from_min_max(
        rect.left_top() + vec2(160.0, 6.0),
        rect.right_bottom() - vec2(18.0, 6.0),
    );
    (content, fold_clicked)
}

/// Rear-panel jack. Returns the response and paints label under it.
pub fn jack(ui: &mut Ui, label: &str, cv: bool) -> Response {
    let size = vec2(34.0, 44.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click_and_drag());
    let center = Pos2::new(rect.center().x, rect.top() + 15.0);
    let painter = ui.painter();
    let ring = if cv {
        Color32::from_rgb(150, 140, 90)
    } else {
        Color32::from_rgb(120, 122, 128)
    };
    let radius = if cv { 9.0 } else { 11.0 };
    painter.circle_filled(center, radius + 2.0, Color32::from_rgb(16, 16, 18));
    painter.circle_filled(center, radius, ring);
    painter.circle_filled(center, radius * 0.55, Color32::from_rgb(8, 8, 10));
    painter.text(
        Pos2::new(rect.center().x, rect.bottom() - 7.0),
        egui::Align2::CENTER_CENTER,
        label,
        egui::FontId::proportional(8.0),
        theme::TEXT_DIM,
    );
    response
}

/// Centre of the jack circle for a jack widget rect (cable endpoint).
pub fn jack_center(rect: Rect) -> Pos2 {
    Pos2::new(rect.center().x, rect.top() + 15.0)
}

/// Native error box + stderr log. File-operation failures must be visible -
/// stderr isn't when the app is launched from a desktop shortcut.
pub fn error_box(title: &str, text: &str) {
    eprintln!("{title}: {text}");
    rfd::MessageDialog::new()
        .set_level(rfd::MessageLevel::Error)
        .set_title(title)
        .set_description(text)
        .show();
}

/// Native info box + stderr log (e.g. export confirmation).
pub fn info_box(title: &str, text: &str) {
    eprintln!("{title}: {text}");
    rfd::MessageDialog::new()
        .set_level(rfd::MessageLevel::Info)
        .set_title(title)
        .set_description(text)
        .show();
}
