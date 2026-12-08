// Copyright 2026 The Quotehuna Authors
// SPDX-License-Identifier: Apache-2.0

use crate::primitives::Viewport;
use crate::primitives::node::{Content, Node};
use crate::primitives::paint::Paint;
use crate::primitives::spoiler::{SpoilerSegment, spoiler_segments};
use crate::primitives::text::{ClampPlan, RichText, Span, SpoilerStyle};
use parley::layout::{Glyph as ParleyGlyph, PositionedLayoutItem};
use parley::{FontContext, GlyphRun, Layout, LayoutContext, Line, Run};
use rand::rngs::SmallRng;
use rand::{RngExt, SeedableRng};
use smallvec::SmallVec;
use std::collections::HashMap;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::ops::Range;
use taffy::{AvailableSpace, NodeId, Size, TaffyError, TaffyTree};
use vello::Glyph;
use vello::Scene;
use vello::kurbo::{Affine, BezPath, Circle as KCircle, Rect as KRect, RoundedRect, RoundedRectRadii, Shape, Stroke as KStroke};
use vello::peniko::{BlendMode, Brush, Compose, Fill, ImageBrush, Mix};

pub struct Renderer {
    font_cx: FontContext,
    layout_cx: LayoutContext<Paint>,
    taffy: TaffyTree<usize>,
    layouts: HashMap<NodeId, Vec<(Option<f32>, Layout<Paint>)>>,
}

enum Task<'a> {
    Enter {
        id: NodeId,
        node: &'a Node,
        parent_transform: Affine,
    },
    PopLayer,
}

impl Renderer {
    pub fn new() -> Self {
        Self {
            font_cx: FontContext::new(),
            layout_cx: LayoutContext::new(),
            taffy: TaffyTree::new(),
            layouts: HashMap::new(),
        }
    }

    pub fn compute_layout(&mut self, node: &Node, viewport: Viewport)
                          -> Result<(f64, f64, NodeId), TaffyError> {
        self.taffy.clear();
        self.layouts.clear();
        let root_id = self.build_taffy_tree(node);

        let font_cx = &mut self.font_cx;
        let layout_cx = &mut self.layout_cx;
        let layouts = &mut self.layouts;

        self.taffy.compute_layout_with_measure(
            root_id,
            Size {
                width: AvailableSpace::Definite(viewport.width as f32),
                height: AvailableSpace::Definite(viewport.height as f32)
            },
            |inputs, id, ctx, style| {
                taffy::compute_leaf_layout(
                    inputs,
                    style,
                    |_, _| 0.0,
                    |known_dims, avail_space| {
                        Self::measure(font_cx, layout_cx, layouts, id, ctx, known_dims, avail_space)
                    }
                )
            }
        )?;

        let layout = self.taffy.layout(root_id)?;
        Ok((layout.size.width as f64, layout.size.height as f64, root_id))
    }

    fn measure(font_cx: &mut FontContext,
               layout_cx: &mut LayoutContext<Paint>,
               layouts: &mut HashMap<NodeId, Vec<(Option<f32>, Layout<Paint>)>>,
               id: NodeId,
               ctx: Option<&mut usize>,
               known_dims: Size<Option<f32>>,
               avail_space: Size<AvailableSpace>) -> Size<f32> {

        // SAFETY: The usize stored in the Taffy context is a raw pointer to the Context struct
        // created synchronously in `build_taffy_tree` from the `node: &Node` reference passed to `compute_layout`.
        // The `node` reference is guaranteed to outlive the `compute_layout_with_measure` call.
        // `self.taffy.clear()` ensures no stale pointers from previous layouts remain in the tree.
        // Thus, dereferencing this pointer during measure is always valid and will never hit freed memory.
        let content = ctx.map(|ptr| unsafe { &*(*ptr as *const Content) });

        if let Some(Content::Text(rich)) = content {
            let max_width = match known_dims.width {
                Some(w) => Some(w),
                None => match avail_space.width {
                    AvailableSpace::Definite(w) => Some(w),
                    AvailableSpace::MinContent => Some(0.0),
                    AvailableSpace::MaxContent => None,
                },
            };
            let limit = match (known_dims.width, avail_space.width) {
                (Some(w), _) => Some(w),
                (None, AvailableSpace::Definite(w)) => Some(w),
                _ => None,
            };

            let pos = match layouts.get(&id).and_then(|v| v.iter().position(|(m, _)| *m == max_width)) {
                Some(p) => p,
                None => {
                    let layout = rich.layout(font_cx, layout_cx, max_width.map(|w| w as f64));
                    let v = layouts.entry(id).or_default();
                    v.push((max_width, layout));
                    v.len() - 1
                }
            };
            let layout = &layouts[&id][pos].1;
            let (w, h) = match rich.clamp_plan(font_cx, layout_cx, layout, limit) {
                Some(plan) => (plan.metrics.width, plan.metrics.height),
                None => (layout.width(), layout.height()),
            };
            Size { width: w.ceil(), height: h.ceil() }
        } else if let Some(Content::Image { image, .. }) = content {
            let iw = image.image.width as f32;
            let ih = image.image.height as f32;
            Size { width: iw, height: ih }
        } else {
            Size::ZERO
        }
    }

