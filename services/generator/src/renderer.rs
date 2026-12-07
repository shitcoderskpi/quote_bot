// Copyright 2026 The Quotehuna Authors
// SPDX-License-Identifier: Apache-2.0

use crate::pipeline::batching::{recv_batch, BatchControl, Stage};
use crate::pipeline::error::RenderError;
use crate::pipeline::metrics::{record_batch, record_stage};
use crossbeam_channel::{bounded, unbounded, Receiver, Sender};
use std::collections::VecDeque;
use std::sync::Arc;
use std::time::Instant;
use prost::bytes::{Bytes, BytesMut};
use smallvec::SmallVec;
use vello::wgpu::{self, Backends};
use vello::{AaConfig, AaSupport, RenderParams, Renderer, RendererOptions, Scene};

const READBACK_POOL_MAX: usize = 4;
const PIXEL_POOL_MAX: usize = 16;

const MAX_IN_FLIGHT: usize = 4;

type MapResult = Result<(), wgpu::BufferAsyncError>;

pub struct JobAck {
    pub payload: Bytes,
    pub req_id: String,
    pub acker: async_nats::jetstream::message::Acker,
}

pub struct SceneTask {
    pub scene: Scene,
    pub width: u32,
    pub height: u32,
    pub req_id: String,
    pub job_start: Instant,
    pub ack: Option<JobAck>,
}

impl SceneTask {
    pub fn new(scene: Scene, width: u32, height: u32) -> Self {
        Self { scene, width, height, req_id: String::new(), job_start: Instant::now(), ack: None }
    }
}

pub struct RenderedJob {
    pub width: u32,
    pub height: u32,
    pub frame: Result<BytesMut, RenderError>,
    pub req_id: String,
    pub job_start: Instant,
    pub ack: Option<JobAck>,
    pub dead_letter: bool,
}

pub enum SceneOutput {
    Task(SceneTask),
    Failed(FailedJob),
}

pub struct FailedJob {
    pub req_id: String,
    pub job_start: Instant,
    pub error: RenderError,
    pub ack: Option<JobAck>,
}

struct Target {
    width: u32,
    height: u32,
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    buffer: wgpu::Buffer,
}

struct InFlight {
    target: Target,
    width: u32,
    height: u32,
    padded: u32,
    pixels: BytesMut,
    map_rx: Receiver<MapResult>,
    submission: wgpu::SubmissionIndex,
}

struct GpuContext {
    device: wgpu::Device,
    queue: wgpu::Queue,
    renderer: Renderer,
    targets: Vec<Target>,
}

pub struct RenderContext {
    tx: Sender<SceneOutput>,
    out_rx: Receiver<RenderedJob>,
}

impl RenderContext {
    pub fn new() -> Result<Self, Box<dyn std::error::Error>> {
        Self::new_configured(0, false, None, None, None, None, Arc::new(BatchControl::default()))
    }

    pub fn new_with_pixel_recycle(
        recycle_rx: Receiver<BytesMut>,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        Self::new_configured(
            0,
            false,
            None,
            None,
            Some(recycle_rx),
            None,
            Arc::new(BatchControl::default()),
        )
    }

    /// Submits a task on the internal channel. Fails when external stage
    /// channels are wired.
    pub fn send_render_task(
        &self,
        task: SceneTask,
    ) -> Result<(), crossbeam_channel::SendError<SceneOutput>> {
        self.tx.send(SceneOutput::Task(task))
    }

    pub fn output_receiver(&self) -> Receiver<RenderedJob> {
        self.out_rx.clone()
    }

