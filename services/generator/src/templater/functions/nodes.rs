// Copyright 2026 The Quotehuna Authors
// SPDX-License-Identifier: Apache-2.0

//! Composite node constructors: `(node ...)`, `(text ...)`, `(shape ...)`,
//! `(image ...)`, `(style ...)`. These build the actual layout tree, so they
//! consume the modifiers produced by the other DSL modules.

use super::helpers::{is_void_or_empty, steel_list_first, steel_list_to_vec};
use crate::primitives::node::{Content, Node, Style};
use crate::primitives::paint::Paint;
use crate::primitives::text::RichText;
use crate::templater::functions::entities::{Item, Rules, build_template, split};
use crate::templater::image::SteelImage;
use crate::templater::types::{
    SchemeNode, SchemeRichText, SchemeStyle, ShapeMod, StyleMod, TextEntities,
};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::{Arc, LazyLock};
use steel::SteelErr;
use steel::rerrs::ErrorKind;
use steel::rvals::{FromSteelVal, SteelVal};
use steel::steel_vm::engine::Engine;
use steel::steel_vm::register_fn::RegisterFn;
use taffy::prelude::*;
use vello::peniko::ImageBrush;
use zune_jpeg::JpegDecoder;
use zune_jpeg::zune_core::bytestream::ZCursor;
use zune_jpeg::zune_core::colorspace::ColorSpace;
use zune_jpeg::zune_core::options::DecoderOptions;

pub(super) fn register(engine: &mut Engine) {
    engine.register_fn("%make-text", fn_make_text);
    engine.register_fn("%make-style", fn_make_style);
    engine.register_fn("%make-node", fn_make_node);
    engine.register_fn("%make-shape", fn_make_shape);
    engine.register_fn("%make-image", fn_make_image);
    engine.register_fn("%stack-column", fn_stack_column);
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

    // A single non-group child is unwrapped, so `(node (style ...) (shape ...))`
    // becomes a shape node with a style rather than a group around it.
    let content = match children.len() {
        0 => Content::Group(vec![]),
        1 if !matches!(children[0].content, Content::Group(_)) => {
            children.pop().unwrap().content
        }
        _ => Content::Group(children),
    };

    Ok(SchemeNode(Rc::new(RefCell::new(Some(Node { style, content })))))
}

pub fn make_text(
    text: &str,
    mods: &SteelVal,
    entities: &TextEntities,
) -> Result<RichText, SteelErr> {
    let template = build_template(mods)?;
    let rules = Rules::with_blocks(&[]);
    let mut items = split(text, &template, &rules, entities.as_slice());
    match (items.pop(), items.is_empty()) {
        (Some(Item::Plain(rich)), true) => Ok(rich),
        _ => unreachable!("no block kinds, so split yields exactly one plain piece"),
    }
}

fn fn_make_text(content: SteelVal,
                mods: SteelVal,
                entities: Option<TextEntities>
) -> Result<SchemeRichText, SteelErr>
{
    let SteelVal::StringV(s) = content else {
        return Err(SteelErr::new(
            ErrorKind::TypeMismatch,
            format!("text: first argument must be a string, got {:?}", content),
        ));
    };
    let entities = entities.unwrap_or_default();
    make_text(&s, &mods, &entities).map(SchemeRichText)
}

