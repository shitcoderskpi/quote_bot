// Copyright 2026 The Quotehuna Authors
// SPDX-License-Identifier: Apache-2.0

use super::helpers::steel_list_to_vec;
use crate::primitives::paint::{Paint, Stroke};
use crate::primitives::shape::{Corners, ShapeKind};
use crate::templater::types::{SchemeDimension, SchemeNumber, ShapeMod, SteelPaint, SteelShapeKind};
use steel::rerrs::ErrorKind;
use steel::rvals::{FromSteelVal, SteelVal};
use steel::steel_vm::engine::Engine;
use steel::steel_vm::register_fn::RegisterFn;
use steel::SteelErr;
use vello::peniko::Color;

pub(super) fn register(engine: &mut Engine) {
    engine.register_fn("svg-path", fn_svg_path);
    engine.register_fn("fill", fn_fill);
    engine.register_fn("stroke", fn_stroke);
    engine.register_fn("%make-circle", fn_make_circle);
    engine.register_fn("%make-rect", fn_make_rect);
    engine.register_fn("%make-rounded-rect", fn_make_rounded_rect);
}

fn fn_svg_path(d: String) -> SteelShapeKind {
    SteelShapeKind::new(ShapeKind::Path { data: d })
}

fn fn_fill(paint: SteelPaint) -> ShapeMod {
    ShapeMod::Fill(paint.0)
}

fn fn_stroke(paint: SteelPaint, width: SchemeNumber) -> ShapeMod {
    ShapeMod::Stroke(Stroke { width: width.0, color: match paint.0 {
        Paint::Solid(c) => c.into(),
        _ => Color::BLACK.into(),
    }})
}

fn fn_make_circle(args: SteelVal) -> Result<SteelShapeKind, SteelErr> {
    let list = steel_list_to_vec(&args)?;
    if list.is_empty() {
        Ok(SteelShapeKind::new(ShapeKind::Circle))
    } else if list.len() == 1 {
        let d = SchemeDimension::from_steelval(&list[0])?;
        let v = d.to_f32() as f32;
        Ok(SteelShapeKind::with_size(ShapeKind::Circle, v, v))
    } else if list.len() == 2 {
        let w = SchemeDimension::from_steelval(&list[0])?;
        let h = SchemeDimension::from_steelval(&list[1])?;
        Ok(SteelShapeKind::with_size(ShapeKind::Circle, w.to_f32() as f32, h.to_f32() as f32))
    } else {
        Err(SteelErr::new(ErrorKind::BadSyntax,
            format!("circle: expected 0, 1, or 2 arguments, got {}", list.len())
        ))
    }
}

fn fn_make_rect(args: SteelVal) -> Result<SteelShapeKind, SteelErr> {
    let list = steel_list_to_vec(&args)?;
    if list.is_empty() {
        Ok(SteelShapeKind::new(ShapeKind::Rect { corners: Corners::zero() }))
    } else if list.len() == 1 {
        let d = SchemeDimension::from_steelval(&list[0])?;
        let v = d.to_f32() as f32;
        Ok(SteelShapeKind::with_size(ShapeKind::Rect { corners: Corners::zero() }, v, v))
    } else if list.len() == 2 {
        let w = SchemeDimension::from_steelval(&list[0])?;
        let h = SchemeDimension::from_steelval(&list[1])?;
        Ok(SteelShapeKind::with_size(ShapeKind::Rect { corners: Corners::zero() }, w.to_f32() as f32, h.to_f32() as f32))
    } else {
        Err(SteelErr::new(
            ErrorKind::BadSyntax,
            format!("rect: expected 0, 1, or 2 arguments, got {}", list.len())
        ))
    }
}

