// Copyright 2026 The Quotehuna Authors
// SPDX-License-Identifier: Apache-2.0

use crate::config::Config;
use super::batching::{recv_batch, BatchControl, Stage};
use super::metrics::{record_batch, record_stage};
use crate::primitives::{Renderer, Viewport};
use crate::renderer::{FailedJob, JobAck, RenderedJob, SceneOutput, SceneTask};
use crate::pipeline::error::{error_result, FailureKind, RenderError};
use crate::templater::Templater;
use crate::{compressor, proto};
use crossbeam_channel::{Receiver, Sender};
use prost::bytes::{Bytes, BytesMut};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;
use steel::compiler::program::Executable;
use steel::rerrs::ErrorKind as SteelErrorKind;
use steel::SteelErr;
use tracing::error;
use vello::Scene;
use webpx::{Encoder, Preset, Unstoppable};

pub struct QueuedJob {
    pub payload: Bytes,
    pub job_start: Instant,
    pub ack: Option<JobAck>,
}

/// A stable hash of the request id, used to seed the spoiler noise. FNV-1a
/// is used instead of the standard library hasher so the pattern of a quote
/// does not change when the toolchain does.
pub fn seed_for_request(req_id: &str) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in req_id.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

pub struct EncodedJob {
    pub payload: Bytes,
    pub job_start: Instant,
    pub ack: Option<JobAck>,
    pub dead_letter: bool,
}

struct ProcessFailure {
    req_id: String,
    job_start: Instant,
    error: RenderError,
    ack: Option<JobAck>,
}

/// Encodes pixels as lossless WebP, wraps them in a `ResultImage` and
/// compresses the result. `pb_buf` and `scratch` are caller-owned so they can
/// be reused across jobs; `scratch` only grows, which avoids zero-filling the
/// worst-case bound on every job.
pub fn encode_and_compress(
    w: u32,
    h: u32,
    pixels: &[u8],
    req_id: String,
    pb_buf: &mut BytesMut,
    scratch: &mut BytesMut,
) -> Result<Bytes, Box<dyn std::error::Error>> {
    use prost::Message;

    let t = Instant::now();
    let webp_data = Encoder::new_rgba(pixels, w, h)
        .preset(Preset::Text)
        .lossless(true)
        .method(0)
        .encode(Unstoppable)?;
    record_stage("gen_webp", t);

    let result_img = proto::quote::ResultImage {
        req_id,
        outcome: Some(proto::quote::result_image::Outcome::Image(webp_data)),
    };

    pb_buf.clear();
    pb_buf.reserve(result_img.encoded_len());
    let t = Instant::now();
    result_img.encode(pb_buf)?;
    record_stage("gen_pb", t);

    let t = Instant::now();
    let cap = compressor::max_compressed_size(pb_buf.len());
    if scratch.len() < cap {
        scratch.resize(cap, 0);
    }
    let n = compressor::compress(pb_buf, 4, scratch.as_mut())?;
    let payload = Bytes::copy_from_slice(&scratch[..n]);
    record_stage("gen_compress", t);

    Ok(payload)
}

pub struct SceneStage {
    cfg: Arc<Config>,
    templater: Templater,
    themes: HashMap<String, Executable>,
    renderer: Renderer,
    decompressed: BytesMut,
    scene: Option<Scene>,
    scene_recycle: Option<Receiver<Scene>>,
}

impl SceneStage {
    pub fn new(
        cfg: Arc<Config>,
        scene_recycle: Option<Receiver<Scene>>,
    ) -> Result<Self, SteelErr> {
        let mut templater = Templater::new();
        let themes = read_and_compile_templates(&cfg.templates_dir, &mut templater)?;
        Ok(Self {
            cfg,
            templater,
            themes,
            renderer: Renderer::new(),
            decompressed: BytesMut::new(),
            scene: Some(Scene::new()),
            scene_recycle,
        })
    }

    pub fn run(
        mut self,
        job_rx: Receiver<QueuedJob>,
        scene_tx: Sender<SceneOutput>,
        batches: Arc<BatchControl>,
    ) {
        while let Some(batch) = recv_batch(&job_rx, batches.factor(Stage::Scene)) {
            record_batch(Stage::Scene.name(), batch.len());
            for job in batch {
                let output = match self.process_one(job) {
                    Ok(task) => SceneOutput::Task(task),
                    Err(failure) => {
                        metrics::counter!("generator_failures_total").increment(1);
                        error!("Job {} failed: {}", failure.req_id, failure.error);
                        SceneOutput::Failed(FailedJob {
                            req_id: failure.req_id,
                            job_start: failure.job_start,
                            error: failure.error,
                            ack: failure.ack,
                        })
                    }
                };
                if scene_tx.send(output).is_err() {
                    error!("GPU stage is gone, stopping scene worker");
                    return;
                }
            }
        }
    }

