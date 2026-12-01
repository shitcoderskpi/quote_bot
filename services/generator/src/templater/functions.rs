use super::types::*;
use crate::primitives::node::{Content, Node, Style};
use crate::primitives::paint::{Paint, Stop, Stroke};
use crate::primitives::shape::{Corners, ShapeKind};
use crate::primitives::text::{RichText, Span, SpoilerStyle, TextAlign};
use crate::templater::image::SteelImage;
use crate::templater::types::TextMod::Weight;
use std::borrow::Cow;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::{Arc, LazyLock};
use steel::SteelErr;
use steel::rerrs::ErrorKind;
use steel::rvals::{FromSteelVal, SteelVal};
use steel::steel_vm::engine::Engine;
use steel::steel_vm::register_fn::RegisterFn;
use taffy::prelude::*;
use vello::peniko::{Color, ImageBrush};
use zune_jpeg::JpegDecoder;
use zune_jpeg::zune_core::bytestream::ZCursor;
use zune_jpeg::zune_core::colorspace::ColorSpace;
use zune_jpeg::zune_core::options::DecoderOptions;

pub fn register_all(engine: &mut Engine) {
    engine.register_value("payload", SteelVal::ListV(Default::default()));
    engine.register_fn("px", fn_px);
    engine.register_fn("pt", fn_pt);
    engine.register_fn("min-content", fn_min_content);
    engine.register_fn("max-content", fn_max_content);
    engine.register_fn("fit-content", fn_fit_content);
    engine.register_fn("stretch", fn_stretch);
    engine.register_fn("pct", fn_pct);
    engine.register_fn("auto", fn_auto);
    engine.register_fn("hex", fn_hex);
    engine.register_fn("rgb", fn_rgb);
    engine.register_fn("rgba", fn_rgba);
    engine.register_fn("solid", fn_solid);
    engine.register_fn("angle", fn_angle);
    engine.register_fn("stop", fn_stop);
    engine.register_fn("svg-path", fn_svg_path);
    engine.register_fn("fill", fn_fill);
    engine.register_fn("stroke", fn_stroke);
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
    engine.register_fn("link-color", fn_link_color);
    engine.register_fn("code-color", fn_code_color);
    engine.register_fn("code-family", fn_code_family);
    engine.register_fn("line-height", fn_line_height);
    engine.register_fn("wrap", fn_wrap);
    engine.register_fn("overflow-wrap", fn_overflow_wrap);
    engine.register_fn("align", fn_text_align);
    engine.register_fn("string-byte-length", |s: String| s.len());
    engine.register_fn("%make-circle", fn_make_circle);
    engine.register_fn("%make-text", fn_make_text);
    engine.register_fn("%make-style", fn_make_style);
    engine.register_fn("%make-node", fn_make_node);
    engine.register_fn("%make-shape", fn_make_shape);
    engine.register_fn("%make-linear-gradient", fn_make_linear_gradient);
    engine.register_fn("%make-radial-gradient", fn_make_radial_gradient);
    engine.register_fn("%make-sweep-gradient", fn_make_sweep_gradient);
    engine.register_fn("%make-rounded-rect", fn_make_rounded_rect);
    engine.register_fn("%make-rect", fn_make_rect);
    engine.register_fn("%make-padding", fn_make_padding);
    engine.register_fn("%make-image", fn_make_image);
    engine.compile_and_run_raw_program(
            r#"
            (define (text content #:entities [entities #f] . mods)
                (%make-text content mods entities))
            (define (get-payload m key default)
                (if (hash-contains? m key) (hash-ref m key) default))
            (define (style . mods) (%make-style mods))
            (define (circle . args) (%make-circle args))
            (define (rect . args) (%make-rect args))
            (define (node . args) (%make-node args))
            (define (shape kind . mods) (%make-shape kind mods))
            (define (linear-gradient . args) (%make-linear-gradient args))
            (define (radial-gradient . args) (%make-radial-gradient args))
            (define (sweep-gradient . args) (%make-sweep-gradient args))
            (define (rounded-rect . args) (%make-rounded-rect args))
            (define (padding . args) (%make-padding args))
            (define (image data . args) (%make-image data args))
            "#,
        )
        .expect("Failed to register Scheme wrapper functions");
}
fn fn_px(v: SchemeNumber) -> SchemeDimension {
    SchemeDimension::Length(v.0 as f32)
}

fn fn_pt(v: SchemeNumber) -> SchemeDimension {
    SchemeDimension::Length((v.0 * 1.333333) as f32)
}

fn fn_min_content() -> SchemeDimension {
    SchemeDimension::MinContent
}

fn fn_max_content() -> SchemeDimension {
    SchemeDimension::MaxContent
}

fn fn_fit_content() -> SchemeDimension {
    SchemeDimension::FitContent
}

fn fn_stretch() -> SchemeDimension {
    SchemeDimension::Stretch
}

fn fn_pct(v: SchemeNumber) -> SchemeDimension {
    SchemeDimension::Percent(v.0 as f32 / 100.0)
}

fn fn_auto() -> SchemeDimension {
    SchemeDimension::Auto
}

fn fn_hex(s: String) -> Result<SteelColor, String> {
    parse_hex_color(&s)
        .map(SteelColor)
        .ok_or_else(|| format!("hex: invalid hex color \"{}\"", s))
}

fn fn_rgb(r: isize, g: isize, b: isize) -> SteelColor {
    SteelColor(Color::from_rgb8(r as u8, g as u8, b as u8))
}

fn fn_rgba(r: isize, g: isize, b: isize, a: isize) -> SteelColor {
    SteelColor(Color::from_rgba8(r as u8, g as u8, b as u8, a as u8))
}

fn parse_hex_color(hex: &str) -> Option<Color> {
    let hex = hex.trim_start_matches('#');
    if !hex.is_ascii() {
        return None;
    }
    let expanded: String;
    let hex = if hex.len() == 3 || hex.len() == 4 {
        expanded = hex.chars().flat_map(|c| [c, c]).collect();
        expanded.as_str()
    } else {
        hex
    };

    if hex.len() == 6 || hex.len() == 8 {
        let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
        let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
        let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
        let a = if hex.len() == 8 {
            u8::from_str_radix(&hex[6..8], 16).ok()?
        } else {
            255
        };
        Some(Color::from_rgba8(r, g, b, a))
    } else {
        None
    }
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
            stops: vec![
                Stop { offset: 0.0, color: top.0 },
                Stop { offset: 1.0, color: bottom.0 },
            ],
            extend: Default::default(),
            alpha: 1.0,
        }));
    }

    let mut angle_deg: f64 = 0.0;
    let mut stops: Vec<Stop> = Vec::new();

    for item in &list {
        if let Ok(a) = SteelAngle::from_steelval(item) {
            angle_deg = a.0;
        } else if let Ok(s) = SteelStop::from_steelval(item) {
            stops.push(Stop { offset: s.offset, color: s.color });
        } else {
            return Err(SteelErr::new(
                ErrorKind::UnexpectedToken,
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
        alpha: 1.0,
    }))
}

