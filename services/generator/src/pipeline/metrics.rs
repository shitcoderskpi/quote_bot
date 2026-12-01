//! Per-stage latency metrics.
//!
//! Every `record_stage` call updates cumulative sum/count atomics, which feed
//! calibration and the drift monitor and work without a Prometheus recorder.
//! Once the exporter is installed, the same call also records into a
//! histogram. Set `METRICS_ADDR=""` to disable the exporter endpoint.
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::OnceLock;
use std::time::Instant;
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
static STAGE_HISTOGRAMS: OnceLock<HashMap<&'static str, ::metrics::Histogram>> = OnceLock::new();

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

pub fn record_stage(stage: &'static str, start: Instant) {
    let elapsed_ns = start.elapsed().as_nanos() as u64;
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
    STAGES
        .iter()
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

    if addr.is_empty() {
        info!("METRICS_ADDR empty, metrics endpoint disabled");
        return Ok(());
    }

    let sock: std::net::SocketAddr = addr
        .parse()
        .map_err(|e| format!("invalid METRICS_ADDR '{}': {}", addr, e))?;

    metrics_exporter_prometheus::PrometheusBuilder::new()
        .with_http_listener(sock)
        .install()?;
    info!("Prometheus metrics served on http://{}", sock);

    let _ = STAGE_HISTOGRAMS.set(
        STAGES
            .iter()
            .map(|(name, _)| (*name, ::metrics::histogram!(*name)))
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