    fn process_one(&mut self, job: QueuedJob) -> Result<SceneTask, ProcessFailure> {
        use prost::Message;
        let QueuedJob { payload, job_start, ack } = job;
        let req_id_hint = ack.as_ref().map(|source| source.req_id.clone()).unwrap_or_default();
        self.decompressed.clear();

        let t = Instant::now();
        if let Err(e) = compressor::decompress(payload.as_ref(), &mut self.decompressed) {
            return Err(ProcessFailure {
                req_id: req_id_hint,
                job_start,
                error: RenderError::internal(format!("decompress failed: {e}")),
                ack,
            });
        }
        record_stage("gen_decompress", t);

        let t = Instant::now();
        let mut req = match proto::quote::QuoteRequest::decode(&self.decompressed[..]) {
            Ok(req) => req,
            Err(e) => return Err(ProcessFailure {
                req_id: req_id_hint,
                job_start,
                error: RenderError::internal(format!("request decode failed: {e}")),
                ack,
            }),
        };
        record_stage("gen_decode", t);

        let req_id = std::mem::take(&mut req.req_id);
        let seed = seed_for_request(&req_id);
        let dpi = req.dpi.unwrap_or(self.cfg.dpi as u32) as f64;
        let theme = if req.theme.is_empty() { "light" } else { &req.theme };
        let executable = match self.themes.get(theme) {
            Some(executable) => executable,
            None => return Err(ProcessFailure {
                req_id,
                job_start,
                error: RenderError::user(format!("Unknown theme \"{theme}\"")),
                ack,
            }),
        };

        let t = Instant::now();
        let node_tree = match self.templater.render_template(executable, req) {
            Ok(node_tree) => node_tree,
            Err(e) => return Err(ProcessFailure {
                req_id,
                job_start,
                error: RenderError::internal(format!("template rendering failed: {e}")),
                ack,
            }),
        };
        record_stage("gen_template", t);

        let viewport = Viewport { width: 1.0, height: 1.0 };
        let t = Instant::now();
        let (width, height, root_id) = match self.renderer.compute_layout(&node_tree, viewport) {
            Ok(layout) => layout,
            Err(e) => return Err(ProcessFailure {
                req_id,
                job_start,
                error: RenderError::internal(format!("layout failed: {e}")),
                ack,
            }),
        };
        record_stage("gen_layout", t);

        let scale = dpi / 96.0;
        let scaled_width = (width * scale).ceil() as u32;
        let scaled_height = (height * scale).ceil() as u32;
        let mut scene = self.scene
            .take()
            .or_else(|| self.scene_recycle.as_ref().and_then(|r| r.try_recv().ok()))
            .unwrap_or_else(Scene::new);
        scene.reset();

        let t = Instant::now();
        self.renderer.render_scaled(&mut scene, &node_tree, root_id, scale, seed);
        record_stage("gen_scene", t);

        Ok(SceneTask {
            scene,
            width: scaled_width,
            height: scaled_height,
            req_id,
            job_start,
            ack,
        })
    }
}

pub struct EncodeStage {
    scratch: BytesMut,
    pb_buf: BytesMut,
}

impl EncodeStage {
    pub fn new() -> Self {
        Self { scratch: BytesMut::new(), pb_buf: BytesMut::new() }
    }

    pub fn run(
        mut self,
        render_rx: Receiver<RenderedJob>,
        publish_tx: Sender<EncodedJob>,
        recycle_tx: Sender<BytesMut>,
        batches: Arc<BatchControl>,
    ) {
        while let Some(batch) = recv_batch(&render_rx, batches.factor(Stage::Encode)) {
            record_batch(Stage::Encode.name(), batch.len());
            for job in batch {
                let RenderedJob { width: w, height: h, frame, req_id, job_start, ack, dead_letter } = job;
                let pixels = match frame {
                    Ok(pixels) => pixels,
                    Err(e) => {
                        metrics::counter!("generator_failures_total").increment(1);
                        error!("Render failed for {}: {}", req_id, e);
                        if let Err(err) = self.publish_error(req_id, &e, job_start, ack, dead_letter, &publish_tx) {
                            error!("{}", err);
                            return;
                        }
                        continue;
                    }
                };
                match encode_and_compress(w, h, &pixels, req_id.clone(), &mut self.pb_buf, &mut self.scratch) {
                    Ok(payload) => {
                        if let Err(e) = publish_tx.send(EncodedJob { payload, job_start, ack, dead_letter }) {
                            error!("Publish channel closed, stopping encode worker: {}", e);
                            return;
                        }
                    }
                    Err(e) => {
                        metrics::counter!("generator_failures_total").increment(1);
                        error!("Job failed: {}", e);
                        let error = RenderError::internal(format!("encoding failed: {e}"));
                        if let Err(err) = self.publish_error(req_id, &error, job_start, ack, true, &publish_tx) {
                            error!("{}", err);
                            return;
                        }
                    }
                }
                let _ = recycle_tx.try_send(pixels);
            }
        }
    }

