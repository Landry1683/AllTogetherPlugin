//! Custom-drawn controls reused by the node canvas and later milestones (macros):
//! rotary knobs, gain formatting and level meters.

use std::ops::RangeInclusive;

use crate::egui::{
    self, pos2, vec2, Color32, Id, Painter, Pos2, Response, Sense, Stroke, Ui, Vec2,
};
use crate::theme::{
    ACCENT, BORDER, CARD_BG, METER_CLIP, METER_HIGH, METER_LOW, PANEL_BG, TEXT_COLOR, VOID_BG,
};

/// Start angle (degrees, screen coordinates where 0° is right and 90° is down) of the open knob
/// ring: bottom-left of the 90° gap at the bottom.
pub const KNOB_START_DEGREES: f32 = 135.0;
/// Total sweep of the knob ring: 270° from bottom-left through top to bottom-right.
pub const KNOB_SWEEP_DEGREES: f32 = 270.0;

/// Angle (radians) of the knob indicator for a normalized value (`0.0..=1.0`).
pub fn knob_angle(normalized: f32) -> f32 {
    let normalized = if normalized.is_finite() {
        normalized.clamp(0.0, 1.0)
    } else {
        0.0
    };
    (KNOB_START_DEGREES + normalized * KNOB_SWEEP_DEGREES).to_radians()
}

/// Adds `amount` to the RGB channels of `color` (used for hover highlights).
fn lighten(color: Color32, amount: u8) -> Color32 {
    Color32::from_rgba_unmultiplied(
        color.r().saturating_add(amount),
        color.g().saturating_add(amount),
        color.b().saturating_add(amount),
        color.a(),
    )
}

/// Linear RGB interpolation: `0.0` returns `a`, `1.0` returns `b`.
fn blend_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = if t.is_finite() { t.clamp(0.0, 1.0) } else { 0.0 };
    let mix = |x: u8, y: u8| -> u8 {
        (x as f32 + (y as f32 - x as f32) * t).round().clamp(0.0, 255.0) as u8
    };
    Color32::from_rgba_unmultiplied(
        mix(a.r(), b.r()),
        mix(a.g(), b.g()),
        mix(a.b(), b.b()),
        mix(a.a(), b.a()),
    )
}

/// One fine-adjustment step (1% of a normalized `0..=1` parameter) and the number of pixels of
/// pointer travel needed for that step while Shift is held.
pub const FINE_DRAG_STEP: f32 = 0.01;
pub const FINE_DRAG_PIXELS_PER_STEP: f32 = 4.0;

/// Computes the normalized delta for a Shift+drag fine adjustment: one exact 1% step every
/// 4 pixels of accumulated pointer travel. Fractional pixels are accumulated under `id` so slow
/// mouse movements are never lost between frames.
pub fn fine_drag_normalized_delta(
    ui: &Ui,
    id: Id,
    drag_pixels: f32,
    drag_started: bool,
    drag_stopped: bool,
) -> f32 {
    if !drag_pixels.is_finite() {
        return 0.0;
    }
    if drag_started {
        ui.data_mut(|data| data.insert_temp(id, 0.0_f32));
    }
    let accumulator = ui.data_mut(|data| {
        let accumulator = data.get_temp_mut_or_insert_with(id, || 0.0_f32);
        *accumulator += drag_pixels;
        *accumulator
    });
    let steps = (accumulator / FINE_DRAG_PIXELS_PER_STEP).trunc();
    if steps != 0.0 {
        ui.data_mut(|data| data.insert_temp(id, accumulator - steps * FINE_DRAG_PIXELS_PER_STEP));
    }
    if drag_stopped {
        ui.data_mut(|data| data.remove_temp::<f32>(id));
    }
    steps * FINE_DRAG_STEP
}