    pub fn render(&mut self, scene: &mut Scene, node: &Node, root_id: NodeId) {
        self.render_taffy_tree(scene, root_id, node, Affine::IDENTITY, 0);
    }

    /// Renders the tree scaled by `scale`. `seed` makes the spoiler noise
    /// deterministic per request: the same seed renders the same pattern, a
    /// different one gives a different pattern.
    pub fn render_scaled(
        &mut self,
        scene: &mut Scene,
        node: &Node,
        root_id: NodeId,
        scale: f64,
        seed: u64,
    ) {
        self.render_taffy_tree(scene, root_id, node, Affine::scale(scale), seed);
    }

    fn build_taffy_tree(&mut self, node: &Node) -> NodeId {
        let style = &node.style.layout;
        let content_ptr = &node.content as *const Content as usize;

        match &node.content {
            Content::Group(children) => {
                let mut child_ids = Vec::with_capacity(children.len());
                for c in children {
                    child_ids.push(self.build_taffy_tree(c));
                }
                self.taffy.new_with_children(style.clone(), &child_ids).unwrap()
            }
            Content::Text(_) | Content::Image { .. } => {
                self.taffy.new_leaf_with_context(style.clone(), content_ptr).unwrap()
            }
            _ => {
                self.taffy.new_leaf(style.clone()).unwrap()
            }
        }
    }

    fn render_taffy_tree<'a>(
        &mut self,
        scene: &mut Scene,
        root_id: NodeId,
        root_node: &'a Node,
        parent_transform: Affine,
        seed: u64,
    ) {
        const TOLERANCE: f64 = 0.1;

        let mut stack: Vec<Task<'a>> = vec![Task::Enter {
            id: root_id,
            node: root_node,
            parent_transform,
        }];

        while let Some(task) = stack.pop() {
            let (id, node, parent_transform) = match task {
                Task::PopLayer => {
                    scene.pop_layer();
                    continue;
                }
                Task::Enter { id, node, parent_transform } => (id, node, parent_transform),
            };

            let layout = self.taffy.layout(id).unwrap();
            let x = layout.location.x as f64;
            let y = layout.location.y as f64;
            let w = layout.size.width as f64;
            let h = layout.size.height as f64;

            let center = Affine::translate((x + w / 2.0, y + h / 2.0));
            let rotate = Affine::rotate(node.style.rotate_deg.to_radians());
            let local = center * rotate * Affine::translate((-w / 2.0, -h / 2.0));
            let transform = parent_transform * local;

            let needs_layer = node.style.clip.is_some()
                || node.style.opacity < 1.0
                || node.style.blend_mode.is_some();
            if needs_layer {
                let clip_shape = node.style.clip.as_ref()
                    .map(|c| c.to_kurbo(w, h))
                    .unwrap_or_else(|| KRect::new(0.0, 0.0, w, h).into_path(TOLERANCE));
                let blend = node.style
                    .blend_mode
                    .map_or(BlendMode::default(), |mix| BlendMode::new(mix, Compose::SrcOver));
                scene.push_layer(
                    Fill::NonZero,
                    blend,
                    node.style.opacity,
                    transform,
                    &clip_shape,
                );
                stack.push(Task::PopLayer);
            }

            match &node.content {
                Content::Shape { kind, fill, stroke } => {
                    let path = kind.to_kurbo(w, h);
                    if let Some(paint) = fill {
                        let brush = paint.to_brush(w, h);
                        scene.fill(Fill::NonZero, transform, &brush, None, &path);
                    }
                    if let Some(s) = stroke {
                        let kstroke = KStroke::new(s.width);
                        scene.stroke(&kstroke, transform, s.color, None, &path);
                    }
                }
                Content::Text(rich) => {
                    // Reuse a measure-pass layout when the render-time width
                    // provably yields identical line breaks: greedy breaking
                    // at `w` reproduces breaking at `max_width` iff every
                    // measured line fits in `w` (w >= layout width) and the
                    // shaping bound is not wider than `w` (max_width None, or
                    // max_width >= w). Any matching entry is equivalent;
                    // otherwise reshape exactly as before.
                    let cached = self.layouts.get(&id).and_then(|entries| {
                        entries.iter().find_map(|(max_width, layout)| {
                            let ok = w >= layout.width() as f64
                                && max_width.map_or(true, |m| m as f64 >= w);
                            ok.then_some(layout)
                        })
                    });
                    let limit = Some(w as f32);
                    if let Some(layout) = cached {
                        let plan = rich.clamp_plan(&mut self.font_cx, &mut self.layout_cx, layout, limit);
                        draw_text_layout(scene, transform, layout, rich, seed, plan.as_ref());
                    } else {
                        let text_layout = rich.layout(&mut self.font_cx, &mut self.layout_cx, Some(w));
                        let plan = rich.clamp_plan(&mut self.font_cx, &mut self.layout_cx, &text_layout, limit);
                        draw_text_layout(scene, transform, &text_layout, rich, seed, plan.as_ref());
                    }
                }
                Content::Image { image, clip } => {
                    let clip_shape = clip.as_ref()
                        .map(|c| c.to_kurbo(w, h))
                        .unwrap_or_else(|| KRect::new(0.0, 0.0, w, h).into_path(TOLERANCE));
                    let brush_transform = cover_fit_transform(image, w, h);
                    scene.fill(
                        Fill::NonZero,
                        transform,
                        &Brush::Image(image.as_ref().clone()),
                        Some(brush_transform),
                        &clip_shape,
                    );
                }
                Content::Group(children) => {
                    let child_ids = self.taffy.children(id).unwrap();
                    for (child, child_id) in children.iter().zip(child_ids.iter()).rev() {
                        stack.push(Task::Enter {
                            id: *child_id,
                            node: child,
                            parent_transform: transform,
                        });
                    }
                }
            }
        }
    }
}