fn fn_make_rounded_rect(args: SteelVal) -> Result<SteelShapeKind, SteelErr> {
    let list = steel_list_to_vec(&args)?;

    if list.len() == 1 {
        let r = SchemeDimension::from_steelval(&list[0])?;
        let v = r.to_f32();
        Ok(SteelShapeKind::new(ShapeKind::Rect { corners: Corners::all(v as f64) }))
    } else if list.len() == 4 {
        let tl = SchemeDimension::from_steelval(&list[0])?;
        let tr = SchemeDimension::from_steelval(&list[1])?;
        let br = SchemeDimension::from_steelval(&list[2])?;
        let bl = SchemeDimension::from_steelval(&list[3])?;
        Ok(SteelShapeKind::new(ShapeKind::Rect {
            corners: Corners {
                top_left: tl.to_f32() as f64,
                top_right: tr.to_f32() as f64,
                bottom_right: br.to_f32() as f64,
                bottom_left: bl.to_f32() as f64,
            },
        }))
    } else {
        Err(SteelErr::new(
            ErrorKind::BadSyntax,
            format!("rounded-rect: expected 1 or 4 arguments, got {}", list.len())
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::primitives::paint::Paint;
    use crate::templater::functions::helpers::test_support::{make_steel_list, steel_dim};

    #[test]
    fn fill_creates_shape_mod() {
        let p = SteelPaint(Paint::solid(Color::BLACK.into()));
        let m = fn_fill(p);
        assert!(matches!(m, ShapeMod::Fill(_)));
    }

    #[test]
    fn stroke_creates_shape_mod() {
        let p = SteelPaint(Paint::solid(Color::WHITE.into()));
        let m = fn_stroke(p, SchemeNumber(3.0));
        match m {
            ShapeMod::Stroke(s) => {
                assert_eq!(s.width, 3.0);
                assert_eq!(s.color, Color::WHITE.into());
            }
            _ => panic!("Expected Stroke"),
        }
    }

    #[test]
    fn stroke_gradient_paint_falls_back_to_black() {
        let p = SteelPaint(Paint::LinearGradient {
            start: (0.0, 0.0),
            end: (1.0, 1.0),
            stops: vec![].into(),
            extend: Default::default(),
        });
        let m = fn_stroke(p, SchemeNumber(1.0));
        match m {
            ShapeMod::Stroke(s) => assert_eq!(s.color, Color::BLACK.into()),
            _ => panic!("Expected Stroke"),
        }
    }

    #[test]
    fn svg_path_creates_shape_kind() {
        let s = fn_svg_path("M 0 0 L 10 10".to_string());
        assert!(matches!(s.kind, ShapeKind::Path { ref data } if data == "M 0 0 L 10 10"));
    }

    #[test]
    fn make_circle_no_args() {
        let args = make_steel_list(vec![]);
        let result = fn_make_circle(args).unwrap();
        assert!(matches!(result.kind, ShapeKind::Circle));
        assert!(result.width.is_none());
    }

    #[test]
    fn make_circle_one_arg() {
        let args = make_steel_list(vec![steel_dim(50.0)]);
        let result = fn_make_circle(args).unwrap();
        assert!(matches!(result.kind, ShapeKind::Circle));
        assert_eq!(result.width, Some(50.0));
        assert_eq!(result.height, Some(50.0));
    }

    #[test]
    fn make_circle_two_args() {
        let args = make_steel_list(vec![steel_dim(80.0), steel_dim(60.0)]);
        let result = fn_make_circle(args).unwrap();
        assert_eq!(result.width, Some(80.0));
        assert_eq!(result.height, Some(60.0));
    }

    #[test]
    fn make_circle_error_too_many_args() {
        let args = make_steel_list(vec![steel_dim(1.0), steel_dim(2.0), steel_dim(3.0)]);
        assert!(fn_make_circle(args).is_err());
    }

    #[test]
    fn make_rect_no_args() {
        let args = make_steel_list(vec![]);
        let result = fn_make_rect(args).unwrap();
        assert!(matches!(result.kind, ShapeKind::Rect { .. }));
    }

    #[test]
    fn make_rect_one_arg() {
        let args = make_steel_list(vec![steel_dim(100.0)]);
        let result = fn_make_rect(args).unwrap();
        assert_eq!(result.width, Some(100.0));
    }

    #[test]
    fn make_rect_two_args() {
        let args = make_steel_list(vec![steel_dim(100.0), steel_dim(50.0)]);
        let result = fn_make_rect(args).unwrap();
        assert_eq!(result.width, Some(100.0));
        assert_eq!(result.height, Some(50.0));
    }

    #[test]
    fn make_rect_error_too_many() {
        let args = make_steel_list(vec![steel_dim(1.0), steel_dim(2.0), steel_dim(3.0)]);
        assert!(fn_make_rect(args).is_err());
    }

    #[test]
    fn make_rounded_rect_four_args() {
        let args = make_steel_list(vec![
            steel_dim(5.0), steel_dim(10.0), steel_dim(15.0), steel_dim(20.0),
        ]);
        let result = fn_make_rounded_rect(args).unwrap();
        match result.kind {
            ShapeKind::Rect { corners } => {
                assert_eq!(corners.top_left, 5.0);
                assert_eq!(corners.top_right, 10.0);
                assert_eq!(corners.bottom_right, 15.0);
                assert_eq!(corners.bottom_left, 20.0);
            }
            _ => panic!("Expected Rect"),
        }
    }

    #[test]
    fn make_rounded_rect_error_bad_count() {
        let args = make_steel_list(vec![steel_dim(1.0), steel_dim(2.0)]);
        assert!(fn_make_rounded_rect(args).is_err());
    }
}
