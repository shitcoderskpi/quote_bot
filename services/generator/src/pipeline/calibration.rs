// Copyright 2026 The Quotehuna Authors
// SPDX-License-Identifier: Apache-2.0

//! Worker-count calibration and the drift monitor that invalidates it.
//!
//! Calibration measures the real scene -> GPU -> encode pipeline on a fixed
//! synthetic job mix, sweeps worker counts with coordinate descent and caches
//! the winner in an INI file keyed by a hardware fingerprint. It runs before
//! metrics and NATS are initialized, so no synthetic result can reach the
//! results stream.
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::Write as _;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use prost::bytes::{Bytes, BytesMut};
use steel::parser::ast::IteratorExtensions;
use tracing::{error, info, warn};
use vello::wgpu::{self, Backends};

use crate::config::Config;
use super::batching::BatchControl;
use super::metrics::{all_stage_stats, stage_name, window_means};
use crate::pipeline::{EncodeStage, EncodedJob, QueuedJob, SceneStage};
use crate::renderer::{RenderContext, RenderedJob, SceneOutput};
use crate::{compressor, proto};
use crate::small_string::SmallString;

/// A candidate must beat the incumbent by at least this factor. The effective
/// threshold is raised to the measured noise (see `improve_threshold`).
const IMPROVE_FACTOR: f64 = 1.05;
/// Upper bound on the noise-derived threshold, so a noisy baseline cannot
/// freeze the search entirely.
const IMPROVE_FACTOR_MAX: f64 = 1.15;
/// A smaller scene/encode config is accepted when it keeps at least this
/// fraction of the best throughput accepted so far (compared to the peak, not
/// the incumbent, so repeated small losses cannot accumulate).
const SHRINK_KEEP: f64 = 0.98;
const MAX_PASSES: u32 = 3;
/// Wall-clock budget for the whole calibration: baseline, sweep, drift check
/// and final confirmation.
const CALIBRATION_BUDGET: Duration = Duration::from_secs(45);
/// Repeated probes whose median is used for the baseline, the end-of-sweep
/// drift check and the final throughput.
const BASELINE_SAMPLES: usize = 3;
const CONFIRM_SAMPLES: usize = 3;
const PROBE_TIMEOUT: Duration = Duration::from_secs(15);
/// Job counts per probe. These are floors; they grow with the worker count so
/// every thread has warmed up and the window is long enough to be stable.
const WARMUP_JOBS: usize = 64;
const MEASURED_JOBS: usize = 400;
const WARMUP_PER_WORKER: usize = 4;
const MEASURED_PER_WORKER: usize = 16;
const MEASURED_JOBS_MAX: usize = 20_000;
/// Relative baseline change between sweep start and end above which the
/// result is discarded.
const DRIFT_TOLERANCE: f64 = 0.05;
const DRIFT_RATE_FRACTION: f64 = 0.85;
/// Per-stage slowdown ratios must diverge by more than this to count as a
/// shape change. Generous on purpose: window means jitter widely under real
/// load, and a false strike costs more than a late one.
const SHAPE_SPREAD: f64 = 2.0;
/// Stages faster than this are jitter-dominated and excluded from the shape
/// comparison.
const SHAPE_MEAN_FLOOR_NS: f64 = 100_000.0;
const MONITOR_TICK: Duration = Duration::from_secs(1);
const MONITOR_WINDOW_TICKS: usize = 30;
const WINDOW_SATURATED_SAMPLES: usize = 20;
const STRIKE_SUSTAINED: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, Copy, Hash, PartialEq, Eq)]
pub struct Workers {
    pub scene: usize,
    pub gpu: usize,
    pub encode: usize,
}

impl Workers {
    fn total(&self) -> usize {
        self.scene + self.gpu + self.encode
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Cache,
    Measured,
    Static,
}

#[derive(Debug, Clone)]
pub struct Resolution {
    pub workers: Workers,
    pub source: Source,
    pub expected_mps: Option<f64>,
    pub suspect: bool,
}

impl Resolution {
    fn fixed(workers: Workers) -> Self {
        Self { workers, source: Source::Static, expected_mps: None, suspect: false }
    }
}

/// Decides the worker counts for this run, in order of precedence:
///  1. empty `CALIBRATION_FILE`: calibration disabled, use the static defaults
///     from `SCENE_WORKERS` / `GPU_WORKERS` / `ENCODE_WORKERS`;
///  2. cache file with a matching fingerprint and a finished sweep: use it;
///  3. otherwise measure, persist and use the result. A cache whose sweep ran
///     out of time is the starting point of that measurement, so repeated
///     starts keep making progress on machines too big to converge in one go.
///
/// The environment knobs only supply fallback defaults; they never override a
/// calibration result.
pub fn resolve(cfg: &Arc<Config>) -> Resolution {
    let mut adapters = pollster::block_on(wgpu::Instance::default().enumerate_adapters(Backends::PRIMARY));
    if !cfg.allow_cpu && adapters.iter().any(|a| a.get_info().device_type != wgpu::DeviceType::Cpu) {
        adapters.retain(|a| a.get_info().device_type != wgpu::DeviceType::Cpu);
    }
    if adapters.is_empty() {
        error!("No GPU adapter found; worker counts default and startup will fail anyway");
    }
    let fixed = static_workers(cfg, adapters.len());

    let path = cfg.calibration_file.as_str();
    if path.is_empty() {
        info!(
            "CALIBRATION_FILE not set, calibration disabled (scene {} gpu {} encode {})",
            fixed.scene, fixed.gpu, fixed.encode
        );
        return Resolution::fixed(fixed);
    }

    let hardware = match Hardware::detect(&adapters) {
        Ok(h) => h,
        Err(e) => {
            warn!("Hardware detection failed ({}); calibration disabled", e);
            return Resolution::fixed(fixed);
        }
    };

    let mut warm_start = None;
    if let Some(cache) = load_matching_cache(path, &hardware) {
        if cache.converged {
            info!(
                "Loaded calibration from {}: scene {} gpu {} encode {} (expected {:.1} msg/s{})",
                path,
                cache.workers.scene,
                cache.workers.gpu,
                cache.workers.encode,
                cache.throughput_mps,
                if cache.suspect { ", marked suspect by a previous run" } else { "" },
            );
            return Resolution {
                workers: cache.workers,
                source: Source::Cache,
                expected_mps: Some(cache.throughput_mps),
                suspect: cache.suspect,
            };
        }
        info!(
            "Calibration in {} stopped early on its time budget; resuming from scene {} gpu {} encode {}",
            path, cache.workers.scene, cache.workers.gpu, cache.workers.encode
        );
        warm_start = Some(cache.workers);
    }

    run_calibration(&hardware, adapters.len(), cfg, path, warm_start).unwrap_or_else(|e| {
        warn!("Calibration failed ({}); serving with static defaults", e);
        Resolution::fixed(fixed)
    })
}

fn static_workers(cfg: &Config, adapters: usize) -> Workers {
    Workers {
        scene: cfg.scene_workers.unwrap_or(2),
        gpu: cfg.gpu_workers.unwrap_or_else(|| adapters.max(1)),
        encode: cfg.encode_workers.unwrap_or(3),
    }
}

fn load_matching_cache(path: &str, hardware: &Hardware) -> Option<CacheContents> {
    match read_cache(path) {
        Ok(cache) if fingerprint_matches(hardware, &cache) => Some(cache),
        Ok(_) => {
            info!("Calibration cache fingerprint changed, recalibrating");
            None
        }
        Err(e) => {
            info!("No usable calibration cache ({}), calibrating", e);
            None
        }
    }
}



pub struct Hardware {
    pub cpu_model: SmallString,
    /// Host-wide counts from sysfs and /proc/cpuinfo. Used for the fingerprint.
    pub cores_logical: usize,
    pub cores_physical: usize,
    /// CPUs this process may really use (cgroup quota and affinity), from
    /// `available_parallelism`. Used for sizing and part of the fingerprint.
    pub cpu_quota: usize,
    /// (adapter name, driver version) per GPU.
    pub gpus: Vec<(SmallString, SmallString)>,
}

impl Hardware {
    /// `(logical, physical)` cores this process can actually use.
    fn effective_cores(&self) -> (usize, usize) {
        effective_cores(self.cores_logical, self.cores_physical, self.cpu_quota)
    }
}

/// Scales the host topology down to the CPU quota, assuming SMT siblings are
/// spread evenly. A pod limited to 8 CPUs on a 256-thread / 128-core host
/// gets `(8, 4)`.
fn effective_cores(host_logical: usize, host_physical: usize, quota: usize) -> (usize, usize) {
    let host_logical = host_logical.max(1);
    let host_physical = host_physical.clamp(1, host_logical);
    let usable = quota.clamp(1, host_logical);
    let physical = if usable >= host_logical {
        host_physical
    } else {
        (host_physical * usable).div_ceil(host_logical)
    };
    (usable, physical.clamp(1, usable))
}

#[derive(Debug, Default, PartialEq)]
struct CpuInfo {
    model: Option<SmallString>,
    logical: usize,
    /// Distinct (package, core) pairs; `None` when the file has no topology.
    physical: Option<usize>,
}

/// Parses /proc/cpuinfo. x86 has `model name` and `physical id` / `core id`;
/// aarch64 has neither, only `CPU implementer` / `CPU part`, which become a
/// synthetic model string so the fingerprint is still stable.
fn parse_cpuinfo(raw: &str) -> CpuInfo {
    let mut info = CpuInfo::default();
    let (mut implementer, mut part) = (None, None);
    let mut cores: HashSet<(String, SmallString)> = HashSet::new();
    let mut package = String::new();
    for line in raw.lines() {
        let Some((key, val)) = line.split_once(':') else { continue };
        let val = val.trim();
        match key.trim() {
            "processor" => info.logical += 1,
            "model name" if info.model.is_none() => info.model = Some(val.into()),
            "CPU implementer" if implementer.is_none() => implementer = Some(val),
            "CPU part" if part.is_none() => part = Some(val),
            "physical id" => package = val.into(),
            "core id" => {
                cores.insert((package.clone(), val.into()));
            }
            _ => {}
        }
    }
    if info.model.is_none() {
        if let (Some(i), Some(p)) = (implementer, part) {
            info.model = Some(format!("{}-implementer-{i}-part-{p}", std::env::consts::ARCH).into());
        }
    }
    info.physical = (!cores.is_empty()).then_some(cores.len());
    info
}

/// Counts distinct SMT sibling sets, i.e. physical cores, from sysfs. Unlike
/// `core id` in /proc/cpuinfo this works on aarch64 and in VMs.
fn physical_cores_from_sysfs(root: &Path) -> Option<usize> {
    let mut sibling_sets = HashSet::new();
    for entry in fs::read_dir(root).ok()?.flatten() {
        let name = entry.file_name();
        let is_cpu = name
            .to_str()
            .and_then(|n| n.strip_prefix("cpu"))
            .is_some_and(|rest| !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit()));
        if !is_cpu {
            continue;
        }
        let topo = entry.path().join("topology");
        // `thread_siblings_list` is the long-standing name, `core_cpus_list` the newer one.
        let siblings = ["thread_siblings_list", "core_cpus_list"]
            .iter()
            .find_map(|f| fs::read_to_string(topo.join(f)).ok());
        if let Some(s) = siblings {
            sibling_sets.insert(s.trim().to_owned());
        }
    }
    (!sibling_sets.is_empty()).then_some(sibling_sets.len())
}