fn fn_make_shape(kind: crate::templater::types::SteelShapeKind, mods: SteelVal) -> Result<SchemeNode, SteelErr> {
    let mod_list = steel_list_to_vec(&mods)?;

    let mut fill: Option<Paint> = None;
    let mut stroke: Option<crate::primitives::paint::Stroke> = None;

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

fn child_node(item: &SteelVal) -> Result<Node, SteelErr> {
    if let Ok(n) = SchemeNode::from_steelval(item) {
        Ok(n.0.take().unwrap_or_default())
    } else if let Ok(t) = SchemeRichText::from_steelval(item) {
        Ok(Node::text(t.0))
    } else {
        Err(SteelErr::new(
            ErrorKind::BadSyntax,
            format!("stack-column: unexpected item: {:?}", item),
        ))
    }
}

fn stack(mut children: Vec<Node>) -> Node {
    if children.len() == 1 {
        return children.pop().unwrap();
    }
    let mut style = Style::default();
    style.layout.flex_direction = FlexDirection::Column;
    Node { style, content: Content::Group(children) }
}

fn fn_stack_column(items: SteelVal) -> Result<SchemeNode, SteelErr> {
    let children = steel_list_to_vec(&items)?
        .iter()
        .map(|i| child_node(i))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(SchemeNode(Rc::new(RefCell::new(Some(stack(children))))))
}

fn fn_make_image(data: SteelVal, args: SteelVal) -> Result<SchemeNode, SteelErr> {
    let image = SteelImage::from_steelval(data)?;

    if image.is_empty() {
        return Ok(SchemeNode(Rc::new(RefCell::new(Some(Node {
            style: Style::default(),
            content: Content::Group(vec![]),
        })))));
    }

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
        Some(crate::templater::types::SteelShapeKind::from_steelval(item)?)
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::primitives::shape::ShapeKind;
    use crate::proto::quote::Entity;
    use crate::templater::functions::helpers::test_support::{epsilon, make_steel_list};
    use crate::templater::types::{SteelShapeKind, TextMod};
    use steel::rvals::IntoSteelVal;
    use vello::peniko::Color;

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
        let bold = TextMod::Weight(parley::FontWeight::BOLD);
        let mods = make_steel_list(vec![bold.into_steelval().unwrap()]);
        let result = fn_make_text(content, mods, None).unwrap();
        assert_eq!(result.0.default_weight, parley::FontWeight::BOLD);
    }

    #[test]
    fn stack_column_single_item_is_returned_as_is() {
        let n = wrap_node(Node::shape(ShapeKind::Circle, None)).into_steelval().unwrap();
        let node = fn_stack_column(make_steel_list(vec![n])).unwrap().0.take().unwrap();
        assert!(matches!(node.content, Content::Shape { .. }));
    }

    #[test]
    fn stack_column_several_items_form_a_column() {
        let a = wrap_node(Node::shape(ShapeKind::Circle, None)).into_steelval().unwrap();
        let b = wrap_node(Node::shape(ShapeKind::Circle, None)).into_steelval().unwrap();
        let node = fn_stack_column(make_steel_list(vec![a, b])).unwrap().0.take().unwrap();
        assert_eq!(node.style.layout.flex_direction, FlexDirection::Column);
        assert!(matches!(node.content, Content::Group(ref c) if c.len() == 2));
    }

    #[test]
    fn stack_column_error_bad_item() {
        assert!(fn_stack_column(make_steel_list(vec![SteelVal::IntV(42)])).is_err());
    }
    #[test]
    fn make_text_with_entities() {
        let content = SteelVal::StringV("Hello bold world".into());
        let mods = make_steel_list(vec![]);
        let entities = vec![
            Entity { r#type: "bold".to_string(), offset: 6, length: 4, ..Default::default() },
            Entity { r#type: "italic".to_string(), offset: 0, length: 5, ..Default::default() },
            Entity { r#type: "underline".to_string(), offset: 0, length: 5, ..Default::default() },
            Entity { r#type: "strikethrough".to_string(), offset: 0, length: 5, ..Default::default() },
            Entity { r#type: "code".to_string(), offset: 0, length: 5, ..Default::default() },
            Entity { r#type: "text_link".to_string(), offset: 0, length: 5, ..Default::default() },
            Entity { r#type: "bot_command".to_string(), offset: 0, length: 5, ..Default::default() },
            Entity { r#type: "unknown_type".to_string(), offset: 0, length: 5, ..Default::default() },
        ];
        let result = fn_make_text(
            content,
            mods,
            Some(TextEntities(Arc::from(entities))),
        ).unwrap();
        assert!(!result.0.spans.is_empty());
    }

    #[test]
    fn make_shape_with_fill() {
        let kind = SteelShapeKind::new(ShapeKind::Circle);
        let fill_mod = ShapeMod::Fill(Paint::solid(Color::BLACK.into()));
        let mods = make_steel_list(vec![fill_mod.into_steelval().unwrap()]);
        let result = fn_make_shape(kind, mods).unwrap();
        let node = result.0.take().unwrap();
        assert!(matches!(node.content, Content::Shape { ref fill, .. } if fill.is_some()));
    }

    #[test]
    fn make_shape_with_stroke() {
        let kind = SteelShapeKind::new(ShapeKind::Circle);
        let stroke_mod = ShapeMod::Stroke(crate::primitives::paint::Stroke {
            width: 3.0,
            color: Color::WHITE.into(),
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

        let data = SteelImage::new(Arc::from(jpeg)).into_steelval().unwrap();
        let args = make_steel_list(vec![]);
        let result = fn_make_image(data, args).unwrap();
        let node = result.0.take().unwrap();
        assert!(matches!(node.content, Content::Image { .. }));
    }

    #[test]
    fn make_image_with_clip() {
        let jpeg = solid_jpeg(2, 2, [0, 0, 255]);

        let clip = SteelShapeKind::with_size(ShapeKind::Circle, 50.0, 50.0);
        let data = SteelImage::new(Arc::from(jpeg)).into_steelval().unwrap();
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
        let data = SteelImage::new(Arc::from(b"not-an-image".to_vec())).into_steelval().unwrap();
        let args = make_steel_list(vec![]);
        assert!(fn_make_image(data, args).is_err());
    }
}
