// Copyright 2026 The Quotehuna Authors
// SPDX-License-Identifier: Apache-2.0

use crossbeam_channel::{bounded, unbounded};
use prost::bytes::BytesMut;
use quote_generator::pipeline::batching::{self, BatchControl};
use quote_generator::pipeline::calibration;
use quote_generator::pipeline::{self, QueuedJob};
use quote_generator::renderer::{RenderedJob, SceneOutput};
use quote_generator::{config, renderer};
use signal_hook::consts::{SIGINT, SIGTERM};
use signal_hook::iterator::Signals;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use tracing::{info};
use tracing_subscriber::EnvFilter;
use quote_generator::pipeline::spawn::{spawn_dequeue, spawn_encode_workers, spawn_publishers, spawn_scene_workers};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::from_default_env()
                .add_directive("quote_generator=info".parse()?),
        )
        .init();

    // Registered before anything else is spawned so an early signal is never
    // lost. A second signal hits the conditional handler and exits with 130;
    // the first wakes the iterator below and starts the graceful drain.
    let shutdown = Arc::new(AtomicBool::new(false));
    for sig in [SIGINT, SIGTERM] {
        signal_hook::flag::register_conditional_shutdown(sig, 130, shutdown.clone())?;
    }
    let mut signals = Signals::new([SIGINT, SIGTERM])?;

    // Tokio serves NATS I/O only. Entering it lets runtime-dependent init
    // (the metrics exporter) work from this synchronous main.
    let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build()?;
    let _guard = runtime.enter();

    let cfg = Arc::new(config::Config::from_env().map_err(|e| e.to_string())?);

    // Resolved before metrics and NATS so calibration measurements stay out of
    // the Prometheus series and no synthetic result reaches the results stream.
    let resolution = calibration::resolve(&cfg);
    let workers = resolution.workers;
    info!(
        "Calibration complete (source: {:?}); starting pipeline",
        resolution.source
    );
    info!(
        "Stage layout: scene workers: {}, GPU workers: {}, encode workers: {}, publishers: {}",
        workers.scene, workers.gpu, workers.encode, cfg.publish_conns
    );

    pipeline::metrics::init(cfg.metrics_addr.as_str())?;
    let batches = Arc::new(BatchControl::new(cfg.batch_max, cfg.batch_initial));

    // Scene->GPU and GPU->encode are bounded so finished scenes and multi-MB
    // pixel buffers cannot pile up. The other queues carry small payloads.
    let (job_tx, job_rx) = unbounded::<QueuedJob>();
    let (scene_tx, scene_rx) = bounded::<SceneOutput>(workers.gpu + 4);
    let (render_tx, render_rx) = bounded::<RenderedJob>(workers.encode + 2);
    let (publish_tx, publish_rx) = unbounded::<pipeline::EncodedJob>();
    let (recycle_tx, recycle_rx) = bounded::<BytesMut>(workers.scene + 2 * workers.encode + 4);
    let (scene_recycle_tx, scene_recycle_rx) = bounded::<vello::Scene>(16);

    // Shutdown cascades through channel closure, so the handle is not kept.
    renderer::RenderContext::new_configured(
        workers.gpu,
        cfg.allow_cpu,
        Some(scene_rx),
        Some(render_tx),
        Some(recycle_rx),
        Some(scene_recycle_tx),
        batches.clone(),
    ).expect("Failed to initialize GPU render context");

    spawn_scene_workers(workers.scene, &cfg, &job_rx, &scene_tx, &scene_recycle_rx, &batches)?;
    drop(job_rx);
    drop(scene_tx);
    drop(scene_recycle_rx);

    spawn_encode_workers(workers.encode, &render_rx, &publish_tx, &recycle_tx, &batches)?;
    drop(render_rx);
    drop(publish_tx);
    drop(recycle_tx);

    info!("Connecting to NATS at {}", cfg.nats_url);

    let jobs_published = Arc::new(AtomicU64::new(0));
    let publishers = spawn_publishers(&runtime, &cfg, &publish_rx, &jobs_published, &batches)?;
    drop(publish_rx);

    let dequeue = spawn_dequeue(&runtime, &cfg, &shutdown, job_tx.clone());

    // The controller keeps a `job_tx` clone for queue-depth sampling, so it
    // must be stopped and joined before shutdown drains the pipeline.
    let batch_stop = Arc::new(AtomicBool::new(false));
    let job_tx_batch = job_tx.clone();
    let batch_controller = batching::spawn_batch_controller(
        batches.clone(),
        batching::BatchHandles {
            jobs: jobs_published.clone(),
            job_len: Box::new(move || job_tx_batch.len()),
            stop: batch_stop.clone(),
        },
    );

    // The monitor holds a `job_tx` clone, so it must be stopped before the
    // drain or the stage teardown cascade never completes.
    let monitor_stop = Arc::new(AtomicBool::new(false));
    if resolution.expected_mps.is_some() {
        let job_tx_monitor = job_tx.clone();
        calibration::spawn_monitor(
            &resolution,
            &cfg,
            calibration::MonitorHandles {
                jobs: jobs_published.clone(),
                job_len: Box::new(move || job_tx_monitor.len()),
                stop: monitor_stop.clone(),
            },
        );
    }
    drop(job_tx);

    if let Some(sig) = signals.forever().next() {
        info!("Received signal {sig}, draining in-flight jobs (send again to force quit)...");
    }
    shutdown.store(true, Ordering::Relaxed);
    monitor_stop.store(true, Ordering::Relaxed);
    batch_stop.store(true, Ordering::Relaxed);
    let _ = batch_controller.join();

    let _ = runtime.block_on(dequeue);
    for publisher in publishers {
        let _ = publisher.join();
    }
    info!("Shutdown complete");

    Ok(())
}