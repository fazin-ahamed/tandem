// SPDX-License-Identifier: AGPL-3.0-only
//! Tandem's learned inference, as one deterministic library (PRD v4 6.2, 6.3, 6.5, 7.2, 9.2, 11.2).
//!
//! The crate answers one question: given the records for one segment, what is the eligible duration
//! under one named frozen release, and how sure are we? It holds no database, opens no socket, and
//! signs nothing. It also never mints time: it returns integer parts per million plus a status, and the
//! server's allocator decides what a figure is worth.
//!
//! ## What is here
//!
//! - [`release`]: a release is five digests; a [`release::ReleaseManifest`] names every artifact by
//!   sha256, and loading bytes that do not match the digest fails closed (M43). Only JSON artifacts
//!   load. Pickle-shaped bytes are refused by name before anything is deserialized.
//! - [`segment`]: one elementary segment: bounded time, a closed feature vocabulary with explicit
//!   missingness, a source coverage bitset, and the hard gates no model may trade away.
//! - [`estimate`]: exclusive state masses quantized to ppm with one documented rule, plus status and
//!   versioned reason codes.
//! - [`model`]: the [`model::InferenceModel`] trait of 11.2 and [`model::Estimator`], the validating
//!   wrapper that rejects a bad model output and falls back instead (M40, M42).
//! - [`baseline`]: the approved fallback, which reproduces the strict decision from gate flags alone.
//! - [`tree`]: a deterministic gradient-boosted tree evaluator reading a documented JSON artifact, so a
//!   model trained offline with CatBoost or any other library can be exported into it (M41).
//! - [`calibrate`]: isotonic and temperature calibration fitted on duration-weighted examples, release
//!   metrics with builder-clustered bootstrap intervals, and the selective rule that abstains (9.2).
//! - [`hsmm`]: a bounded hidden semi-Markov model with hard observation masks, log-domain
//!   forward-backward, Viterbi, exact piecewise decoding of long stretches split at their mask seams,
//!   supervised counts and Baum-Welch EM (6.3).
//!
//! ## Determinism
//!
//! For fixed inputs, a fixed release and a fixed policy, every output here is the same bytes: no clocks,
//! no randomness except a seeded one, no iteration over unordered maps, and quantization that leaves no
//! choice. Floating point still runs on hardware, so the release contract is the quantized ppm figure,
//! which is what golden vectors test (6.5). Nothing here claims parity across machines beyond those tests.
//!
//! ## What this crate does not know
//!
//! It has never seen a real builder's data. Every number in its tests is synthetic, so no test result
//! here is evidence that any model is accurate on real work; [`calibrate`] measures a model against
//! labels somebody else adjudicated.

#![forbid(unsafe_code)]

pub mod baseline;
pub mod calibrate;
pub mod digest;
pub mod estimate;
pub mod hsmm;
pub mod interval;
pub mod model;
pub mod release;
pub mod segment;
pub mod strict_json;
pub mod tree;

pub use baseline::BaselineModel;
pub use calibrate::{
    AbstainReason, BootstrapInterval, Calibrated, Calibration, CalibrationMap, CalibrationTarget,
    Example, FitReport, Metrics, ReliabilityBin, Select, SelectivePrediction,
};
pub use digest::Digest;
pub use estimate::{
    EstimateSource, EstimateStatus, MassBreakdown, PPM_UNIT, ReasonCode, SegmentEstimate,
    StateClass,
};
pub use hsmm::{
    DEFAULT_PIECE_TICKS, DurationModel, HiddenState, Hsmm, HsmmDecode, HsmmError, HsmmFit,
    HsmmParams, HsmmSegment, LabeledTick, MAX_DECODE_TICKS, MAX_DURATION, MAX_SEQUENCE_TICKS,
    MAX_STATES, Observation, PiecewiseDecode, Tick, Transition, piecewise_bytes,
};
pub use model::{Estimator, EstimatorConfig, InferenceError, InferenceModel, PolicyMode};
pub use release::{ReleaseId, ReleaseManifest, VerifiedArtifact};
pub use segment::{Coverage, Feature, FeatureVector, HardGates, SegmentInput, SourceKind};
pub use tree::TreeEnsemble;