fn cover_fit_transform(image: &ImageBrush, box_w: f64, box_h: f64) -> Affine {
    let iw = image.image.width.max(1) as f64;
    let ih = image.image.height.max(1) as f64;
    let scale = (box_w / iw).max(box_h / ih);
    let scaled_w = iw * scale;
    let scaled_h = ih * scale;
    let dx = (box_w - scaled_w) / 2.0;
    let dy = (box_h - scaled_h) / 2.0;
    Affine::translate((dx, dy)) * Affine::scale(scale)
}

const CLIP_FAR: f64 = 1.0e6;

fn draw_text_layout(
    scene: &mut Scene,
    transform: Affine,
    layout: &Layout<Paint>,
    rich: &RichText,
    seed: u64,
    plan: Option<&ClampPlan>,
) {
    let visible = plan.map_or(usize::MAX, |p| p.metrics.visible_lines);
    let mut pending = SmallVec::<[GlyphRun<Paint>; 8]>::new();

    for (idx, line) in layout.lines().enumerate().take(visible) {
        let trim = plan.and_then(|p| p.trim_for(idx));
        let m = line.metrics();

        let clipped = trim.filter(|t| t.removed);
        if let Some(t) = clipped {
            let pad = m.line_height as f64;
            let (y0, y1) = (m.block_min_coord as f64 - pad, m.block_max_coord as f64 + pad);
            let rect = if t.cut.rtl {
                KRect::new(t.cut.x as f64, y0, CLIP_FAR, y1)
            } else {
                KRect::new(-CLIP_FAR, y0, t.cut.x as f64, y1)
            };
            scene.push_layer(Fill::NonZero, BlendMode::default(), 1.0, transform, &rect);
        }

        draw_line_items(scene, transform, &line, rich, seed, &mut pending);

        if clipped.is_some() {
            scene.pop_layer();
        }

        if let (Some(t), Some(p)) = (trim, plan) {
            if let (true, Some(ell)) = (t.draw_ellipsis, p.ellipsis.as_ref()) {
                let dx = if t.cut.rtl { t.cut.x - t.cut.advance } else { t.cut.x };
                let dy = m.baseline - ell.baseline;
                let et = transform * Affine::translate((dx as f64, dy as f64));
                draw_text_layout(scene, et, &ell.layout, &ell.rich, seed, None);
            }
        }
    }
}

fn draw_line_items<'a>(
    scene: &mut Scene,
    transform: Affine,
    line: &Line<'a, Paint>,
    rich: &RichText,
    seed: u64,
    pending: &mut SmallVec<[GlyphRun<'a, Paint>; 8]>,
) {
    pending.clear();
    let mut pending_run_idx = None;
    for item in line.items() {
        match item {
            PositionedLayoutItem::GlyphRun(gr) => {
                let idx = gr.run().index();
                if pending_run_idx != Some(idx) {
                    flush(scene, transform, pending, rich, seed);
                    pending_run_idx = Some(idx);
                }
                pending.push(gr);
            }
            PositionedLayoutItem::InlineBox(_) => {
                flush(scene, transform, pending, rich, seed);
                pending_run_idx = None;
            }
        }
    }
    flush(scene, transform, pending, rich, seed);
}

fn real_edges(seg: &SpoilerSegment, tr: &Range<usize>) -> (bool, bool) {
    (seg.span_range.start >= tr.start, seg.span_range.end <= tr.end)
}

