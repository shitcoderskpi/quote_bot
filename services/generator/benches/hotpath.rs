// Copyright 2026 The Quotehuna Authors
// SPDX-License-Identifier: Apache-2.0

use criterion::{criterion_group, criterion_main, Criterion};
use quote_generator::compressor;
use quote_generator::primitives::{Renderer, Viewport};
use quote_generator::proto::quote::{
    result_image::Outcome, Author, Entity, QuoteMessage, QuoteRequest, ResultImage,
};
use quote_generator::templater::Templater;
use prost::Message;
use webpx::{Encoder, Preset, Unstoppable};

fn template_src() -> String {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("templates/light.scm");
    std::fs::read_to_string(path).expect("failed to read light.scm template")
}

fn author(username: &str, color_index: i32, sender_index: u32) -> Author {
    Author {
        sender_index,
        color_index,
        username: username.to_owned(),
        user_status: Some("member".to_owned()),
        user_role: None,
        ..Default::default()
    }
}

fn msg(username: &str, color_index: i32, sender_index: u32, content: &str, entities: Vec<Entity>) -> QuoteMessage {
    QuoteMessage {
        author: Some(author(username, color_index, sender_index)),
        content: content.to_owned(),
        entities,
        forward: None,
        reply: None,
    }
}

/// Mirrors the E2E harness "basic" case.
fn request_basic() -> QuoteRequest {
    QuoteRequest {
        req_id: "UUIDV7".to_owned(),
        theme: "light".to_owned(),
        dpi: Some(96),
        messages: vec![msg("Test User", 3, 0, "Hello, this is a test message!", vec![])],
    }
}

