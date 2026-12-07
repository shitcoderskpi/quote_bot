// Copyright 2026 The Quotehuna Authors
// SPDX-License-Identifier: Apache-2.0

//! Per-stage event batching and the SEDA-style batching controller.
//!
//! A stage thread pulls up to its current batch factor from its incoming
//! queue, processes each event, and enqueues downstream results immediately.
//!
//! The factor follows the batching controller of Welsh et al., "SEDA: An
//! Architecture for Well-Conditioned, Scalable Internet Services" (SOSP 2001):
//! it watches only each stage's smoothed output rate, looks for the smallest
//! factor that still sustains throughput (a larger batch only adds response
//! time), and snaps back to the maximum when a saturated stream goes quiet.
//! Latency is logged for context but is never a control signal.
//!
//! The paper does not specify step sizes, tolerances or sampling, so this
//! module fills them in as a probing hill climber:
//!
//! * A move is a *probe*, judged on the first full window run at the new
//!   factor. An increase must beat the smoothed rate from before the move; a
//!   decrease must stay within tolerance of the *peak* rate, so tolerated
//!   losses cannot compound step after step.
//! * The step doubles while moves are accepted and halves on overshoot, so a
//!   stage converges in O(log max) probes rather than O(max).
//! * Consecutive failed probes back off exponentially, and a large shift in
//!   the output rate cancels the backoff.
//! * A window in which the queue is not backed up measures demand rather than
//!   capacity, so it undoes any unvalidated probe instead of judging it.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::thread::JoinHandle;
use std::time::Duration;

use crossbeam_channel::Receiver;
use tracing::info;

use super::metrics::{all_stage_stats, window_means};

const TICK: Duration = Duration::from_secs(1);
const WINDOW_TICKS: usize = 5;
const WINDOW_SECS: f64 = (WINDOW_TICKS as u64 * TICK.as_secs()) as f64;
const WINDOW_SATURATED_SAMPLES: usize = 3;
const MIN_COMPLETIONS: u64 = 10;

/// Weight of the newest window in the smoothed output rate.
const RATE_SMOOTHING: f64 = 0.5;
/// A steady-state window this far from the smoothed rate means the workload
/// changed; what was learned about the old regime (baseline, peak, backoff)
/// is dropped.
const RATE_SHIFT_FRACTION: f64 = 0.2;
/// Throughput must improve by this much for an upward probe to be accepted.
const IMPROVE_TOLERANCE: f64 = 0.05;
/// Throughput may fall this far below the peak when probing smaller.
const REGRESS_TOLERANCE: f64 = 0.03;
/// Windows to wait after an accepted move or the first failed probe.
const PROBE_COOLDOWN: u32 = 1;
/// The wait after repeated failures doubles up to `PROBE_COOLDOWN << this`.
const MAX_BACKOFF_SHIFT: u32 = 3;
/// A saturated previous window followed by this much lower output is a load
/// drop; the factor resets to its maximum, as in the SEDA controller.
const LOAD_DROP_FRACTION: f64 = 0.5;
pub(crate) const DEFAULT_MAX_BATCH_FACTOR: usize = 32;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Stage {
    Scene,
    Gpu,
    Encode,
    Publish,
}

impl Stage {
    pub const ALL: [Stage; 4] = [Stage::Scene, Stage::Gpu, Stage::Encode, Stage::Publish];
    pub const COUNT: usize = Self::ALL.len();

    pub const fn index(self) -> usize {
        self as usize
    }

    pub const fn name(self) -> &'static str {
        match self {
            Stage::Scene => "scene",
            Stage::Gpu => "gpu",
            Stage::Encode => "encode",
            Stage::Publish => "publish",
        }
    }

    /// The per-stage completion metric used as the stage output rate.
    const fn metric(self) -> &'static str {
        match self {
            Stage::Scene => "gen_scene",
            Stage::Gpu => "gen_gpu",
            Stage::Encode => "gen_webp",
            Stage::Publish => "gen_enqueue",
        }
    }
}

/// Shared, lock-free batch factors read by every stage worker.
#[derive(Debug)]
pub struct BatchControl {
    factors: [AtomicUsize; Stage::COUNT],
    max: usize,
}

