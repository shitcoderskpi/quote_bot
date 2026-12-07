// Copyright 2026 The Quotehuna Authors
// SPDX-License-Identifier: Apache-2.0

//! Style modifiers for layout nodes: direction, alignment, sizing, spacing,
//! insets and visual transforms. Everything here produces a `StyleMod`, to be
//! applied inside `(style ...)` or directly in `(node ...)`.

use super::helpers::{steel_list_to_vec, symbol_str};
use crate::templater::types::{SchemeDimension, SchemeNumber, Side, StyleMod};
use steel::rerrs::ErrorKind;
use steel::rvals::{FromSteelVal, SteelVal};
use steel::steel_vm::engine::Engine;
use steel::steel_vm::register_fn::RegisterFn;
use steel::SteelErr;
use taffy::prelude::*;
use vello::peniko::Mix;

pub(super) fn register(engine: &mut Engine) {
    engine.register_fn("direction", fn_direction);
    engine.register_fn("align-items", fn_align_items);
    engine.register_fn("justify-content", fn_justify_content);
    engine.register_fn("display", fn_display);
    engine.register_fn("position", fn_position);

    engine.register_fn("width", fn_width);
    engine.register_fn("height", fn_height);
    engine.register_fn("max-width", fn_max_width);
    engine.register_fn("max-height", fn_max_height);
    engine.register_fn("min-width", fn_min_width);
    engine.register_fn("min-height", fn_min_height);

    engine.register_fn("%make-padding", fn_make_padding);
    engine.register_fn("padding-xy", fn_padding_xy);
    engine.register_fn("margin", fn_margin);
    engine.register_fn("margin-top", |d: SchemeDimension| StyleMod::MarginSide { side: Side::Top, dim: d });
    engine.register_fn("margin-right", |d: SchemeDimension| StyleMod::MarginSide { side: Side::Right, dim: d });
    engine.register_fn("margin-bottom", |d: SchemeDimension| StyleMod::MarginSide { side: Side::Bottom, dim: d });
    engine.register_fn("margin-left", |d: SchemeDimension| StyleMod::MarginSide { side: Side::Left, dim: d });
    engine.register_fn("gap", fn_gap);
    engine.register_fn("inset", fn_inset);
    engine.register_fn("top", |d: SchemeDimension| StyleMod::InsetSide { side: Side::Top, dim: d });
    engine.register_fn("right", |d: SchemeDimension| StyleMod::InsetSide { side: Side::Right, dim: d });
    engine.register_fn("bottom", |d: SchemeDimension| StyleMod::InsetSide { side: Side::Bottom, dim: d });
    engine.register_fn("left", |d: SchemeDimension| StyleMod::InsetSide { side: Side::Left, dim: d });

    engine.register_fn("opacity", fn_opacity);
    engine.register_fn("rotate", fn_rotate);
    engine.register_fn("blend-mode", fn_blend_mode);

    // Zero-argument aliases for common modifier combinations.
    engine.register_fn("flex-row", || StyleMod::Direction(FlexDirection::Row));
    engine.register_fn("flex-column", || StyleMod::Direction(FlexDirection::Column));
    engine.register_fn("align-start", || StyleMod::AlignItems(Some(AlignItems::FLEX_START)));
    engine.register_fn("align-center", || StyleMod::AlignItems(Some(AlignItems::CENTER)));
    engine.register_fn("align-end", || StyleMod::AlignItems(Some(AlignItems::FLEX_END)));
    engine.register_fn("justify-center", || StyleMod::JustifyContent(Some(JustifyContent::CENTER)));
    engine.register_fn("justify-between", || StyleMod::JustifyContent(Some(JustifyContent::SPACE_BETWEEN)));
    engine.register_fn("justify-evenly", || StyleMod::JustifyContent(Some(JustifyContent::SPACE_EVENLY)));
    engine.register_fn("hidden", || StyleMod::Display(Display::None));
    engine.register_fn("absolute", || StyleMod::Position(Position::Absolute));
    engine.register_fn("relative", || StyleMod::Position(Position::Relative));
}

