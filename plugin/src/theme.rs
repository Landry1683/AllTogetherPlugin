//! Color palette for the plugin editor.
//!
//! Neutral dark gray surfaces (#111111 / #262626 / #292929 / #353535), cyan `#5cd3ff` for active
//! controls and modulation curves, orange `#ffb432` for highlights and selected tabs, and light
//! gray text on dark wells.

use crate::egui::{Color32, Stroke, Visuals};

// Surfaces (panels, cards, controls and wells).
/// Deepest background: header bar / display wells.
pub const VOID_BG: Color32 = Color32::from_rgb(17, 17, 17); // #111111
/// Main panel/canvas background.
pub const CANVAS_BG: Color32 = Color32::from_rgb(38, 38, 38); // #262626
/// Standard panel background (#262626 surface).
pub const PANEL_BG: Color32 = Color32::from_rgb(38, 38, 38); // #262626
/// Slightly lighter alternate panel surface.
pub const PANEL_ALT: Color32 = Color32::from_rgb(41, 41, 41); // #292929
/// Recessed control surface.
pub const CONTROL_BG: Color32 = Color32::from_rgb(48, 48, 48); // #303030
/// Cards, buttons and controls (dominant #353535 blocks).
pub const CARD_BG: Color32 = Color32::from_rgb(53, 53, 53); // #353535
/// Hovered card/control surface.
pub const CARD_HOVER: Color32 = Color32::from_rgb(67, 67, 67); // #434343
/// Subtle border / separator.
pub const BORDER_DIM: Color32 = Color32::from_rgb(61, 61, 61); // #3d3d3d
/// Strong border / active control outline.
pub const BORDER: Color32 = Color32::from_rgb(82, 82, 82); // #525252
/// Minor grid lines in graph/display wells.
pub const GRID_MINOR: Color32 = Color32::from_rgb(53, 53, 53); // #353535
/// Major grid lines in graph/display wells.
pub const GRID_MAJOR: Color32 = Color32::from_rgb(64, 64, 64); // #404040

// Text.
/// Primary text (bright label gray).
pub const TEXT_COLOR: Color32 = Color32::from_rgb(224, 224, 224); // #e0e0e0
/// Secondary text for icon glyphs and labels needing slightly less emphasis.
pub const TEXT_SOFT: Color32 = Color32::from_rgb(181, 179, 179); // #b5b3b3
/// Dimmed secondary text.
pub const TEXT_DIM: Color32 = Color32::from_rgb(155, 155, 155); // #9b9b9b
/// Muted/inactive labels.
pub const TEXT_MUTED: Color32 = Color32::from_rgb(122, 121, 121); // #7a7979

// Accents (cyan curves/knobs and orange highlights/waveforms).
/// Primary accent: active cyan.
pub const ACCENT: Color32 = Color32::from_rgb(92, 211, 255); // #5cd3ff
/// Slightly dimmer cyan.
pub const ACCENT_SOFT: Color32 = Color32::from_rgb(86, 191, 230); // #56bfe6
/// Steel-cyan accent (filter curve family).
pub const ACCENT_DIM: Color32 = Color32::from_rgb(78, 167, 200); // #4ea7c8
/// Deep cyan/teal for dragged/selected backgrounds.
pub const ACCENT_DEEP: Color32 = Color32::from_rgb(62, 116, 136); // #3e7488
/// Tinted selection/active-row surface.
pub const ACCENT_FILL: Color32 = Color32::from_rgb(51, 81, 92); // #33515c
/// Darker tinted surface (envelope/LFO fill bottom).
pub const ACCENT_SHADE: Color32 = Color32::from_rgb(38, 49, 52); // #263134
/// Secondary accent: active orange.
pub const HIGHLIGHT: Color32 = Color32::from_rgb(255, 180, 50); // #ffb432
/// Dimmer orange.
pub const HIGHLIGHT_SOFT: Color32 = Color32::from_rgb(216, 156, 52); // #d89c34

