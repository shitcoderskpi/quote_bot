// Copyright 2026 The Quotehuna Authors
// SPDX-License-Identifier: Apache-2.0

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use crossbeam_channel::{Receiver, Sender};
use prost::bytes::BytesMut;
use tracing::error;
use crate::{config, nats_queue, pipeline};
use crate::pipeline::batching::{recv_batch, BatchControl, Stage};
use crate::pipeline::{EncodeStage, QueuedJob, SceneStage};
use crate::renderer::{JobAck, RenderedJob, SceneOutput};
use async_nats::jetstream::AckKind;

pub fn spawn_scene_workers(
    count: usize,
    cfg: &Arc<config::Config>,
    job_rx: &Receiver<QueuedJob>,
    scene_tx: &Sender<SceneOutput>,
    scene_recycle_rx: &Receiver<vello::Scene>,
    batches: &Arc<BatchControl>,
) -> std::io::Result<()> {
    for i in 0..count {
        let cfg = cfg.clone();
        let job_rx = job_rx.clone();
        let scene_tx = scene_tx.clone();
        let scene_recycle_rx = scene_recycle_rx.clone();
        let batches = batches.clone();
        std::thread::Builder::new()
            .name(format!("scene-{i}"))
            .spawn(move || match SceneStage::new(cfg, Some(scene_recycle_rx)) {
                Ok(stage) => stage.run(job_rx, scene_tx, batches),
                Err(e) => {
                    error!("Failed to build scene worker: {}", e);
                    std::process::exit(1);
                }
            })?;
    }
    Ok(())
}

pub fn spawn_encode_workers(
    count: usize,
    render_rx: &Receiver<RenderedJob>,
    publish_tx: &Sender<pipeline::EncodedJob>,
    recycle_tx: &Sender<BytesMut>,
    batches: &Arc<BatchControl>,
) -> std::io::Result<()> {
    for i in 0..count {
        let render_rx = render_rx.clone();
        let publish_tx = publish_tx.clone();
        let recycle_tx = recycle_tx.clone();
        let batches = batches.clone();
        std::thread::Builder::new()
            .name(format!("encode-{i}"))
            .spawn(move || EncodeStage::new().run(render_rx, publish_tx, recycle_tx, batches))?;
    }
    Ok(())
}

pub fn spawn_publishers(
    runtime: &tokio::runtime::Runtime,
    cfg: &Arc<config::Config>,
    publish_rx: &Receiver<pipeline::EncodedJob>,
    jobs_published: &Arc<AtomicU64>,
    batches: &Arc<BatchControl>,
) -> std::io::Result<Vec<JoinHandle<()>>> {
    let handle = runtime.handle().clone();
    (0..cfg.publish_conns)
        .map(|i| {
            let publish_rx = publish_rx.clone();
            let cfg = cfg.clone();
            let handle = handle.clone();
            let jobs_published = jobs_published.clone();
            let batches = batches.clone();
            std::thread::Builder::new()
                .name(format!("publish-{i}"))
                .spawn(move || {
                    let mut queue = match handle.block_on(nats_queue::NatsQueue::connect(cfg.nats_url.as_str())) {
                        Ok(q) => q,
                        Err(e) => {
                            error!("Failed to connect to NATS for publishing: {}", e);
                            std::process::exit(1);
                        }
                    };
                    while let Some(batch) = recv_batch(&publish_rx, batches.factor(Stage::Publish)) {
                        pipeline::metrics::record_batch(Stage::Publish.name(), batch.len());
                        let payloads: Vec<_> = batch.iter().map(|encoded| encoded.payload.clone()).collect();
                        let t = Instant::now();
                        let results = handle.block_on(queue.enqueue_batch(cfg.results_queue.as_str(), &payloads));
                        // Publish latency is observed per batch; charge an
                        // equal share to every job so completion counts and
                        // the batching controller stay in job units.
                        let per_job = t.elapsed() / payloads.len().max(1) as u32;
                        for (encoded, res) in batch.into_iter().zip(results) {
                            pipeline::metrics::record_stage_elapsed("gen_enqueue", per_job);
                            match res {
                                Ok(()) => {
                                    let mut dead_letter_ok = true;
                                    if encoded.dead_letter {
                                        if let Some(source) = encoded.ack.as_ref() {
                                            if let Err(e) = handle.block_on(queue.enqueue(
                                                cfg.dead_letter_queue.as_str(),
                                                source.payload.clone(),
                                            )) {
                                                error!("Failed to enqueue dead-letter job: {}", e);
                                                dead_letter_ok = false;
                                            }
                                        }
                                    }
                                    if let Some(source) = encoded.ack {
                                        if dead_letter_ok {
                                            if let Err(e) = handle.block_on(async { source.acker.ack().await }) {
                                                error!("Failed to acknowledge completed job: {}", e);
                                            }
                                        } else {
                                            let _ = handle.block_on(async {
                                                source.acker.ack_with(AckKind::Nak(Some(Duration::from_secs(5)))).await
                                            });
                                        }
                                    }
                                    pipeline::metrics::record_stage("gen_job_total", encoded.job_start);
                                    metrics::counter!("generator_jobs_total").increment(1);
                                    jobs_published.fetch_add(1, Ordering::Relaxed);
                                }
                                Err(e) => {
                                    metrics::counter!("generator_failures_total").increment(1);
                                    error!("Failed to enqueue result: {}", e);
                                    if let Some(source) = encoded.ack {
                                        let _ = handle.block_on(async {
                                            source.acker.ack_with(AckKind::Nak(Some(Duration::from_secs(5)))).await
                                        });
                                    }
                                }
                            }
                        }
                    }
                })
        })
        .collect()
}

pub fn spawn_dequeue(
    runtime: &tokio::runtime::Runtime,
    cfg: &Arc<config::Config>,
    shutdown: &Arc<AtomicBool>,
    job_tx: Sender<QueuedJob>,
) -> tokio::task::JoinHandle<()> {
    let cfg = cfg.clone();
    let shutdown = shutdown.clone();
    runtime.spawn(async move {
        let mut queue = match nats_queue::NatsQueue::connect(cfg.nats_url.as_str()).await {
            Ok(q) => q,
            Err(e) => {
                error!("Failed to connect to NATS for dequeue: {}", e);
                std::process::exit(1);
            }
        };
        while !shutdown.load(Ordering::Relaxed) {
            match queue.dequeue_batch(cfg.queue_name.as_str(), cfg.batch_max).await {
                Ok(payloads) if !payloads.is_empty() => {
                    let job_start = Instant::now();
                    for incoming in payloads {
                        let job = QueuedJob {
                            payload: incoming.payload.clone(),
                            job_start,
                            ack: Some(JobAck {
                                payload: incoming.payload,
                                req_id: incoming.req_id,
                                acker: incoming.acker,
                            }),
                        };
                        if job_tx.send(job).is_err() {
                            return;
                        }
                    }
                }
                Ok(_) => tokio::time::sleep(Duration::from_millis(5)).await,
                Err(e) => error!("Error getting job: {}", e),
            }
        }
    })
}