fn fn_direction(val: SteelVal) -> Result<StyleMod, SteelErr> {
    let s = symbol_str(&val, "direction")?;
    match s.as_ref() {
        "row" => Ok(StyleMod::Direction(FlexDirection::Row)),
        "column" => Ok(StyleMod::Direction(FlexDirection::Column)),
        "row-reverse" => Ok(StyleMod::Direction(FlexDirection::RowReverse)),
        "column-reverse" => Ok(StyleMod::Direction(FlexDirection::ColumnReverse)),
        _ => Err(SteelErr::new(
            ErrorKind::BadSyntax,
            format!(
            "direction: unknown value '{}', expected one of: row, column, row-reverse, column-reverse",
            s
        ))),
    }
}

fn fn_align_items(val: SteelVal) -> Result<StyleMod, SteelErr> {
    let s = symbol_str(&val, "align-items")?;
    let ai = match s.as_ref() {
        "start" | "flex-start" => Some(AlignItems::FLEX_START),
        "end" | "flex-end" => Some(AlignItems::FLEX_END),
        "center" => Some(AlignItems::CENTER),
        "stretch" => Some(AlignItems::STRETCH),
        "baseline" => Some(AlignItems::BASELINE),
        _ => return Err(
            SteelErr::new(ErrorKind::BadSyntax,
            format!(
            "align-items: unknown value '{}', expected one of: start, end, center, stretch, baseline",
            s
        ))),
    };
    Ok(StyleMod::AlignItems(ai))
}

fn fn_justify_content(val: SteelVal) -> Result<StyleMod, SteelErr> {
    let s = symbol_str(&val, "justify-content")?;
    let jc = match s.as_ref() {
        "start" | "flex-start" => Some(JustifyContent::FLEX_START),
        "end" | "flex-end" => Some(JustifyContent::FLEX_END),
        "center" => Some(JustifyContent::CENTER),
        "space-between" => Some(JustifyContent::SPACE_BETWEEN),
        "space-around" => Some(JustifyContent::SPACE_AROUND),
        "space-evenly" => Some(JustifyContent::SPACE_EVENLY),
        _ => return Err(
            SteelErr::new(ErrorKind::BadSyntax,
            format!(
            "justify-content: unknown value '{}', expected one of: start, end, center, space-between, space-around, space-evenly",
            s
        ))),
    };
    Ok(StyleMod::JustifyContent(jc))
}

fn fn_display(val: SteelVal) -> Result<StyleMod, SteelErr> {
    let s = symbol_str(&val, "display")?;
    match s.as_ref() {
        "flex" => Ok(StyleMod::Display(Display::Flex)),
        "none" => Ok(StyleMod::Display(Display::None)),
        _ => Err(SteelErr::new(ErrorKind::BadSyntax,
            format!("display: unknown value '{}', expected: flex, none", s)
        )),
    }
}

fn fn_position(val: SteelVal) -> Result<StyleMod, SteelErr> {
    let s = symbol_str(&val, "position")?;
    match s.as_ref() {
        "absolute" => Ok(StyleMod::Position(Position::Absolute)),
        "relative" => Ok(StyleMod::Position(Position::Relative)),
        _ => Err(SteelErr::new(ErrorKind::BadSyntax,
            format!("position: unknown value '{}', expected: absolute, relative", s)
        )),
    }
}

fn fn_width(d: SchemeDimension) -> StyleMod { StyleMod::Width(d) }
fn fn_height(d: SchemeDimension) -> StyleMod { StyleMod::Height(d) }
fn fn_max_width(d: SchemeDimension) -> StyleMod { StyleMod::MaxWidth(d) }
fn fn_max_height(d: SchemeDimension) -> StyleMod { StyleMod::MaxHeight(d) }
fn fn_min_width(d: SchemeDimension) -> StyleMod { StyleMod::MinWidth(d) }
fn fn_min_height(d: SchemeDimension) -> StyleMod { StyleMod::MinHeight(d) }