    /// Publishes an error result for a failed job, so the caller gets an
    /// answer instead of waiting for a timeout.
    fn publish_error(
        &mut self,
        req_id: String,
        error: &RenderError,
        job_start: Instant,
        ack: Option<JobAck>,
        dead_letter: bool,
        publish_tx: &Sender<EncodedJob>,
    ) -> Result<(), String> {
        metrics::counter!("generator_error_results_total").increment(1);
        if error.kind == FailureKind::User {
            metrics::counter!("generator_user_errors_total").increment(1);
        }
        let result = error_result(req_id, error);
        use prost::Message;
        self.pb_buf.clear();
        self.pb_buf.reserve(result.encoded_len());
        if let Err(e) = result.encode(&mut self.pb_buf) {
            return Err(format!("Failed to encode error result: {e}"));
        }
        let cap = compressor::max_compressed_size(self.pb_buf.len());
        if self.scratch.len() < cap {
            self.scratch.resize(cap, 0);
        }
        let n = compressor::compress(&self.pb_buf, 4, self.scratch.as_mut())
            .map_err(|e| format!("Failed to compress error result: {e}"))?;
        let payload = Bytes::copy_from_slice(&self.scratch[..n]);
        publish_tx
            .send(EncodedJob { payload, job_start, ack, dead_letter })
            .map_err(|e| format!("Publish channel closed: {e}"))
    }
}

pub fn read_and_compile_templates(dir: &str, templater: &mut Templater) -> Result<HashMap<String, Executable>, SteelErr> {
    let mut map = HashMap::new();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Ok(map);
    };

    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        if path.extension().is_none_or(|ext| ext != "scm") {
            continue;
        }
        let name = path.file_stem()
            .unwrap()
            .to_string_lossy()
            .to_string();
        let content = std::fs::read_to_string(&path).unwrap_or_default();
        match templater.compile(content) {
            Ok(exec) => {
                map.insert(name, exec);
            },
            Err(e) => {
                return Err(SteelErr::new(
                    SteelErrorKind::Parse,
                    format!("Failed to compile template {}: {}", name, e)
                ));
            }
        }
    }

    Ok(map)
}

#[cfg(test)]
mod tests {
    use std::time::Duration;
    use super::*;
    use prost::Message;

    #[test]
    fn encode_and_compress_round_trip() {
        let (w, h) = (16u32, 12u32);
        let mut pixels = Vec::with_capacity((w * h * 4) as usize);
        for y in 0..h {
            for x in 0..w {
                let v = ((x * 7 + y * 11) % 256) as u8;
                pixels.extend_from_slice(&[v, v.wrapping_add(3), 255 - v, 255]);
            }
        }

        let mut pb_buf = BytesMut::new();
        let mut scratch = BytesMut::new();
        let req_id = "req-4242";
        let out = encode_and_compress(w, h, &pixels, req_id.to_owned(), &mut pb_buf, &mut scratch)
            .expect("encode_and_compress failed");

        let mut decompressed = BytesMut::new();
        compressor::decompress(&out, &mut decompressed).expect("decompress failed");

        let result = proto::quote::ResultImage::decode(&mut decompressed)
            .expect("decode ResultImage failed");
        assert_eq!(result.req_id, req_id);
        let image = match result.outcome {
            Some(proto::quote::result_image::Outcome::Image(image)) => image,
            other => panic!("expected image outcome, got {other:?}"),
        };
        assert!(!image.is_empty());

        let expected = Encoder::new_rgba(pixels.as_slice(), w, h)
            .preset(Preset::Text)
            .lossless(true)
            .method(0)
            .encode(Unstoppable)
            .expect("reference webp encode failed");
        assert_eq!(image, expected);
    }

