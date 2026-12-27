//! Guided Voice Calibration (issues #984–#990).
//!
//! Walks the user through reading a few short prompted phrases, checks
//! microphone signal quality (silence, clipping, length), evaluates shortlisted
//! local models on the recorded takes, ranks them with a documented composite
//! contract (accuracy, speed, memory, tie detection), and lets the user accept
//! or decline before touching `config.toml`.
//!
//! Temporary recordings live only in an ephemeral session directory and are
//! removed automatically when the session ends, fails, or is interrupted.

pub mod apply;
pub mod evaluator;
pub mod fixtures;
pub mod phrases;
pub mod scoring;

pub use apply::{
    apply_recommendation, execute_review_decision, format_recommendation_summary, CurrentSetup,
    ReviewDecision,
};
pub use evaluator::{
    build_shortlist, evaluate_shortlist, filter_shortlist, parse_candidate_list, CalibrationPolicy,
    CandidateEvaluator, CandidateShortlist, CandidateSpec, MockBehavior, MockEvaluator,
    VoxtypeTranscriberEvaluator,
};
pub use phrases::{
    assess_take, default_phrases, level_meter_bar, parse_custom_phrases, run_guided_recording,
    CalibrationPhrase, CalibrationSessionDir, MicRecordingHarness, RecordedPhrase,
    RecordingHarness, RecordingSessionOutcome, TakeAssessment, TakeOutcome, TakeQuality,
    CALIBRATION_SAMPLE_RATE,
};
pub use scoring::{
    char_error_rate, compare_candidates, normalize_text, raw_word_error_rate, word_error_rate,
    CandidateId, CandidateMeasurement, ComparisonReport, ExcludedCandidate, ExclusionReason,
    HardwareBudget, PhraseMeasurement, PhraseScore, RankedCandidate, ScoringWeights,
    SelectionOutcome, CALIBRATION_DISCLAIMER, DEFAULT_MAX_CANDIDATES, DEFAULT_PHRASE_TIMEOUT_SECS,
    TIE_EPSILON,
};
