// Copyright 2026 The Quotehuna Authors
// SPDX-License-Identifier: Apache-2.0

//! Golden snapshot test for the full render pipeline (CPU stages + GPU raster).
//!
//! Pins the exact pixels produced from a QuoteRequest so refactors of the
//! scene-building path (scale handling, layout caching) can be verified
//! byte-for-byte.
//!
//! Regenerate snapshots with:
//!   UPDATE_SNAPSHOT=1 cargo test -p generator --test golden

use quote_generator::primitives::{Renderer, Viewport};
use quote_generator::proto::quote::{Author, Entity, ForwardOrigin, QuoteMessage, QuoteRequest};
use quote_generator::renderer::{RenderContext, SceneTask};
use quote_generator::templater::Templater;
use prost::bytes::BytesMut;
use prost::Message;
use vello::Scene;

const DPI: u32 = 150;

fn template_src(name: &str) -> String {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("templates")
        .join(format!("{name}.scm"));
    std::fs::read_to_string(path).expect("failed to read template")
}

fn author(username: &str, color_index: i32, sender_index: u32, status: &str, role: &str) -> Author {
    Author {
        sender_index,
        color_index,
        username: username.to_owned(),
        user_status: if status.is_empty() { None } else { Some(status.to_owned()) },
        user_role: if role.is_empty() { None } else { Some(role.to_owned()) },
        ..Default::default()
    }
}

fn msg(
    username: &str,
    color_index: i32,
    sender_index: u32,
    status: &str,
    role: &str,
    content: &str,
    entities: Vec<Entity>,
) -> QuoteMessage {
    QuoteMessage {
        author: Some(author(username, color_index, sender_index, status, role)),
        content: content.to_owned(),
        entities,
        ..Default::default()
    }
}

/// A message that was forwarded from someone else.
fn forwarded_msg(
    username: &str,
    color_index: i32,
    sender_index: u32,
    forwarded_from: &str,
    forwarded_color_index: i32,
    hidden: bool,
    content: &str,
) -> QuoteMessage {
    let mut msg = msg(username, color_index, sender_index, "", "member", content, vec![]);
    msg.forward = Some(ForwardOrigin {
        author: Some(Author {
            username: forwarded_from.to_owned(),
            color_index: forwarded_color_index,
            ..Default::default()
        }),
        hidden,
    });
    msg
}

fn ent(kind: &str, offset: i32, length: i32) -> Entity {
    Entity { r#type: kind.to_owned(), offset, length, ..Default::default() }
}

/// Covers: plain text, wrapping, bold/italic/underline/strikethrough/code/pre,
/// spoiler (particle drawing), link paint + underline, two senders with
/// grouping flags, and non-integer DPI scale.
fn request_kitchen_sink() -> QuoteRequest {
    QuoteRequest {
        req_id: "golden-kitchen-sink".to_owned(),
        theme: "light".to_owned(),
        dpi: Some(DPI),
        messages: vec![
            msg(
                "Entity User",
                1,
                0,
                "entities!",
                "member",
                "b i u s code pre spoiler link",
                vec![
                    ent("bold", 0, 1),
                    ent("italic", 2, 1),
                    ent("underline", 4, 1),
                    ent("strikethrough", 6, 1),
                    ent("code", 8, 4),
                    ent("pre", 13, 3),
                    ent("spoiler", 17, 7),
                    ent("text_link", 25, 4),
                ],
            ),
            msg(
                "Entity User",
                1,
                0,
                "entities!",
                "member",
                "This is a longer second message from the same sender to force wrapping.",
                vec![],
            ),
            msg(
                "Other User",
                4,
                1,
                "Premium",
                "administrator",
                "Second sender, first message",
                vec![],
            ),
        ],
    }
}

/// Covers: the "Forwarded from" label with a gradient avatar, the label of a
/// hidden user (no avatar, regular weight) and a message without a label.
fn request_forwarded() -> QuoteRequest {
    QuoteRequest {
        req_id: "golden-forwarded".to_owned(),
        theme: "light".to_owned(),
        dpi: Some(DPI),
        messages: vec![
            forwarded_msg(
                "Alice Smith",
                2,
                0,
                "Max Mustermann",
                3,
                false,
                "Forwarded from a known user",
            ),
            forwarded_msg(
                "Alice Smith",
                2,
                0,
                "Anonymous",
                0,
                true,
                "Forwarded from a hidden user",
            ),
            msg(
                "Alice Smith",
                2,
                0,
                "",
                "member",
                "Not forwarded at all",
                vec![],
            ),
        ],
    }
}

fn golden_path(name: &str) -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("golden")
        .join(format!("{name}.bin"))
}