fn flush(scene: &mut Scene,
         transform: Affine,
         pending: &mut SmallVec<[GlyphRun<Paint>; 8]>,
         rich: &RichText,
         seed: u64,
) {
    if pending.is_empty() { return; }

    let spans = &rich.spans;
    let spoiler_style = rich.spoiler_style;
    let default_color = &rich.default_color;
    let feather = rich.spoiler_feather;

    let run = pending[0].run().clone();
    let run_start_x = pending[0].offset() as f64;
    let tr = run.text_range();

    let segments_all = spoiled_spans(&tr, spans)
        .map(|spans_iter| spoiler_segments(&run, spans_iter, run_start_x))
        .unwrap_or_default();

    for glyph_run in pending.drain(..) {
        let window_start = glyph_run.offset() as f64;
        let window_end = window_start + glyph_run.advance() as f64;

        let lo = segments_all.partition_point(|s| s.end <= window_start - 0.5);
        let hi = segments_all.partition_point(|s| s.start < window_end + 0.5);
        let segments = &segments_all[lo..hi];

        if segments.is_empty() {
            draw_text(scene, transform, &glyph_run, &run, &[], None);
            continue;
        }

        match spoiler_style {
            SpoilerStyle::TgMasked => {
                draw_text(scene, transform, &glyph_run, &run, segments, None);
                draw_spoiler_tg(scene, transform, &glyph_run, &run, segments, 1.0, default_color, seed, feather, &tr);
            }
            SpoilerStyle::TgOverlay => {
                draw_text(scene, transform, &glyph_run, &run, &[], None);
                draw_spoiler_tg(scene, transform, &glyph_run, &run, segments, 0.7, default_color, seed, feather, &tr);
            }
            SpoilerStyle::Redacted => {
                draw_text(scene, transform, &glyph_run, &run, segments, None);
                draw_spoiler_redacted(scene, transform, &glyph_run, &run, segments, default_color, feather, &tr);
            }
            SpoilerStyle::Faded => {
                draw_text(scene, transform, &glyph_run, &run, segments, None);
                draw_spoiler_faded(scene, transform, &glyph_run, &run, segments, default_color, feather, &tr);
            }
            _ => {
                draw_text(scene, transform, &glyph_run, &run, &[], None);
            }
        }
    }
}

fn draw_text(scene: &mut Scene,
             transform: Affine,
             glyph_run: &GlyphRun<Paint>,
             run: &Run<Paint>,
             segments: &[SpoilerSegment],
             brush_override: Option<&Brush>,
) {
    let mut x = glyph_run.offset() as f64;
    let y = glyph_run.baseline() as f64;
    let font = run.font();
    let font_size = run.font_size();
    let src = run.normalized_coords();
    // SAFETY: parlance::normalized_coord::NormalizedCoord is 16-bit number underneath:
    // SEE: https://docs.rs/parlance/0.1.1/parlance/struct.NormalizedCoord.html
    //      https://docs.rs/vello/0.11.0/vello/type.NormalizedCoord.html
    // Both of these types use 2.14 fixed-point fractional number format.
    let coords: &[i16] = unsafe {
        std::slice::from_raw_parts(src.as_ptr().cast::<i16>(), src.len())
    };

    let style = glyph_run.style();
    let run_width = glyph_run.advance();
    let start_x = glyph_run.offset() as f64;
    let run_height = (run.font_metrics().ascent + run.font_metrics().descent) as f64;
    let own;
    let brush = match brush_override {
        Some(b) => b,
        None => {
            own = style.brush.to_brush(run_width as f64, run_height);
            &own
        }
    };

    let top_y = y - run.font_metrics().ascent as f64;
    let brush_transform = Affine::translate((start_x, top_y));

    scene.draw_glyphs(font)
        .brush(brush)
        .brush_transform(Some(brush_transform))
        .hint(true)
        .transform(transform)
        .font_size(font_size)
        .normalized_coords(coords)
        .draw(
            Fill::NonZero,
            glyph_run.glyphs().filter_map(|g: ParleyGlyph| {
                let glyph_start_x = x;
                let advance = g.advance as f64;
                let mid_x = glyph_start_x + advance / 2.0;
                let gx = x + g.x as f64;
                let gy = y - g.y as f64;
                x += advance;

                if !is_skipped(segments, mid_x) {
                    Some(Glyph { id: g.id, x: gx as f32, y: gy as f32 })
                } else {
                    None
                }
            }),
        );

    let curr_x = start_x;
    let end_x = start_x + run_width as f64;

    if let Some(underline) = style.underline.as_ref() {
        let offset = underline.offset.unwrap_or(run.font_metrics().underline_offset) as f64;
        let size = underline.size.unwrap_or(run.font_metrics().underline_size) as f64;
        let y_pos = y - offset;
        let ubrush = underline.brush.to_brush(run_width as f64, run_height);

        draw_line(scene, transform, segments, end_x, size, y_pos, &ubrush, curr_x)
    }

    if let Some(strikethrough) = style.strikethrough.as_ref() {
        let offset = strikethrough.offset.unwrap_or(run.font_metrics().strikethrough_offset) as f64;
        let size = strikethrough.size.unwrap_or(run.font_metrics().strikethrough_size) as f64;
        let y_pos = y - offset;
        let sbrush = strikethrough.brush.to_brush(run_width as f64, run_height);

        draw_line(scene, transform, segments, end_x, size, y_pos, &sbrush, curr_x);
    }
}