impl BatchControl {
    pub fn new(max: usize, initial: usize) -> Self {
        let max = max.max(1);
        let initial = initial.clamp(1, max);
        Self {
            factors: std::array::from_fn(|_| AtomicUsize::new(initial)),
            max,
        }
    }

    pub fn factor(&self, stage: Stage) -> usize {
        self.factors[stage.index()].load(Ordering::Relaxed)
    }

    pub fn set_factor(&self, stage: Stage, factor: usize) {
        let factor = factor.clamp(1, self.max);
        self.factors[stage.index()].store(factor, Ordering::Relaxed);
        record_factor(stage, factor);
    }

    pub fn max(&self) -> usize {
        self.max
    }

    fn reset_to_max(&self) {
        for stage in Stage::ALL {
            self.set_factor(stage, self.max);
        }
    }
}

impl Default for BatchControl {
    fn default() -> Self {
        Self::new(DEFAULT_MAX_BATCH_FACTOR, 1)
    }
}

/// Blocks for the first event, then drains up to `max - 1` more without
/// waiting, replacing the contents of `buf`. Returns `false` once the channel
/// is disconnected and empty.
///
/// This is the allocation-free form for stage loops: keep one buffer per
/// worker and `drain(...)` it after each call. A factor of one behaves exactly
/// like a plain `recv()` loop.
pub fn recv_batch_into<T>(rx: &Receiver<T>, buf: &mut Vec<T>, max: usize) -> bool {
    buf.clear();
    let Ok(first) = rx.recv() else {
        return false;
    };
    let extra = max.saturating_sub(1);
    // Size for what is actually queued, not for the factor: a large factor on
    // a quiet queue must not cost a large allocation per event.
    buf.reserve(1 + rx.len().min(extra));
    buf.push(first);
    buf.extend(rx.try_iter().take(extra));
    true
}

/// Convenience wrapper around [`recv_batch_into`] that allocates a new batch.
pub fn recv_batch<T>(rx: &Receiver<T>, max: usize) -> Option<Vec<T>> {
    let mut batch = Vec::new();
    recv_batch_into(rx, &mut batch, max).then_some(batch)
}

pub struct BatchHandles {
    /// Published jobs, used to detect a sudden drop in load.
    pub jobs: Arc<AtomicU64>,
    /// Current depth of the ingress job queue.
    pub job_len: Box<dyn Fn() -> usize + Send>,
    /// Set on shutdown so the controller stops holding its `job_tx` clone.
    pub stop: Arc<AtomicBool>,
}

pub fn spawn_batch_controller(control: Arc<BatchControl>, handles: BatchHandles) -> JoinHandle<()> {
    std::thread::Builder::new()
        .name("batch-controller".to_owned())
        .spawn(move || BatchController::new(control).run(handles))
        .expect("spawn batching controller")
}

#[derive(Clone, Copy, Debug)]
struct Sample {
    /// Stage completions per second: the only control input.
    rate: f64,
    /// Mean service time of the stage itself, for diagnostics only.
    latency: f64,
    /// Mean end-to-end latency, for diagnostics only.
    e2e: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Direction {
    Increase,
    Decrease,
}

impl Direction {
    fn opposite(self) -> Self {
        match self {
            Direction::Increase => Direction::Decrease,
            Direction::Decrease => Direction::Increase,
        }
    }
}

/// A move awaiting its verdict from the next window.
#[derive(Clone, Copy, Debug)]
struct Probe {
    from: usize,
    /// Smoothed rate at `from`, measured before the move.
    baseline: f64,
    direction: Direction,
}

/// Hill climber for one stage. It sees only the output rate, so latency
/// cannot influence it.
#[derive(Debug)]
struct StageTuner {
    factor: usize,
    direction: Direction,
    /// Size of the next move: doubles on acceptance, halves on overshoot.
    step: usize,
    probe: Option<Probe>,
    /// Smoothed rate at the current factor, from windows with no probe live.
    baseline: Option<f64>,
    /// Highest smoothed `baseline` since the last re-seed. A decrease is
    /// judged against it, so a tolerated loss per step cannot add up to a large
    /// one. It never decays: a stale peak after a slow capacity decline only
    /// stops further decreases, while a rate shift, an idle window or a load
    /// drop re-seeds it.
    peak: f64,
    /// Windows to hold still before the next probe.
    wait: u32,
    /// Consecutive probes that failed at the finest step; drives the backoff.
    rejects: u32,
}

impl StageTuner {
    fn new(factor: usize, max: usize) -> Self {
        Self {
            factor,
            direction: if factor >= max && max > 1 {
                Direction::Decrease
            } else {
                Direction::Increase
            },
            step: 1,
            probe: None,
            baseline: None,
            peak: 0.0,
            wait: 0,
            rejects: 0,
        }
    }

