// Copyright 2026 The Quotehuna Authors
// SPDX-License-Identifier: Apache-2.0

//! The generator's SEDA pipeline: stage implementations, per-stage metrics,
//! and the worker-count calibration/drift monitor.
//!
//! This `mod.rs` is the module's front door: the files next to it are its
//! submodules (`generator::pipeline::pipeline`, `::metrics`, `::calibration`).
//! The stage types are re-exported so callers write
//! `generator::pipeline::QueuedJob` instead of
//! `generator::pipeline::pipeline::QueuedJob`.
pub mod batching;
pub mod calibration;
pub mod error;
pub mod metrics;
pub mod pipeline;
pub mod spawn;

pub use pipeline::{EncodeStage, EncodedJob, QueuedJob, SceneStage};
