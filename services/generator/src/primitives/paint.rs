// Copyright 2026 The Quotehuna Authors
// SPDX-License-Identifier: Apache-2.0

use smallvec::SmallVec;
use vello::peniko::color::DynamicColor;
use vello::peniko::{Brush, Color, ColorStop, ColorStops, Extend, Gradient};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Stop {
    pub offset: f32,
    pub color: DynamicColor,
}

impl Stop {
    pub fn new(offset: f32, color: impl Into<DynamicColor>) -> Self {
        Self { offset, color: color.into() }
    }

    pub fn multiply_alpha(self, alpha: f32) -> Self {
        Self { 
            offset: self.offset,
            color: self.color.multiply_alpha(alpha),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Paint {
    Solid(DynamicColor),
    LinearGradient {
        start: (f64, f64),
        end: (f64, f64),
        stops: SmallVec<[Stop; 4]>,
        extend: Extend,
    },
    RadialGradient {
        center: (f64, f64),
        radius: f64,
        stops: SmallVec<[Stop; 4]>,
        extend: Extend,
    },
    SweepGradient {
        center: (f64, f64),
        start_angle: f32,
        end_angle: f32,
        stops: SmallVec<[Stop; 4]>,
        extend: Extend,
    },
}

impl Default for Paint {
    fn default() -> Self {
        Paint::Solid(Color::BLACK.into())
    }
}

impl Paint {
    pub fn solid(color: DynamicColor) -> Self {
        Paint::Solid(color)
    }

    fn build_stops(stops: &[Stop]) -> ColorStops {
        ColorStops(
            stops
                .iter()
                .map(|s| ColorStop { offset: s.offset, color: s.color })
                .collect(),
        )
    }

    /// The brush of this paint over a box of `w` x `h` at the origin.
    pub fn to_brush(&self, w: f64, h: f64) -> Brush {
        self.to_brush_in(0.0, 0.0, w, h)
    }

    /// The brush of this paint over a box at an arbitrary position. Gradient
    /// coordinates are fractions of the box, so text can align a gradient
    /// with the glyphs it covers.
    pub fn to_brush_in(&self, x0: f64, y0: f64, w: f64, h: f64) -> Brush {
        let (mut g, stops, extend) = match self {
            Paint::Solid(c) => return Brush::Solid(c.to_alpha_color()),
            Paint::LinearGradient { start, end, stops, extend } => (
                Gradient::new_linear(
                    (x0 + start.0 * w, y0 + start.1 * h),
                    (x0 + end.0 * w, y0 + end.1 * h),
                ),
                stops, extend,
            ),
            Paint::RadialGradient { center, radius, stops, extend } => (
                Gradient::new_radial(
                    (x0 + center.0 * w, y0 + center.1 * h),
                    (radius * w.max(h)) as f32,
                ),
                stops, extend,
            ),
            Paint::SweepGradient { center, start_angle, end_angle, stops, extend } => (
                Gradient::new_sweep(
                    (x0 + center.0 * w, y0 + center.1 * h),
                    *start_angle,
                    *end_angle,
                ),
                stops, extend,
            ),
        };
        g.stops = Self::build_stops(stops);
        g.extend = *extend;
        Brush::Gradient(g)
    }

    pub fn multiply_alpha(&self, alpha: f32) -> Self {
        match self {
            Paint::Solid(c) => Paint::Solid(c.multiply_alpha(alpha)),
            Paint::LinearGradient { start, end, stops, extend } => Paint::LinearGradient {
                start: *start,
                end: *end,
                stops: stops.into_iter().map(|s| s.multiply_alpha(alpha)).collect(),
                extend: *extend,
            },
            Paint::RadialGradient { center, radius, stops, extend } => Paint::RadialGradient {
                center: *center,
                radius: *radius,
                stops: stops.into_iter().map(|s| s.multiply_alpha(alpha)).collect(),
                extend: *extend,
            },
            Paint::SweepGradient { center, start_angle, end_angle, stops, extend } => Paint::SweepGradient {
                center: *center,
                start_angle: *start_angle,
                end_angle: *end_angle,
                stops: stops.into_iter().map(|s| s.multiply_alpha(alpha)).collect(),
                extend: *extend,
            },
        }
    }

    pub fn horizontal_edge_mask(fade_in: bool, fade_out: bool, frac: f32) -> Self {
        let f = frac.clamp(0.0, 0.5);
        let (opaque, clear) = (Color::BLACK, Color::BLACK.with_alpha(0.0));
        let mut stops: SmallVec<[Stop; 4]> = SmallVec::new();
        stops.push(Stop::new(0.0, if fade_in { clear } else { opaque }));
        if fade_in  { stops.push(Stop::new(f, opaque)); }
        if fade_out { stops.push(Stop::new(1.0 - f, opaque)); }
        stops.push(Stop::new(1.0, if fade_out { clear } else { opaque }));
        Paint::LinearGradient {
            start: (0.0, 0.0), end: (1.0, 0.0),
            stops, extend: Extend::Pad,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Stroke {
    pub width: f64,
    pub color: DynamicColor,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn two_stops() -> SmallVec<[Stop; 4]> {
        [Stop::new(0.0, Color::BLACK), Stop::new(1.0, Color::WHITE)].into_iter().collect()
    }

    fn linear() -> Paint {
        Paint::LinearGradient {
            start: (0.0, 0.0), end: (1.0, 1.0),
            stops: two_stops(), extend: Extend::default()
        }
    }

    #[test]
    fn solid_to_brush() {
        assert!(matches!(Paint::Solid(Color::BLACK.into()).to_brush(100.0, 100.0), Brush::Solid(_)));
    }

    #[test]
    fn gradients_to_brush() {
        assert!(matches!(linear().to_brush(200.0, 100.0), Brush::Gradient(_)));
        let radial = Paint::RadialGradient {
            center: (0.5, 0.5), radius: 0.5,
            stops: two_stops(), extend: Extend::default()
        };
        assert!(matches!(radial.to_brush(100.0, 100.0), Brush::Gradient(_)));
        let sweep = Paint::SweepGradient {
            center: (0.5, 0.5), start_angle: 0.0, end_angle: std::f32::consts::TAU,
            stops: two_stops(), extend: Extend::default()
        };
        assert!(matches!(sweep.to_brush(100.0, 100.0), Brush::Gradient(_)));
    }

    #[test]
    fn linear_endpoints_are_offset_and_scaled() {
        let Brush::Gradient(g) = linear().to_brush_in(10.0, 20.0, 200.0, 100.0) else { panic!() };
        let Gradient { kind: vello::peniko::GradientKind::Linear(l), .. } = g else { panic!() };
        assert_eq!((l.start.x, l.start.y), (10.0, 20.0));
        assert_eq!((l.end.x, l.end.y), (210.0, 120.0));
    }

    #[test]
    fn stops_respect_alpha() {
        let stops = [Stop::new(0.0, Color::BLACK.with_alpha(0.5))];
        let cs = Paint::build_stops(&stops);
        assert!((cs[0].color.components[3] - 0.5).abs() < 1e-6);
    }

    #[test]
    fn edge_mask_stops() {
        let Paint::LinearGradient { stops, .. } = Paint::horizontal_edge_mask(true, true, 0.1)
        else { panic!() };
        assert_eq!(stops.len(), 4);
        let Paint::LinearGradient { stops, .. } = Paint::horizontal_edge_mask(false, false, 0.1)
        else { panic!() };
        assert_eq!(stops.len(), 2);
    }
}