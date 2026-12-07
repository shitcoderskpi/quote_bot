// Copyright 2026 The Quotehuna Authors
// SPDX-License-Identifier: Apache-2.0

//! Per-stage latency metrics.
//!
//! Every `record_stage` call updates cumulative sum/count atomics, which feed
//! calibration and the drift monitor and work without a Prometheus recorder.
//! Once the exporter is installed, the same call also records into a
//! histogram. Set `METRICS_ADDR=""` to disable the exporter endpoint.
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::OnceLock;
use std::time::{Duration, Instant};
use tracing::info;

/// Stage latency histograms in pipeline order, recorded in seconds.
const STAGES: &[(&str, &str)] = &[
    ("gen_decode", "Protobuf decode of the incoming QuoteRequest"),
    ("gen_template", "Steel template render into a node tree"),
    ("gen_layout", "Taffy layout computation"),
    ("gen_scene", "Vello scene construction from the node tree"),
    ("gen_gpu", "GPU render + readback of pixels (service time, no queue wait)"),
    ("gen_webp", "WebP lossless encode of rendered pixels"),
    ("gen_pb", "Protobuf encode of the ResultImage"),
    ("gen_compress", "zstd compression of the result payload"),
    ("gen_decompress", "zstd decompression of the incoming job"),
    ("gen_enqueue", "NATS publish of the result"),
    ("gen_job_total", "End-to-end job latency (dequeue to enqueue)"),
];

/// Cached handles avoid the registry lookup `histogram!(name)` does per call.
static STAGE_HISTOGRAMS: OnceLock<HashMap<&'static str, metrics::Histogram>> = OnceLock::new();
static BATCH_HISTOGRAMS: OnceLock<HashMap<&'static str, metrics::Histogram>> = OnceLock::new();

struct StageStats {
    /// (sum_ns, count) per stage, indexed like `STAGES`.
    totals: Vec<(AtomicU64, AtomicU64)>,
    slots: HashMap<&'static str, usize>,
}

static STAGE_STATS: OnceLock<StageStats> = OnceLock::new();

fn stage_stats() -> &'static StageStats {
    STAGE_STATS.get_or_init(|| StageStats {
        totals: STAGES.iter().map(|_| (AtomicU64::new(0), AtomicU64::new(0))).collect(),
        slots: STAGES.iter().enumerate().map(|(i, (name, _))| (*name, i)).collect(),
    })
}

/// Records the number of events a stage pulled in one batch.
pub fn record_batch(stage: &'static str, len: usize) {
    if let Some(histogram) = BATCH_HISTOGRAMS.get().and_then(|m| m.get(stage)) {
        histogram.record(len as f64);
    }
}

pub fn record_stage(stage: &'static str, start: Instant) {
    record_stage_elapsed(stage, start.elapsed());
}

/// Records a stage duration measured in bulk. The publisher uses this to
/// charge one batch publish to each job it covered.
pub fn record_stage_elapsed(stage: &'static str, elapsed: Duration) {
    let elapsed_ns = elapsed.as_nanos().min(u64::MAX as u128) as u64;
    let stats = stage_stats();
    if let Some(&slot) = stats.slots.get(stage) {
        let (sum, count) = &stats.totals[slot];
        sum.fetch_add(elapsed_ns, Ordering::Relaxed);
        count.fetch_add(1, Ordering::Relaxed);
    }
    if let Some(histogram) = STAGE_HISTOGRAMS.get().and_then(|m| m.get(stage)) {
        histogram.record(elapsed_ns as f64 / 1e9);
    }
}

/// Cumulative (stage, sum_ns, count) per stage. Diff two snapshots with
/// `window_means` to get means over the interval between them.
pub fn all_stage_stats() -> Vec<(&'static str, u64, u64)> {
    let stats = stage_stats();
    STAGES.iter()
        .zip(&stats.totals)
        .map(|((name, _), (sum, count))| (*name, sum.load(Ordering::Relaxed), count.load(Ordering::Relaxed)))
        .collect()
}

/// Mean stage latency in nanoseconds between two snapshots; stages with no
/// samples in the interval are omitted.
pub fn window_means(
    before: &[(&'static str, u64, u64)],
    after: &[(&'static str, u64, u64)],
) -> Vec<(&'static str, f64)> {
    before
        .iter()
        .zip(after)
        .filter_map(|(&(name, sum0, count0), &(_, sum1, count1))| {
            let count = count1.saturating_sub(count0);
            if count == 0 {
                return None;
            }
            Some((name, sum1.saturating_sub(sum0) as f64 / count as f64))
        })
        .collect()
}

pub fn stage_name(name: &str) -> Option<&'static str> {
    STAGES.iter().find(|(n, _)| *n == name).map(|(n, _)| *n)
}

/// Starts the Prometheus exporter on `addr` inside the current tokio runtime.
/// An empty `addr` disables the exporter.
pub fn init(addr: &str) -> Result<(), Box<dyn std::error::Error>> {
    for (name, desc) in STAGES {
        metrics::describe_histogram!(*name, *desc);
    }
    metrics::describe_counter!("generator_jobs_total", "Jobs processed successfully");
    metrics::describe_counter!("generator_failures_total", "Jobs that failed processing");
    metrics::describe_counter!(
        "generator_error_results_total",
        "Failed jobs reported back to the caller as an error result"
    );
    metrics::describe_counter!(
        "generator_user_errors_total",
        "Failed jobs caused by the request itself"
    );
    metrics::describe_gauge!(
        "generator_batch_factor",
        "Current SEDA batching factor for a stage"
    );
    metrics::describe_gauge!(
        "generator_ingress_queue_depth",
        "Jobs waiting in the ingress queue"
    );
    metrics::describe_histogram!(
        "generator_stage_batch_size",
        "Events pulled in one batch by a stage"
    );

    if addr.is_empty() {
        info!("METRICS_ADDR empty, metrics endpoint disabled");
        return Ok(());
    }

    let sock: std::net::SocketAddr = addr
        .parse()
        .map_err(|e| format!("invalid METRICS_ADDR '{}': {}", addr, e))?;

    metrics_exporter_prometheus::PrometheusBuilder::new()
        .with_http_listener(sock)
        .set_buckets_for_metric(
            metrics_exporter_prometheus::Matcher::Full("generator_stage_batch_size".to_owned()),
            &[1.0, 2.0, 4.0, 8.0, 16.0, 32.0, 64.0, 128.0],
        )?
        .install()?;
    info!("Prometheus metrics served on http://{}", sock);

    let _ = STAGE_HISTOGRAMS.set(
        STAGES
            .iter()
            .map(|(name, _)| (*name, metrics::histogram!(*name)))
            .collect(),
    );
    let _ = BATCH_HISTOGRAMS.set(
        ["scene", "gpu", "encode", "publish"]
            .into_iter()
            .map(|name| {
                (
                    name,
                    metrics::histogram!("generator_stage_batch_size", "stage" => name),
                )
            })
            .collect(),
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_means_diffs_snapshots_and_skips_idle_stages() {
        let before = [("gen_webp", 100, 2), ("gen_gpu", 50, 5)];
        let after = [("gen_webp", 700, 5), ("gen_gpu", 50, 5)];
        let means = window_means(&before, &after);
        assert_eq!(means, vec![("gen_webp", 200.0)]);
    }
}