    #[test]
    fn encode_and_compress_reuses_dirty_buffer() {
        let (w, h) = (8u32, 8u32);
        let pixels = vec![0xA5u8; (w * h * 4) as usize];

        let mut pb_buf = BytesMut::new();
        let mut scratch = BytesMut::new();
        let first =
            encode_and_compress(w, h, &pixels, "req-1".to_owned(), &mut pb_buf, &mut scratch)
                .unwrap();
        let first_scratch_len = scratch.len();
        assert!(first_scratch_len >= first.len());

        let smaller_pixels = vec![0x11u8; 4 * 4 * 4];
        let dirty =
            encode_and_compress(4, 4, &smaller_pixels, "req-3".to_owned(), &mut pb_buf, &mut scratch)
                .unwrap();
        let mut fresh_scratch = BytesMut::new();
        let fresh = encode_and_compress(
            4,
            4,
            &smaller_pixels,
            "req-3".to_owned(),
            &mut pb_buf,
            &mut fresh_scratch,
        )
        .unwrap();
        assert_eq!(dirty, fresh);
        assert_eq!(scratch.len(), first_scratch_len);

        let mut decompressed = BytesMut::new();
        compressor::decompress(&dirty, &mut decompressed).unwrap();
        let result = proto::quote::ResultImage::decode(&decompressed[..]).unwrap();
        assert_eq!(result.req_id, "req-3");
        assert!(matches!(
            result.outcome,
            Some(proto::quote::result_image::Outcome::Image(_))
        ));
    }

    #[test]
    fn encode_stage_publishes_an_error_result_for_a_failed_job() {
        let (render_tx, render_rx) = crossbeam_channel::unbounded::<RenderedJob>();
        let (publish_tx, publish_rx) = crossbeam_channel::unbounded::<EncodedJob>();
        let (recycle_tx, _recycle_rx) = crossbeam_channel::unbounded::<BytesMut>();
        let batches = Arc::new(BatchControl::new(8, 1));

        render_tx
            .send(RenderedJob {
                width: 0,
                height: 0,
                frame: Err(RenderError::user("Unknown theme \"neon\"")),
                req_id: "req-err-1".to_owned(),
                job_start: Instant::now(),
                ack: None,
                dead_letter: false,
            })
            .unwrap();
        drop(render_tx);

        let stage = EncodeStage::new();
        std::thread::spawn(move || stage.run(render_rx, publish_tx, recycle_tx, batches));

        let encoded = publish_rx.recv_timeout(Duration::from_secs(5)).expect("no error result");
        let mut decompressed = BytesMut::new();
        compressor::decompress(encoded.payload.as_ref(), &mut decompressed).unwrap();
        let result = proto::quote::ResultImage::decode(&decompressed[..]).unwrap();

        assert_eq!(result.req_id, "req-err-1");
        match result.outcome {
            Some(proto::quote::result_image::Outcome::Error(msg)) => {
                assert_eq!(msg, "Unknown theme \"neon\"");
            }
            other => panic!("expected error outcome, got {other:?}"),
        }
    }

    #[test]
    fn internal_errors_do_not_leak_details_to_the_caller() {
        let (render_tx, render_rx) = crossbeam_channel::unbounded::<RenderedJob>();
        let (publish_tx, publish_rx) = crossbeam_channel::unbounded::<EncodedJob>();
        let (recycle_tx, _recycle_rx) = crossbeam_channel::unbounded::<BytesMut>();
        let batches = Arc::new(BatchControl::new(8, 1));

        render_tx
            .send(RenderedJob {
                width: 0,
                height: 0,
                frame: Err(RenderError::internal("device lost: secret detail")),
                req_id: "req-err-2".to_owned(),
                job_start: Instant::now(),
                ack: None,
                dead_letter: false,
            })
            .unwrap();
        drop(render_tx);

        let stage = EncodeStage::new();
        std::thread::spawn(move || stage.run(render_rx, publish_tx, recycle_tx, batches));

        let encoded = publish_rx.recv_timeout(Duration::from_secs(5)).expect("no error result");
        let mut decompressed = BytesMut::new();
        compressor::decompress(encoded.payload.as_ref(), &mut decompressed).unwrap();
        let result = proto::quote::ResultImage::decode(&decompressed[..]).unwrap();

        match result.outcome {
            Some(proto::quote::result_image::Outcome::Error(msg)) => {
                assert!(!msg.contains("secret detail"), "leaked: {msg}");
                assert_eq!(msg, "internal error while rendering the quote");
            }
            other => panic!("expected error outcome, got {other:?}"),
        }
    }
}