fn fn_make_circle(args: SteelVal) -> Result<SteelShapeKind, SteelErr> {
    let list = steel_list_to_vec(&args)?;
    if list.is_empty() {
        Ok(SteelShapeKind::new(ShapeKind::Circle))
    } else if list.len() == 1 {
        let d = SchemeDimension::from_steelval(&list[0])?;
        let v = d.to_f64() as f32;
        Ok(SteelShapeKind::with_size(ShapeKind::Circle, v, v))
    } else if list.len() == 2 {
        let w = SchemeDimension::from_steelval(&list[0])?;
        let h = SchemeDimension::from_steelval(&list[1])?;
        Ok(SteelShapeKind::with_size(ShapeKind::Circle, w.to_f64() as f32, h.to_f64() as f32))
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
        let v = d.to_f64() as f32;
        Ok(SteelShapeKind::with_size(ShapeKind::Rect { corners: Corners::zero() }, v, v))
    } else if list.len() == 2 {
        let w = SchemeDimension::from_steelval(&list[0])?;
        let h = SchemeDimension::from_steelval(&list[1])?;
        Ok(SteelShapeKind::with_size(ShapeKind::Rect { corners: Corners::zero() }, w.to_f64() as f32, h.to_f64() as f32))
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
        let v = r.to_f64();
        Ok(SteelShapeKind::new(ShapeKind::Rect { corners: Corners::all(v) }))
    } else if list.len() == 4 {
        let tl = SchemeDimension::from_steelval(&list[0])?;
        let tr = SchemeDimension::from_steelval(&list[1])?;
        let br = SchemeDimension::from_steelval(&list[2])?;
        let bl = SchemeDimension::from_steelval(&list[3])?;
        Ok(SteelShapeKind::new(ShapeKind::Rect {
            corners: Corners {
                top_left: tl.to_f64(),
                top_right: tr.to_f64(),
                bottom_right: br.to_f64(),
                bottom_left: bl.to_f64(),
            },
        }))
    } else {
        Err(SteelErr::new(
            ErrorKind::BadSyntax,
            format!("rounded-rect: expected 1 or 4 arguments, got {}", list.len())
        ))
    }
}

fn fn_svg_path(d: String) -> SteelShapeKind {
    SteelShapeKind::new(ShapeKind::Path { data: d })
}

fn fn_fill(paint: SteelPaint) -> ShapeMod {
    ShapeMod::Fill(paint.0)
}