fn fn_make_padding(args: SteelVal) -> Result<StyleMod, SteelErr> {
    let list = steel_list_to_vec(&args)?;
    if list.len() == 1 {
        let d = SchemeDimension::from_steelval(&list[0])?;
        Ok(StyleMod::PaddingUniform(d))
    } else if list.len() == 4 {
        let t = SchemeDimension::from_steelval(&list[0])?;
        let r = SchemeDimension::from_steelval(&list[1])?;
        let b = SchemeDimension::from_steelval(&list[2])?;
        let l = SchemeDimension::from_steelval(&list[3])?;
        Ok(StyleMod::PaddingTRBL(t, r, b, l))
    } else {
        Err(SteelErr::new(
            ErrorKind::BadSyntax,
            format!("padding: expected 1 or 4 arguments, got {}", list.len())
        ))
    }
}
fn fn_padding_xy(h: SchemeDimension, v: SchemeDimension) -> StyleMod { StyleMod::PaddingXY(h, v) }

fn fn_margin(d: SchemeDimension) -> StyleMod { StyleMod::MarginUniform(d) }
fn fn_gap(d: SchemeDimension) -> StyleMod { StyleMod::GapUniform(d) }

fn fn_inset(
    t: SchemeDimension, r: SchemeDimension,
    b: SchemeDimension, l: SchemeDimension,
) -> StyleMod {
    StyleMod::InsetAll(t, r, b, l)
}

fn fn_opacity(v: SchemeNumber) -> StyleMod { StyleMod::Opacity(v.0 as f32) }
fn fn_rotate(v: SchemeNumber) -> StyleMod { StyleMod::Rotate(v.0) }