fn detect_cpu() -> Result<(SmallString, usize, usize), SmallString> {
    let raw = fs::read_to_string("/proc/cpuinfo").map_err(|e| e.to_string())?;
    let info = parse_cpuinfo(&raw);
    let logical = if info.logical > 0 {
        info.logical
    } else {
        std::thread::available_parallelism().map_or(1, |n| n.get())
    };
    let physical = physical_cores_from_sysfs(Path::new("/sys/devices/system/cpu"))
        .or(info.physical)
        .unwrap_or(logical)
        .clamp(1, logical);
    let model = info
        .model
        .unwrap_or_else(|| format!("{}-unknown", std::env::consts::ARCH).into());
    Ok((SmallString::from(model), logical, physical))
}

impl Hardware {
    fn detect(adapters: &[wgpu::Adapter]) -> Result<Self, SmallString> {
        let (cpu_model, cores_logical, cores_physical) = detect_cpu()?;
        let cpu_quota = std::thread::available_parallelism().map_or(cores_logical, |n| n.get());
        let gpus = adapters
            .iter()
            .map(|a| {
                let info = a.get_info();
                (info.name.into(), info.driver.into())
            })
            .collect();
        Ok(Self { cpu_model, cores_logical, cores_physical, cpu_quota, gpus })
    }
}

struct CacheContents {
    fingerprint: HashMap<String, String>,
    workers: Workers,
    throughput_mps: f64,
    stage_means: Vec<(&'static str, f64)>,
    suspect: bool,
    /// The sweep that produced this entry finished. Entries from before this
    /// field existed count as converged.
    converged: bool,
}

/// `gpu_workers` shares the `gpu_` prefix, so only digit suffixes are adapters.
fn is_gpu_entry(key: &str) -> bool {
    key.strip_prefix("gpu_")
        .is_some_and(|rest| !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit()))
}

fn fingerprint_matches(hw: &Hardware, cache: &CacheContents) -> bool {
    let f = &cache.fingerprint;
    let usize_field = |k: &str| f.get(k).and_then(|v| v.parse::<usize>().ok());
    f.get("app_version").map(String::as_str) == Some(env!("CARGO_PKG_VERSION"))
        && f.get("cpu_model").map(String::as_str) == Some(hw.cpu_model.as_str())
        && usize_field("cores_logical") == Some(hw.cores_logical)
        && usize_field("cores_physical") == Some(hw.cores_physical)
        && usize_field("cpu_quota") == Some(hw.cpu_quota)
        && usize_field("search_revision") == Some(SEARCH_REVISION as usize)
        && hw.gpus.iter().enumerate().all(|(i, (name, driver))| {
        f.get(&format!("gpu_{i}")).map(String::as_str) == Some(format!("{name} | {driver}").as_str())
    })
        && f.keys().filter(|k| is_gpu_entry(k)).count() == hw.gpus.len()
}

fn read_cache(path: &str) -> Result<CacheContents, SmallString> {
    let raw = fs::read_to_string(path).map_err(|e| format!("{}: {}", path, e))?;
    let mut fields: HashMap<String, String> = HashMap::new();
    for line in raw.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with('[') {
            continue;
        }
        if let Some((k, v)) = line.split_once('=') {
            fields.insert(k.trim().to_owned(), v.trim().to_owned());
        }
    }

    let parse_usize = |k: &str| -> Result<usize, String> {
        fields
            .get(k)
            .and_then(|v| v.parse().ok())
            .ok_or_else(|| format!("missing key {k}"))
    };
    let workers = Workers {
        scene: parse_usize("scene_workers")?,
        gpu: parse_usize("gpu_workers")?,
        encode: parse_usize("encode_workers")?,
    };
    let throughput_mps = fields
        .get("throughput_mps")
        .and_then(|v| v.parse().ok())
        .ok_or("missing throughput_mps")?;
    let stage_means = fields
        .iter()
        .filter_map(|(k, v)| {
            let name = k.strip_prefix("stage_")?.strip_suffix("_ns")?;
            let mean: f64 = v.parse().ok()?;
            Some((stage_name(name)?, mean))
        })
        .collect();
    let suspect = fields.get("suspect").map(|v| v == "1").unwrap_or(false);
    let converged = fields.get("converged").map(|v| v != "0").unwrap_or(true);

    Ok(CacheContents { fingerprint: fields, workers, throughput_mps, stage_means, suspect, converged })
}