fn fn_stroke(paint: SteelPaint, width: SchemeNumber) -> ShapeMod {
    ShapeMod::Stroke(Stroke { width: width.0, color: match paint.0 {
        Paint::Solid(c) => c,
        _ => Color::BLACK,
    }})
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
        _ => return Err(SteelErr::new(
            ErrorKind::BadSyntax,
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
fn fn_link_color(val: SteelVal) -> Result<TextMod, String> {
    if let Ok(c) = SteelColor::from_steelval(&val) {
        Ok(TextMod::LinkBrush(Paint::solid(c.0)))
    } else if let Ok(p) = SteelPaint::from_steelval(&val) {
        Ok(TextMod::LinkBrush(p.0))
    } else {
        Err(format!("link-color: expected color or paint, got {:?}", val))
    }
}

fn fn_code_color(val: SteelVal) -> Result<TextMod, String> {
    if let Ok(c) = SteelColor::from_steelval(&val) {
        Ok(TextMod::CodeBrush(Paint::solid(c.0)))
    } else if let Ok(p) = SteelPaint::from_steelval(&val) {
        Ok(TextMod::CodeBrush(p.0))
    } else {
        Err(format!("code-color: expected color or paint, got {:?}", val))
    }
}
fn fn_code_family(s: String) -> TextMod { TextMod::CodeFamily(s) }
fn fn_line_height(v: SchemeNumber) -> TextMod { TextMod::LineHeight(v.0 as f32) }
fn fn_wrap(b: bool) -> TextMod { TextMod::Wrap(b) }

fn fn_text_align(val: SteelVal) -> Result<TextMod, SteelErr> {
    let s = symbol_str(&val, "align")?;
    match s.as_ref() {
        "start" | "left" => Ok(TextMod::Align(TextAlign::Start)),
        "center" => Ok(TextMod::Align(TextAlign::Center)),
        "end" | "right" => Ok(TextMod::Align(TextAlign::End)),
        "justify" => Ok(TextMod::Align(TextAlign::Justify)),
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
            format!("spoiler: unknown style '{}', expected: tg-masked, tg-overlay, redacted transparent", s)
        )),
    }
}

fn fn_make_style(mods: SteelVal) -> Result<SchemeStyle, SteelErr> {
    let list = steel_list_to_vec(&mods)?;
    let mut style = Style::default();
    for item in &list {
        let m = StyleMod::from_steelval(item)?;
        m.apply(&mut style);
    }
    Ok(SchemeStyle(Rc::new(RefCell::new(Some(style)))))
}
fn fn_make_node(args: SteelVal) -> Result<SchemeNode, SteelErr> {
    let list = steel_list_to_vec(&args)?;
    let mut style = Style::default();
    let mut children: Vec<Node> = Vec::new();

    for item in &list {
        if let Ok(s) = SchemeStyle::from_steelval(item) {
            style = s.0.take().unwrap_or_default();
        } else if let Ok(n) = SchemeNode::from_steelval(item) {
            children.push(n.0.take().unwrap_or_default());
        } else if let Ok(t) = SchemeRichText::from_steelval(item) {
            children.push(Node::text(t.0));
        } else if is_void_or_empty(item) {
            continue;
        } else {
            return Err(SteelErr::new(ErrorKind::BadSyntax,
                format!("node: unexpected argument: {:?}", item)
            ));
        }
    }

    let content = match children.len() {
        0 => Content::Group(vec![]),
        1 if !matches!(children[0].content, Content::Group(_)) => {
            children.pop().unwrap().content
        }
        _ => Content::Group(children),
    };

    Ok(SchemeNode(Rc::new(RefCell::new(Some(Node { style, content })))))
}

struct StyleOpts {
    link_brush: Paint,
    code_family: String,
    code_brush: Paint,
}

fn build_rich(text: &str, mods: &SteelVal) -> Result<(RichText, StyleOpts), SteelErr> {
    let mod_list = steel_list_to_vec(mods)
        .map_err(|e| SteelErr::new(ErrorKind::TypeMismatch, e.to_string()))?;
    let mut rich = RichText::plain(text);
    let mut opts = StyleOpts {
        link_brush: Paint::solid(Color::BLACK),
        code_family: "monospace".into(),
        code_brush: Paint::solid(Color::BLACK),
    };

    for item in &mod_list {
        let mut m = TextMod::from_steelval(item)?;
        match &m {
            TextMod::LinkBrush(c) => opts.link_brush = c.clone(),
            TextMod::CodeFamily(f) => opts.code_family = f.clone(),
            TextMod::CodeBrush(c) => opts.code_brush = c.clone(),
            _ => {}
        }
        m.apply(&mut rich);
    }
    Ok((rich, opts))
}

fn apply_entities(rich: &mut RichText,
                  entities: TextEntities,
                  opts: &StyleOpts
) {
    let mut span_vec: Vec<Span> = Vec::with_capacity(entities.as_slice().len());
    for ent in entities.into_iter() {
        let Some(range) = Some(ent.offset as usize..(ent.offset + ent.length) as usize)
        else { continue };

        let mut span = Span::new(range);
        match ent.r#type.as_str() {
            "bold" => span.weight = Some(parley::FontWeight::BOLD),
            "italic" => span.italic = true,
            "underline" => span.underline = true,
            "strikethrough" => span.strikethrough = true,
            "spoiler" => span.spoiler = true,
            "code" | "pre" => {
                span.font_family = Some(opts.code_family.clone());
                span.paint = Some(opts.code_brush.clone());
            }
            "text_link" | "url" | "mention" | "hashtag" | "cashtag" | "email"
            | "phone_number" | "text_mention" => {
                span.paint = Some(opts.link_brush.clone());
                span.underline = true;
            }
            "bot_command" => span.paint = Some(opts.link_brush.clone()),
            _ => {}
        }
        span_vec.push(span);
    }

    rich.spans = span_vec.into_boxed_slice();
}