/// Runs the same stages as `SceneStage::process_one`, minus metrics and
/// worker plumbing. Fully synchronous: no runtime needed.
fn render_to_pixels(req_bytes: &[u8]) -> Result<(u32, u32, BytesMut), Box<dyn std::error::Error>> {
    let req = QuoteRequest::decode(req_bytes)?;

    let mut templater = Templater::new();
    let executable = templater.compile(template_src("light"))?;
    let node_tree = templater.render_template(&executable, req.clone())?;

    // The spoiler noise is seeded from the request id, exactly like the
    // service does, so the snapshot pins the real output.
    let seed = quote_generator::pipeline::pipeline::seed_for_request(&req.req_id);

    let mut renderer = Renderer::new();
    let viewport = Viewport { width: 1.0, height: 1.0 };
    let (width, height, root_id) = renderer.compute_layout(&node_tree, viewport)?;

    let scale = DPI as f64 / 96.0;
    let scaled_width = (width * scale).ceil() as u32;
    let scaled_height = (height * scale).ceil() as u32;

    let mut scene = Scene::new();
    renderer.render_scaled(&mut scene, &node_tree, root_id, scale, seed);

    let render_ctx = RenderContext::new()?;
    render_ctx
        .send_render_task(SceneTask::new(scene, scaled_width, scaled_height))
        .map_err(|_| "GPU stage is gone")?;

    let job = render_ctx.output_receiver().recv()?;
    let pixels = job.frame?;
    Ok((job.width, job.height, pixels))
}

fn snapshot(name: &str, req_bytes: &[u8]) {
    let (w, h, pixels) = render_to_pixels(req_bytes).expect("pipeline failed");

    let mut current = Vec::with_capacity(8 + pixels.len());
    current.extend_from_slice(&w.to_le_bytes());
    current.extend_from_slice(&h.to_le_bytes());
    current.extend_from_slice(&pixels);

    let path = golden_path(name);
    if std::env::var("UPDATE_SNAPSHOT").is_ok() {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).unwrap();
        }
        std::fs::write(&path, &current).unwrap();
        println!("snapshot updated: {}", path.display());
        return;
    }

    let expected = std::fs::read(&path).unwrap_or_else(|e| {
        panic!(
            "missing golden snapshot {} ({e}). Regenerate with UPDATE_SNAPSHOT=1 cargo test -p generator --test golden",
            path.display()
        )
    });

    assert!(expected.len() >= 8, "{name}: golden file is truncated");
    if expected.len() != current.len() {
        panic!(
            "{name}: size mismatch: expected {} bytes (w={}, h={}), got {} (w={w}, h={h})",
            expected.len(),
            u32::from_le_bytes(expected[0..4].try_into().unwrap()),
            u32::from_le_bytes(expected[4..8].try_into().unwrap()),
            current.len(),
        );
    }

    // The (w, h) header must match exactly.
    assert_eq!(&expected[..8], &current[..8], "{name}: header (w, h) differs");

    // GPU area-AA is not bit-deterministic run-to-run (~±1-2/255 on a handful
    // of edge pixels). Compare channels with a small tolerance; any structural
    // change (wrong transform, lost glyph, shifted layout) produces deltas far
    // beyond this and fails.
    const TOLERANCE: i32 = 8;
    let mut max_delta = 0i32;
    let mut over = 0usize;
    let mut first_over = None;
    for (i, (a, b)) in expected[8..].iter().zip(&current[8..]).enumerate() {
        let d = (*a as i32 - *b as i32).abs();
        max_delta = max_delta.max(d);
        if d > TOLERANCE {
            over += 1;
            first_over.get_or_insert(i);
        }
    }
    if over > 0 {
        // Report as pixel coordinates; the offset is relative to the pixel data.
        let at = first_over.map(|i| {
            let px = i / 4;
            (px as u32 % w, px as u32 / w, i % 4)
        });
        panic!(
            "{name}: {over} bytes exceed tolerance {TOLERANCE} (max delta {max_delta}, first at (x, y, channel) {at:?})"
        );
    }
}

#[test]
fn golden_kitchen_sink() {
    snapshot("kitchen_sink", &request_kitchen_sink().encode_to_vec());
}

#[test]
fn golden_forwarded() {
    snapshot("forwarded", &request_forwarded().encode_to_vec());
}