// Copyright 2026 The Quotehuna Authors
// SPDX-License-Identifier: Apache-2.0

use steel::rvals::IntoSteelVal;
use super::helpers::symbol_str;
use crate::primitives::paint::Paint;
use crate::primitives::text::{ClampMarker, LineClamp, SpoilerStyle, TextOverflow};
use crate::templater::types::TextMod::Weight;
use crate::templater::types::{SchemeDimension, SchemeNumber, SteelColor, SteelPaint, TextMod};
use steel::rerrs::ErrorKind;
use steel::rvals::{FromSteelVal, SteelVal};
use steel::steel_vm::engine::Engine;
use steel::steel_vm::register_fn::RegisterFn;
use steel::SteelErr;

pub(super) fn register(engine: &mut Engine) {
    engine.register_fn("size", fn_size);
    engine.register_fn("color", fn_color);
    engine.register_fn("family", fn_family);
    engine.register_fn("weight", fn_weight);

    engine.register_fn("thin", || Weight(parley::FontWeight::new(100.0)));
    engine.register_fn("extra-light", || Weight(parley::FontWeight::new(200.0)));
    engine.register_fn("light", || Weight(parley::FontWeight::new(300.0)));
    engine.register_fn("regular", || Weight(parley::FontWeight::new(400.0)));
    engine.register_fn("medium", || Weight(parley::FontWeight::new(500.0)));
    engine.register_fn("semi-bold", || Weight(parley::FontWeight::new(600.0)));
    engine.register_fn("bold", || Weight(parley::FontWeight::new(700.0)));
    engine.register_fn("extra-bold", || Weight(parley::FontWeight::new(800.0)));
    engine.register_fn("black", || Weight(parley::FontWeight::new(900.0)));

    engine.register_fn("italic", fn_italic);
    engine.register_fn("underline", || TextMod::Underline);
    engine.register_fn("strikethrough", || TextMod::Strikethrough);
    engine.register_fn("spoiler", fn_spoiler);
    engine.register_fn("spoiler-feather", fn_spoiler_feather);
    engine.register_fn("letter-spacing", fn_letter_spacing);
    engine.register_fn("baseline-shift", fn_baseline_shift);
    engine.register_fn("line-height", fn_line_height);
    engine.register_value("line-clamp", SteelVal::FuncV(fn_line_clamp));
    engine.register_fn("text-overflow", fn_text_overflow);
    engine.register_fn("wrap", fn_wrap);
    engine.register_fn("overflow-wrap", fn_overflow_wrap);
    engine.register_fn("align", fn_text_align);
}

fn fn_size(d: SchemeDimension) -> TextMod { TextMod::Size(d) }

fn fn_color(val: SteelVal) -> Result<TextMod, SteelErr> {
    if let Ok(c) = SteelColor::from_steelval(&val) {
        Ok(TextMod::Brush(Paint::solid(c.0)))
    } else if let Ok(p) = SteelPaint::from_steelval(&val) {
        Ok(TextMod::Brush(p.0))
    } else {
        Err(SteelErr::new(
            ErrorKind::BadSyntax,
            format!("color: expected color or paint, got {:?}", val)
        ))
    }
}

fn fn_family(s: String) -> TextMod { TextMod::Family(s) }

fn fn_weight(v: SchemeNumber) -> TextMod { Weight(parley::FontWeight::new(v.0 as f32)) }

fn fn_italic() -> TextMod { TextMod::Italic }

fn fn_line_height(v: SchemeNumber) -> TextMod { TextMod::LineHeight(v.0 as f32) }

fn fn_wrap(b: bool) -> TextMod { TextMod::Wrap(b) }

fn fn_text_align(val: SteelVal) -> Result<TextMod, SteelErr> {
    let s = symbol_str(&val, "align")?;
    match s.as_ref() {
        "start" | "left" => Ok(TextMod::Align(crate::primitives::text::TextAlign::Start)),
        "center" => Ok(TextMod::Align(crate::primitives::text::TextAlign::Center)),
        "end" | "right" => Ok(TextMod::Align(crate::primitives::text::TextAlign::End)),
        "justify" => Ok(TextMod::Align(crate::primitives::text::TextAlign::Justify)),
        _ => Err(SteelErr::new(
            ErrorKind::BadSyntax,
            format!("align: unknown value '{}', expected: start, center, end, justify", s)
        )),
    }
}