    fn reset(&mut self, factor: usize, max: usize) {
        *self = Self::new(factor, max);
    }

    /// Feeds one saturated window's output rate. Returns the new factor when
    /// the window changed it.
    fn observe(&mut self, rate: f64, max: usize) -> Option<usize> {
        match self.probe.take() {
            Some(probe) => self.judge(probe, rate, max),
            None => self.hold(rate, max),
        }
    }

    /// Throughput is demand-limited or unmeasured, so nothing learned from it
    /// can be trusted: forget the baseline and undo any unvalidated move.
    fn pause(&mut self) -> Option<usize> {
        self.baseline = None;
        let probe = self.probe.take()?;
        self.factor = probe.from;
        Some(probe.from)
    }

    /// Verdict on a probe, using the clean window that just ran at the new
    /// factor (the factor only changes at window boundaries).
    fn judge(&mut self, probe: Probe, rate: f64, max: usize) -> Option<usize> {
        let moved = probe.from.abs_diff(self.factor);
        let accepted = match probe.direction {
            Direction::Increase => rate >= probe.baseline * (1.0 + IMPROVE_TOLERANCE),
            Direction::Decrease => rate >= self.peak * (1.0 - REGRESS_TOLERANCE),
        };

        if accepted {
            self.baseline = Some(rate);
            self.step = (moved * 2).min((max / 4).max(1));
            self.rejects = 0;
            self.wait = PROBE_COOLDOWN;
            return None;
        }

        self.factor = probe.from;
        if moved > 1 {
            // Overshot: retry the same way with a smaller step. The baseline
            // at `from` is still valid, so there is nothing to wait for.
            self.step = moved / 2;
            self.wait = 0;
        } else {
            // Even the finest step failed: try the other way, and probe less
            // often while nothing works.
            self.step = 1;
            self.direction = probe.direction.opposite();
            self.rejects += 1;
            self.wait = PROBE_COOLDOWN << (self.rejects - 1).min(MAX_BACKOFF_SHIFT);
        }
        Some(self.factor)
    }

    /// A window with no probe in flight: refine the baseline, then maybe probe.
    fn hold(&mut self, rate: f64, max: usize) -> Option<usize> {
        let Some(prev) = self.baseline else {
            self.baseline = Some(rate);
            self.peak = rate;
            return None;
        };

        if prev <= 0.0 || (rate / prev - 1.0).abs() > RATE_SHIFT_FRACTION {
            self.baseline = Some(rate);
            self.peak = rate;
            self.rejects = 0;
            self.wait = 0;
            return None;
        }

        let baseline = prev + (rate - prev) * RATE_SMOOTHING;
        self.baseline = Some(baseline);
        self.peak = self.peak.max(baseline);

        if self.wait > 0 {
            self.wait -= 1;
            return None;
        }
        self.start_probe(baseline, max)
    }

    fn start_probe(&mut self, baseline: f64, max: usize) -> Option<usize> {
        if self.factor <= 1 {
            self.direction = Direction::Increase;
        } else if self.factor >= max {
            self.direction = Direction::Decrease;
        }

        let next = match self.direction {
            Direction::Increase => (self.factor + self.step).min(max),
            Direction::Decrease => self.factor.saturating_sub(self.step).max(1),
        };
        if next == self.factor {
            return None;
        }

        self.probe = Some(Probe {
            from: self.factor,
            baseline,
            direction: self.direction,
        });
        self.factor = next;
        Some(next)
    }
}

/// What a closed window says about the offered load.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Load {
    /// Queue backed up and work flowing: output rate is the stage capacity.
    Saturated,
    /// Demand-limited or stalled: the output rate says nothing about capacity.
    Idle,
    /// A saturated stream went quiet; `from` is the previous output rate.
    Dropped { from: f64 },
}