fn fn_blend_mode(val: SteelVal) -> Result<StyleMod, SteelErr> {
    let s = symbol_str(&val, "blend-mode")?;
    let mix = match s.as_ref() {
        "normal" => Mix::Normal,
        "multiply" => Mix::Multiply,
        "screen" => Mix::Screen,
        "overlay" => Mix::Overlay,
        "darken" => Mix::Darken,
        "lighten" => Mix::Lighten,
        "color-dodge" => Mix::ColorDodge,
        "color-burn" => Mix::ColorBurn,
        "hard-light" => Mix::HardLight,
        "soft-light" => Mix::SoftLight,
        "difference" => Mix::Difference,
        "exclusion" => Mix::Exclusion,
        "hue" => Mix::Hue,
        "saturation" => Mix::Saturation,
        "color" => Mix::Color,
        "luminosity" => Mix::Luminosity,
        _ => return Err(SteelErr::new(
            ErrorKind::BadSyntax,
            format!("blend-mode: unknown value '{}', expected one of: normal, multiply, screen, overlay, darken, lighten, color-dodge, color-burn, hard-light, soft-light, difference, exclusion, hue, saturation, color, luminosity", s)
        )),
    };
    Ok(StyleMod::BlendMode(mix))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::templater::functions::helpers::test_support::{make_steel_list, steel_dim};

    #[test]
    fn width_height_fns() {
        let w = fn_width(SchemeDimension::Length(100.0));
        assert!(matches!(w, StyleMod::Width(_)));
        let h = fn_height(SchemeDimension::Length(50.0));
        assert!(matches!(h, StyleMod::Height(_)));
    }

    #[test]
    fn opacity_fn() {
        let o = fn_opacity(SchemeNumber(0.5));
        assert!(matches!(o, StyleMod::Opacity(v) if (v - 0.5).abs() < 0.0001));
    }

    #[test]
    fn rotate_fn() {
        let r = fn_rotate(SchemeNumber(90.0));
        assert!(matches!(r, StyleMod::Rotate(v) if v == 90.0));
    }

    #[test]
    fn direction_all_variants() {
        for (sym, expected) in [
            ("row", FlexDirection::Row),
            ("column", FlexDirection::Column),
            ("row-reverse", FlexDirection::RowReverse),
            ("column-reverse", FlexDirection::ColumnReverse),
        ] {
            let val = SteelVal::SymbolV(sym.into());
            let result = fn_direction(val).unwrap();
            assert!(matches!(result, StyleMod::Direction(d) if d == expected));
        }
    }

    #[test]
    fn direction_error() {
        let val = SteelVal::SymbolV("diagonal".into());
        assert!(fn_direction(val).is_err());
    }

    #[test]
    fn align_items_all_variants() {
        for sym in ["start", "flex-start", "end", "flex-end", "center", "stretch", "baseline"] {
            let val = SteelVal::SymbolV(sym.into());
            assert!(fn_align_items(val).is_ok());
        }
    }

    #[test]
    fn align_items_error() {
        let val = SteelVal::SymbolV("middle".into());
        assert!(fn_align_items(val).is_err());
    }

    #[test]
    fn justify_content_all_variants() {
        for sym in ["start", "flex-start", "end", "flex-end", "center",
                     "space-between", "space-around", "space-evenly"] {
            let val = SteelVal::SymbolV(sym.into());
            assert!(fn_justify_content(val).is_ok());
        }
    }

    #[test]
    fn justify_content_error() {
        let val = SteelVal::SymbolV("spread".into());
        assert!(fn_justify_content(val).is_err());
    }

    #[test]
    fn display_flex() {
        let val = SteelVal::SymbolV("flex".into());
        assert!(matches!(fn_display(val).unwrap(), StyleMod::Display(Display::Flex)));
    }

    #[test]
    fn display_none() {
        let val = SteelVal::SymbolV("none".into());
        assert!(matches!(fn_display(val).unwrap(), StyleMod::Display(Display::None)));
    }

    #[test]
    fn display_error() {
        let val = SteelVal::SymbolV("grid".into());
        assert!(fn_display(val).is_err());
    }

    #[test]
    fn position_absolute() {
        let val = SteelVal::SymbolV("absolute".into());
        assert!(matches!(fn_position(val).unwrap(), StyleMod::Position(Position::Absolute)));
    }

    #[test]
    fn position_relative() {
        let val = SteelVal::SymbolV("relative".into());
        assert!(matches!(fn_position(val).unwrap(), StyleMod::Position(Position::Relative)));
    }

    #[test]
    fn position_error() {
        let val = SteelVal::SymbolV("fixed".into());
        assert!(fn_position(val).is_err());
    }

    #[test]
    fn make_padding_uniform() {
        let args = make_steel_list(vec![steel_dim(10.0)]);
        let result = fn_make_padding(args).unwrap();
        assert!(matches!(result, StyleMod::PaddingUniform(_)));
    }

    #[test]
    fn make_padding_trbl() {
        let args = make_steel_list(vec![
            steel_dim(1.0), steel_dim(2.0), steel_dim(3.0), steel_dim(4.0),
        ]);
        let result = fn_make_padding(args).unwrap();
        assert!(matches!(result, StyleMod::PaddingTRBL(..)));
    }

    #[test]
    fn make_padding_error_bad_count() {
        let args = make_steel_list(vec![steel_dim(1.0), steel_dim(2.0)]);
        assert!(fn_make_padding(args).is_err());
    }

    #[test]
    fn padding_xy_fn() {
        let result = fn_padding_xy(SchemeDimension::Length(10.0), SchemeDimension::Length(5.0));
        assert!(matches!(result, StyleMod::PaddingXY(..)));
    }

    #[test]
    fn margin_fn() {
        let result = fn_margin(SchemeDimension::Length(8.0));
        assert!(matches!(result, StyleMod::MarginUniform(_)));
    }

    #[test]
    fn gap_fn() {
        let result = fn_gap(SchemeDimension::Length(4.0));
        assert!(matches!(result, StyleMod::GapUniform(_)));
    }

    #[test]
    fn inset_fn() {
        let result = fn_inset(
            SchemeDimension::Length(1.0),
            SchemeDimension::Length(2.0),
            SchemeDimension::Length(3.0),
            SchemeDimension::Length(4.0),
        );
        assert!(matches!(result, StyleMod::InsetAll(..)));
    }

    #[test]
    fn max_min_width_height_fns() {
        assert!(matches!(fn_max_width(SchemeDimension::Length(500.0)), StyleMod::MaxWidth(_)));
        assert!(matches!(fn_max_height(SchemeDimension::Length(300.0)), StyleMod::MaxHeight(_)));
        assert!(matches!(fn_min_width(SchemeDimension::Length(10.0)), StyleMod::MinWidth(_)));
        assert!(matches!(fn_min_height(SchemeDimension::Length(5.0)), StyleMod::MinHeight(_)));
    }
}