/// Mirrors the E2E harness "all_entities" case (spans, spoiler, code, links).
fn request_all_entities() -> QuoteRequest {
    let ents = [
        ("bold", 0, 1),
        ("italic", 2, 1),
        ("underline", 4, 1),
        ("strikethrough", 6, 1),
        ("code", 8, 4),
        ("pre", 13, 3),
        ("spoiler", 17, 7),
        ("text_link", 25, 4),
        ("mention", 31, 7),
    ];
    QuoteRequest {
        req_id: "UUIDV7".to_owned(),
        theme: "light".to_owned(),
        dpi: Some(96),
        messages: vec![msg(
            "All Entities",
            4,
            0,
            "b i u s code pre spoiler link mention",
            ents.iter()
                .map(|(t, o, l)| Entity { r#type: t.to_string(), offset: *o, length: *l, language: None })
                .collect(),
        )],
    }
}

/// Mirrors the E2E harness "multi_long" case (5 short + 1 long wrapping message).
fn request_multi_long() -> QuoteRequest {
    let mut messages: Vec<QuoteMessage> = (0..5)
        .map(|i| msg("Verbose User", 6, 0, &format!("Message number {i}"), vec![]))
        .collect();
    messages.push(msg(
        "Verbose User",
        6,
        0,
        "This is a much longer message to test word wrapping inside a group. \
         This is a much longer message to test word wrapping inside a group. \
         This is a much longer message to test word wrapping inside a group.",
        vec![],
    ));
    QuoteRequest { req_id: "UUIDV7".to_owned(), theme: "light".to_owned(), dpi: Some(96), messages }
}

struct BenchTemplater {
    templater: Templater,
    executable: steel::compiler::program::Executable,
}

impl BenchTemplater {
    fn new() -> Self {
        let mut templater = Templater::new();
        let executable = templater.compile(template_src()).expect("compile light.scm");
        Self { templater, executable }
    }

    fn render(&mut self, req: QuoteRequest) -> quote_generator::primitives::node::Node {
        self.templater.render_template(&self.executable, req).expect("render template")
    }
}

fn bench_decode_and_template(c: &mut Criterion) {
    let mut bt = BenchTemplater::new();
    for (name, req) in [("basic", request_basic()), ("all_entities", request_all_entities()), ("multi_long", request_multi_long())] {
        let raw = req.encode_to_vec();
        let mut group = c.benchmark_group("decode_and_template");
        group.throughput(criterion::Throughput::Bytes(raw.len() as u64));
        group.bench_function(name, |b| {
            b.iter(|| {
                let req = QuoteRequest::decode(raw.as_slice()).unwrap();
                bt.render(req)
            })
        });
        group.finish();
    }
}

fn bench_layout_and_render(c: &mut Criterion) {
    let mut bt = BenchTemplater::new();
    let mut renderer = Renderer::new();
    for (name, req) in [("basic", request_basic()), ("all_entities", request_all_entities()), ("multi_long", request_multi_long())] {
        let node = bt.render(req);
        let mut group = c.benchmark_group("layout_and_render");
        group.bench_function(name, |b| {
            b.iter(|| {
                let mut scene = vello::Scene::new();
                let (w, h, root) = renderer
                    .compute_layout(&node, Viewport { width: 1.0, height: 1.0 })
                    .unwrap();
                renderer.render(&mut scene, &node, root);
                (w, h)
            })
        });
        group.bench_function(format!("{name}/layout_only"), |b| {
            b.iter(|| {
                renderer
                    .compute_layout(&node, Viewport { width: 1.0, height: 1.0 })
                    .unwrap()
            })
        });
        group.bench_function(format!("{name}/render_only"), |b| {
            let (_, _, root) = renderer
                .compute_layout(&node, Viewport { width: 1.0, height: 1.0 })
                .unwrap();
            let scale = 1.5625_f64;
            b.iter(|| {
                let mut scene = vello::Scene::new();
                renderer.render_scaled(&mut scene, &node, root, scale, 0);
                scene
            })
        });
        group.finish();
    }
}

fn bench_encode_and_compress(c: &mut Criterion) {
    // Synthetic "rendered" pixel buffer with plausible structure (rows of noise).
    let (w, h) = (720u32, 400u32);
    let mut pixels = Vec::with_capacity((w * h * 4) as usize);
    let mut state = 0x243F6A8885A308D3u64;
    for y in 0..h {
        for x in 0..w {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            let v = (state >> 33) as u8;
            pixels.extend_from_slice(&[v, v.wrapping_add(x as u8), v.wrapping_add(y as u8), 255]);
        }
    }

    let mut flat = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            let v = if (x / 37 + y / 11) % 2 == 0 { 0xEF } else { 0xDD };
            flat.extend_from_slice(&[v, 0xFD, v, 255]);
        }
    }

    let webp = Encoder::new_rgba(pixels.as_slice(), w, h)
        .preset(Preset::Text)
        .lossless(true)
        .method(0)
        .encode(Unstoppable)
        .expect("webp encode");

    let result = ResultImage {
        req_id: "UUIDV7".to_owned(),
        outcome: Some(Outcome::Image(webp)),
    };

    let mut group = c.benchmark_group("encode_and_compress");
    group.bench_function("webp_lossless", |b| {
        b.iter(|| {
            Encoder::new_rgba(pixels.as_slice(), w, h)
                .preset(Preset::Text)
                .lossless(true)
                .method(0)
                .encode(Unstoppable)
                .unwrap()
        })
    });
    group.bench_function("webp_lossless_flat", |b| {
        b.iter(|| {
            Encoder::new_rgba(flat.as_slice(), w, h)
                .preset(Preset::Text)
                .lossless(true)
                .method(0)
                .encode(Unstoppable)
                .unwrap()
        })
    });
    group.bench_function("pb_and_zstd", |b| {
        b.iter(|| {
            let mut pb_buf = Vec::new();
            result.encode(&mut pb_buf).unwrap();
            let mut out = vec![0u8; compressor::max_compressed_size(pb_buf.len())];
            let n = compressor::compress(&pb_buf, 4, &mut out).unwrap();
            out.truncate(n);
            out
        })
    });
    group.finish();
}

/// GPU raster + readback roundtrip for a prebuilt scene. The scene is cloned
/// per iteration (µs-scale) since SceneTask consumes it; the measured cost is
/// dominated by render_to_texture, the copy to the readback buffer and the
/// row-unpad copy.
fn bench_gpu_roundtrip(c: &mut Criterion) {
    let ctx = quote_generator::renderer::RenderContext::new().expect("no GPU available for bench");

    let mut bt = BenchTemplater::new();
    let mut renderer = Renderer::new();
    let node = bt.render(request_all_entities());
    let (width, height, root_id) = renderer
        .compute_layout(&node, Viewport { width: 1.0, height: 1.0 })
        .unwrap();
    let scale = 1.5625_f64; // 150 dpi
    let mut scene = vello::Scene::new();
    renderer.render_scaled(&mut scene, &node, root_id, scale, 0);
    let w = (width * scale).ceil() as u32;
    let h = (height * scale).ceil() as u32;

    let mut group = c.benchmark_group("gpu_roundtrip");
    group.throughput(criterion::Throughput::Elements((w as u64) * (h as u64) * 4));
    group.bench_function("render_and_readback", |b| {
        b.iter(|| {
            let task = quote_generator::renderer::SceneTask::new(scene.clone(), w, h);
            ctx.send_render_task(task).unwrap();
            ctx.output_receiver().recv().unwrap().frame.unwrap()
        })
    });
    group.finish();
}

criterion_group!(benches, bench_decode_and_template, bench_layout_and_render, bench_encode_and_compress, bench_gpu_roundtrip);
criterion_main!(benches);
