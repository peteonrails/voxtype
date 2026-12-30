//! Language- and hardware-aware model recommendation engine for Voxtype 2.0.
//!
//! Unifies:
//! - [`matrix`]: versioned per-checkpoint language support, measured accuracy,
//!   and per-device-tier performance records (#992).
//! - [`probe`]: unified accelerator and runtime detector covering Vulkan GPUs,
//!   Apple Metal, Qualcomm Hexagon NPU, Intel NPU/OpenVINO, and CPU SIMD (#993).
//! - [`engine`]: deterministic recommender that picks a primary model and
//!   working fallback with a plain-language explanation (#994).
//! - [`fixtures`]: per-language evaluation fixture set verifying coverage and
//!   accuracy floors across advertised and long-tail languages (#996).
//! - [`picker`]: shared language-first selection planner used by CLI setup,
//!   `voxtype info recommend`, and settings UIs (#997).

pub mod engine;
pub mod fixtures;
pub mod matrix;
pub mod picker;
pub mod probe;

pub use engine::{
    normalize_language, recommend_for_language, recommend_for_language_and_hardware,
    LanguageHardwareRecommendation, ModelPick, MAX_RECOMMENDED_WER_PCT,
};
pub use fixtures::{
    evaluate_language_fixtures, FixtureResult, FixtureSuiteReport, LanguageFixture,
    LANGUAGE_FIXTURES,
};
pub use matrix::{
    coverage_audit, find_model_record, model_support_matrix, CoverageAudit, DeviceTier,
    DeviceTierProfile, EvidenceLevel, LanguageCapabilities, LanguageCoverageRow, LanguageEvidence,
    LanguageScope, ModelSupportRecord, ADVERTISED_LANGUAGES, MATRIX_SCHEMA_VERSION,
};
pub use picker::{
    advertised_languages, apply_selection_decision, plan_language_selection, LanguageOption,
    LanguageSelectionPlan, SelectionDecision, SelectionOutcome,
};
pub use probe::{
    AcceleratorKind, CpuProbe, DeviceUsability, HardwareProbe, ProbedDevice, PROBE_SCHEMA_VERSION,
};