/// Paints a custom rotary knob: an open 270° ring track, a colored value arc, an inner body and
/// an indicator line. `center` and `radius` are in screen coordinates.
pub fn paint_rotary_knob(
    painter: &Painter,
    center: Pos2,
    radius: f32,
    normalized: f32,
    color: Color32,
    hovered: bool,
    active: bool,
) {
    let normalized = if normalized.is_finite() {
        normalized.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let radius = radius.max(4.0);
    let ring_width = (radius * 0.24).max(2.0);
    let ring_radius = (radius - ring_width * 0.5).max(1.0);

    // Track: the whole 270° sweep.
    let mut track = Vec::with_capacity(41);
    for step in 0..=40 {
        let t = step as f32 / 40.0;
        let angle = knob_angle(t);
        track.push(center + vec2(angle.cos(), angle.sin()) * ring_radius);
    }
    let track_base = if hovered || active {
        BORDER
    } else {
        CARD_BG
    };
    // Keep the ring visibly tinted with the knob's color even when the value is at 0 (assigned
    // macros used to look completely gray until the first value change). Neutral gray knobs stay
    // gray because their passed color is gray too.
    let track_color = blend_color(color, track_base, 0.45);
    painter.add(egui::Shape::line(
        track,
        Stroke::new(ring_width, track_color),
    ));

    // Value arc.
    if normalized > 0.001 {
        let arc_color = if active {
            lighten(color, 40)
        } else if hovered {
            lighten(color, 20)
        } else {
            color
        };
        let mut arc = Vec::with_capacity(25);
        for step in 0..=24 {
            let t = normalized * step as f32 / 24.0;
            let angle = knob_angle(t);
            arc.push(center + vec2(angle.cos(), angle.sin()) * ring_radius);
        }
        painter.add(egui::Shape::line(arc, Stroke::new(ring_width, arc_color)));
    }

    // Inner body.
    let body_radius = radius * 0.60;
    painter.circle_filled(center, body_radius, PANEL_BG);
    painter.circle_stroke(
        center,
        body_radius,
        Stroke::new(1.0f32, CARD_BG),
    );

    // Indicator line from the inner body towards the ring.
    let angle = knob_angle(normalized);
    let direction = vec2(angle.cos(), angle.sin());
    let indicator_color = if hovered || active {
        Color32::WHITE
    } else {
        TEXT_COLOR
    };
    painter.line_segment(
        [
            center + direction * radius * 0.22,
            center + direction * radius * 0.82,
        ],
        Stroke::new((radius * 0.16).max(1.5), indicator_color),
    );
}

/// Horizontal gain formatting ("-inf dB", "0.0 dB", "+6.0 dB").
pub fn format_gain_db(gain: f32) -> String {
    let gain = if gain.is_finite() {
        gain.max(0.0)
    } else {
        0.0
    };
    if gain <= 0.0001 {
        return "-inf dB".to_string();
    }
    let db = 20.0 * gain.log10();
    if db.abs() < 0.05 {
        "0.0 dB".to_string()
    } else if db > 0.0 {
        format!("+{db:.1} dB")
    } else {
        format!("{db:.1} dB")
    }
}

/// Color of a level meter fill for a linear peak level (`0.0..=1.0`).
pub fn meter_color(level: f32) -> Color32 {
    if level >= 0.92 {
        METER_CLIP
    } else if level >= 0.72 {
        METER_HIGH
    } else {
        METER_LOW
    }
}

/// Paints a vertical level meter with a dark background and a bottom-up fill (linear scale).
pub fn paint_meter(painter: &Painter, rect: egui::Rect, level: f32) {
    painter.rect_filled(rect, 2.0, VOID_BG);
    let inner = rect.shrink2(vec2(1.5, 2.0));
    let level = if level.is_finite() {
        level.clamp(0.0, 1.0)
    } else {
        0.0
    };
    if level <= 0.002 || inner.height() <= 1.0 {
        return;
    }
    let fill_height = inner.height() * level;
    let fill_rect = egui::Rect::from_min_max(
        pos2(inner.min.x, inner.max.y - fill_height),
        inner.max,
    );
    painter.rect_filled(fill_rect, 1.0, meter_color(level));
}

/// Paints a five-pointed star centered at `center` with outer radius `radius` (used by the plugin
/// browser favorites buttons). Filled stars are composed of 10 triangles from the center so the
/// concave shape renders correctly with egui's tessellator.
pub fn paint_star(painter: &Painter, center: Pos2, radius: f32, color: Color32, filled: bool) {
    let mut points = Vec::with_capacity(10);
    for index in 0..10 {
        let angle = -std::f32::consts::FRAC_PI_2 + index as f32 * std::f32::consts::PI / 5.0;
        let point_radius = if index % 2 == 0 {
            radius
        } else {
            radius * 0.42
        };
        points.push(center + vec2(angle.cos(), angle.sin()) * point_radius);
    }
    if filled {
        for index in 0..10 {
            let next = (index + 1) % 10;
            painter.add(egui::Shape::convex_polygon(
                vec![center, points[index], points[next]],
                color,
                Stroke::NONE,
            ));
        }
    } else {
        painter.add(egui::Shape::closed_line(
            points,
            Stroke::new((radius * 0.16).max(1.0), color),
        ));
    }
}

/// Custom rotary knob widget: drag vertically (or horizontally) to change `value` within
/// `range`; hold Shift for fine adjustments.
pub struct RotaryKnob<'a> {
    value: &'a mut f32,
    range: RangeInclusive<f32>,
    color: Color32,
    size: f32,
}

impl<'a> RotaryKnob<'a> {
    pub fn new(value: &'a mut f32, range: RangeInclusive<f32>) -> Self {
        let finite_min = if range.start().is_finite() { *range.start() } else { 0.0 };
        let finite_max = if range.end().is_finite() { *range.end() } else { 1.0 };
        Self {
            value,
            range: finite_min..=finite_max,
            color: ACCENT,
            size: 32.0,
        }
    }

    pub fn color(mut self, color: Color32) -> Self {
        self.color = color;
        self
    }

    pub fn size(mut self, size: f32) -> Self {
        self.size = size;
        self
    }
}