fn fn_make_text(content: SteelVal, mods: SteelVal, entities: Option<TextEntities>) -> Result<SchemeRichText, SteelErr> {
    let SteelVal::StringV(s) = content else {
        return Err(SteelErr::new(
            ErrorKind::TypeMismatch,
            format!("text: first argument must be a string, got {:?}", content),
        ));
    };
    let (mut rich, opts) = build_rich(&s, &mods)?;

    if let Some(entities) = entities {
        apply_entities(&mut rich, entities, &opts)
    }

    Ok(SchemeRichText(rich))
}

fn fn_make_shape(kind: SteelShapeKind, mods: SteelVal) -> Result<SchemeNode, SteelErr> {
    let mod_list = steel_list_to_vec(&mods)?;

    let mut fill: Option<Paint> = None;
    let mut stroke: Option<Stroke> = None;

    for item in &mod_list {
        let m = ShapeMod::from_steelval(item)?;
        match m {
            ShapeMod::Fill(p) => fill = Some(p),
            ShapeMod::Stroke(s) => stroke = Some(s),
        }
    }

    Ok(SchemeNode(Rc::new(RefCell::new(Some(Node {
        style: Style::default(),
        content: Content::Shape { kind: kind.kind, fill, stroke },
    })))))
}

fn fn_make_image(data: SteelVal, args: SteelVal) -> Result<SchemeNode, SteelErr> {
    let image = SteelImage::from_steelval(data)?;

    if image.is_empty() {
        return Ok(SchemeNode(Rc::new(RefCell::new(Some(Node {
            style: Style::default(),
            content: Content::Group(vec![]),
        })))));
    }

    // TODO: cache
    // Shared decoder options: fixed RGBA output colorspace for every
    // make-image call, built once instead of per invocation.
    static JPEG_OPTIONS: LazyLock<DecoderOptions> = LazyLock::new(|| {
        DecoderOptions::default().jpeg_set_out_colorspace(ColorSpace::RGBA)
    });

    let mut decoder = JpegDecoder::new_with_options(ZCursor::new(image.as_slice()), *JPEG_OPTIONS);
    decoder.decode_headers().map_err(|e| SteelErr::new(ErrorKind::Generic, format!("decoder headers error: {}", e)))?;
    let info = decoder.info().unwrap();
    let rgb = decoder.decode()
        .map_err(|e| SteelErr::new(ErrorKind::Generic, format!("image: failed to decode image: {}", e)))?;

    let vello_image = vello::peniko::ImageData {
        data: vello::peniko::Blob::new(Arc::new(rgb)),
        format: vello::peniko::ImageFormat::Rgba8,
        alpha_type: vello::peniko::ImageAlphaType::Alpha,
        width: info.width as u32,
        height: info.height as u32,
    };
    let image_brush = Arc::new(ImageBrush::new(vello_image));

    let clip_shape = if let Some(item) = steel_list_first(&args)? {
        Some(SteelShapeKind::from_steelval(item)?)
    } else {
        None
    };

    let mut node = Node::image(image_brush, clip_shape.as_ref().map(|s| s.kind.clone()));
    if let Some(ref shape) = clip_shape {
        if let Some(w) = shape.width {
            node.style.layout.size.width = Dimension::length(w);
        }
        if let Some(h) = shape.height {
            node.style.layout.size.height = Dimension::length(h);
        }
    }
    Ok(SchemeNode(Rc::new(RefCell::new(Some(node)))))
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
            stops: vec![
                Stop { offset: 0.0, color: inner.0 },
                Stop { offset: 1.0, color: outer.0 },
            ],
            extend: Default::default(),
            alpha: 1.0,
        }));
    }

    let mut stops: Vec<Stop> = Vec::new();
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
        alpha: 1.0,
    }))
}

fn fn_make_sweep_gradient(args: SteelVal) -> Result<SteelPaint, SteelErr> {
    let list = steel_list_to_vec(&args)?;

    let mut angles: Vec<f32> = Vec::new();
    let mut stops: Vec<Stop> = Vec::new();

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
        alpha: 1.0,
    }))
}

fn symbol_str<'a>(val: &'a SteelVal, fn_name: &str) -> Result<Cow<'a, str>, SteelErr> {
    match val {
        SteelVal::SymbolV(s) => Ok(Cow::Borrowed(s.as_str())),
        SteelVal::StringV(s) => Ok(Cow::Borrowed(s.as_str())),
        _ => Err(SteelErr::new(
            ErrorKind::BadSyntax,
            format!("{}: expected a symbol (e.g., 'row), got {:?}", fn_name, val)
        )),
    }
}