#[derive(Default)]
struct LoadMonitor {
    prev_rate: Option<f64>,
    prev_saturated: bool,
}

impl LoadMonitor {
    fn close_window(&mut self, rate: f64, saturated: bool) -> Load {
        let load = if load_dropped(self.prev_saturated, saturated, self.prev_rate, rate) {
            Load::Dropped {
                from: self.prev_rate.unwrap_or_default(),
            }
        } else if saturated && rate > 0.0 {
            Load::Saturated
        } else {
            Load::Idle
        };
        self.prev_rate = Some(rate);
        self.prev_saturated = saturated;
        load
    }
}

struct BatchController {
    control: Arc<BatchControl>,
    tuners: [StageTuner; Stage::COUNT],
    load: LoadMonitor,
}

impl BatchController {
    fn new(control: Arc<BatchControl>) -> Self {
        let max = control.max();
        let tuners = Stage::ALL.map(|stage| StageTuner::new(control.factor(stage), max));
        Self {
            control,
            tuners,
            load: LoadMonitor::default(),
        }
    }

    fn run(mut self, handles: BatchHandles) {
        let BatchHandles {
            jobs,
            job_len,
            stop,
        } = handles;

        for stage in Stage::ALL {
            record_factor(stage, self.control.factor(stage));
        }

        let mut jobs_prev = jobs.load(Ordering::Relaxed);
        let mut stats_prev = all_stage_stats();

        loop {
            let mut backed_up = 0usize;
            for _ in 0..WINDOW_TICKS {
                if stop.load(Ordering::Relaxed) {
                    info!("Batch controller stopped");
                    return;
                }
                std::thread::sleep(TICK);
                let queued = job_len();
                metrics::gauge!("generator_ingress_queue_depth").set(queued as f64);
                backed_up += usize::from(queued > 0);
            }

            let jobs_now = jobs.load(Ordering::Relaxed);
            let stats_now = all_stage_stats();
            let rate = jobs_now.saturating_sub(jobs_prev) as f64 / WINDOW_SECS;

            match self
                .load
                .close_window(rate, backed_up >= WINDOW_SATURATED_SAMPLES)
            {
                Load::Dropped { from } => {
                    let max = self.reset_for_load_drop();
                    info!(
                        "Batch factors reset to maximum {} after load dropped from {:.1} to {:.1} msg/s",
                        max, from, rate,
                    );
                }
                Load::Saturated => {
                    let samples = stage_samples(&stats_prev, &stats_now, WINDOW_SECS);
                    self.observe_window(&samples);
                }
                Load::Idle => self.observe_window(&[None; Stage::COUNT]),
            }

            jobs_prev = jobs_now;
            stats_prev = stats_now;
        }
    }

    /// A saturated stream that suddenly goes quiet is a load drop rather than
    /// an idle blip. The SEDA controller reacts by making batching maximal:
    /// on an idle queue a large factor only drains what is actually there.
    fn reset_for_load_drop(&mut self) -> usize {
        let max = self.control.max();
        self.control.reset_to_max();
        for tuner in &mut self.tuners {
            tuner.reset(max, max);
        }
        max
    }

    /// Advances every stage by one window. A stage without a sample (too few
    /// completions, or an idle window) is paused rather than skipped.
    fn observe_window(&mut self, samples: &[Option<Sample>; Stage::COUNT]) {
        let max = self.control.max();
        for stage in Stage::ALL {
            let old = self.control.factor(stage);
            let sample = samples[stage.index()];
            let tuner = &mut self.tuners[stage.index()];
            if tuner.factor != old {
                // Someone else moved the factor; start over from there.
                tuner.reset(old, max);
            }
            let change = match sample {
                Some(sample) => tuner.observe(sample.rate, max),
                None => tuner.pause(),
            };
            if let Some(new) = change {
                self.apply(stage, old, new, sample);
            }
        }
    }

