use egui::{Color32, Context, Visuals};

// Dark palette. Referenced by all UI modules so the look stays consistent.
pub const APP_BG: Color32 = Color32::from_rgb(24, 25, 27);
pub const PANEL_BG: Color32 = Color32::from_rgb(34, 36, 39);
pub const PANEL_EDGE: Color32 = Color32::from_rgb(14, 14, 16);
// Brightened from (140,144,150): that value read ~3.2:1 against the
// mid-tone device faceplates (WCAG AA text needs 4.5:1) - knob/jack labels
// were nearly illegible on panels, even though it read fine on the near-
// black app chrome. This tone clears >=4.5:1 against every panel_color in
// devices::panel_color while staying visibly dimmer than TEXT.
pub const TEXT_DIM: Color32 = Color32::from_rgb(196, 198, 202);
pub const TEXT: Color32 = Color32::from_rgb(214, 216, 220);
pub const ACCENT: Color32 = Color32::from_rgb(255, 149, 0);
pub const PLAY_GREEN: Color32 = Color32::from_rgb(80, 200, 120);
pub const REC_RED: Color32 = Color32::from_rgb(226, 61, 61);
pub const LCD_BG: Color32 = Color32::from_rgb(12, 16, 14);
pub const LCD_TEXT: Color32 = Color32::from_rgb(120, 230, 170);

pub fn apply(ctx: &Context) {
    let mut visuals = Visuals::dark();
    visuals.panel_fill = PANEL_BG;
    visuals.window_fill = APP_BG;
    visuals.extreme_bg_color = LCD_BG;
    visuals.override_text_color = Some(TEXT);
    visuals.selection.bg_fill = ACCENT.linear_multiply(0.4);
    ctx.set_visuals(visuals);
}