impl egui::Widget for RotaryKnob<'_> {
    fn ui(self, ui: &mut Ui) -> Response {
        let size = self.size.max(16.0);
        let (rect, mut response) = ui.allocate_exact_size(Vec2::splat(size), Sense::click_and_drag());
        let min = *self.range.start();
        let max = *self.range.end();
        let span = (max - min).max(f32::EPSILON);
        let current = if self.value.is_finite() { *self.value } else { min };
        let mut normalized = ((current - min) / span).clamp(0.0, 1.0);

        if response.dragged() {
            let delta = response.drag_delta();
            // Dragging up (negative y) increases the value; horizontal drag also contributes.
            let drag_pixels = delta.x * 0.5 - delta.y;
            let change = if ui.input(|input| input.modifiers.shift) {
                fine_drag_normalized_delta(
                    ui,
                    response.id,
                    drag_pixels,
                    response.drag_started(),
                    response.drag_stopped(),
                )
            } else {
                if response.drag_stopped() {
                    ui.data_mut(|data| data.remove_temp::<f32>(response.id));
                }
                drag_pixels / 140.0
            };
            if change != 0.0 {
                normalized = (normalized + change).clamp(0.0, 1.0);
                let new_value = min + normalized * span;
                if (new_value - current).abs() > f32::EPSILON {
                    *self.value = new_value;
                    response.mark_changed();
                }
            }
        }

        paint_rotary_knob(
            ui.painter(),
            rect.center(),
            rect.width() * 0.5 - 1.0,
            normalized,
            self.color,
            response.hovered(),
            response.dragged(),
        );
        response
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knob_angle_spans_270_degrees_with_bottom_gap() {
        assert!((knob_angle(0.0) - 135.0f32.to_radians()).abs() < 1e-5);
        assert!((knob_angle(0.5) - 270.0f32.to_radians()).abs() < 1e-5);
        assert!((knob_angle(1.0) - 405.0f32.to_radians()).abs() < 1e-5);
        assert!((knob_angle(2.0) - 405.0f32.to_radians()).abs() < 1e-5);
        assert!((knob_angle(f32::NAN) - 135.0f32.to_radians()).abs() < 1e-5);
    }

    #[test]
    fn gain_formatting_and_meter_colors() {
        assert_eq!(format_gain_db(0.0), "-inf dB");
        assert_eq!(format_gain_db(1.0), "0.0 dB");
        assert_eq!(format_gain_db(2.0), "+6.0 dB");
        assert_eq!(format_gain_db(0.5), "-6.0 dB");
        assert_eq!(format_gain_db(f32::NAN), "-inf dB");
        assert_eq!(meter_color(0.2), METER_LOW);
        assert_eq!(meter_color(0.8), METER_HIGH);
        assert_eq!(meter_color(0.95), METER_CLIP);
    }

    #[test]
    fn fine_drag_accumulates_exact_one_percent_steps() {
        let ctx = egui::Context::default();
        let id = Id::new("fine-drag-test");
        let mut deltas = Vec::new();
        let _ = ctx.run(Default::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                // 4 px of travel = one exact 1% step; fractional travel is kept for next frames.
                deltas.push(fine_drag_normalized_delta(ui, id, 2.0, true, false));
                deltas.push(fine_drag_normalized_delta(ui, id, 2.0, false, false));
                deltas.push(fine_drag_normalized_delta(ui, id, 3.0, false, false));
                deltas.push(fine_drag_normalized_delta(ui, id, 1.0, false, false));
                deltas.push(fine_drag_normalized_delta(ui, id, -8.0, false, false));
                deltas.push(fine_drag_normalized_delta(ui, id, 0.0, false, true));
            });
        });
        assert_eq!(deltas[0], 0.0);
        assert!((deltas[1] - 0.01).abs() < 1e-6, "first step: {}", deltas[1]);
        assert_eq!(deltas[2], 0.0);
        assert!((deltas[3] - 0.01).abs() < 1e-6, "second step: {}", deltas[3]);
        assert!((deltas[4] + 0.02).abs() < 1e-6, "negative steps: {}", deltas[4]);
        assert_eq!(deltas[5], 0.0);
    }

    #[test]
    fn blend_color_interpolates_and_clamps() {
        let a = Color32::from_rgb(200, 100, 0);
        let b = Color32::from_rgb(0, 0, 100);
        assert_eq!(blend_color(a, b, 0.0), a);
        assert_eq!(blend_color(a, b, 1.0), b);
        assert_eq!(blend_color(a, b, 0.5), Color32::from_rgb(100, 50, 50));
        assert_eq!(blend_color(a, b, f32::NAN), a);
        // An assigned macro color stays visibly distinct from a neutral gray track.
        let macro_blue = ACCENT;
        let neutral = crate::theme::MACRO_UNASSIGNED_COLOR;
        let base = CARD_BG;
        let colored_track = blend_color(macro_blue, base, 0.45);
        let gray_track = blend_color(neutral, base, 0.45);
        assert!(
            colored_track.b().saturating_sub(colored_track.r()) > 40,
            "blue macro track should remain visibly blue: {colored_track:?}"
        );
        assert!(
            gray_track.b().saturating_sub(gray_track.r()) < 20,
            "unassigned macro track should stay gray: {gray_track:?}"
        );
    }
}