    fn apply(&self, stage: Stage, old: usize, new: usize, sample: Option<Sample>) {
        self.control.set_factor(stage, new);
        match sample {
            Some(sample) => info!(
                "Batch factor for {}: {} -> {} ({:.1} events/s, stage {:.2}ms, e2e {:.0}ms)",
                stage.name(),
                old,
                new,
                sample.rate,
                sample.latency / 1e6,
                sample.e2e / 1e6,
            ),
            None => info!(
                "Batch factor for {}: {} -> {} (probe abandoned, no saturated sample)",
                stage.name(),
                old,
                new,
            ),
        }
    }
}

/// Returns true when a saturated previous window is followed by a quiet one
/// with sharply lower throughput.
fn load_dropped(
    prev_saturated: bool,
    saturated_now: bool,
    prev_rate: Option<f64>,
    rate: f64,
) -> bool {
    prev_saturated
        && !saturated_now
        && prev_rate.is_some_and(|p| p > 0.0 && rate < p * LOAD_DROP_FRACTION)
}

type StageStat = (&'static str, u64, u64);

/// Builds one sample per stage from the metric window. Stages without enough
/// completions are skipped so idle traffic cannot drive the controller.
fn stage_samples(
    before: &[StageStat],
    after: &[StageStat],
    window_secs: f64,
) -> [Option<Sample>; Stage::COUNT] {
    let means = window_means(before, after);
    let mean_of = |name: &str| {
        means
            .iter()
            .find(|(n, _)| *n == name)
            .map(|(_, mean)| *mean)
    };
    let e2e = mean_of("gen_job_total");

    Stage::ALL.map(|stage| {
        let metric = stage.metric();
        let completions = stage_count(after, metric).saturating_sub(stage_count(before, metric));
        if completions < MIN_COMPLETIONS {
            return None;
        }
        let latency = mean_of(metric).unwrap_or(0.0);
        Some(Sample {
            rate: completions as f64 / window_secs,
            latency,
            e2e: e2e.unwrap_or(latency),
        })
    })
}

fn stage_count(stats: &[StageStat], name: &str) -> u64 {
    stats
        .iter()
        .find(|(stage, _, _)| *stage == name)
        .map_or(0, |(_, _, count)| *count)
}

fn record_factor(stage: Stage, factor: usize) {
    metrics::gauge!("generator_batch_factor", "stage" => stage.name()).set(factor as f64);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crossbeam_channel::unbounded;

    fn sample(rate: f64, stage_ms: f64, e2e_ms: f64) -> Sample {
        Sample {
            rate,
            latency: stage_ms * 1e6,
            e2e: e2e_ms * 1e6,
        }
    }

    /// Only the scene stage carries a sample; the others are idle.
    fn scene_only(rate: f64) -> [Option<Sample>; Stage::COUNT] {
        [Some(sample(rate, 5.0, 10.0)), None, None, None]
    }

    /// Runs the controller against a throughput curve: each window measures
    /// the plant at the factor that was in force during it. Returns the factor
    /// in force after each window.
    fn drive(
        max: usize,
        initial: usize,
        windows: usize,
        plant: impl Fn(usize) -> f64,
    ) -> Vec<usize> {
        let control = Arc::new(BatchControl::new(max, initial));
        let mut controller = BatchController::new(control.clone());
        (0..windows)
            .map(|_| {
                controller.observe_window(&scene_only(plant(control.factor(Stage::Scene))));
                control.factor(Stage::Scene)
            })
            .collect()
    }

    fn changes(trace: &[usize]) -> usize {
        trace.windows(2).filter(|w| w[0] != w[1]).count()
    }

    #[test]
    fn recv_batch_drains_up_to_the_limit() {
        let (tx, rx) = unbounded();
        for i in 0..5 {
            tx.send(i).unwrap();
        }
        assert_eq!(recv_batch(&rx, 3).unwrap(), vec![0, 1, 2]);
        assert_eq!(recv_batch(&rx, 10).unwrap(), vec![3, 4]);
    }

    #[test]
    fn recv_batch_returns_a_partial_batch_and_then_none() {
        let (tx, rx) = unbounded();
        tx.send("only").unwrap();
        drop(tx);
        assert_eq!(recv_batch(&rx, 8).unwrap(), vec!["only"]);
        assert!(recv_batch(&rx, 8).is_none());
    }

    #[test]
    fn recv_batch_treats_a_zero_factor_as_one() {
        let (tx, rx) = unbounded();
        tx.send(1).unwrap();
        tx.send(2).unwrap();
        assert_eq!(recv_batch(&rx, 0).unwrap(), vec![1]);
    }

    #[test]
    fn recv_batch_into_reuses_the_buffer_and_reports_disconnect() {
        let (tx, rx) = unbounded();
        for i in 0..5 {
            tx.send(i).unwrap();
        }
        let mut buf = Vec::new();
        assert!(recv_batch_into(&rx, &mut buf, 3));
        assert_eq!(buf, [0, 1, 2]);
        let capacity = buf.capacity();

        assert!(recv_batch_into(&rx, &mut buf, 48));
        assert_eq!(buf, [3, 4], "previous contents are replaced");
        assert_eq!(
            buf.capacity(),
            capacity,
            "no reallocation for a smaller batch"
        );

        drop(tx);
        assert!(!recv_batch_into(&rx, &mut buf, 48));
        assert!(buf.is_empty());
    }

    #[test]
    fn recv_batch_sizes_the_buffer_for_the_queue_not_the_factor() {
        let (tx, rx) = unbounded();
        tx.send(1).unwrap();
        let batch = recv_batch(&rx, DEFAULT_MAX_BATCH_FACTOR).unwrap();
        assert!(batch.capacity() < DEFAULT_MAX_BATCH_FACTOR);
    }

    #[test]
    fn controller_increases_after_a_profitable_probe() {
        let control = Arc::new(BatchControl::new(8, 1));
        let mut controller = BatchController::new(control.clone());

        controller.observe_window(&scene_only(100.0));
        controller.observe_window(&scene_only(100.0));
        assert_eq!(control.factor(Stage::Scene), 2);

        // The probe window runs at the new factor and is judged on its own,
        // not diluted by the window before it.
        controller.observe_window(&scene_only(110.0));
        assert_eq!(control.factor(Stage::Scene), 2, "accepted probe stays");

        // One window settles the baseline, the next starts a doubled step.
        for _ in 0..2 {
            controller.observe_window(&scene_only(110.0));
        }
        assert_eq!(control.factor(Stage::Scene), 4, "next probe starts");
    }

    #[test]
    fn controller_reverts_an_unprofitable_increase() {
        let control = Arc::new(BatchControl::new(8, 1));
        let mut controller = BatchController::new(control.clone());

        controller.observe_window(&scene_only(100.0));
        controller.observe_window(&scene_only(100.0));
        assert_eq!(control.factor(Stage::Scene), 2);

        controller.observe_window(&scene_only(90.0));
        assert_eq!(control.factor(Stage::Scene), 1);
    }

    #[test]
    fn an_overshooting_step_is_refined_not_abandoned() {
        // Throughput grows up to 6 and is flat beyond. A doubled step from 4
        // lands on 8, which gains nothing; the climber must retry smaller
        // from 4 and find 6 rather than give up on going up.
        let trace = drive(48, 1, 40, |f| 100.0 * f.min(6) as f64);
        assert!(trace.contains(&8), "the doubled step overshoots: {trace:?}");
        assert!(
            trace[30..].iter().all(|f| (5..=7).contains(f)),
            "settles around the knee: {trace:?}"
        );
        assert!(trace[30..].contains(&6));
    }

    #[test]
    fn a_decrease_is_judged_against_the_peak_so_losses_do_not_compound() {
        // Flat at 1000 down to 20, then losing 2% per step. Each step alone is
        // inside the tolerance, but 5 steps down is -10%, which is not.
        let plant = |f: usize| {
            if f >= 20 {
                1000.0
            } else {
                1000.0 * (1.0 - 0.02 * (20 - f) as f64)
            }
        };
        let trace = drive(48, 48, 150, plant);
        let floor = *trace[40..].iter().min().unwrap();
        assert!(
            plant(floor) >= 940.0,
            "throughput stayed near the peak, lowest factor {floor}: {trace:?}"
        );
        assert!(
            trace[100..].iter().all(|f| (17..=24).contains(f)),
            "and the factor still came down to the knee: {trace:?}"
        );
    }

    #[test]
    fn the_smallest_sufficient_factor_is_found_quickly_from_below() {
        let trace = drive(48, 1, 60, |f| 100.0 * f.min(12) as f64);
        let reached = trace
            .iter()
            .position(|&f| f >= 12)
            .expect("reaches the knee");
        assert!(reached < 20, "log-time convergence, took {reached} windows");
        assert!(
            trace[40..].iter().all(|f| (11..=13).contains(f)),
            "{trace:?}"
        );
    }

    #[test]
    fn flat_throughput_settles_on_the_smallest_factor() {
        // SEDA: look for the smallest factor that sustains throughput. When
        // batching buys nothing, that is one event at a time.
        let trace = drive(48, 48, 120, |_| 1_000.0);
        assert_eq!(*trace.last().unwrap(), 1, "{trace:?}");
    }

    #[test]
    fn failed_probes_back_off_at_the_optimum() {
        // Factor 6 is strictly best, so every probe fails.
        let trace = drive(8, 6, 160, |f| if f == 6 { 1_000.0 } else { 800.0 });
        assert!(trace.iter().all(|f| (5..=7).contains(f)));
        assert!(
            changes(&trace[60..]) <= 24,
            "probing is rare once nothing works: {} changes in 100 windows",
            changes(&trace[60..])
        );
    }

    #[test]
    fn a_rate_shift_cancels_the_backoff() {
        let mut tuner = StageTuner::new(5, 8);
        assert_eq!(tuner.observe(100.0, 8), None, "first window only seeds");

        tuner.wait = 8;
        tuner.rejects = 3;
        assert_eq!(tuner.observe(100.0, 8), None);
        assert_eq!(tuner.wait, 7, "backoff is counting down");

        assert_eq!(tuner.observe(300.0, 8), None, "shift window re-learns");
        assert_eq!((tuner.wait, tuner.rejects), (0, 0));
        assert!(tuner.observe(300.0, 8).is_some(), "probing resumes at once");
    }

    #[test]
    fn a_pending_probe_is_undone_when_the_window_is_not_saturated() {
        let control = Arc::new(BatchControl::new(8, 1));
        let mut controller = BatchController::new(control.clone());

        controller.observe_window(&scene_only(100.0));
        controller.observe_window(&scene_only(100.0));
        assert_eq!(control.factor(Stage::Scene), 2, "probe in flight");

        controller.observe_window(&[None; Stage::COUNT]);
        assert_eq!(control.factor(Stage::Scene), 1, "unvalidated move undone");

        // The stale baseline is gone: one window to re-seed, then probing.
        controller.observe_window(&scene_only(100.0));
        assert_eq!(control.factor(Stage::Scene), 1);
        controller.observe_window(&scene_only(100.0));
        assert_eq!(control.factor(Stage::Scene), 2);
    }

    #[test]
    fn latency_is_not_a_control_signal() {
        // Same flat rate, wildly different service and end-to-end latency.
        // The factor trajectory must be identical, probe for probe.
        let run = |latencies: &[(f64, f64)]| {
            let control = Arc::new(BatchControl::new(8, 4));
            let mut controller = BatchController::new(control.clone());
            latencies
                .iter()
                .map(|&(stage_ms, e2e_ms)| {
                    controller.observe_window(&[
                        Some(sample(464.0, stage_ms, e2e_ms)),
                        None,
                        None,
                        None,
                    ]);
                    control.factor(Stage::Scene)
                })
                .collect::<Vec<_>>()
        };

        let calm = vec![(5.0, 10.0); 24];
        let wild: Vec<_> = (0..24)
            .map(|i| (5.0 * f64::from(1 + i % 8), 10.0 * 4f64.powi(i % 6)))
            .collect();

        let calm_trace = run(&calm);
        assert!(changes(&calm_trace) > 0, "the trace must actually move");
        assert_eq!(calm_trace, run(&wild));
    }

    #[test]
    fn load_drop_requires_a_saturated_previous_window_and_sharper_fall() {
        assert!(load_dropped(true, false, Some(100.0), 40.0));
        assert!(
            !load_dropped(false, false, Some(100.0), 10.0),
            "an unsaturated window is not a load drop"
        );
        assert!(
            !load_dropped(true, true, Some(100.0), 10.0),
            "still backed up means no drop"
        );
        assert!(
            !load_dropped(true, false, Some(100.0), 80.0),
            "a mild dip stays with the tuners"
        );
        assert!(
            !load_dropped(true, false, None, 10.0),
            "the first window has no baseline"
        );
    }

    #[test]
    fn load_monitor_classifies_windows() {
        let mut monitor = LoadMonitor::default();
        assert_eq!(monitor.close_window(100.0, true), Load::Saturated);
        assert_eq!(
            monitor.close_window(20.0, false),
            Load::Dropped { from: 100.0 }
        );
        assert_eq!(
            monitor.close_window(20.0, false),
            Load::Idle,
            "reported once"
        );
        assert_eq!(
            monitor.close_window(0.0, true),
            Load::Idle,
            "backed up but nothing flowing is a stall, not capacity"
        );
    }

    #[test]
    fn reset_for_load_drop_maxes_every_stage_and_rearms_the_tuners() {
        let control = Arc::new(BatchControl::new(8, 1));
        let mut controller = BatchController::new(control.clone());

        controller.observe_window(&scene_only(100.0));
        controller.observe_window(&scene_only(100.0));
        assert_eq!(control.factor(Stage::Scene), 2);

        assert_eq!(controller.reset_for_load_drop(), 8);
        for stage in Stage::ALL {
            assert_eq!(control.factor(stage), 8);
        }

        // A reset tuner starts from a fresh rate average and immediately
        // probes downward from the maximum.
        controller.observe_window(&scene_only(100.0));
        controller.observe_window(&scene_only(100.0));
        assert_eq!(control.factor(Stage::Scene), 7);
    }

    #[test]
    fn an_external_factor_change_restarts_that_tuner() {
        let control = Arc::new(BatchControl::new(8, 1));
        let mut controller = BatchController::new(control.clone());
        controller.observe_window(&scene_only(100.0));
        control.set_factor(Stage::Scene, 5);

        controller.observe_window(&scene_only(100.0));
        assert_eq!(control.factor(Stage::Scene), 5, "re-seeding, no move yet");
        controller.observe_window(&scene_only(100.0));
        assert_eq!(
            control.factor(Stage::Scene),
            6,
            "probes up from the new factor"
        );
    }

    #[test]
    fn stage_samples_skip_idle_stages_and_report_job_units() {
        let before = [
            ("gen_scene", 0, 0),
            ("gen_gpu", 0, 0),
            ("gen_webp", 0, 0),
            ("gen_enqueue", 0, 0),
            ("gen_job_total", 0, 0),
        ];
        let after = [
            ("gen_scene", 500_000, 50),
            ("gen_gpu", 1_000, 2),
            ("gen_webp", 250_000, 50),
            ("gen_enqueue", 100_000, 50),
            ("gen_job_total", 1_000_000, 50),
        ];

        let samples = stage_samples(&before, &after, 5.0);
        let scene = samples[Stage::Scene.index()].expect("scene has enough completions");
        assert!((scene.rate - 10.0).abs() < f64::EPSILON);
        assert!((scene.e2e - 20_000.0).abs() < f64::EPSILON);
        assert!(
            samples[Stage::Gpu.index()].is_none(),
            "two completions are below the sample floor"
        );
        assert!(samples[Stage::Encode.index()].is_some());
        assert!(samples[Stage::Publish.index()].is_some());
    }

    #[test]
    fn load_drop_and_reset_clamp_to_the_configured_maximum() {
        let control = Arc::new(BatchControl::new(6, 2));
        control.set_factor(Stage::Gpu, 1);
        control.reset_to_max();
        for stage in Stage::ALL {
            assert_eq!(control.factor(stage), 6);
        }

        control.set_factor(Stage::Scene, 999);
        assert_eq!(control.factor(Stage::Scene), 6);
    }
}