fn draw_line(scene: &mut Scene,
             transform: Affine,
             segments: &[SpoilerSegment],
             end_x: f64,
             size: f64,
             y_pos: f64,
             brush: &Brush,
             mut curr_x: f64) {
    for seg in segments {
        if curr_x >= end_x { return; }
        if seg.start > curr_x {
            let rect = KRect::new(curr_x, y_pos - size / 2.0, seg.start.min(end_x), y_pos + size / 2.0);
            scene.fill(Fill::NonZero, transform, brush, None, &rect);
        }
        curr_x = curr_x.max(seg.end);
    }
    if curr_x < end_x {
        let rect = KRect::new(curr_x, y_pos - size / 2.0, end_x, y_pos + size / 2.0);
        scene.fill(Fill::NonZero, transform, brush, None, &rect);
    }
}

fn is_skipped(segments: &[SpoilerSegment], x: f64) -> bool {
    let idx = segments.partition_point(|s| s.start <= x);
    idx > 0 && x < segments[idx - 1].end
}

/// Runs `draw` inside a layer clipped to `clip`, then multiplies the result by
/// a horizontal alpha mask that fades in/out over `feather` px at the edges of
/// the box `box_x..box_x + box_w`. Works for any `Paint`, gradients included.
fn with_edge_fade(
    scene: &mut Scene,
    transform: Affine,
    clip: &KRect,
    box_x: f64,
    box_w: f64,
    feather: f32,
    (fade_l, fade_r): (bool, bool),
    draw: impl FnOnce(&mut Scene),
) {
    scene.push_layer(Fill::NonZero, BlendMode::default(), 1.0, transform, clip);
    draw(scene);

    if feather > 0.0 && (fade_l || fade_r) {
        let frac = (feather as f64 / box_w.max(1.0)) as f32;
        let mask = Paint::horizontal_edge_mask(fade_l, fade_r, frac)
            .to_brush_in(box_x, clip.y0, box_w.max(1.0), clip.height());
        scene.push_layer(
            Fill::NonZero,
            BlendMode::new(Mix::Normal, Compose::DestIn),
            1.0,
            transform,
            clip,
        );
        scene.fill(Fill::NonZero, transform, &mask, None, clip);
        scene.pop_layer();
    }

    scene.pop_layer();
}

fn draw_spoiler_tg(
    scene: &mut Scene,
    transform: Affine,
    glyph_run: &GlyphRun<Paint>,
    run: &Run<Paint>,
    segments: &[SpoilerSegment],
    opacity: f32,
    paint: &Paint,
    seed: u64,
    feather: f32,
    tr: &Range<usize>,
) {
    const ALPHAS: [f32; 3] = [0.3, 0.6, 1.0];
    let metrics = run.font_metrics();
    let font_size = run.font_size() as f64;
    let h = (metrics.ascent + metrics.descent) as f64;
    if h <= 0.0 { return; }

    let top = (glyph_run.baseline() - metrics.ascent) as f64;
    let window_start = glyph_run.offset() as f64;
    let window_end = window_start + glyph_run.advance() as f64;

    for seg in segments {
        let w = seg.end - seg.start;
        if w <= 0.0 { continue; }

        let draw_start = seg.start.max(window_start);
        let draw_end = seg.end.min(window_end);
        if draw_end <= draw_start { continue; }

        let mut tiers: [BezPath; 3] = Default::default();
        accumulate_spoiler_particles(
            &mut tiers,
            seg.start, top, w, h,
            draw_start, draw_end,
            font_size, seed_for(seed, &seg.span_range),
        );

        let brush = paint.to_brush_in(seg.start, top, w, h);
        let clip = KRect::new(draw_start, top, draw_end, top + h);

        with_edge_fade(scene, transform, &clip, seg.start, w, feather, real_edges(seg, tr), |s| {
            for (path, alpha) in tiers.iter().zip(ALPHAS) {
                if path.elements().is_empty() { continue; }
                s.push_layer(Fill::NonZero, BlendMode::default(), alpha * opacity, transform, &clip);
                s.fill(Fill::NonZero, transform, &brush, None, path);
                s.pop_layer();
            }
        });
    }
}

fn draw_spoiler_redacted(
    scene: &mut Scene,
    transform: Affine,
    glyph_run: &GlyphRun<Paint>,
    run: &Run<Paint>,
    segments: &[SpoilerSegment],
    paint: &Paint,
    feather: f32,
    tr: &Range<usize>,
) {
    let metrics = run.font_metrics();
    let h = (metrics.ascent + metrics.descent) as f64;
    let run_width = glyph_run.advance() as f64;
    if h <= 0.0 || run_width <= 0.0 {
        return;
    }

    let top = (glyph_run.baseline() - metrics.ascent) as f64;
    let window_start = glyph_run.offset() as f64;
    let window_end = window_start + run_width;

    // TODO: would be nice to have control over these parameters in the script.
    let radius = (h * 0.2).min(4.0);

    for seg in segments {
        let seg_w = seg.end - seg.start;
        if seg_w <= 0.0 {
            continue;
        }

        let draw_start = seg.start.max(window_start);
        let draw_end = seg.end.min(window_end);
        if draw_end <= draw_start {
            continue;
        }

        let left_r = if seg.start >= window_start { radius } else { 0.0 };
        let right_r = if seg.end <= window_end { radius } else { 0.0 };
        let radii = RoundedRectRadii::new(left_r, right_r, right_r, left_r);
        let rect = RoundedRect::new(draw_start, top, draw_end, top + h, radii);
        let brush = paint.to_brush_in(seg.start, top, seg_w, h);
        let clip = KRect::new(draw_start, top, draw_end, top + h);

        with_edge_fade(scene, transform, &clip, seg.start, seg_w, feather, real_edges(seg, tr), |s| {
            s.fill(Fill::NonZero, transform, &brush, None, &rect);
        });
    }
}

