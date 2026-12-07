// Copyright 2026 The Quotehuna Authors
// SPDX-License-Identifier: Apache-2.0

use std::env;
use crate::pipeline::batching;
use crate::small_string::SmallString;

#[derive(Debug, Default)]
pub struct Config {
    pub nats_url: SmallString,
    pub queue_name: SmallString,
    pub results_queue: SmallString,
    pub dead_letter_queue: SmallString,
    pub templates_dir: SmallString,
    pub dpi: f32,
    pub metrics_addr: SmallString,
    pub scene_workers: Option<usize>,
    pub gpu_workers: Option<usize>,
    pub encode_workers: Option<usize>,
    pub publish_conns: usize,
    pub batch_max: usize,
    pub batch_initial: usize,
    pub calibration_file: SmallString,
    pub allow_cpu: bool,
}

impl Config {
    pub fn from_env() -> Result<Self, SmallString> {
        let nats_url = env::var("NATS_URL").unwrap_or("nats://127.0.0.1:4222".to_string());

        let queue_name = env::var("QUEUE_NAME").unwrap_or("generate:jobs".to_string());
        let results_queue = env::var("RESULTS_QUEUE").unwrap_or("generate:results".to_string());
        let dead_letter_queue = env::var("DEAD_LETTER_QUEUE").unwrap_or("generate:deadletter".to_string());

        let templates_dir = env::var("TEMPLATE").unwrap_or("templates/".to_string());

        let md = std::fs::metadata(&templates_dir)
            .map_err(|e| format!("Failed to access TEMPLATE path '{}': {}", templates_dir, e))?;
        if !md.is_dir() {
            return Err(format!("TEMPLATE path '{}' is not a directory", templates_dir).into());
        }

        let dpi = env::var("DPI")
            .ok()
            .and_then(|p| p.parse::<f32>().ok())
            .unwrap_or(300.0);

        let metrics_addr = env::var("METRICS_ADDR").unwrap_or("127.0.0.1:9100".to_string());

        let parse_usize = |name: &str, default: usize| -> usize {
            env::var(name).ok()
                .and_then(|p| p.parse::<usize>().ok())
                .filter(|&n| n > 0)
                .unwrap_or(default)
        };
        let parse_opt_usize = |name: &str| -> Option<usize> {
            env::var(name)
                .ok()
                .and_then(|p| p.parse::<usize>().ok())
                .filter(|&n| n > 0)
        };

        let scene_workers = parse_opt_usize("SCENE_WORKERS");
        let gpu_workers = parse_opt_usize("GPU_WORKERS");
        let encode_workers = parse_opt_usize("ENCODE_WORKERS");

        let publish_conns = parse_usize("PUBLISH_CONNS", 2);
        let batch_max = parse_usize("BATCH_MAX", batching::DEFAULT_MAX_BATCH_FACTOR);
        // Start maximal: on an idle queue a large factor only drains what is
        // actually queued, while a small one forces per-event overhead (GPU
        // round trips, single-payload publishes) during the cold start. The
        // controller probes down from here once it has saturated windows.
        let batch_initial = parse_usize("BATCH_INITIAL", batch_max).min(batch_max);
        let calibration_file = env::var("CALIBRATION_FILE").unwrap_or_default();
        let allow_cpu = env::var("ALLOW_CPU")
            .ok()
            .and_then(|p| p.parse::<bool>().ok())
            .unwrap_or(false);

        Ok(Self {
            nats_url: nats_url.into(),
            queue_name: queue_name.into(),
            results_queue: results_queue.into(),
            dead_letter_queue: dead_letter_queue.into(),
            templates_dir: templates_dir.into(),
            dpi,
            metrics_addr: metrics_addr.into(),
            scene_workers,
            gpu_workers,
            encode_workers,
            publish_conns,
            batch_max,
            batch_initial,
            calibration_file: calibration_file.into(),
            allow_cpu,
        })
    }
}
