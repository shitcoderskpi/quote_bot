// Copyright 2026 The Quotehuna Authors
// SPDX-License-Identifier: Apache-2.0

use super::helpers::steel_list_to_vec;
use crate::primitives::paint::{Paint, Stop};
use crate::templater::types::{SchemeNumber, SteelAngle, SteelColor, SteelPaint, SteelStop};
use smallvec::SmallVec;
use steel::SteelErr;
use steel::rerrs::ErrorKind;
use steel::rvals::{FromSteelVal, SteelVal};
use steel::steel_vm::engine::Engine;
use steel::steel_vm::register_fn::RegisterFn;

pub(super) fn register(engine: &mut Engine) {
    engine.register_fn("solid", fn_solid);
    engine.register_fn("angle", fn_angle);
    engine.register_fn("stop", fn_stop);
    engine.register_fn("%make-linear-gradient", fn_make_linear_gradient);
    engine.register_fn("%make-radial-gradient", fn_make_radial_gradient);
    engine.register_fn("%make-sweep-gradient", fn_make_sweep_gradient);
}

fn fn_solid(c: SteelColor) -> SteelPaint {
    SteelPaint(Paint::Solid(c.0))
}

fn fn_angle(deg: SchemeNumber) -> SteelAngle {
    SteelAngle(deg.0)
}

fn fn_stop(pct: SchemeNumber, color: SteelColor) -> SteelStop {
    SteelStop {
        offset: (pct.0 / 100.0) as f32,
        color: color.0,
    }
}

fn fn_make_linear_gradient(args: SteelVal) -> Result<SteelPaint, SteelErr> {
    let list = steel_list_to_vec(&args)?;

    if list.len() == 2 && SteelColor::from_steelval(&list[0]).is_ok() && SteelColor::from_steelval(&list[1]).is_ok() {
        let top = SteelColor::from_steelval(&list[0])?;
        let bottom = SteelColor::from_steelval(&list[1])?;
        return Ok(SteelPaint(Paint::LinearGradient {
            start: (0.0, 0.0),
            end: (0.0, 1.0),
            stops: SmallVec::from_slice([
                Stop { offset: 0.0, color: top.0 },
                Stop { offset: 1.0, color: bottom.0 },
            ].as_ref()),
            extend: Default::default(),
        }));
    }

    let mut angle_deg: f64 = 0.0;
    let mut stops: SmallVec<[Stop; 4]> = SmallVec::new();

    for item in &list {
        if let Ok(a) = SteelAngle::from_steelval(item) {
            angle_deg = a.0;
        } else if let Ok(s) = SteelStop::from_steelval(item) {
            stops.push(Stop { offset: s.offset, color: s.color });
        } else {
            return Err(SteelErr::new(
                ErrorKind::BadSyntax,
                format!("linear-gradient: unexpected argument: {:?}", item)
            ));
        }
    }

    if stops.len() < 2 {
        return Err(SteelErr::new(
            ErrorKind::BadSyntax,
            "linear-gradient: need exactly 2 colors OR at least 2 stops".to_string()
        ));
    }

    let rad = (angle_deg - 90.0_f64).to_radians();
    let (dx, dy) = (rad.cos(), rad.sin());
    let start = (0.5 - dx / 2.0, 0.5 - dy / 2.0);
    let end = (0.5 + dx / 2.0, 0.5 + dy / 2.0);

    Ok(SteelPaint(Paint::LinearGradient {
        start,
        end,
        stops,
        extend: Default::default(),
    }))
}

fn fn_make_radial_gradient(args: SteelVal) -> Result<SteelPaint, SteelErr> {
    let list = steel_list_to_vec(&args)?;

    if list.len() == 2
        && SteelColor::from_steelval(&list[0]).is_ok()
        && SteelColor::from_steelval(&list[1]).is_ok()
    {
        let inner = SteelColor::from_steelval(&list[0])?;
        let outer = SteelColor::from_steelval(&list[1])?;
        return Ok(SteelPaint(Paint::RadialGradient {
            center: (0.5, 0.5),
            radius: 0.5,
            stops: SmallVec::from_slice([
                Stop { offset: 0.0, color: inner.0 },
                Stop { offset: 1.0, color: outer.0 },
            ].as_ref()
            ),
            extend: Default::default(),
        }));
    }

    let mut stops: SmallVec<[Stop; 4]> = SmallVec::new();
    for item in &list {
        if let Ok(s) = SteelStop::from_steelval(item) {
            stops.push(Stop { offset: s.offset, color: s.color });
        } else {
            return Err(SteelErr::new(ErrorKind::BadSyntax,
                format!("radial-gradient: unexpected argument: {:?}", item)
            ));
        }
    }

    if stops.len() < 2 {
        return Err(SteelErr::new(
            ErrorKind::BadSyntax,
            "radial-gradient: need exactly 2 colors OR at least 2 stops".to_string()
        ));
    }

    Ok(SteelPaint(Paint::RadialGradient {
        center: (0.5, 0.5),
        radius: 0.5,
        stops,
        extend: Default::default(),
    }))
}