    pub fn new_configured(
        gpu_workers: usize,
        allow_virtual_gpu: bool,
        scene_rx: Option<Receiver<SceneOutput>>,
        out_tx: Option<Sender<RenderedJob>>,
        pixel_recycle: Option<Receiver<BytesMut>>,
        scene_recycle: Option<Sender<Scene>>,
        batches: Arc<BatchControl>,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        let (tx, rx) = unbounded::<SceneOutput>();
        let (out_tx_internal, out_rx) = unbounded::<RenderedJob>();
        let task_rx = scene_rx.unwrap_or(rx);
        let out = out_tx.unwrap_or(out_tx_internal);

        let mut adapters = pollster::block_on(wgpu::Instance::default().enumerate_adapters(Backends::PRIMARY));
        if !allow_virtual_gpu && adapters.iter().any(|a| a.get_info().device_type != wgpu::DeviceType::Cpu) {
            adapters.retain(|a| a.get_info().device_type != wgpu::DeviceType::Cpu);
        }
        if adapters.is_empty() {
            return Err("no GPU adapter available".into());
        }
        let workers = if gpu_workers == 0 { adapters.len() } else { gpu_workers };

        for i in 0..workers {
            let ctx = GpuContext::new(&adapters[i % adapters.len()])?;
            let rx = task_rx.clone();
            let out = out.clone();
            let pixel_recycle = pixel_recycle.clone();
            let scene_recycle = scene_recycle.clone();
            let batches = batches.clone();
            std::thread::Builder::new()
                .name(format!("gpu-worker-{i}"))
                .spawn(move || Self::worker(ctx, rx, out, pixel_recycle, scene_recycle, batches))?;
        }

        Ok(Self { tx, out_rx })
    }

    fn worker(
        mut ctx: GpuContext,
        rx: Receiver<SceneOutput>,
        out: Sender<RenderedJob>,
        pixel_recycle: Option<Receiver<BytesMut>>,
        scene_recycle: Option<Sender<Scene>>,
        batches: Arc<BatchControl>,
    ) {
        let mut pixel_pool: SmallVec<[BytesMut; PIXEL_POOL_MAX]> = SmallVec::new();
        while let Some(batch) = recv_batch(&rx, batches.factor(Stage::Gpu)) {
            record_batch(Stage::Gpu.name(), batch.len());
            let mut tasks: VecDeque<SceneOutput> = batch.into();
            let mut in_flight: VecDeque<PendingFrame> = VecDeque::new();
            loop {
                while in_flight.len() < MAX_IN_FLIGHT {
                    let Some(output) = tasks.pop_front() else { break };
                    let task = match output {
                        SceneOutput::Task(task) => task,
                        SceneOutput::Failed(failed) => {
                            let job = RenderedJob {
                                width: 0,
                                height: 0,
                                frame: Err(failed.error),
                                req_id: failed.req_id,
                                job_start: failed.job_start,
                                ack: failed.ack,
                                dead_letter: true,
                            };
                            if out.send(job).is_err() {
                                return;
                            }
                            continue;
                        }
                    };
                    let SceneTask { scene, width, height, req_id, job_start, ack } = task;
                    if let Some(recycle) = &pixel_recycle {
                        while let Ok(buf) = recycle.try_recv() {
                            pixel_pool.push(buf);
                        }
                        pixel_pool.truncate(PIXEL_POOL_MAX);
                    }
                    let pixels =
                        take_buffer(&mut pixel_pool, (width * 4) as usize * height as usize);

                    let submitted = Instant::now();
                    let outcome = ctx.submit(&scene, width, height, pixels);
                    if let Some(scenes) = &scene_recycle {
                        let _ = scenes.try_send(scene);
                    }
                    match outcome {
                        Ok(flight) => {
                            in_flight.push_back(PendingFrame {
                                flight,
                                width,
                                height,
                                req_id,
                                job_start,
                                ack,
                                submitted,
                            });
                        }
                        Err(e) => {
                            record_stage("gen_gpu", submitted);
                            let job = RenderedJob {
                                width,
                                height,
                                frame: Err(e),
                                req_id,
                                job_start,
                                ack,
                                dead_letter: true,
                            };
                            if out.send(job).is_err() {
                                return;
                            }
                        }
                    }
                }

                let Some(pending) = in_flight.pop_front() else {
                    break;
                };
                let PendingFrame { flight, width, height, req_id, job_start, ack, submitted } = pending;
                let frame = ctx.complete(flight);
                record_stage("gen_gpu", submitted);
                if out.send(RenderedJob { width, height, frame, req_id, job_start, ack, dead_letter: false }).is_err()
                {
                    return;
                }
            }
        }
    }
}

struct PendingFrame {
    flight: InFlight,
    width: u32,
    height: u32,
    req_id: String,
    job_start: Instant,
    ack: Option<JobAck>,
    submitted: Instant,
}