// Semantic aliases.
/// Selected node outline.
pub const NODE_SELECTED: Color32 = ACCENT;
/// Node card background.
pub const NODE_BG: Color32 = PANEL_ALT;
/// Node card header.
pub const NODE_HEADER: Color32 = CARD_BG;
/// Node card border.
pub const NODE_BORDER: Color32 = BORDER_DIM;
/// Audio ports and connections.
pub const AUDIO_PORT_COLOR: Color32 = ACCENT;
/// MIDI ports and connections.
pub const MIDI_PORT_COLOR: Color32 = HIGHLIGHT;
/// Neutral patch cable.
pub const CABLE_COLOR: Color32 = TEXT_DIM;
/// Hovered/selected patch cable.
pub const CABLE_SELECTED: Color32 = HIGHLIGHT;
/// Error text and missing-plugin state (readable red in the same saturation).
pub const ERROR_COLOR: Color32 = Color32::from_rgb(255, 107, 107); // #ff6b6b
/// Warning text and bypass state.
pub const WARN_COLOR: Color32 = HIGHLIGHT;
/// Success/status text (cyan accent).
pub const SUCCESS_COLOR: Color32 = ACCENT;
/// Favorites star.
pub const BROWSER_STAR_COLOR: Color32 = HIGHLIGHT;
/// Browser instrument accent.
pub const BROWSER_INSTRUMENT_COLOR: Color32 = ACCENT;
/// Browser effect accent.
pub const BROWSER_EFFECT_COLOR: Color32 = HIGHLIGHT;
/// Unassigned macro color (neutral gray).
pub const MACRO_UNASSIGNED_COLOR: Color32 = TEXT_MUTED;

// Meter and level colors.
/// Healthy level meter (cyan accent).
pub const METER_LOW: Color32 = ACCENT;
/// Near-clipping meter (orange accent).
pub const METER_HIGH: Color32 = HIGHLIGHT;
/// Clipping meter.
pub const METER_CLIP: Color32 = ERROR_COLOR;

/// Applies the palette to egui's default dark visual style.
pub fn apply_visuals(visuals: &mut Visuals) {
    visuals.panel_fill = PANEL_BG;
    visuals.window_fill = PANEL_ALT;
    visuals.window_stroke = Stroke::new(1.0_f32, BORDER);
    visuals.extreme_bg_color = VOID_BG;
    visuals.faint_bg_color = CONTROL_BG;
    visuals.code_bg_color = PANEL_ALT;
    visuals.hyperlink_color = ACCENT;
    visuals.warn_fg_color = HIGHLIGHT;
    visuals.error_fg_color = ERROR_COLOR;
    visuals.selection.bg_fill = ACCENT_FILL;
    visuals.selection.stroke = Stroke::new(1.0_f32, ACCENT);
    visuals.widgets.noninteractive.bg_fill = PANEL_BG;
    visuals.widgets.noninteractive.weak_bg_fill = PANEL_BG;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, BORDER_DIM);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, TEXT_DIM);
    visuals.widgets.inactive.bg_fill = CARD_BG;
    visuals.widgets.inactive.weak_bg_fill = CARD_BG;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, BORDER_DIM);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, TEXT_COLOR);
    visuals.widgets.hovered.bg_fill = CARD_HOVER;
    visuals.widgets.hovered.weak_bg_fill = CARD_HOVER;
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, BORDER);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, TEXT_COLOR);
    visuals.widgets.active.bg_fill = BORDER;
    visuals.widgets.active.weak_bg_fill = BORDER;
    visuals.widgets.active.bg_stroke = Stroke::new(1.0_f32, ACCENT);
    visuals.widgets.active.fg_stroke = Stroke::new(1.0_f32, TEXT_COLOR);
    visuals.widgets.open.bg_fill = CARD_HOVER;
    visuals.widgets.open.weak_bg_fill = CARD_HOVER;
    visuals.widgets.open.bg_stroke = Stroke::new(1.0_f32, BORDER);
    visuals.widgets.open.fg_stroke = Stroke::new(1.0_f32, TEXT_COLOR);
}