fn draw_spoiler_faded(
    scene: &mut Scene,
    transform: Affine,
    glyph_run: &GlyphRun<Paint>,
    run: &Run<Paint>,
    segments: &[SpoilerSegment],
    paint: &Paint,
    feather: f32,
    tr: &Range<usize>,
) {
    const FADE_ALPHA: f32 = 0.3;
    let m = run.font_metrics();
    let h = (m.ascent + m.descent) as f64;
    if h <= 0.0 { return; }

    let top = (glyph_run.baseline() - m.ascent) as f64;
    let ws = glyph_run.offset() as f64;
    let we = ws + glyph_run.advance() as f64;
    let faded = paint.multiply_alpha(FADE_ALPHA);

    for seg in segments {
        let (ds, de) = (seg.start.max(ws), seg.end.min(we));
        if de <= ds { continue; }
        let w = seg.end - seg.start;

        let brush = faded.to_brush_in(seg.start, top, w, h);
        let clip = KRect::new(ds, top, de, top + h);

        with_edge_fade(scene, transform, &clip, seg.start, w, feather, real_edges(seg, tr), |s| {
            draw_text(s, transform, glyph_run, run, &[], Some(&brush));
        });
    }
}

/// The noise pattern of a spoiler is seeded by the request and the spoiler's
/// own byte range, so two spoilers in one quote differ while the same quote
/// always renders the same pattern.
fn seed_for(base_seed: u64, span_range: &Range<usize>) -> u64 {
    let mut hasher = DefaultHasher::new();
    base_seed.hash(&mut hasher);
    span_range.start.hash(&mut hasher);
    span_range.end.hash(&mut hasher);
    hasher.finish()
}

// TODO: Replace with GPU instancing perhaps
fn accumulate_spoiler_particles(
    tiers: &mut [BezPath; 3],
    x: f64, y: f64, w: f64, h: f64,
    vis_start: f64, vis_end: f64,
    font_size: f64, seed: u64,
) {
    let mut rng = SmallRng::seed_from_u64(seed);
    let char_width = font_size * 0.6;
    let count = ((w / char_width).max(1.0) * 30.0).min(500.0) as usize;
    let radius = (font_size / 16.0) * 0.7;

    for _ in 0..count {
        let px = x + rng.random::<f64>() * w;
        let py = y + rng.random::<f64>() * h;
        let tier = rng.random_range(0usize..3);

        if px + radius < vis_start || px - radius > vis_end { continue; }
        tiers[tier].extend(KCircle::new((px, py), radius).path_elements(0.1));
    }
}