fn fn_make_sweep_gradient(args: SteelVal) -> Result<SteelPaint, SteelErr> {
    let list = steel_list_to_vec(&args)?;

    let mut angles: Vec<f32> = Vec::new();
    let mut stops: SmallVec<[Stop; 4]> = SmallVec::new();

    for item in &list {
        if let Ok(a) = SteelAngle::from_steelval(item) {
            angles.push(a.0 as f32);
        } else if let Ok(s) = SteelStop::from_steelval(item) {
            stops.push(Stop { offset: s.offset, color: s.color });
        } else {
            return Err(SteelErr::new(
                ErrorKind::BadSyntax,
                format!("sweep-gradient: unexpected argument: {:?}", item)
            ));
        }
    }

    let start_angle = angles.first().copied().unwrap_or(0.0);
    let end_angle = angles.get(1).copied().unwrap_or(360.0);

    if stops.len() < 2 {
        return Err(SteelErr::new(
            ErrorKind::BadSyntax,
            "sweep-gradient: need at least 2 stops".to_string()
        ));
    }

    Ok(SteelPaint(Paint::SweepGradient {
        center: (0.5, 0.5),
        start_angle,
        end_angle,
        stops,
        extend: Default::default(),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::templater::functions::helpers::test_support::{make_steel_list, steel_num};
    use steel::rvals::IntoSteelVal;
    use vello::peniko::Color;

    fn steel_stop(pct: f64, r: u8, g: u8, b: u8) -> SteelVal {
        let stop = fn_stop(steel_num(pct), SteelColor(Color::from_rgb8(r, g, b).into()));
        stop.into_steelval().unwrap()
    }

    fn steel_angle(deg: f64) -> SteelVal {
        let a = fn_angle(steel_num(deg));
        a.into_steelval().unwrap()
    }

    #[test]
    fn solid_wraps_color() {
        let c = SteelColor(Color::BLACK.into());
        let p = fn_solid(c);
        assert!(matches!(p.0, Paint::Solid(_)));
    }

    #[test]
    fn angle_wraps_degrees() {
        let a = fn_angle(steel_num(45.0));
        assert_eq!(a.0, 45.0);
    }

    #[test]
    fn stop_normalizes_offset() {
        let s = fn_stop(steel_num(50.0), SteelColor(Color::BLACK.into()));
        assert!((s.offset - 0.5).abs() < 0.0001);
    }

    #[test]
    fn linear_gradient_with_angle_and_stops() {
        let args = make_steel_list(vec![
            steel_angle(90.0),
            steel_stop(0.0, 255, 0, 0),
            steel_stop(100.0, 0, 0, 255),
        ]);
        let result = fn_make_linear_gradient(args).unwrap();
        assert!(matches!(result.0, Paint::LinearGradient { .. }));
    }

    #[test]
    fn linear_gradient_error_too_few_stops() {
        let args = make_steel_list(vec![
            steel_angle(45.0),
            steel_stop(0.0, 255, 0, 0),
        ]);
        let result = fn_make_linear_gradient(args);
        assert!(result.is_err());
    }

    #[test]
    fn linear_gradient_error_bad_argument() {
        let args = make_steel_list(vec![
            SteelVal::StringV("bad".into()),
        ]);
        let result = fn_make_linear_gradient(args);
        assert!(result.is_err());
    }

    #[test]
    fn radial_gradient_with_stops() {
        let args = make_steel_list(vec![
            steel_stop(0.0, 255, 0, 0),
            steel_stop(50.0, 0, 255, 0),
            steel_stop(100.0, 0, 0, 255),
        ]);
        let result = fn_make_radial_gradient(args).unwrap();
        assert!(matches!(result.0, Paint::RadialGradient { .. }));
    }

    #[test]
    fn radial_gradient_error_too_few_stops() {
        let args = make_steel_list(vec![
            steel_stop(0.0, 255, 0, 0),
        ]);
        let result = fn_make_radial_gradient(args);
        assert!(result.is_err());
    }

    #[test]
    fn radial_gradient_error_bad_argument() {
        let args = make_steel_list(vec![
            SteelVal::IntV(42),
        ]);
        let result = fn_make_radial_gradient(args);
        assert!(result.is_err());
    }

    #[test]
    fn sweep_gradient_with_angles_and_stops() {
        let args = make_steel_list(vec![
            steel_angle(0.0),
            steel_angle(180.0),
            steel_stop(0.0, 255, 0, 0),
            steel_stop(100.0, 0, 0, 255),
        ]);
        let result = fn_make_sweep_gradient(args).unwrap();
        assert!(matches!(result.0, Paint::SweepGradient { start_angle, end_angle, .. }
            if start_angle == 0.0 && end_angle == 180.0));
    }

    #[test]
    fn sweep_gradient_error_too_few_stops() {
        let args = make_steel_list(vec![
            steel_stop(0.0, 255, 0, 0),
        ]);
        assert!(fn_make_sweep_gradient(args).is_err());
    }

    #[test]
    fn sweep_gradient_error_bad_argument() {
        let args = make_steel_list(vec![
            SteelVal::StringV("nope".into()),
        ]);
        assert!(fn_make_sweep_gradient(args).is_err());
    }
}