fn take_buffer(pool: &mut SmallVec<[BytesMut; PIXEL_POOL_MAX]>, needed: usize) -> BytesMut {
    match pool.iter().position(|b| b.capacity() >= needed) {
        Some(i) => {
            let mut buf = pool.swap_remove(i);
            buf.clear();
            buf
        }
        None => BytesMut::with_capacity(needed),
    }
}

impl GpuContext {
    fn new(adapter: &wgpu::Adapter) -> Result<Self, Box<dyn std::error::Error>> {
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("generator"),
            required_features: wgpu::Features::empty(),
            required_limits: wgpu::Limits::default(),
            ..Default::default()
        }))?;

        let renderer = Renderer::new(
            &device,
            RendererOptions {
                use_cpu: false,
                antialiasing_support: AaSupport::area_only(),
                num_init_threads: None,
                pipeline_cache: None,
            },
        )?;

        Ok(Self {
            device,
            queue,
            renderer,
            targets: Vec::with_capacity(READBACK_POOL_MAX),
        })
    }

    fn take_target(&mut self, width: u32, height: u32, padded: u32) -> Target {
        if let Some(i) = self.targets.iter().position(|t| t.width == width && t.height == height) {
            return self.targets.swap_remove(i);
        }
        let texture = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("render_target"),
            size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("readback"),
            size: padded as u64 * height as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        Target { width, height, texture, view, buffer }
    }

    /// Validates the frame, renders the scene into a pooled texture and
    /// submits the readback copy. Returns immediately - the GPU may still be
    /// working when it does - so the caller can keep more frames in flight
    /// and overlap rendering with readback.
    fn submit(
        &mut self,
        scene: &Scene,
        width: u32,
        height: u32,
        pixels: BytesMut,
    ) -> Result<InFlight, RenderError> {
        let limits = self.device.limits();
        let max_dim = limits.max_texture_dimension_2d;
        if width == 0 || height == 0 || width > max_dim || height > max_dim {
            return Err(RenderError::user(format!(
                "The quote is too large to render ({width}x{height} at the requested DPI); try a lower DPI"
            )));
        }
        let padded = (width * 4 + 255) & !255;
        if padded as u64 * height as u64 > limits.max_buffer_size {
            return Err(RenderError::user(format!(
                "The quote is too large to render ({width}x{height} at the requested DPI); try a lower DPI"
            )));
        }

        let target = self.take_target(width, height, padded);

        let params = RenderParams {
            base_color: vello::peniko::Color::TRANSPARENT,
            width,
            height,
            antialiasing_method: AaConfig::Area,
        };
        self.renderer
            .render_to_texture(&self.device, &self.queue, scene, &target.view, &params)
            .map_err(|e| RenderError::internal(format!("Failed to render scene to a texture: {e}")))?;

        let mut encoder = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: &target.texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &target.buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded),
                    rows_per_image: Some(height),
                },
            },
            wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
        );
        let submission = self.queue.submit(std::iter::once(encoder.finish()));

        let (map_tx, map_rx) = bounded::<MapResult>(1);
        let slice = target.buffer.slice(..);
        slice.map_async(wgpu::MapMode::Read, move |r| {
            let _ = map_tx.send(r);
        });

        Ok(InFlight { target, width, height, padded, pixels, map_rx, submission })
    }

    /// Waits for a submitted frame and copies its pixels out. The poll is
    /// scoped to the frame's own submission index, so later frames in
    /// flight (or other workers on the same adapter) never delay it.
    fn complete(&mut self, flight: InFlight) -> Result<BytesMut, RenderError> {
        let InFlight { target, width, height, padded, mut pixels, map_rx, submission } = flight;
        self.device
            .poll(wgpu::PollType::Wait { submission_index: Some(submission), timeout: None })
            .map_err(|e| RenderError::internal(format!("Failed to poll on render task: {e}")))?;
        map_rx
            .recv()
            .map_err(|_| RenderError::internal("GPU map_async callback was not invoked"))?
            .map_err(|e| RenderError::internal(format!("GPU buffer map failed: {e}")))?;

        let row = (width * 4) as usize;
        let needed = row * height as usize;
        pixels.clear();
        pixels.reserve(needed);
        {
            let slice = target.buffer.slice(..);
            let mapped = slice
                .get_mapped_range()
                .map_err(|_| RenderError::internal("get_mapped_range failed"))?;
            let data: &[u8] = &mapped;
            if padded as usize == row {
                pixels.extend_from_slice(&data[..needed]);
            } else {
                for r in data.chunks_exact(padded as usize).take(height as usize) {
                    pixels.extend_from_slice(&r[..row]);
                }
            }
        }
        target.buffer.unmap();

        if self.targets.len() >= READBACK_POOL_MAX {
            self.targets.remove(0);
        }
        self.targets.push(target);

        Ok(pixels)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn render(ctx: &RenderContext, scene: Scene, w: u32, h: u32) -> Result<BytesMut, RenderError> {
        ctx.send_render_task(SceneTask::new(scene, w, h)).expect("GPU stage is gone");
        match ctx.output_receiver().recv() {
            Ok(job) => job.frame,
            Err(e) => panic!("GPU worker died before responding: {e}"),
        }
    }

    #[test]
    fn render_context_creation() {
        let ctx = RenderContext::new();
        assert!(ctx.is_ok(), "Failed to create RenderContext: {:?}", ctx.err());
    }

    #[test]
    fn render_scene_returns_correct_dimensions() {
        let ctx = RenderContext::new().expect("No GPU available");
        let scene = Scene::new();
        for &(sw, sh) in &[(1, 1), (10, 10), (64, 64), (100, 200), (300, 150)] {
            let pixels = render(&ctx, scene.clone(), sw, sh).unwrap();
            assert_eq!(pixels.len(), (sw * sh * 4) as usize);
        }
    }

    #[test]
    fn render_filled_rect_has_nonzero_pixels() {
        use vello::kurbo::{Affine, Rect};
        use vello::peniko::{Brush, Fill};

        let ctx = RenderContext::new().expect("No GPU available");
        let mut scene = Scene::new();
        scene.fill(
            Fill::NonZero,
            Affine::IDENTITY,
            &Brush::Solid(vello::peniko::Color::from_rgb8(255, 0, 0)),
            None,
            &Rect::new(0.0, 0.0, 10.0, 10.0),
        );
        let pixels = render(&ctx, scene, 10, 10).unwrap();
        assert!(pixels.iter().any(|&p| p != 0));
    }

    #[test]
    fn render_transparent_scene_is_empty() {
        let ctx = RenderContext::new().expect("No GPU available");
        let pixels = render(&ctx, Scene::new(), 4, 4).unwrap();
        assert!(pixels.iter().all(|&p| p == 0));
    }

    #[test]
    fn invalid_sizes_get_an_error_result() {
        let ctx = RenderContext::new().expect("No GPU available");
        let out = ctx.output_receiver();
        for &(w, h) in &[(0, 10), (10, 0), (1 << 20, 10)] {
            ctx.send_render_task(SceneTask::new(Scene::new(), w, h)).unwrap();
            assert!(out.recv().unwrap().frame.is_err());
        }
    }

    #[test]
    fn pooled_targets_and_pixel_buffers_are_reused_cleanly() {
        use vello::kurbo::{Affine, Rect};
        use vello::peniko::{Brush, Fill};

        let (rtx, rrx) = bounded::<BytesMut>(4);
        let ctx = RenderContext::new_with_pixel_recycle(rrx).expect("No GPU available");
        let mut filled = Scene::new();
        filled.fill(
            Fill::NonZero,
            Affine::IDENTITY,
            &Brush::Solid(vello::peniko::Color::from_rgb8(255, 0, 0)),
            None,
            &Rect::new(0.0, 0.0, 8.0, 8.0),
        );
        let first = render(&ctx, filled, 8, 8).unwrap();
        rtx.send(first).unwrap();
        let second = render(&ctx, Scene::new(), 8, 8).unwrap();
        assert!(second.iter().all(|&p| p == 0), "stale pixels leaked through reuse");
    }

    #[test]
    fn scene_recycle_returns_consumed_scenes() {
        let (stx, srx) = unbounded::<Scene>();
        let ctx = RenderContext::new_configured(
            0,
            false,
            None,
            None,
            None,
            Some(stx),
            Arc::new(BatchControl::default()),
        )
        .expect("No GPU available");
        let _ = render(&ctx, Scene::new(), 8, 8).unwrap();
        assert!(srx.recv_timeout(std::time::Duration::from_secs(5)).is_ok());
    }
}