fn write_cache(
    path: &str,
    hw: &Hardware,
    workers: &Workers,
    throughput_mps: f64,
    stage_means: &[(&'static str, f64)],
    suspect: bool,
    converged: bool,
) -> Result<(), String> {
    if let Some(parent) = Path::new(path).parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }

    let mut lines = vec![
        "[calibration]".to_owned(),
        format!("app_version = {}", env!("CARGO_PKG_VERSION")),
        format!("cpu_model = {}", hw.cpu_model),
        format!("cores_logical = {}", hw.cores_logical),
        format!("cores_physical = {}", hw.cores_physical),
        format!("cpu_quota = {}", hw.cpu_quota),
        format!("search_revision = {}", SEARCH_REVISION),
    ];
    lines.extend(
        hw.gpus
            .iter()
            .enumerate()
            .map(|(i, (name, driver))| format!("gpu_{i} = {name} | {driver}")),
    );
    lines.push(format!("scene_workers = {}", workers.scene));
    lines.push(format!("gpu_workers = {}", workers.gpu));
    lines.push(format!("encode_workers = {}", workers.encode));
    lines.push(format!("throughput_mps = {:.1}", throughput_mps));
    lines.extend(stage_means.iter().map(|(name, mean)| format!("stage_{name}_ns = {:.0}", mean)));
    lines.push(format!("suspect = {}", u8::from(suspect)));
    lines.push(format!("converged = {}", u8::from(converged)));
    lines.push(format!(
        "calibrated_at = {}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0)
    ));

    let tmp = format!("{}.tmp", path);
    let mut out = fs::File::create(&tmp).map_err(|e| e.to_string())?;
    out.write_all(lines.join("\n").as_bytes()).map_err(|e| e.to_string())?;
    out.write_all(b"\n").map_err(|e| e.to_string())?;
    out.sync_all().map_err(|e| e.to_string())?;

    fs::rename(&tmp, path).map_err(|e| e.to_string().into())
}

fn mark_suspect(path: &str) {
    let Ok(raw) = fs::read_to_string(path) else { return };
    let mut out = SmallString::with_capacity(raw.len() + 16);
    let mut found = false;
    for line in raw.lines() {
        if line.trim_start().starts_with("suspect") {
            out.push_str("suspect = 1\n");
            found = true;
        } else {
            out.push_str(line);
            out.push('\n');
        }
    }
    if !found {
        out.push_str("suspect = 1\n");
    }
    if let Ok(mut f) = fs::File::create(path) {
        let _ = f.write_all(out.as_bytes());
    }
}

/// Weighted 3:1:1 toward the job the load harness sends, so the calibrated
/// expectation matches real traffic. A mix dominated by tiny jobs
/// under-represents WebP encoding and under-provisions encode workers.
fn synthetic_payloads() -> Vec<Bytes> {
    use prost::Message;

    fn synthetic_avatar() -> Vec<u8> {
        let width = 32u16;
        let height = 32u16;
        let mut pixels = Vec::with_capacity(width as usize * height as usize * 3);
        for y in 0..height {
            for x in 0..width {
                pixels.push((x * 7 + y * 3) as u8);
                pixels.push((x * 3 + y * 7) as u8);
                pixels.push((x + y) as u8);
            }
        }
        let mut out = Vec::new();
        jpeg_encoder::Encoder::new(&mut out, 85)
            .encode(&pixels, width, height, jpeg_encoder::ColorType::Rgb)
            .expect("encode synthetic avatar");
        out
    }
    let avatar = synthetic_avatar();

    fn author(username: &str, color_index: i32, sender_index: u32, image: Vec<u8>) -> proto::quote::Author {
        proto::quote::Author {
            sender_index,
            color_index,
            username: username.to_owned(),
            user_status: None,
            user_role: Some("member".to_owned()),
            image,
            ..Default::default()
        }
    }
    fn entity(kind: &str, offset: i32, length: i32) -> proto::quote::Entity {
        proto::quote::Entity { r#type: kind.to_owned(), offset, length, ..Default::default() }
    }
    fn msg(
        username: &str,
        color_index: i32,
        sender_index: u32,
        content: &str,
        entities: Vec<proto::quote::Entity>,
        image: Vec<u8>,
    ) -> proto::quote::QuoteMessage {
        proto::quote::QuoteMessage {
            author: Some(author(username, color_index, sender_index, image)),
            content: content.to_owned(),
            entities,
            ..Default::default()
        }
    }
    fn request(messages: Vec<proto::quote::QuoteMessage>) -> proto::quote::QuoteRequest {
        proto::quote::QuoteRequest {
            req_id: "UUIDV7".to_string(),
            theme: "light".to_owned(),
            dpi: None,
            messages,
        }
    }

    let all_entities = request(vec![msg(
        "All Entities",
        4,
        0,
        "b i u s code pre spoiler link mention emoji",
        vec![
            entity("bold", 0, 1),
            entity("italic", 2, 1),
            entity("underline", 4, 1),
            entity("strikethrough", 6, 1),
            entity("code", 8, 4),
            entity("pre", 13, 3),
            entity("spoiler", 17, 7),
            entity("text_link", 25, 4),
            entity("mention", 30, 7),
            entity("custom_emoji", 38, 5),
        ],
        avatar.clone(),
    )]);
    let basic = request(vec![msg(
        "Test User",
        3,
        0,
        "Hello, this is a test message!",
        vec![],
        avatar.clone(),
    )]);
    let multi_long = request(vec![
        msg("Verbose User", 6, 0, "Short one", vec![], avatar.clone()),
        msg(
            "Verbose User",
            6,
            0,
            "This is a much longer message to test word wrapping inside a group. \
             This is a much longer message to test word wrapping inside a group. \
             This is a much longer message to test word wrapping inside a group.",
            vec![],
            avatar,
        ),
    ]);

    let compressed = |req: &proto::quote::QuoteRequest| {
        let raw = req.encode_to_vec();
        let mut scratch = vec![0u8; compressor::max_compressed_size(raw.len())];
        let n = compressor::compress(&raw, 4, &mut scratch).expect("compress payload");
        Bytes::copy_from_slice(&scratch[..n])
    };
    [&all_entities, &all_entities, &all_entities, &basic, &multi_long]
        .into_iter()
        .map(compressed)
        .collect()
}

/// Runs the full pipeline once on `workers` and returns throughput in msg/s
/// plus per-stage mean latencies in nanoseconds. Job counts come from
/// `ProbePlan`; `timeout` bounds the wait for the measured window.
fn measure_pipeline(
    cfg: &Arc<Config>,
    workers: &Workers,
    payloads: &[Bytes],
    timeout: Duration,
) -> Result<(f64, Vec<(&'static str, f64)>), SmallString> {
    let plan = ProbePlan::for_workers(workers);
    let total = plan.total();

    let (job_tx, job_rx) = crossbeam_channel::unbounded::<QueuedJob>();
    let (scene_tx, scene_rx) = crossbeam_channel::bounded::<SceneOutput>(workers.gpu + 4);
    let (render_tx, render_rx) = crossbeam_channel::bounded::<RenderedJob>(workers.encode + 2);
    let (publish_tx, publish_rx) = crossbeam_channel::unbounded::<EncodedJob>();
    let (pixel_recycle_tx, pixel_recycle_rx) = crossbeam_channel::unbounded::<BytesMut>();
    let (scene_recycle_tx, scene_recycle_rx) = crossbeam_channel::bounded::<vello::Scene>(16);
    // Worker-count calibration must be reproducible, so batching stays
    // pinned while probes run. Pinned to one event per worker: the sweep
    // measures how many workers the pipeline can feed, which a large batch
    // factor would hide by letting a single worker drain the queue.
    let batches = Arc::new(BatchControl::new(cfg.batch_max, 1));

    let render_ctx = RenderContext::new_configured(
        workers.gpu,
        cfg.allow_cpu,
        Some(scene_rx),
        Some(render_tx),
        Some(pixel_recycle_rx),
        Some(scene_recycle_tx),
        batches.clone(),
    )
        .map_err(|e| format!("GPU init: {e}"))?;

    let stats_before = all_stage_stats();

    let mut handles = Vec::new();
    for i in 0..workers.scene {
        let cfg = cfg.clone();
        let job_rx = job_rx.clone();
        let scene_tx = scene_tx.clone();
        let scene_recycle_rx = scene_recycle_rx.clone();
        let batches = batches.clone();
        handles.push(
            std::thread::Builder::new()
                .name(format!("cal-scene-{i}"))
                .spawn(move || match SceneStage::new(cfg, Some(scene_recycle_rx)) {
                    Ok(stage) => stage.run(job_rx, scene_tx, batches),
                    Err(e) => error!("calibration scene worker failed: {}", e),
                })
                .map_err(|e| e.to_string())?,
        );
    }
    drop(job_rx);
    drop(scene_tx);

    for i in 0..workers.encode {
        let render_rx = render_rx.clone();
        let publish_tx = publish_tx.clone();
        let recycle_tx = pixel_recycle_tx.clone();
        let batches = batches.clone();
        handles.push(
            std::thread::Builder::new()
                .name(format!("cal-encode-{i}"))
                .spawn(move || EncodeStage::new().run(render_rx, publish_tx, recycle_tx, batches))
                .map_err(|e| e.to_string())?,
        );
    }
    drop(render_rx);
    drop(pixel_recycle_tx);

    // The window is timed from job `warmup` to job `warmup + measured`. The
    // counter keeps draining the tail so the stages shut down cleanly, and
    // reports that through `drained` once every job is out.
    let (timing_tx, timing_rx) = crossbeam_channel::bounded::<(Instant, Instant)>(1);
    let (drained_tx, drained_rx) = crossbeam_channel::bounded::<()>(1);
    handles.push(
        std::thread::Builder::new()
            .name("cal-counter".to_owned())
            .spawn(move || {
                let mut count = 0usize;
                let mut t_start = None;
                while publish_rx.recv().is_ok() {
                    count += 1;
                    if count == plan.warmup {
                        t_start = Some(Instant::now());
                    }
                    if count == plan.window_end() {
                        let _ = timing_tx.send((t_start.expect("warmup counted"), Instant::now()));
                    }
                    if count == total {
                        break;
                    }
                }
                let _ = drained_tx.send(());
            })
            .map_err(|e| e.to_string())?,
    );
    drop(publish_tx);
    drop(scene_recycle_rx);

    for i in 0..total {
        let job = QueuedJob {
            payload: payloads[i % payloads.len()].clone(),
            job_start: Instant::now(),
            ack: None,
        };
        if job_tx.send(job).is_err() {
            return Err("scene stage died during feed".into());
        }
    }
    drop(job_tx);

    // A disconnected channel means the counter exited without finishing the
    // window, i.e. the pipeline died.
    let (t_start, t_end) = timing_rx
        .recv_timeout(timeout)
        .map_err(|_| "measurement timed out or the pipeline stopped".to_owned())?;
    let secs = (t_end - t_start).as_secs_f64();
    if secs <= 0.0 {
        return Err("degenerate measurement window".into());
    }

    // Let the tail finish before tearing the GPU context down.
    let _ = drained_rx.recv_timeout(Duration::from_secs(5));
    drop(render_ctx);
    for handle in handles {
        let _ = handle.join();
    }

    let stage_means = window_means(&stats_before, &all_stage_stats());
    Ok((plan.measured as f64 / secs, stage_means))
}

#[derive(Debug, Clone, Copy)]
struct Limits {
    scene: (usize, usize),
    gpu: (usize, usize),
    encode: (usize, usize),
    core_budget: usize,
}

impl Limits {
    fn from_hardware(hw: &Hardware, adapters: usize) -> Self {
        let (logical, physical) = hw.effective_cores();
        let physical = physical as f64;
        Self {
            scene: (1, ((physical * 0.5).ceil() as usize).max(1)),
            gpu: (1, adapters.max(1) * 4),
            encode: (1, (physical.ceil() as usize).max(2)),
            core_budget: logical.max(2),
        }
    }

    fn in_range(&self, w: &Workers) -> bool {
        (self.scene.0..=self.scene.1).contains(&w.scene)
            && (self.gpu.0..=self.gpu.1).contains(&w.gpu)
            && (self.encode.0..=self.encode.1).contains(&w.encode)
            && w.total() <= self.core_budget
    }

    /// Pulls a config into range, then sheds encode workers first and scene
    /// workers second until it fits the core budget. GPU workers are never shed.
    fn clamp(&self, mut w: Workers) -> Workers {
        w.scene = w.scene.clamp(self.scene.0, self.scene.1);
        w.gpu = w.gpu.clamp(self.gpu.0, self.gpu.1);
        w.encode = w.encode.clamp(self.encode.0, self.encode.1);
        while w.total() > self.core_budget {
            if w.encode > 1 {
                w.encode -= 1;
            } else if w.scene > 1 {
                w.scene -= 1;
            } else {
                break;
            }
        }
        w
    }
}

/// How many jobs one probe pushes through the pipeline.
///
/// The measured window runs from job `warmup` to job `warmup + measured`; the
/// `tail` jobs after it keep the pipeline full until the window closes, so the
/// ramp-down (workers going idle as the queue empties) is not timed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ProbePlan {
    warmup: usize,
    measured: usize,
    tail: usize,
}

impl ProbePlan {
    fn for_workers(w: &Workers) -> Self {
        let n = w.total();
        Self {
            warmup: WARMUP_JOBS.max(WARMUP_PER_WORKER * n),
            measured: MEASURED_JOBS.max(MEASURED_PER_WORKER * n).min(MEASURED_JOBS_MAX),
            tail: n + w.gpu + 6,
        }
    }

    fn total(&self) -> usize {
        self.warmup + self.measured + self.tail
    }

    fn window_end(&self) -> usize {
        self.warmup + self.measured
    }
}

/// Time to hold back for the drift check and the final confirmation:
/// `2 * CONFIRM_SAMPLES` probes at the slowest probe time seen, plus slack,
/// but never more than half the budget.
fn confirm_reserve(slowest_probe: Duration, budget: Duration) -> Duration {
    let probes = (2 * CONFIRM_SAMPLES) as f64;
    slowest_probe.mul_f64(probes * 1.25).min(budget / 2)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Axis {
    Scene,
    Gpu,
    Encode,
}

impl Workers {
    fn axis(&self, a: Axis) -> usize {
        match a {
            Axis::Scene => self.scene,
            Axis::Gpu => self.gpu,
            Axis::Encode => self.encode,
        }
    }

    fn with_axis(&self, a: Axis, v: usize) -> Workers {
        let mut w = *self;
        match a {
            Axis::Scene => w.scene = v,
            Axis::Gpu => w.gpu = v,
            Axis::Encode => w.encode = v,
        }
        w
    }
}

/// One probe result: throughput plus per-stage mean latencies.
#[derive(Debug, Clone)]
struct Sample {
    mps: f64,
    means: Vec<(&'static str, f64)>,
}

/// Median sample by throughput, plus the relative spread `(max - min) / median`
/// as a noise estimate. `None` when there are no samples.
fn median_sample(mut samples: Vec<Sample>) -> Option<(Sample, f64)> {
    if samples.is_empty() {
        return None;
    }
    samples.sort_by(|a, b| a.mps.total_cmp(&b.mps));
    let (lo, hi) = (samples[0].mps, samples[samples.len() - 1].mps);
    let mid = samples.swap_remove(samples.len() / 2);
    let spread = if mid.mps > 0.0 { (hi - lo) / mid.mps } else { f64::INFINITY };
    Some((mid, spread))
}

/// Improvement a candidate must show to be accepted: at least
/// `IMPROVE_FACTOR`, raised to the observed run-to-run spread so noise cannot
/// ratchet the config upward, and capped at `IMPROVE_FACTOR_MAX`.
fn improve_threshold(spread: f64) -> f64 {
    if spread.is_nan() {
        return IMPROVE_FACTOR_MAX;
    }
    (1.0 + spread).clamp(IMPROVE_FACTOR, IMPROVE_FACTOR_MAX)
}

/// Remembers every measured config so the search never pays for one twice
/// (neighbor re-checks, repeated passes). Failures are remembered too.
struct MemoProbe<F> {
    inner: F,
    seen: HashMap<Workers, Option<f64>>,
}

impl<F: FnMut(&Workers) -> Option<f64>> MemoProbe<F> {
    fn new(inner: F) -> Self {
        Self { inner, seen: HashMap::new() }
    }

    /// Pre-loads a result measured elsewhere (e.g. the median baseline).
    fn seed(&mut self, w: Workers, rate: f64) {
        self.seen.insert(w, Some(rate));
    }

    fn measure(&mut self, w: &Workers) -> Option<f64> {
        if let Some(&cached) = self.seen.get(w) {
            return cached;
        }
        let rate = (self.inner)(w);
        self.seen.insert(*w, rate);
        rate
    }
}

#[derive(Debug, Clone, Copy)]
struct Outcome {
    workers: Workers,
    /// Throughput of the incumbent when the search stopped. Biased high by
    /// selection; re-measure before trusting it.
    rate: f64,
    /// A full pass over all axes found nothing to move. False when the
    /// deadline or `MAX_PASSES` ended the search first.
    converged: bool,
}

struct Cursor {
    cur: Workers,
    /// Throughput of `cur`.
    best: f64,
    /// Highest throughput among accepted configs. `best >= SHRINK_KEEP * peak`
    /// always holds, which is what keeps shrinking from drifting downward.
    peak: f64,
}

/// GPU is tuned first: its range is tiny (a couple of probes), so it is
/// always reached before the deadline, and it often decides whether extra CPU
/// workers can help at all.
const AXIS_ORDER: [Axis; 3] = [Axis::Gpu, Axis::Encode, Axis::Scene];

/// Revision of the search space (worker-count caps in `Limits`) and the
/// measured pipeline itself. Bumped when either changes so caches calibrated
/// under the old regime are invalidated instead of winning forever against
/// a wider sweep or a different GPU stage. 3: pipelined GPU readback.
const SEARCH_REVISION: u32 = 3;

fn descend(
    start: Workers,
    limits: &Limits,
    measure: &mut dyn FnMut(&Workers) -> Option<f64>,
    deadline: Instant,
    improve: f64,
) -> Outcome {
    let cur = limits.clamp(start);
    let best = measure(&cur).unwrap_or(0.0);
    let mut st = Cursor { cur, best, peak: best };
    let mut converged = false;

    'passes: for _ in 0..MAX_PASSES {
        let mut moved = false;
        for axis in AXIS_ORDER {
            if Instant::now() >= deadline {
                break 'passes;
            }
            moved |= climb_axis(axis, &mut st, limits, measure, deadline, improve);
        }
        if Instant::now() >= deadline {
            break; // the last axis may have been cut short
        }
        if !moved {
            converged = true;
            break;
        }
    }
    Outcome { workers: st.cur, rate: st.best, converged }
}

/// Pattern search along one axis. The step starts at ~25% of the current
/// value, doubles after each accepted move and halves after a failed round,
/// so covering a range of N takes O(log N) probes instead of N.
///
/// A move is accepted when it beats the incumbent by `improve`, or, for a
/// smaller scene/encode count, when it keeps `SHRINK_KEEP` of the peak: on a
/// plateau the cheaper config wins. GPU workers only move on a real gain.
fn climb_axis(
    axis: Axis,
    st: &mut Cursor,
    limits: &Limits,
    measure: &mut dyn FnMut(&Workers) -> Option<f64>,
    deadline: Instant,
    improve: f64,
) -> bool {
    let mut moved = false;
    let mut step = (st.cur.axis(axis) / 4).max(1) as isize;
    // Try the direction that just worked first.
    let mut dirs = [1isize, -1];
    loop {
        let mut accepted = false;
        for dir in dirs {
            if Instant::now() >= deadline {
                return moved;
            }
            let v = st.cur.axis(axis) as isize + dir * step;
            if v < 1 {
                continue;
            }
            let cand = st.cur.with_axis(axis, v as usize);
            if !limits.in_range(&cand) {
                continue;
            }
            let Some(rate) = measure(&cand) else { continue };
            let better = rate > st.best * improve;
            let cheaper = dir < 0 && axis != Axis::Gpu && rate >= st.peak * SHRINK_KEEP;
            if better || cheaper {
                st.cur = cand;
                st.best = rate;
                st.peak = st.peak.max(rate);
                moved = true;
                accepted = true;
                dirs = if dir > 0 { [1, -1] } else { [-1, 1] };
                step *= 2;
                break;
            }
        }
        if !accepted {
            if step == 1 {
                return moved;
            }
            step = (step / 2).max(1);
        }
    }
}

fn start_config(cfg: &Config, hw: &Hardware, adapters: usize) -> Workers {
    let physical = hw.effective_cores().1 as f64;
    Workers {
        scene: cfg
            .scene_workers
            .unwrap_or_else(|| ((physical * 0.2).round() as usize).max(1)),
        gpu: cfg
            .gpu_workers
            .unwrap_or_else(|| adapters.max(1)),
        encode: cfg
            .encode_workers
            .unwrap_or_else(|| ((physical * 0.8).round() as usize).max(1)),
    }
}

fn format_means(means: &[(&'static str, f64)]) -> SmallString {
    means.iter()
        .map(|(name, mean)| format!("{}={:.2}ms", name.trim_start_matches("gen_"), mean / 1e6))
        .join(" ")
        .into()
}

fn run_calibration(
    hw: &Hardware,
    adapters: usize,
    cfg: &Arc<Config>,
    path: &str,
    warm_start: Option<Workers>,
) -> Result<Resolution, SmallString> {
    let payloads = synthetic_payloads();
    let limits = Limits::from_hardware(hw, adapters);
    let start = limits.clamp(warm_start.unwrap_or_else(|| start_config(cfg, hw, adapters)));
    let began = Instant::now();
    let hard_deadline = began + CALIBRATION_BUDGET;
    let (logical, physical) = hw.effective_cores();

    info!(
        "Calibrating worker counts on {} ({} usable of {} host cores, {} physical, {} adapter(s)), {} s budget{}",
        hw.cpu_model,
        logical,
        hw.cores_logical,
        physical,
        adapters,
        CALIBRATION_BUDGET.as_secs(),
        if warm_start.is_some() { ", resuming an unfinished sweep" } else { "" },
    );

    let slowest_probe = std::cell::Cell::new(Duration::ZERO);
    let sample = |w: &Workers| -> Option<Sample> {
        let t0 = Instant::now();
        let timeout = hard_deadline
            .saturating_duration_since(t0)
            .clamp(Duration::from_secs(2), PROBE_TIMEOUT);
        let result = measure_pipeline(cfg, w, &payloads, timeout);
        slowest_probe.set(slowest_probe.get().max(t0.elapsed()));
        match result {
            Ok((mps, means)) => {
                info!(
                    "config scene {} gpu {} encode {}: {:.1} msg/s [{}]",
                    w.scene, w.gpu, w.encode, mps, format_means(&means)
                );
                Some(Sample { mps, means })
            }
            Err(e) => {
                warn!("measurement at scene {} gpu {} encode {} failed: {}", w.scene, w.gpu, w.encode, e);
                None
            }
        }
    };
    let sample_median = |w: &Workers, n: usize| -> Option<(Sample, f64)> {
        let mut taken = Vec::with_capacity(n);
        for i in 0..n {
            if i > 0 && Instant::now() >= hard_deadline {
                break;
            }
            taken.extend(sample(w));
        }
        median_sample(taken)
    };

    let (base, spread) = sample_median(&start, BASELINE_SAMPLES).ok_or("baseline measurement failed")?;
    let improve = improve_threshold(spread);
    info!(
        "Baseline {0} msg/s, run-to-run spread {1}%: a candidate must gain {2}% to be accepted",
        base.mps,
        spread * 100.0,
        (improve - 1.0) * 100.0,
    );

    // The sweep may only use what is left after the drift check and the final
    // confirmation have been paid for.
    let reserve = confirm_reserve(slowest_probe.get(), CALIBRATION_BUDGET);
    let sweep_deadline = hard_deadline.checked_sub(reserve).unwrap_or(began);

    let mut memo = MemoProbe::new(|w: &Workers| sample(w).map(|s| s.mps));
    memo.seed(start, base.mps);
    let found = descend(start, &limits, &mut |w: &Workers| memo.measure(w), sweep_deadline, improve);
    let best = found.workers;
    if !found.converged {
        info!("Sweep stopped before converging (time budget or pass limit); result cached as partial");
    }

    // Drift check: same median-of-N protocol as the baseline.
    let (end, _) = sample_median(&start, CONFIRM_SAMPLES).unwrap_or_else(|| (base.clone(), spread));
    let drift = (end.mps - base.mps).abs() / base.mps;
    if drift > DRIFT_TOLERANCE {
        warn!(
            "Calibration untrusted: baseline drifted from {:.1} to {:.1} msg/s during the sweep \
             (thermal or power-state drift); not caching a result",
            base.mps, end.mps,
        );
        return Err("baseline drift".into());
    }

    // The sweep's own figure is the best of many noisy probes and runs high.
    // Re-measure the winner and use the median as the expected throughput.
    let confirmed = if best == start {
        end
    } else {
        match sample_median(&best, CONFIRM_SAMPLES) {
            Some((s, _)) => s,
            None => {
                warn!("Confirming the chosen config failed; using the sweep's own figure");
                Sample { mps: found.rate, means: Vec::new() }
            }
        }
    };

    write_cache(path, hw, &best, confirmed.mps, &confirmed.means, false, found.converged)
        .map_err(|e| format!("cache write failed: {e}"))?;
    info!(
        "Calibrated in {:.0}s: scene {} gpu {} encode {} at {:.1} msg/s{}, cached to {}",
        began.elapsed().as_secs_f64(),
        best.scene,
        best.gpu,
        best.encode,
        confirmed.mps,
        if found.converged { "" } else { " (partial, next start resumes)" },
        path
    );

    Ok(Resolution {
        workers: best,
        source: Source::Measured,
        expected_mps: Some(confirmed.mps),
        suspect: false,
    })
}

pub struct MonitorHandles {
    /// Published-jobs counter, incremented by the publish stage.
    pub jobs: Arc<AtomicU64>,
    /// Current job-queue depth, backed by a clone of the job channel sender.
    pub job_len: Box<dyn Fn() -> usize + Send>,
    /// Set on shutdown. The monitor must exit before the stage teardown
    /// cascade, because `job_len` keeps the job channel open.
    pub stop: Arc<AtomicBool>,
}

/// Starts the conservative cache-invalidation watchdog.
///
/// Every 30 s window is evaluated only if the job queue had backlog for most
/// of it; idle windows are skipped, never counted as slow. A smoothed rate
/// below `DRIFT_RATE_FRACTION` of the expected throughput for at least
/// `STRIKE_SUSTAINED` is then classified by comparing per-stage slowdowns:
///
///  - uniform slowdown: the machine is slower (thermal, background load);
///    logged, config kept, no strike;
///  - shape change: one stage got relatively slower, so the ratio no longer
///    fits; one strike.
///
/// The first strike marks the cache suspect and keeps using it. A second
/// strike, or a first one when the cache was already suspect at startup,
/// deletes the file so the next startup recalibrates.
pub fn spawn_monitor(resolution: &Resolution, cfg: &Arc<Config>, handles: MonitorHandles) {
    let Some(expected_mps) = resolution.expected_mps.filter(|e| e.is_finite() && *e > 0.0) else {
        return;
    };
    let cache_path = SmallString::from(cfg.calibration_file.as_str());
    if cache_path.is_empty() {
        return;
    }

    let calibrated_means = read_cache(&cache_path).map(|c| c.stage_means).unwrap_or_default();
    let monitor = DriftMonitor {
        cache_path,
        workers: resolution.workers,
        expected_mps,
        calibrated_means,
        suspect_at_start: resolution.suspect,
        rate_ema: None,
        underperforming: Duration::ZERO,
        strikes: 0,
    };

    std::thread::Builder::new()
        .name("drift-monitor".to_owned())
        .spawn(move || monitor.run(handles))
        .expect("spawn drift monitor");
}

struct DriftMonitor {
    cache_path: SmallString,
    workers: Workers,
    expected_mps: f64,
    calibrated_means: Vec<(&'static str, f64)>,
    suspect_at_start: bool,
    rate_ema: Option<f64>,
    underperforming: Duration,
    strikes: u32,
}

impl DriftMonitor {
    fn run(mut self, handles: MonitorHandles) {
        let MonitorHandles { jobs, job_len, stop } = handles;
        let window = MONITOR_TICK * MONITOR_WINDOW_TICKS as u32;
        let mut jobs_prev = jobs.load(Ordering::Relaxed);
        let mut stats_prev = all_stage_stats();
        let mut saturated_samples = 0usize;
        let mut ticks = 0usize;

        loop {
            if stop.load(Ordering::Relaxed) {
                info!("Drift monitor stopped");
                return;
            }
            std::thread::sleep(MONITOR_TICK);
            if job_len() > 0 {
                saturated_samples += 1;
            }
            ticks += 1;
            if ticks < MONITOR_WINDOW_TICKS {
                continue;
            }

            let jobs_now = jobs.load(Ordering::Relaxed);
            let stats_now = all_stage_stats();
            let rate = jobs_now.saturating_sub(jobs_prev) as f64 / window.as_secs_f64();
            jobs_prev = jobs_now;

            if saturated_samples >= WINDOW_SATURATED_SAMPLES
                && self.observe_window(rate, window, &stats_prev, &stats_now)
            {
                return;
            }
            saturated_samples = 0;
            ticks = 0;
            stats_prev = stats_now;
        }
    }

    /// Feeds one saturated window. Returns true once the cache was deleted
    /// and monitoring is finished.
    fn observe_window(
        &mut self,
        rate: f64,
        window: Duration,
        before: &[(&'static str, u64, u64)],
        after: &[(&'static str, u64, u64)],
    ) -> bool {
        let smoothed = match self.rate_ema {
            Some(prev) => prev * 0.5 + rate * 0.5,
            None => rate,
        };
        self.rate_ema = Some(smoothed);

        if smoothed >= self.expected_mps * DRIFT_RATE_FRACTION {
            self.underperforming = Duration::ZERO;
            return false;
        }
        self.underperforming += window;
        if self.underperforming < STRIKE_SUSTAINED {
            return false;
        }

        self.rate_ema = None;
        self.underperforming = Duration::ZERO;

        let ratios = self.stage_ratios(&window_means(before, after));
        let spread = ratio_spread(&ratios);
        if spread < SHAPE_SPREAD {
            info!(
                "Throughput {:.0} msg/s is below the expected {:.0} but all stages slowed \
                 proportionally (spread {:.2}); machine is slower, config kept",
                smoothed, self.expected_mps, spread,
            );
            return false;
        }
        self.record_strike(smoothed, &ratios)
    }

    /// Per-stage slowdown versus calibration, skipping jitter-dominated stages.
    fn stage_ratios(&self, means: &[(&'static str, f64)]) -> Vec<(&'static str, f64)> {
        means
            .iter()
            .filter_map(|&(name, mean)| {
                let &(_, calibrated) = self.calibrated_means.iter().find(|(n, _)| *n == name)?;
                (calibrated > SHAPE_MEAN_FLOOR_NS).then(|| (name, mean / calibrated))
            })
            .collect()
    }

    fn record_strike(&mut self, smoothed: f64, ratios: &[(&'static str, f64)]) -> bool {
        self.strikes += 1;
        let ratios_str = ratios
            .iter()
            .map(|(name, ratio)| format!("{}x{:.2}", name.trim_start_matches("gen_"), ratio))
            .collect::<Vec<_>>()
            .join(" ");
        warn!(
            "Drift strike {}: sustained {:.0} msg/s vs expected {:.0} (scene {} gpu {} encode {}), shape changed [{}]",
            self.strikes,
            smoothed,
            self.expected_mps,
            self.workers.scene,
            self.workers.gpu,
            self.workers.encode,
            ratios_str,
        );

        if self.strikes >= 2 || self.suspect_at_start {
            match fs::remove_file(self.cache_path.as_str()) {
                Ok(()) => warn!(
                    "Calibration cache {} invalidated after repeated underperformance; \
                     recalibrating on next startup",
                    self.cache_path
                ),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => error!("Failed to remove cache {}: {}", self.cache_path, e),
            }
            true
        } else {
            mark_suspect(&self.cache_path);
            warn!(
                "Calibration cache {} marked suspect; it will be deleted if the next session also underperforms",
                self.cache_path
            );
            false
        }
    }
}

/// Ratio between the most and least slowed stage; infinite when fewer than
/// two stages are comparable.
fn ratio_spread(ratios: &[(&'static str, f64)]) -> f64 {
    if ratios.len() < 2 {
        return f64::INFINITY;
    }
    let hi = ratios.iter().map(|&(_, r)| r).fold(f64::MIN, f64::max);
    let lo = ratios.iter().map(|&(_, r)| r).fold(f64::MAX, f64::min);
    if lo > 0.0 { hi / lo } else { f64::INFINITY }
}

#[cfg(test)]
mod tests {
    use crate::small_string::SmallString;
    use super::*;

    fn open_limits() -> Limits {
        Limits { scene: (1, 8), gpu: (1, 8), encode: (1, 8), core_budget: usize::MAX }
    }

    #[test]
    fn synthetic_payloads_include_realistic_avatars() {
        use prost::Message;
        let payloads = synthetic_payloads();
        assert!(!payloads.is_empty());
        let mut raw = prost::bytes::BytesMut::new();
        compressor::decompress(payloads[0].as_ref(), &mut raw).expect("decompress synthetic request");
        let req = proto::quote::QuoteRequest::decode(&raw[..]).expect("decode synthetic request");
        let image = req.messages[0]
            .author
            .as_ref()
            .expect("author")
            .image
            .clone();
        assert!(image.len() > 16, "avatar payload should not be empty");
        assert_eq!(&image[..2], &[0xff, 0xd8], "avatar should be a JPEG");
    }

    fn far() -> Instant {
        Instant::now() + Duration::from_secs(60)
    }

    fn hw() -> Hardware {
        Hardware {
            cpu_model: "Test CPU 9000".into(),
            cores_logical: 16,
            cores_physical: 8,
            cpu_quota: 16,
            gpus: vec![("TestGPU".into(), "driver-1.2.3".into())],
        }
    }

    #[test]
    fn effective_cores_follow_the_quota() {
        assert_eq!(effective_cores(16, 8, 16), (16, 8));
        // 8-CPU pod on a 256-thread / 128-core host.
        assert_eq!(effective_cores(256, 128, 8), (8, 4));
        assert_eq!(effective_cores(256, 128, 1), (1, 1));
        // Quota above the host (or zero) is clamped, never trusted.
        assert_eq!(effective_cores(16, 8, 999), (16, 8));
        assert_eq!(effective_cores(16, 8, 0), (1, 1));
    }

    #[test]
    fn limits_use_the_quota_not_the_host() {
        let mut h = hw();
        h.cores_logical = 256;
        h.cores_physical = 128;
        h.cpu_quota = 8;
        let l = Limits::from_hardware(&h, 1);
        assert_eq!(l.core_budget, 8);
        assert_eq!(l.scene, (1, 2));
        assert_eq!(l.encode, (1, 4));
        let s = start_config(&Config::default(), &h, 1);
        assert!(l.in_range(&l.clamp(s)));
    }

    #[test]
    fn parses_x86_cpuinfo() {
        let raw = "processor\t: 0\nmodel name\t: AMD EPYC 9754\nphysical id\t: 0\ncore id\t\t: 0\n\n\
                   processor\t: 1\nmodel name\t: AMD EPYC 9754\nphysical id\t: 0\ncore id\t\t: 0\n\n\
                   processor\t: 2\nmodel name\t: AMD EPYC 9754\nphysical id\t: 1\ncore id\t\t: 0\n";
        let info = parse_cpuinfo(raw);
        assert_eq!(info.model.as_deref(), Some("AMD EPYC 9754"));
        assert_eq!(info.logical, 3);
        // Same core id on different packages are different cores.
        assert_eq!(info.physical, Some(2));
    }

    #[test]
    fn parses_aarch64_cpuinfo_without_model_name() {
        let raw = "processor\t: 0\nBogoMIPS\t: 2100.00\nCPU implementer\t: 0x41\nCPU part\t: 0xd40\n\n\
                   processor\t: 1\nBogoMIPS\t: 2100.00\nCPU implementer\t: 0x41\nCPU part\t: 0xd40\n";
        let info = parse_cpuinfo(raw);
        assert_eq!(info.logical, 2);
        assert_eq!(info.physical, None, "no topology keys on aarch64");
        let model = info.model.expect("synthetic model");
        assert!(model.contains("0x41") && model.contains("0xd40"), "{model}");
    }

    #[test]
    fn sysfs_counts_sibling_sets_as_physical_cores() {
        let root = std::env::temp_dir().join(format!("gen_cal_sysfs_{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        for (cpu, siblings) in [(0, "0-1"), (1, "0-1"), (2, "2-3"), (3, "2-3")] {
            let topo = root.join(format!("cpu{cpu}/topology"));
            fs::create_dir_all(&topo).unwrap();
            fs::write(topo.join("thread_siblings_list"), format!("{siblings}\n")).unwrap();
        }
        // Not CPU directories: must be ignored.
        fs::create_dir_all(root.join("cpufreq")).unwrap();
        fs::create_dir_all(root.join("cpuidle")).unwrap();
        assert_eq!(physical_cores_from_sysfs(&root), Some(2));
        assert_eq!(physical_cores_from_sysfs(&root.join("missing")), None);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn detect_cpu_works_on_this_machine() {
        // Smoke test: on any Linux box this must not fail, aarch64 included.
        let (model, logical, physical) = detect_cpu().expect("detect_cpu");
        assert!(!model.is_empty());
        assert!(logical >= 1 && (1..=logical).contains(&physical));
    }

    #[test]
    fn probe_plan_keeps_old_sizes_on_small_hosts_and_scales_up() {
        let small = ProbePlan::for_workers(&Workers { scene: 2, gpu: 1, encode: 3 });
        assert_eq!((small.warmup, small.measured), (WARMUP_JOBS, MEASURED_JOBS));

        let big = Workers { scene: 60, gpu: 4, encode: 120 };
        let p = ProbePlan::for_workers(&big);
        assert!(p.warmup >= 4 * big.total(), "every worker warms up: {p:?}");
        assert!(p.measured >= 16 * big.total(), "{p:?}");
        assert!(p.tail >= big.total(), "{p:?}");
        assert!(p.window_end() < p.total());

        let huge = ProbePlan::for_workers(&Workers { scene: 500, gpu: 8, encode: 900 });
        assert_eq!(huge.measured, MEASURED_JOBS_MAX);
    }

    #[test]
    fn confirm_reserve_scales_with_probe_time_and_is_capped() {
        let budget = Duration::from_secs(45);
        let r = confirm_reserve(Duration::from_secs(1), budget);
        assert!(r >= Duration::from_secs(6) && r <= Duration::from_secs(10), "{r:?}");
        assert_eq!(confirm_reserve(Duration::from_secs(60), budget), budget / 2);
    }

    #[test]
    fn thresholds_and_medians() {
        assert_eq!(improve_threshold(0.0), IMPROVE_FACTOR);
        assert!((improve_threshold(0.08) - 1.08).abs() < 1e-12);
        assert_eq!(improve_threshold(5.0), IMPROVE_FACTOR_MAX);
        assert_eq!(improve_threshold(f64::NAN), IMPROVE_FACTOR_MAX);
        // Shrinking must never undo an accepted improvement.
        assert!(SHRINK_KEEP * IMPROVE_FACTOR > 1.0);

        let s = |mps| Sample { mps, means: vec![] };
        let (mid, spread) = median_sample(vec![s(110.0), s(90.0), s(100.0)]).unwrap();
        assert_eq!(mid.mps, 100.0);
        assert!((spread - 0.2).abs() < 1e-12);
        assert!(median_sample(vec![]).is_none());
    }

    #[test]
    fn memo_probe_measures_each_config_once() {
        let calls = std::cell::Cell::new(0usize);
        let mut memo = MemoProbe::new(|_: &Workers| {
            calls.set(calls.get() + 1);
            Some(7.0)
        });
        let a = Workers { scene: 1, gpu: 1, encode: 1 };
        let b = Workers { scene: 1, gpu: 1, encode: 2 };
        memo.seed(a, 3.0);
        assert_eq!(memo.measure(&a), Some(3.0), "seeded value, no probe");
        assert_eq!(memo.measure(&b), Some(7.0));
        assert_eq!(memo.measure(&b), Some(7.0));
        assert_eq!(calls.get(), 1);
    }

    #[test]
    fn descend_finds_unimodal_peak_on_encode() {
        let mut measure = |w: &Workers| -> Option<f64> {
            let e = w.encode as f64;
            Some(500.0 - 25.0 * (e - 4.0) * (e - 4.0))
        };
        let start = Workers { scene: 1, gpu: 1, encode: 1 };
        let out = descend(start, &open_limits(), &mut measure, far(), IMPROVE_FACTOR);

        assert_eq!(out.workers, Workers { scene: 1, gpu: 1, encode: 4 }, "{:?}", out.workers);
        assert!((out.rate - 500.0).abs() < 1e-9);
        assert!(out.converged);
    }

    #[test]
    fn descend_covers_a_wide_range_in_few_probes() {
        // Throughput scales with encode workers until a bottleneck at 150, then goes flat.
        let limits = Limits { scene: (1, 8), gpu: (1, 2), encode: (1, 192), core_budget: usize::MAX };
        let calls = std::cell::Cell::new(0usize);
        // Memoized exactly like run_calibration does; `calls` counts real probes.
        let mut memo = MemoProbe::new(|w: &Workers| {
            calls.set(calls.get() + 1);
            Some(6.0 * w.encode.min(150) as f64)
        });
        let start = Workers { scene: 1, gpu: 1, encode: 16 };
        let out = descend(start, &limits, &mut |w: &Workers| memo.measure(w), far(), IMPROVE_FACTOR);

        assert!(out.rate >= 0.98 * 900.0, "stopped short of the knee: {out:?}");
        assert!(
            (130..=175).contains(&out.workers.encode),
            "should land at the knee, not the range cap: {:?}",
            out.workers
        );
        assert!(calls.get() < 40, "a +/-1 walk needs 130+ probes, used {}", calls.get());
    }

    #[test]
    fn descend_ignores_sub_threshold_gain() {
        let mut measure = |w: &Workers| -> Option<f64> {
            match w.encode {
                1 => Some(100.0),
                2 => Some(101.0),
                3 => Some(102.0), // under 3% above the incumbent
                _ => Some(100.0),
            }
        };
        let start = Workers { scene: 1, gpu: 1, encode: 1 };
        let out = descend(start, &open_limits(), &mut measure, far(), IMPROVE_FACTOR);
        assert_eq!(out.workers.encode, 1, "{:?}", out.workers);
    }

    #[test]
    fn descend_shrinks_cpu_workers_on_a_plateau_but_not_gpu() {
        let mut measure = |_: &Workers| -> Option<f64> { Some(100.0) };
        let start = Workers { scene: 6, gpu: 4, encode: 6 };
        let out = descend(start, &open_limits(), &mut measure, far(), IMPROVE_FACTOR);
        assert_eq!(out.workers, Workers { scene: 1, gpu: 4, encode: 1 });
        assert!(out.converged);
    }

    #[test]
    fn shrinking_is_judged_against_the_peak_so_losses_do_not_accumulate() {
        // 0.7% lost per removed encode worker below 8.
        let mut measure = |w: &Workers| -> Option<f64> {
            let e = w.encode as f64;
            Some(if e >= 8.0 { 100.0 } else { 100.0 - 0.7 * (8.0 - e) })
        };
        let start = Workers { scene: 1, gpu: 1, encode: 8 };
        let out = descend(start, &open_limits(), &mut measure, far(), IMPROVE_FACTOR);
        assert_eq!(out.workers.encode, 6, "{:?}", out.workers);
        assert!(out.rate >= 98.0, "{out:?}");
    }

    #[test]
    fn climb_axis_gives_up_when_nothing_helps() {
        let calls = std::cell::Cell::new(0usize);
        let mut measure = |_: &Workers| -> Option<f64> {
            calls.set(calls.get() + 1);
            Some(100.0)
        };
        let cur = Workers { scene: 4, gpu: 4, encode: 4 };
        let mut st = Cursor { cur, best: 100.0, peak: 100.0 };
        // GPU never shrinks on a tie, so it is a pure "no gain" probe: up, down, done.
        let moved = climb_axis(Axis::Gpu, &mut st, &open_limits(), &mut measure, far(), IMPROVE_FACTOR);
        assert!(!moved);
        assert_eq!(calls.get(), 2, "one step each way, got {}", calls.get());
        assert_eq!(st.cur, cur);
    }

    #[test]
    fn descend_respects_core_budget() {
        let mut measure = |w: &Workers| -> Option<f64> {
            let e = w.encode as f64;
            Some(500.0 - 25.0 * (e - 4.0) * (e - 4.0) + 1.0 * w.scene as f64)
        };
        let limits = Limits { scene: (1, 8), gpu: (1, 8), encode: (1, 8), core_budget: 6 };
        let start = Workers { scene: 1, gpu: 1, encode: 1 };
        let out = descend(start, &limits, &mut measure, far(), IMPROVE_FACTOR);

        assert!(out.workers.total() <= 6, "budget violated: {:?}", out.workers);
        assert_eq!(out.workers.encode, 4);
    }

    #[test]
    fn descend_clamps_out_of_budget_start() {
        let limits = Limits { scene: (1, 8), gpu: (1, 8), encode: (1, 8), core_budget: 8 };
        let first = std::cell::Cell::new(None);
        let mut measure = |w: &Workers| -> Option<f64> {
            assert!(w.total() <= 8, "measured an over-budget config: {w:?}");
            if first.get().is_none() {
                first.set(Some(*w));
            }
            Some(100.0)
        };
        let start = Workers { scene: 8, gpu: 4, encode: 8 };
        let out = descend(start, &limits, &mut measure, far(), IMPROVE_FACTOR);
        // The first thing measured is the clamped start: encode shed to 1, then scene to 3.
        assert_eq!(first.get(), Some(Workers { scene: 3, gpu: 4, encode: 1 }));
        // Flat response: scene then shrinks to 1, GPU stays.
        assert_eq!(out.workers, Workers { scene: 1, gpu: 4, encode: 1 });
    }

    #[test]
    fn expired_deadline_stops_after_baseline_and_is_not_converged() {
        let calls = std::cell::Cell::new(0usize);
        let mut measure = |_: &Workers| -> Option<f64> {
            calls.set(calls.get() + 1);
            Some(100.0)
        };
        let start = Workers { scene: 1, gpu: 1, encode: 1 };
        let out = descend(start, &open_limits(), &mut measure, Instant::now(), IMPROVE_FACTOR);
        assert_eq!(calls.get(), 1, "baseline only, got {}", calls.get());
        assert_eq!(out.workers, start);
        assert!(!out.converged, "a deadline stop must not be reported as convergence");
    }

    #[test]
    fn axis_helpers_round_trip() {
        let w = Workers { scene: 2, gpu: 3, encode: 4 };
        assert_eq!(w.axis(Axis::Gpu), 3);
        assert_eq!(w.with_axis(Axis::Gpu, 7).gpu, 7);
        assert_eq!(w.with_axis(Axis::Gpu, 7).scene, 2, "other axes untouched");
        assert_eq!(w.with_axis(Axis::Gpu, 7).encode, 4);
    }

    #[test]
    fn limits_ranges_and_clamp() {
        let limits = Limits { scene: (1, 4), gpu: (1, 2), encode: (1, 6), core_budget: 8 };
        assert!(limits.in_range(&Workers { scene: 2, gpu: 1, encode: 4 }));
        assert!(!limits.in_range(&Workers { scene: 5, gpu: 1, encode: 1 }), "scene above range");
        assert!(!limits.in_range(&Workers { scene: 1, gpu: 3, encode: 1 }), "gpu above range");
        assert!(!limits.in_range(&Workers { scene: 4, gpu: 2, encode: 6 }), "over the core budget");

        // 4+2+6 = 12 exceeds the budget of 8, so four are shed from encode.
        let clamped = limits.clamp(Workers { scene: 9, gpu: 5, encode: 9 });
        assert_eq!(clamped, Workers { scene: 4, gpu: 2, encode: 2 });
        assert_eq!(clamped.total(), 8, "{clamped:?}");
    }

    #[test]
    fn cache_write_read_round_trip() {
        let path = cache_path("roundtrip");
        let h = hw();
        let workers = Workers { scene: 3, gpu: 1, encode: 4 };
        let means = vec![("gen_webp", 9_500_000.0), ("gen_gpu", 2_100_000.0)];

        write_cache(&path, &h, &workers, 404.8, &means, false, true).expect("write failed");
        let cache = read_cache(&path).expect("read failed");

        assert_eq!(cache.workers, workers);
        assert!((cache.throughput_mps - 404.8).abs() < 0.05);
        assert!(!cache.suspect);
        assert!(cache.converged);
        assert_eq!(cache.stage_means.len(), 2);
        let _ = fs::remove_file(&path.as_str());
    }

    #[test]
    fn partial_sweeps_are_flagged_and_old_caches_count_as_converged() {
        let path = cache_path("partial");
        let h = hw();
        let w = Workers { scene: 1, gpu: 1, encode: 2 };
        write_cache(&path, &h, &w, 100.0, &[], false, false).unwrap();
        assert!(!read_cache(&path).unwrap().converged);

        // A cache written before the field existed.
        let raw = fs::read_to_string(&path.as_str()).unwrap();
        let legacy: String = raw.lines().filter(|l| !l.starts_with("converged")).collect::<Vec<_>>().join("\n");
        fs::write(&path.as_str(), legacy).unwrap();
        assert!(read_cache(&path).unwrap().converged);
        let _ = fs::remove_file(&path.as_str());
    }

    #[test]
    fn fingerprint_matches_after_round_trip() {
        let path = cache_path("fp_match");
        let h = hw();
        write_cache(&path, &h, &Workers { scene: 1, gpu: 1, encode: 2 }, 100.0, &[], false, true).unwrap();
        let cache = read_cache(&path).unwrap();
        assert!(fingerprint_matches(&h, &cache));
        let _ = fs::remove_file(&path.as_str());
    }

    #[test]
    fn fingerprint_mismatches_on_cpu_core_quota_or_gpu_change() {
        let path = cache_path("fp_mismatch");
        let h = hw();
        write_cache(&path, &h, &Workers { scene: 1, gpu: 1, encode: 2 }, 100.0, &[], false, true).unwrap();
        let mut cache = read_cache(&path).unwrap();

        let mut other = hw();
        other.cpu_model = "Different CPU".into();
        assert!(!fingerprint_matches(&other, &cache));
        let mut other = hw();
        other.cores_logical = 32;
        assert!(!fingerprint_matches(&other, &cache));
        let mut other = hw();
        other.cores_physical = 4;
        assert!(!fingerprint_matches(&other, &cache));
        // Same host, different container CPU limit.
        let mut other = hw();
        other.cpu_quota = 8;
        assert!(!fingerprint_matches(&other, &cache));
        let mut other = hw();
        other.gpus[0].1 = "driver-9.9.9".into();
        assert!(!fingerprint_matches(&other, &cache));

        cache.fingerprint.insert("gpu_1".into(), "Second GPU | x".into());
        assert!(!fingerprint_matches(&h, &cache));
        let _ = fs::remove_file(&path.as_str());
    }

    #[test]
    fn mark_suspect_flips_only_that_line_and_keeps_converged() {
        let path = cache_path("suspect");
        let h = hw();
        write_cache(&path, &h, &Workers { scene: 2, gpu: 1, encode: 3 }, 200.0, &[], false, true).unwrap();
        mark_suspect(&path);
        let cache = read_cache(&path).unwrap();
        assert!(cache.suspect && cache.converged);
        assert_eq!(cache.workers, Workers { scene: 2, gpu: 1, encode: 3 });
        let _ = fs::remove_file(path.as_str());
    }

    #[test]
    fn unknown_stage_names_are_skipped_on_read() {
        let path = cache_path("stageskip");
        let h = hw();
        write_cache(&path, &h, &Workers { scene: 1, gpu: 1, encode: 1 }, 100.0, &[], false, true)
            .expect("write failed");
        let raw = fs::read_to_string(&path.as_str()).unwrap();
        let patched = raw.replace(
            "suspect = 0",
            "stage_gen_renamed_ns = 12345\nstage_gen_webp_ns = notanumber\nsuspect = 0",
        );
        fs::write(&path.as_str(), patched).unwrap();

        let cache = read_cache(&path).expect("read failed");
        assert!(cache.stage_means.is_empty());
        let _ = fs::remove_file(&path.as_str());
    }
    fn cache_path(tag: &str) -> SmallString {
        let dir = std::env::temp_dir().join("gen_cal_tests");
        let _ = fs::create_dir_all(&dir);
        format!("{}/cal_{tag}_{}.ini", dir.display(), std::process::id()).into()
    }

    #[test]
    fn ratio_spread_needs_two_comparable_stages() {
        assert!(ratio_spread(&[("gen_webp", 1.5)]).is_infinite());
        assert!((ratio_spread(&[("gen_webp", 1.0), ("gen_gpu", 2.0)]) - 2.0).abs() < 1e-9);
    }
}