fn steel_list_to_vec(val: &SteelVal) -> Result<Vec<&SteelVal>, SteelErr> {
    match val {
        SteelVal::ListV(l) => Ok(l.iter().collect()),
        SteelVal::Void => Ok(Vec::new()),
        _ => {
            if is_void_or_empty(val) {
                Ok(Vec::new())
            } else {
                Err(SteelErr::new(
                    ErrorKind::BadSyntax,
                    format!("expected a list, got {:?}", val)
                ))
            }
        }
    }
}

/// Like `steel_list_to_vec(...).first()`, but without building the Vec —
/// for call sites that only ever look at the head of the list.
fn steel_list_first(val: &SteelVal) -> Result<Option<&SteelVal>, SteelErr> {
    match val {
        SteelVal::ListV(l) => Ok(l.iter().next()),
        SteelVal::Void => Ok(None),
        _ => {
            if is_void_or_empty(val) {
                Ok(None)
            } else {
                Err(SteelErr::new(
                    ErrorKind::BadSyntax,
                    format!("expected a list, got {:?}", val)
                ))
            }
        }
    }
}

fn is_void_or_empty(val: &SteelVal) -> bool {
    matches!(val, SteelVal::Void)
        || matches!(val, SteelVal::ListV(l) if l.is_empty())
        || matches!(val, SteelVal::BoolV(false))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proto::quote::Entity;
    use steel::rvals::IntoSteelVal;

    fn epsilon() -> f32 {
        0.0001
    }

    #[test]
    fn hex_6_char_no_hash() {
        let c = parse_hex_color("FF0000").unwrap();
        assert_eq!(c, Color::from_rgba8(255, 0, 0, 255));
    }

    #[test]
    fn hex_6_char_with_hash() {
        let c = parse_hex_color("#00FF00").unwrap();
        assert_eq!(c, Color::from_rgba8(0, 255, 0, 255));
    }

    #[test]
    fn hex_8_char_with_alpha() {
        let c = parse_hex_color("#0000FF80").unwrap();
        assert_eq!(c, Color::from_rgba8(0, 0, 255, 128));
    }

    #[test]
    fn hex_8_char_no_hash() {
        let c = parse_hex_color("AABBCCDD").unwrap();
        assert_eq!(c, Color::from_rgba8(0xAA, 0xBB, 0xCC, 0xDD));
    }

    #[test]
    fn hex_invalid_too_short() {
        assert!(parse_hex_color("FF").is_none());
    }

    #[test]
    fn hex_invalid_too_long() {
        assert!(parse_hex_color("AABBCCDDEEFF").is_none());
    }

    #[test]
    fn hex_invalid_chars() {
        assert!(parse_hex_color("ZZZZZZ").is_none());
    }

    #[test]
    fn hex_empty() {
        assert!(parse_hex_color("").is_none());
    }

    #[test]
    fn hex_case_insensitive() {
        let upper = parse_hex_color("AABB00").unwrap();
        let lower = parse_hex_color("aabb00").unwrap();
        assert_eq!(upper, lower);
    }

    #[test]
    fn hex_3_char_expands() {
        assert_eq!(
            parse_hex_color("#f80").unwrap(),
            vello::peniko::Color::from_rgba8(0xFF, 0x88, 0x00, 255)
        );
    }

    #[test]
    fn void_is_void_or_empty() {
        assert!(is_void_or_empty(&SteelVal::Void));
    }

    #[test]
    fn false_is_void_or_empty() {
        assert!(is_void_or_empty(&SteelVal::BoolV(false)));
    }

    #[test]
    fn true_is_not_void_or_empty() {
        assert!(!is_void_or_empty(&SteelVal::BoolV(true)));
    }

    #[test]
    fn int_is_not_void_or_empty() {
        assert!(!is_void_or_empty(&SteelVal::IntV(42)));
    }

    #[test]
    fn px_converts() {
        let d = fn_px(SchemeNumber(100.0));
        assert!(matches!(d, SchemeDimension::Length(v) if (v - 100.0).abs() < 0.01));
    }

    #[test]
    fn px_zero() {
        let d = fn_px(SchemeNumber(0.0));
        assert!(matches!(d, SchemeDimension::Length(v) if v == 0.0));
    }

    #[test]
    fn pt_converts() {
        let d = fn_pt(SchemeNumber(12.0));
        match d {
            SchemeDimension::Length(v) => assert!((v - 16.0).abs() < 0.01, "12pt = {}px", v),
            _ => panic!("Expected Length"),
        }
    }

    #[test]
    fn pct_converts() {
        let d = fn_pct(SchemeNumber(50.0));
        assert!(matches!(d, SchemeDimension::Percent(v) if (v - 0.5).abs() < epsilon()));
    }

    #[test]
    fn pct_100() {
        let d = fn_pct(SchemeNumber(100.0));
        assert!(matches!(d, SchemeDimension::Percent(v) if (v - 1.0).abs() < epsilon()));
    }

    #[test]
    fn auto_dim() {
        let d = fn_auto();
        assert!(matches!(d, SchemeDimension::Auto));
    }

    #[test]
    fn solid_wraps_color() {
        let c = SteelColor(Color::BLACK);
        let p = fn_solid(c);
        assert!(matches!(p.0, Paint::Solid(_)));
    }

    #[test]
    fn angle_wraps_degrees() {
        let a = fn_angle(SchemeNumber(45.0));
        assert_eq!(a.0, 45.0);
    }

    #[test]
    fn stop_normalizes_offset() {
        let s = fn_stop(SchemeNumber(50.0), SteelColor(Color::BLACK));
        assert!((s.offset - 0.5).abs() < epsilon());
    }

    #[test]
    fn fill_creates_shape_mod() {
        let p = SteelPaint(Paint::solid(Color::BLACK));
        let m = fn_fill(p);
        assert!(matches!(m, ShapeMod::Fill(_)));
    }

    #[test]
    fn stroke_creates_shape_mod() {
        let p = SteelPaint(Paint::solid(Color::WHITE));
        let m = fn_stroke(p, SchemeNumber(3.0));
        match m {
            ShapeMod::Stroke(s) => {
                assert_eq!(s.width, 3.0);
                assert_eq!(s.color, Color::WHITE);
            }
            _ => panic!("Expected Stroke"),
        }
    }

    #[test]
    fn stroke_gradient_paint_falls_back_to_black() {
        let p = SteelPaint(Paint::LinearGradient {
            start: (0.0, 0.0),
            end: (1.0, 1.0),
            stops: vec![],
            extend: Default::default(),
            alpha: 1.0,
        });
        let m = fn_stroke(p, SchemeNumber(1.0));
        match m {
            ShapeMod::Stroke(s) => assert_eq!(s.color, Color::BLACK),
            _ => panic!("Expected Stroke"),
        }
    }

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
        assert!(matches!(o, StyleMod::Opacity(v) if (v - 0.5).abs() < epsilon()));
    }

    #[test]
    fn rotate_fn() {
        let r = fn_rotate(SchemeNumber(90.0));
        assert!(matches!(r, StyleMod::Rotate(v) if v == 90.0));
    }

    #[test]
    fn size_fn() {
        let m = fn_size(SchemeDimension::Length(20.0));
        assert!(matches!(m, TextMod::Size(_)));
    }

    #[test]
    fn color_fn() {
        let m = fn_color(SteelColor(Color::WHITE).into_steelval().unwrap());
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
        assert!(matches!(m, TextMod::LineHeight(v) if (v - 1.5).abs() < epsilon()));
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
    fn svg_path_creates_shape_kind() {
        let s = fn_svg_path("M 0 0 L 10 10".to_string());
        assert!(matches!(s.kind, ShapeKind::Path { ref data } if data == "M 0 0 L 10 10"));
    }

    #[test]
    fn rgb_creates_color() {
        let c = fn_rgb(255, 128, 0);
        assert_eq!(c.0, Color::from_rgb8(255, 128, 0));
    }

    #[test]
    fn rgba_creates_color() {
        let c = fn_rgba(10, 20, 30, 128);
        assert_eq!(c.0, Color::from_rgba8(10, 20, 30, 128));
    }

    #[test]
    fn fn_hex_valid() {
        let c = fn_hex("#FF0000".to_string()).unwrap();
        assert_eq!(c.0, Color::from_rgba8(255, 0, 0, 255));
    }

    #[test]
    fn fn_hex_invalid() {
        let err = fn_hex("ZZZ".to_string());
        assert!(err.is_err());
    }

    fn make_steel_list(items: Vec<SteelVal>) -> SteelVal {
        SteelVal::ListV(items.into_iter().collect())
    }

    fn steel_stop(pct: f64, r: u8, g: u8, b: u8) -> SteelVal {
        let stop = fn_stop(SchemeNumber(pct), SteelColor(Color::from_rgb8(r, g, b)));
        stop.into_steelval().unwrap()
    }

    fn steel_angle(deg: f64) -> SteelVal {
        let a = fn_angle(SchemeNumber(deg));
        a.into_steelval().unwrap()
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

    fn steel_dim(px: f64) -> SteelVal {
        SchemeDimension::Length(px as f32).into_steelval().unwrap()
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

    #[test]
    fn link_color_fn() {
        let m = fn_link_color(SteelColor(Color::WHITE).into_steelval().unwrap());
        assert!(matches!(m, Ok(TextMod::LinkBrush(_))));
    }

    #[test]
    fn code_family_fn() {
        let m = fn_code_family("Fira Code".to_string());
        assert!(matches!(m, TextMod::CodeFamily(f) if f == "Fira Code"));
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

    fn wrap_node(node: Node) -> SchemeNode {
        SchemeNode(Rc::new(RefCell::new(Some(node))))
    }

    fn wrap_style(style: Style) -> SchemeStyle {
        SchemeStyle(Rc::new(RefCell::new(Some(style))))
    }

    #[test]
    fn make_style_empty() {
        let mods = make_steel_list(vec![]);
        let result = fn_make_style(mods).unwrap();
        let style = result.0.take().unwrap();
        assert_eq!(style.opacity, 1.0);
    }

    #[test]
    fn make_style_with_mods() {
        let opacity_mod = StyleMod::Opacity(0.5);
        let rotate_mod = StyleMod::Rotate(90.0);
        let mods = make_steel_list(vec![
            opacity_mod.into_steelval().unwrap(),
            rotate_mod.into_steelval().unwrap(),
        ]);
        let result = fn_make_style(mods).unwrap();
        let style = result.0.take().unwrap();
        assert!((style.opacity - 0.5).abs() < epsilon());
        assert_eq!(style.rotate_deg, 90.0);
    }

    #[test]
    fn make_node_empty() {
        let args = make_steel_list(vec![]);
        let result = fn_make_node(args).unwrap();
        let node = result.0.take().unwrap();
        assert!(matches!(node.content, Content::Group(ref c) if c.is_empty()));
    }

    #[test]
    fn make_node_with_style_and_child() {
        let style = wrap_style(Style::default()).into_steelval().unwrap();
        let child = wrap_node(Node::shape(ShapeKind::Circle, None)).into_steelval().unwrap();
        let args = make_steel_list(vec![style, child]);
        let result = fn_make_node(args).unwrap();
        let node = result.0.take().unwrap();
        assert!(matches!(node.content, Content::Shape { .. }));
    }

    #[test]
    fn make_node_with_multiple_children() {
        let c1 = wrap_node(Node::shape(ShapeKind::Circle, None)).into_steelval().unwrap();
        let c2 = wrap_node(Node::shape(ShapeKind::Circle, None)).into_steelval().unwrap();
        let args = make_steel_list(vec![c1, c2]);
        let result = fn_make_node(args).unwrap();
        let node = result.0.take().unwrap();
        assert!(matches!(node.content, Content::Group(ref c) if c.len() == 2));
    }

    #[test]
    fn make_node_skips_void() {
        let c1 = wrap_node(Node::shape(ShapeKind::Circle, None)).into_steelval().unwrap();
        let args = make_steel_list(vec![SteelVal::Void, c1]);
        let result = fn_make_node(args).unwrap();
        let node = result.0.take().unwrap();
        assert!(matches!(node.content, Content::Shape { .. }));
    }

    #[test]
    fn make_node_error_bad_arg() {
        let args = make_steel_list(vec![SteelVal::IntV(42)]);
        assert!(fn_make_node(args).is_err());
    }

    #[test]
    fn make_text_basic() {
        let content = SteelVal::StringV("hello".into());
        let mods = make_steel_list(vec![]);
        let result = fn_make_text(content, mods, None).unwrap();
        assert_eq!(result.0.text, "hello");
    }

    #[test]
    fn make_text_error_not_string() {
        let content = SteelVal::IntV(42);
        let mods = make_steel_list(vec![]);
        assert!(fn_make_text(content, mods, None).is_err());
    }

    #[test]
    fn make_text_with_mods() {
        let content = SteelVal::StringV("styled".into());
        let bold = Weight(parley::FontWeight::BOLD);
        let mods = make_steel_list(vec![bold.into_steelval().unwrap()]);
        let result = fn_make_text(content, mods, None).unwrap();
        assert_eq!(result.0.default_weight, parley::FontWeight::BOLD);
    }

    #[test]
    fn make_text_with_link_color_and_code_family() {
        let content = SteelVal::StringV("links".into());
        let lc = TextMod::LinkBrush(Paint::solid(Color::WHITE));
        let cf = TextMod::CodeFamily("Fira Code".into());
        let mods = make_steel_list(vec![
            lc.into_steelval().unwrap(),
            cf.into_steelval().unwrap(),
        ]);
        let result = fn_make_text(content, mods, None).unwrap();
        assert_eq!(result.0.text, "links");
    }

    #[test]
    fn make_text_with_entities() {
        let text = "Hello bold world";
        let content = SteelVal::StringV(text.into());
        let mods = make_steel_list(vec![]);
        let entities = vec![
            Entity { r#type: "bold".to_string(), offset: 6, length: 4 },
            Entity { r#type: "italic".to_string(), offset: 0, length: 5 },
            Entity { r#type: "underline".to_string(), offset: 0, length: 5 },
            Entity { r#type: "strikethrough".to_string(), offset: 0, length: 5 },
            Entity { r#type: "code".to_string(), offset: 0, length: 5 },
            Entity { r#type: "text_link".to_string(), offset: 0, length: 5 },
            Entity { r#type: "bot_command".to_string(), offset: 0, length: 5 },
            Entity { r#type: "unknown_type".to_string(), offset: 0, length: 5 },
        ];
        let result = fn_make_text(
            content,
            mods,
            Some(TextEntities(entities.into_boxed_slice())),
        ).unwrap();
        assert!(!result.0.spans.is_empty());
    }

    #[test]
    fn make_shape_with_fill() {
        let kind = SteelShapeKind::new(ShapeKind::Circle);
        let fill_mod = ShapeMod::Fill(Paint::solid(Color::BLACK));
        let mods = make_steel_list(vec![fill_mod.into_steelval().unwrap()]);
        let result = fn_make_shape(kind, mods).unwrap();
        let node = result.0.take().unwrap();
        assert!(matches!(node.content, Content::Shape { ref fill, .. } if fill.is_some()));
    }

    #[test]
    fn make_shape_with_stroke() {
        let kind = SteelShapeKind::new(ShapeKind::Circle);
        let stroke_mod = ShapeMod::Stroke(Stroke {
            width: 3.0,
            color: Color::WHITE,
        });
        let mods = make_steel_list(vec![stroke_mod.into_steelval().unwrap()]);
        let result = fn_make_shape(kind, mods).unwrap();
        let node = result.0.take().unwrap();
        assert!(matches!(node.content, Content::Shape { ref stroke, .. } if stroke.is_some()));
    }

    fn solid_jpeg(width: u16, height: u16, rgb: [u8; 3]) -> Vec<u8> {
        let pixels: Vec<u8> = rgb
            .iter()
            .copied()
            .cycle()
            .take(width as usize * height as usize * 3)
            .collect();

        let mut out = Vec::new();
        jpeg_encoder::Encoder::new(&mut out, 100)
            .encode(&pixels, width, height, jpeg_encoder::ColorType::Rgb)
            .unwrap();
        out
    }

    #[test]
    fn make_image_valid() {
        let jpeg = solid_jpeg(1, 1, [255, 0, 0]);

        let data = SteelImage::new(jpeg.into_boxed_slice()).into_steelval();
        let args = make_steel_list(vec![]);
        let result = fn_make_image(data, args).unwrap();
        let node = result.0.take().unwrap();
        assert!(matches!(node.content, Content::Image { .. }));
    }

    #[test]
    fn make_image_with_clip() {
        let jpeg = solid_jpeg(2, 2, [0, 0, 255]);

        let clip = SteelShapeKind::with_size(ShapeKind::Circle, 50.0, 50.0);
        let data = SteelImage::new(jpeg.into_boxed_slice()).into_steelval();
        let args = make_steel_list(vec![clip.into_steelval().unwrap()]);
        let result = fn_make_image(data, args).unwrap();
        let node = result.0.take().unwrap();
        assert!(matches!(node.content, Content::Image { ref clip, .. } if clip.is_some()));
    }

    #[test]
    fn make_image_error_not_string() {
        let data = SteelVal::IntV(42);
        let args = make_steel_list(vec![]);
        assert!(fn_make_image(data, args).is_err());
    }

    #[test]
    fn make_image_error_invalid_base64() {
        let data = SteelVal::StringV("not-base64!!!".into());
        let args = make_steel_list(vec![]);
        assert!(fn_make_image(data, args).is_err());
    }

    #[test]
    fn make_image_error_invalid_bytes() {
        let data = SteelImage::new(b"not-an-image".to_vec().into_boxed_slice()).into_steelval();
        let args = make_steel_list(vec![]);
        assert!(fn_make_image(data, args).is_err());
    }

    #[test]
    fn symbol_str_from_symbol() {
        let val = SteelVal::SymbolV("test".into());
        assert_eq!(symbol_str(&val, "fn").unwrap(), "test");
    }

    #[test]
    fn symbol_str_from_string() {
        let val = SteelVal::StringV("test".into());
        assert_eq!(symbol_str(&val, "fn").unwrap(), "test");
    }

    #[test]
    fn symbol_str_error() {
        let val = SteelVal::IntV(42);
        assert!(symbol_str(&val, "fn").is_err());
    }

    #[test]
    fn steel_list_to_vec_from_list() {
        let list = make_steel_list(vec![SteelVal::IntV(1), SteelVal::IntV(2)]);
        let result = steel_list_to_vec(&list).unwrap();
        assert_eq!(result.len(), 2);
    }

    #[test]
    fn steel_list_to_vec_from_void() {
        let result = steel_list_to_vec(&SteelVal::Void).unwrap();
        assert!(result.is_empty());
    }

    #[test]
    fn steel_list_to_vec_error() {
        let val = SteelVal::IntV(42);
        assert!(steel_list_to_vec(&val).is_err());
    }

    #[test]
    fn steel_list_to_vec_from_false() {
        let result = steel_list_to_vec(&SteelVal::BoolV(false)).unwrap();
        assert!(result.is_empty());
    }
}