fn fn_overflow_wrap(val: SteelVal) -> Result<TextMod, SteelErr> {
    let s = symbol_str(&val, "overflow-wrap")?;
    match s.as_ref() {
        "normal" => Ok(TextMod::OverflowWrap(parley::OverflowWrap::Normal)),
        "anywhere" => Ok(TextMod::OverflowWrap(parley::OverflowWrap::Anywhere)),
        "break-word" => Ok(TextMod::OverflowWrap(parley::OverflowWrap::BreakWord)),
        _ => Err(SteelErr::new(
            ErrorKind::BadSyntax,
            format!("overflow-wrap: unknown value '{}', expected: normal, anywhere, break-word", s)
        )),
    }
}

fn fn_spoiler(val: SteelVal) -> Result<TextMod, SteelErr> {
    let s = symbol_str(&val, "spoiler")?;
    match s.as_ref() {
        "none" => Ok(TextMod::SpoilerStyle(SpoilerStyle::None)),
        "tg-masked" => Ok(TextMod::SpoilerStyle(SpoilerStyle::TgMasked)),
        "tg-overlay" => Ok(TextMod::SpoilerStyle(SpoilerStyle::TgOverlay)),
        "redacted" => Ok(TextMod::SpoilerStyle(SpoilerStyle::Redacted)),
        "faded" => Ok(TextMod::SpoilerStyle(SpoilerStyle::Faded)),
        _ => Err(SteelErr::new(
            ErrorKind::BadSyntax,
            format!("spoiler: unknown style '{}', expected: none, tg-masked, tg-overlay, redacted, faded", s)
        )),
    }
}

fn fn_spoiler_feather(d: SchemeDimension) -> TextMod {
    TextMod::SpoilerFeather(d.to_f32())
}

fn fn_letter_spacing(v: SchemeDimension) -> TextMod {
    TextMod::LetterSpacing(v.to_f32())
}

fn fn_baseline_shift(v: SchemeDimension) -> TextMod {
    TextMod::BaselineShift(v.to_f32())
}

fn fn_line_clamp(args: &[SteelVal]) -> Result<SteelVal, SteelErr> {
    parse_line_clamp(args)?.into_steelval()
}

fn parse_line_clamp(args: &[SteelVal]) -> Result<TextMod, SteelErr> {
    if args.is_empty() || args.len() > 2 {
        return Err(SteelErr::new(
            ErrorKind::ArityMismatch,
            format!("line-clamp: expected 1 or 2 arguments, got {}", args.len()),
        ));
    }

    let n = match &args[0] {
        SteelVal::IntV(i) if *i >= 1 => *i as usize,
        SteelVal::IntV(i) => {
            return Err(SteelErr::new(
                ErrorKind::ContractViolation,
                format!("line-clamp: max-lines must be >= 1, got {}", i),
            ));
        }
        other => {
            return Err(SteelErr::new(
                ErrorKind::TypeMismatch,
                format!("line-clamp: expected positive integer, got {:?}", other),
            ));
        }
    };

    let marker = if let Some(val) = args.get(1) {
        let s = symbol_str(val, "line-clamp")?;
        match s.as_ref() {
            "ellipsis" => ClampMarker::Ellipsis,
            "clip" => ClampMarker::Clip,
            _ => {
                return Err(SteelErr::new(
                    ErrorKind::BadSyntax,
                    format!(
                        "line-clamp: unknown marker '{}', expected: ellipsis, clip",
                        s
                    ),
                ));
            }
        }
    } else {
        ClampMarker::Ellipsis
    };

    Ok(TextMod::LineClamp(LineClamp { max_lines: n, marker }))
}