fn spoiled_spans<'a>(
    text_range: &Range<usize>,
    spans: &'a [Span],
) -> Option<impl Iterator<Item = &'a Span>> {
    let start = text_range.start;
    let end = text_range.end;

    let mut iter = spans
        .iter()
        .filter(move |s| s.spoiler && start < s.range.end && s.range.start < end)
        .peekable();

    iter.peek().is_some().then_some(iter)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::primitives::Viewport;
    use crate::primitives::node::{Content, Node, Style};
    use crate::primitives::paint::Paint;
    use crate::primitives::shape::{Corners, ShapeKind};
    use crate::primitives::text::RichText;
    use std::sync::Arc;
    use taffy::{Dimension, FlexDirection, LengthPercentage, Rect};
    use vello::peniko::Color;

    fn vp() -> Viewport {
        Viewport { width: 1.0, height: 1.0 }
    }

    fn epsilon() -> f64 {
        0.0001
    }

    fn make_image_brush(w: u32, h: u32) -> ImageBrush {
        let pixels = vec![0u8; (w * h * 4) as usize];
        ImageBrush::new(vello::peniko::ImageData {
            data: vello::peniko::Blob::new(Arc::new(pixels)),
            format: vello::peniko::ImageFormat::Rgba8,
            alpha_type: vello::peniko::ImageAlphaType::Alpha,
            width: w,
            height: h,
        })
    }

    fn shaped_node(w: f32, h: f32) -> Node {
        let mut style = Style::default();
        style.layout.size.width = Dimension::length(w);
        style.layout.size.height = Dimension::length(h);
        make_node(style)
    }

    #[test]
    fn cover_fit_exact() {
        let img = make_image_brush(100, 100);
        let t = cover_fit_transform(&img, 100.0, 100.0);
        let c = t.as_coeffs();
        assert!((c[0] - 1.0).abs() < epsilon(), "scale_x = {}", c[0]);
        assert!(c[4].abs() < epsilon(), "dx = {}", c[4]);
        assert!(c[5].abs() < epsilon(), "dy = {}", c[5]);
    }

    #[test]
    fn cover_fit_wide_image() {
        let img = make_image_brush(200, 100);
        let t = cover_fit_transform(&img, 100.0, 100.0);
        let c = t.as_coeffs();
        assert!((c[0] - 1.0).abs() < epsilon(), "scale = {}", c[0]);
        assert!((c[4] - (-50.0)).abs() < epsilon(), "dx = {}", c[4]);
        assert!(c[5].abs() < epsilon(), "dy = {}", c[5]);
    }

    #[test]
    fn cover_fit_tall_image() {
        let img = make_image_brush(100, 200);
        let t = cover_fit_transform(&img, 100.0, 100.0);
        let c = t.as_coeffs();
        assert!((c[0] - 1.0).abs() < epsilon(), "scale = {}", c[0]);
        assert!(c[4].abs() < epsilon(), "dx = {}", c[4]);
        assert!((c[5] + 50.0).abs() < epsilon(), "dy = {}", c[5]);
    }

    #[test]
    fn cover_fit_small_image_upscales() {
        let img = make_image_brush(50, 50);
        let t = cover_fit_transform(&img, 100.0, 100.0);
        let c = t.as_coeffs();
        assert!((c[0] - 2.0).abs() < epsilon(), "scale = {}", c[0]);
        assert!(c[4].abs() < epsilon(), "dx = {}", c[4]);
        assert!(c[5].abs() < epsilon(), "dy = {}", c[5]);
    }

    #[test]
    fn cover_fit_zero_image_uses_max1() {
        let img = make_image_brush(0, 0);
        let t = cover_fit_transform(&img, 100.0, 100.0);
        let c = t.as_coeffs();
        assert!((c[0] - 100.0).abs() < epsilon(), "scale = {}", c[0]);
    }

    #[test]
    fn compute_layout_explicit_size() {
        let node = shaped_node(120.0, 80.0);
        let mut renderer = Renderer::new();
        let (w, h, _) = renderer.compute_layout(&node, vp()).unwrap();
        assert!((w - 120.0).abs() < epsilon(), "w = {}", w);
        assert!((h - 80.0).abs() < epsilon(), "h = {}", h);
    }

    #[test]
    fn compute_layout_group_column() {
        let mut group_style = Style::default();
        group_style.layout.flex_direction = FlexDirection::Column;

        let group = Node {
            style: group_style,
            content: Content::Group(vec![
                shaped_node(100.0, 50.0),
                shaped_node(100.0, 50.0),
            ]),
        };
        let mut renderer = Renderer::new();
        let (w, h, _) = renderer.compute_layout(&group, vp()).unwrap();
        assert!((w - 100.0).abs() < epsilon(), "w = {}", w);
        assert!((h - 100.0).abs() < epsilon(), "h = {}", h);
    }

    #[test]
    fn compute_layout_group_row() {
        let mut group_style = Style::default();
        group_style.layout.flex_direction = FlexDirection::Row;

        let group = Node {
            style: group_style,
            content: Content::Group(vec![
                shaped_node(50.0, 100.0),
                shaped_node(50.0, 100.0),
            ]),
        };
        let mut renderer = Renderer::new();
        let (w, h, _) = renderer.compute_layout(&group, vp()).unwrap();
        assert!((w - 100.0).abs() < epsilon(), "w = {}", w);
        assert!((h - 100.0).abs() < epsilon(), "h = {}", h);
    }

    #[test]
    fn compute_layout_nested_groups() {
        let inner = Node {
            style: Style::default(),
            content: Content::Group(vec![shaped_node(60.0, 40.0)]),
        };
        let outer = Node {
            style: Style::default(),
            content: Content::Group(vec![inner]),
        };
        let mut renderer = Renderer::new();
        let (w, h, _) = renderer.compute_layout(&outer, vp()).unwrap();
        assert!((w - 60.0).abs() < epsilon(), "w = {}", w);
        assert!((h - 40.0).abs() < epsilon(), "h = {}", h);
    }

    #[test]
    fn compute_layout_with_padding() {
        let mut style = Style::default();
        style.layout.size.width = Dimension::length(100.0);
        style.layout.size.height = Dimension::length(100.0);
        style.layout.padding = Rect {
            top: LengthPercentage::length(10.0),
            right: LengthPercentage::length(10.0),
            bottom: LengthPercentage::length(10.0),
            left: LengthPercentage::length(10.0),
        };
        let node = Node {
            style,
            content: Content::Group(vec![]),
        };
        let mut renderer = Renderer::new();
        let (w, h, _) = renderer.compute_layout(&node, vp()).unwrap();
        assert!((w - 100.0).abs() < epsilon(), "w = {}", w);
        assert!((h - 100.0).abs() < epsilon(), "h = {}", h);
    }

    #[test]
    fn compute_layout_text_node() {
        let rt = RichText::plain("Hello World");
        let node = Node::text(rt);
        let mut renderer = Renderer::new();
        let (w, h, _) = renderer.compute_layout(&node, vp()).unwrap();
        assert!(w > 0.0, "text width should be > 0, got {}", w);
        assert!(h > 0.0, "text height should be > 0, got {}", h);
    }

    #[test]
    fn render_does_not_panic_with_valid_tree() {
        let node = shaped_node(100.0, 50.0);
        let mut renderer = Renderer::new();
        let (_, _, root_id) = renderer.compute_layout(&node, vp()).unwrap();

        let mut scene = Scene::new();
        renderer.render(&mut scene, &node, root_id);
    }

    #[test]
    fn render_group_with_mixed_content() {
        let mut style = Style::default();
        style.layout.flex_direction = FlexDirection::Column;
        let group = Node {
            style,
            content: Content::Group(vec![
                shaped_node(100.0, 30.0),
                Node::text(RichText::plain("test")),
                shaped_node(100.0, 30.0),
            ]),
        };
        let mut renderer = Renderer::new();
        let (_, _, root_id) = renderer.compute_layout(&group, vp()).unwrap();
        let mut scene = Scene::new();
        renderer.render(&mut scene, &group, root_id);
    }

    #[test]
    fn render_shape_with_stroke() {
        let mut style = Style::default();
        style.layout.size.width = Dimension::length(80.0);
        style.layout.size.height = Dimension::length(40.0);
        let node = Node {
            style,
            content: Content::Shape {
                kind: ShapeKind::Rect { corners: Corners::zero() },
                fill: Some(Paint::solid(Color::BLACK.into())),
                stroke: Some(crate::primitives::paint::Stroke {
                    width: 2.0,
                    color: Color::WHITE.into(),
                }),
            },
        };
        let mut renderer = Renderer::new();
        let (_, _, root_id) = renderer.compute_layout(&node, vp()).unwrap();
        let mut scene = Scene::new();
        renderer.render(&mut scene, &node, root_id);
    }

    #[test]
    fn render_image_node() {
        let brush = Arc::new(make_image_brush(50, 30));
        let mut style = Style::default();
        style.layout.size.width = Dimension::length(50.0);
        style.layout.size.height = Dimension::length(30.0);
        let node = Node {
            style,
            content: Content::Image { image: brush, clip: Some(ShapeKind::Circle) },
        };
        let mut renderer = Renderer::new();
        let (_, _, root_id) = renderer.compute_layout(&node, vp()).unwrap();
        let mut scene = Scene::new();
        renderer.render(&mut scene, &node, root_id);
    }

    #[test]
    fn render_node_with_opacity() {
        let mut style = Style::default();
        style.layout.size.width = Dimension::length(60.0);
        style.layout.size.height = Dimension::length(60.0);
        style.opacity = 0.5;
        let node = make_node(style);
        let mut renderer = Renderer::new();
        let (_, _, root_id) = renderer.compute_layout(&node, vp()).unwrap();
        let mut scene = Scene::new();
        renderer.render(&mut scene, &node, root_id);
    }

    fn make_node(style: Style) -> Node {
        Node {
            style,
            content: Content::Shape {
                kind: ShapeKind::Rect { corners: Corners::zero() },
                fill: Some(Paint::solid(Color::BLACK.into())),
                stroke: None,
            },
        }
    }

    #[test]
    fn render_node_with_clip() {
        let mut style = Style::default();
        style.layout.size.width = Dimension::length(80.0);
        style.layout.size.height = Dimension::length(80.0);
        style.clip = Some(ShapeKind::Circle);
        let node = make_node(style);
        let mut renderer = Renderer::new();
        let (_, _, root_id) = renderer.compute_layout(&node, vp()).unwrap();
        let mut scene = Scene::new();
        renderer.render(&mut scene, &node, root_id);
    }

    #[test]
    fn compute_layout_image_node_uses_intrinsic_size() {
        let brush = Arc::new(make_image_brush(120, 80));
        let node = Node {
            style: Style::default(),
            content: Content::Image { image: brush, clip: None },
        };
        let mut renderer = Renderer::new();
        let (w, h, _) = renderer.compute_layout(&node, vp()).unwrap();
        assert!((w - 120.0).abs() < epsilon(), "w = {}", w);
        assert!((h - 80.0).abs() < epsilon(), "h = {}", h);
    }

    #[test]
    fn spoiler_noise_is_seeded_by_request_and_span() {
        let span_range = 10..20;
        let a = seed_for(42, &span_range);
        let b = seed_for(42, &span_range);
        let other_request = seed_for(43, &span_range);
        let other_span = seed_for(42, &(10..21));

        assert_eq!(a, b, "the same request must render the same pattern");
        assert_ne!(a, other_request, "another request gets another pattern");
        assert_ne!(a, other_span, "another spoiler gets another pattern");
    }
}