fn fn_text_overflow(val: SteelVal) -> Result<TextMod, SteelErr> {
    let s = symbol_str(&val, "text-overflow")?;
    match s.as_ref() {
        "visible" => Ok(TextMod::TextOverflow(TextOverflow::Visible)),
        "clip" => Ok(TextMod::TextOverflow(TextOverflow::Clip)),
        "ellipsis" => Ok(TextMod::TextOverflow(TextOverflow::Ellipsis)),
        _ => Err(SteelErr::new(
            ErrorKind::BadSyntax,
            format!(
                "text-overflow: unknown value '{}', expected: visible, clip, ellipsis",
                s
            ),
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::primitives::text::TextAlign;
    use steel::rvals::IntoSteelVal;

    #[test]
    fn size_fn() {
        let m = fn_size(SchemeDimension::Length(20.0));
        assert!(matches!(m, TextMod::Size(_)));
    }

    #[test]
    fn color_fn() {
        let m = fn_color(SteelColor(vello::peniko::Color::WHITE.into()).into_steelval().unwrap());
        assert!(matches!(m, Ok(TextMod::Brush(_))));
    }

    #[test]
    fn family_fn() {
        let m = fn_family("serif".to_string());
        assert!(matches!(m, TextMod::Family(f) if f == "serif"));
    }

    #[test]
    fn weight_fn() {
        let m = fn_weight(SchemeNumber(700.0));
        match m {
            Weight(w) => assert_eq!(w, parley::FontWeight::new(700.0)),
            _ => panic!("Expected Weight"),
        }
    }

    #[test]
    fn italic_fn() {
        let m = fn_italic();
        assert!(matches!(m, TextMod::Italic));
    }

    #[test]
    fn line_height_fn() {
        let m = fn_line_height(SchemeNumber(1.5));
        assert!(matches!(m, TextMod::LineHeight(v) if (v - 1.5).abs() < 0.0001));
    }

    #[test]
    fn wrap_fn() {
        let m = fn_wrap(false);
        match m {
            TextMod::Wrap(b) => assert!(!b),
            _ => panic!("Expected Wrap"),
        }
    }

    #[test]
    fn text_align_all_variants() {
        for (sym, expected) in [
            ("start", TextAlign::Start),
            ("left", TextAlign::Start),
            ("center", TextAlign::Center),
            ("end", TextAlign::End),
            ("right", TextAlign::End),
            ("justify", TextAlign::Justify),
        ] {
            let val = SteelVal::SymbolV(sym.into());
            let result = fn_text_align(val).unwrap();
            assert!(matches!(result, TextMod::Align(a) if a == expected));
        }
    }

    #[test]
    fn text_align_error() {
        let val = SteelVal::SymbolV("middle".into());
        assert!(fn_text_align(val).is_err());
    }

    #[test]
    fn line_clamp_variants_and_errors() {
        let default_marker = parse_line_clamp(&[SteelVal::IntV(3)]).unwrap();
        assert!(matches!(
        default_marker,
        TextMod::LineClamp(LineClamp { max_lines: 3, marker: ClampMarker::Ellipsis })
    ));

        let explicit_ellipsis = parse_line_clamp(&[
            SteelVal::IntV(2),
            SteelVal::SymbolV("ellipsis".into()),
        ]).unwrap();
        assert!(matches!(
        explicit_ellipsis,
        TextMod::LineClamp(LineClamp { max_lines: 2, marker: ClampMarker::Ellipsis })
    ));

        let clip = parse_line_clamp(&[
            SteelVal::IntV(1),
            SteelVal::SymbolV("clip".into()),
        ]).unwrap();
        assert!(matches!(
        clip,
        TextMod::LineClamp(LineClamp { max_lines: 1, marker: ClampMarker::Clip })
    ));

        assert!(parse_line_clamp(&[]).is_err());
        assert!(parse_line_clamp(&[SteelVal::IntV(0)]).is_err());
        assert!(parse_line_clamp(&[SteelVal::IntV(-2)]).is_err());
        assert!(parse_line_clamp(&[SteelVal::NumV(2.0)]).is_err());
        assert!(parse_line_clamp(&[SteelVal::IntV(2), SteelVal::SymbolV("fade".into())]).is_err());
        assert!(parse_line_clamp(&[
            SteelVal::IntV(2),
            SteelVal::SymbolV("clip".into()),
            SteelVal::IntV(1),
        ]).is_err());
    }

    #[test]
    fn text_overflow_all_variants() {
        for (sym, expected) in [
            ("visible", TextOverflow::Visible),
            ("clip", TextOverflow::Clip),
            ("ellipsis", TextOverflow::Ellipsis),
        ] {
            let res = fn_text_overflow(SteelVal::SymbolV(sym.into())).unwrap();
            assert!(matches!(res, TextMod::TextOverflow(v) if v == expected));
        }
        assert!(fn_text_overflow(SteelVal::SymbolV("fade".into())).is_err());
    }
}
