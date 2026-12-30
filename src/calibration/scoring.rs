//! Calibration comparison contract (#984): text normalization, WER/CER
//! accuracy scoring, latency/RTF speed scoring, memory budget exclusion,
//! composite ranking, and tie detection/tie-breaking.
//!
//! # Scoring Rules
//!
//! Every candidate model is evaluated on the same set of prompted phrases.
//! Models that fail to load, exceed the per-phrase timeout, or exceed the
//! machine's available memory budget are **excluded**, never ranked.
//!
//! Eligible candidates receive a composite score in `[0.0, 1.0]` (higher is
//! better):
//!
//! ```text
//! composite = w_accuracy * accuracy_score
//!           + w_speed    * speed_score
//!           + w_memory   * memory_score
//! ```
//!
//! Default weights ([`ScoringWeights::DEFAULT`]):
//! - **Accuracy (`0.60`)**: `1.0 - combined_error.clamp(0.0, 1.0)` where
//!   `combined_error = 0.75 * normalized_wer + 0.15 * raw_wer + 0.10 * normalized_cer`.
//!   Normalized WER strips punctuation and case so minor formatting differences
//!   do not dominate, while raw WER and CER preserve sensitivity to casing,
//!   punctuation, and partial-word errors.
//! - **Speed (`0.25`)**: `1.0 / (1.0 + mean_rtf)` where
//!   `rtf = inference_secs / audio_secs`. An RTF of `0.10` scores `0.91`,
//!   `0.50` scores `0.67`, `1.00` scores `0.50`, and `3.00` scores `0.25`.
//! - **Memory (`0.15`)**: `1.0 - (memory_mb / budget_mb).clamp(0.0, 1.0)`.
//!
//! # Candidate Limit
//!
//! Calibration evaluates at most [`DEFAULT_MAX_CANDIDATES`] (4) shortlisted
//! models per session to keep setup quick and responsive.
//!
//! # Ties and Tie-Breaking
//!
//! Any eligible candidate whose composite score is within [`TIE_EPSILON`]
//! (`0.03`, i.e. 3 percentage points) of the top candidate is reported as a
//! **tie** rather than claiming a false winner from measurement noise.
//! Among tied candidates, a deterministic suggested default is chosen by:
//! 1. Lower normalized WER
//! 2. Lower mean RTF (faster inference)
//! 3. Lower memory footprint (`memory_mb`)
//! 4. Lexicographical `(engine, model)` order
//!
//! The recommendation always represents the best fit for the user's voice,
//! microphone, and hardware — never a claim of a universal best model.

use serde::{Deserialize, Serialize};
use std::cmp::Ordering;

/// Default maximum number of shortlisted candidates evaluated in one session.
pub const DEFAULT_MAX_CANDIDATES: usize = 4;

/// Default per-phrase inference timeout in seconds.
pub const DEFAULT_PHRASE_TIMEOUT_SECS: u64 = 30;

/// Composite score margin within which two candidates count as a tie.
pub const TIE_EPSILON: f64 = 0.03;

/// Disclaimer included in every calibration report.
pub const CALIBRATION_DISCLAIMER: &str =
    "This recommendation reflects your voice, microphone, and hardware — not a universal ranking.";

/// Weights for the composite score. Must sum to a positive value; normalized
/// internally if custom weights do not sum to 1.0.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ScoringWeights {
    pub accuracy: f64,
    pub speed: f64,
    pub memory: f64,
    /// Composite score difference at or below which candidates are reported as tied.
    pub tie_epsilon: f64,
}

impl ScoringWeights {
    pub const DEFAULT: Self = Self {
        accuracy: 0.60,
        speed: 0.25,
        memory: 0.15,
        tie_epsilon: TIE_EPSILON,
    };

    /// Return normalized `(accuracy, speed, memory)` weights summing to `1.0`.
    pub fn normalized(&self) -> (f64, f64, f64) {
        let a = self.accuracy.max(0.0);
        let s = self.speed.max(0.0);
        let m = self.memory.max(0.0);
        let sum = a + s + m;
        if sum <= f64::EPSILON {
            (0.60, 0.25, 0.15)
        } else {
            (a / sum, s / sum, m / sum)
        }
    }
}

impl Default for ScoringWeights {
    fn default() -> Self {
        Self::DEFAULT
    }
}

/// Hardware constraints used to exclude models that do not fit and to score
/// memory efficiency.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HardwareBudget {
    /// Available system RAM in MiB.
    pub available_ram_mb: u64,
    /// Available GPU VRAM in MiB, if a usable GPU is present.
    pub available_vram_mb: Option<u64>,
    /// Whether a usable GPU backend (Vulkan/CUDA/Metal/ROCm) was detected.
    pub has_gpu: bool,
    /// Maximum number of candidate models evaluated per calibration run.
    pub max_candidates: usize,
    /// Maximum allowed inference time per phrase in seconds before exclusion.
    pub max_phrase_timeout_secs: u64,
}

impl HardwareBudget {
    /// Effective memory ceiling in MiB for fitting a local model.
    ///
    /// When a GPU is present and its VRAM is known, models that run on GPU
    /// share or fit within VRAM + system RAM (using the larger of VRAM or 75%
    /// of available RAM as the hard ceiling, since unified-memory and CPU
    /// fallback can use RAM). On CPU-only systems, the ceiling is 75% of
    /// available RAM so the OS stays responsive.
    pub fn memory_ceiling_mb(&self) -> u64 {
        let ram_budget = (self.available_ram_mb * 3) / 4;
        match self.available_vram_mb {
            Some(vram) if self.has_gpu => vram.max(ram_budget),
            _ => ram_budget,
        }
    }

    /// Detect the current machine's memory and GPU budget.
    pub fn detect() -> Self {
        let gpus = crate::setup::binary::detect_gpus();
        let has_gpu = gpus.nvidia || gpus.amd || gpus.intel;
        let available_ram_mb = detect_available_ram_mb().unwrap_or(8_192);
        Self {
            available_ram_mb,
            available_vram_mb: None,
            has_gpu,
            max_candidates: DEFAULT_MAX_CANDIDATES,
            max_phrase_timeout_secs: DEFAULT_PHRASE_TIMEOUT_SECS,
        }
    }
}

impl Default for HardwareBudget {
    fn default() -> Self {
        Self {
            available_ram_mb: 8_192,
            available_vram_mb: None,
            has_gpu: false,
            max_candidates: DEFAULT_MAX_CANDIDATES,
            max_phrase_timeout_secs: DEFAULT_PHRASE_TIMEOUT_SECS,
        }
    }
}

/// Read available system memory from `/proc/meminfo` on Linux.
fn detect_available_ram_mb() -> Option<u64> {
    #[cfg(target_os = "linux")]
    {
        let content = std::fs::read_to_string("/proc/meminfo").ok()?;
        let mut mem_available_kb = None;
        let mut mem_total_kb = None;
        for line in content.lines() {
            if let Some(rest) = line.strip_prefix("MemAvailable:") {
                mem_available_kb = rest
                    .split_whitespace()
                    .next()
                    .and_then(|v| v.parse::<u64>().ok());
            } else if let Some(rest) = line.strip_prefix("MemTotal:") {
                mem_total_kb = rest
                    .split_whitespace()
                    .next()
                    .and_then(|v| v.parse::<u64>().ok());
            }
        }
        mem_available_kb.or(mem_total_kb).map(|kb| kb / 1024)
    }
    #[cfg(not(target_os = "linux"))]
    {
        None
    }
}

/// Why a candidate model was excluded from ranking.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ExclusionReason {
    InsufficientMemory { required_mb: u64, available_mb: u64 },
    LoadFailed { message: String },
    TimedOut { elapsed_ms: u64, limit_ms: u64 },
    NotInstalled { download_hint: String },
    CloudNotConsented,
    UnsupportedBackend { message: String },
    InferenceFailed { message: String },
}

impl std::fmt::Display for ExclusionReason {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ExclusionReason::InsufficientMemory {
                required_mb,
                available_mb,
            } => write!(
                f,
                "needs ~{required_mb} MB memory, exceeds available budget ({available_mb} MB)"
            ),
            ExclusionReason::LoadFailed { message } => write!(f, "failed to load: {message}"),
            ExclusionReason::TimedOut {
                elapsed_ms,
                limit_ms,
            } => write!(
                f,
                "timed out after {:.1}s (limit {:.1}s)",
                *elapsed_ms as f64 / 1000.0,
                *limit_ms as f64 / 1000.0
            ),
            ExclusionReason::NotInstalled { download_hint } => {
                write!(f, "not downloaded ({download_hint})")
            }
            ExclusionReason::CloudNotConsented => {
                write!(f, "cloud model skipped (local-only calibration)")
            }
            ExclusionReason::UnsupportedBackend { message } => {
                write!(f, "unsupported backend: {message}")
            }
            ExclusionReason::InferenceFailed { message } => {
                write!(f, "transcription failed: {message}")
            }
        }
    }
}

/// Per-phrase transcription measurement for a single candidate model.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PhraseMeasurement {
    pub phrase_id: String,
    pub reference: String,
    pub hypothesis: String,
    pub audio_duration_secs: f64,
    pub inference_ms: u64,
}

/// Complete measured performance of one candidate model across all recorded phrases.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CandidateMeasurement {
    pub engine: String,
    pub model: String,
    pub display_name: String,
    pub size_bytes: u64,
    /// Measured or estimated memory footprint in MiB.
    pub memory_mb: u64,
    /// Time spent loading the model in milliseconds, if measured.
    pub load_ms: Option<u64>,
    /// Runtime backend reported by the engine (e.g. `"vulkan"`, `"cpu"`), if known.
    pub backend: Option<String>,
    pub phrases: Vec<PhraseMeasurement>,
}

/// Scored per-phrase breakdown.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PhraseScore {
    pub phrase_id: String,
    pub reference: String,
    pub hypothesis: String,
    pub normalized_wer: f64,
    pub raw_wer: f64,
    pub normalized_cer: f64,
    pub audio_duration_secs: f64,
    pub inference_ms: u64,
    pub rtf: f64,
}

/// A candidate that passed all eligibility checks and was scored and ranked.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RankedCandidate {
    pub rank: usize,
    pub engine: String,
    pub model: String,
    pub display_name: String,
    pub size_bytes: u64,
    pub memory_mb: u64,
    pub load_ms: Option<u64>,
    pub backend: Option<String>,
    pub normalized_wer: f64,
    pub raw_wer: f64,
    pub normalized_cer: f64,
    pub mean_latency_ms: f64,
    pub mean_rtf: f64,
    pub accuracy_score: f64,
    pub speed_score: f64,
    pub memory_score: f64,
    pub composite_score: f64,
    pub tied_for_first: bool,
    pub phrases: Vec<PhraseScore>,
}

/// A candidate that was excluded rather than ranked.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExcludedCandidate {
    pub engine: String,
    pub model: String,
    pub display_name: String,
    pub size_bytes: u64,
    pub reason: ExclusionReason,
}

/// Top-level selection outcome of a calibration comparison.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SelectionOutcome {
    /// One clear winner ahead of the runner-up by more than `tie_epsilon`.
    Winner {
        engine: String,
        model: String,
        margin: f64,
        explanation: String,
    },
    /// Two or more candidates scored within `tie_epsilon` of each other.
    Tie {
        tied: Vec<CandidateId>,
        suggested: CandidateId,
        spread: f64,
        explanation: String,
    },
    /// No candidate was eligible (all excluded or none provided).
    NoEligibleCandidates { explanation: String },
}

/// Lightweight `(engine, model)` identifier.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CandidateId {
    pub engine: String,
    pub model: String,
}

/// Complete, serializable calibration comparison report.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ComparisonReport {
    pub ranked: Vec<RankedCandidate>,
    pub excluded: Vec<ExcludedCandidate>,
    pub outcome: SelectionOutcome,
    pub hardware: HardwareBudget,
    pub weights: ScoringWeights,
    pub disclaimer: String,
}

impl ComparisonReport {
    /// Return the recommended `(engine, model)` pair, if at least one candidate
    /// was eligible (the clear winner, or the tie-breaker suggestion on a tie).
    pub fn suggested_candidate(&self) -> Option<(&str, &str)> {
        match &self.outcome {
            SelectionOutcome::Winner { engine, model, .. } => Some((engine, model)),
            SelectionOutcome::Tie { suggested, .. } => Some((&suggested.engine, &suggested.model)),
            SelectionOutcome::NoEligibleCandidates { .. } => None,
        }
    }
}

/// Normalize text for case- and punctuation-insensitive comparison:
/// - lowercases Unicode characters
/// - replaces hyphens/dashes and apostrophes cleanly (keeps intra-word apostrophes)
/// - strips other punctuation
/// - collapses whitespace to single spaces
pub fn normalize_text(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let chars: Vec<char> = input.chars().collect();
    let mut prev_space = true;

    for (i, &ch) in chars.iter().enumerate() {
        if ch.is_alphanumeric() {
            for lc in ch.to_lowercase() {
                out.push(lc);
            }
            prev_space = false;
        } else if (ch == '\'' || ch == '\u{2019}')
            && i > 0
            && i + 1 < chars.len()
            && chars[i - 1].is_alphanumeric()
            && chars[i + 1].is_alphanumeric()
        {
            // Keep contractions like "don't" as a single word token.
            out.push('\'');
            prev_space = false;
        } else if !prev_space {
            out.push(' ');
            prev_space = true;
        }
    }

    if out.ends_with(' ') {
        out.pop();
    }
    out
}

/// Compute Levenshtein edit distance between two slices.
fn levenshtein<T: PartialEq>(a: &[T], b: &[T]) -> usize {
    if a.is_empty() {
        return b.len();
    }
    if b.is_empty() {
        return a.len();
    }
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    let mut curr = vec![0usize; b.len() + 1];

    for (i, item_a) in a.iter().enumerate() {
        curr[0] = i + 1;
        for (j, item_b) in b.iter().enumerate() {
            let cost = usize::from(item_a != item_b);
            curr[j + 1] = (prev[j + 1] + 1).min(curr[j] + 1).min(prev[j] + cost);
        }
        std::mem::swap(&mut prev, &mut curr);
    }
    prev[b.len()]
}

/// Normalized Word Error Rate (case- and punctuation-insensitive).
///
/// Returns `0.0` for an exact normalized match. Can exceed `1.0` if the
/// hypothesis inserts more words than the reference length; callers clamp when
/// converting to an accuracy score. Empty hypothesis against a non-empty
/// reference yields `1.0`.
pub fn word_error_rate(reference: &str, hypothesis: &str) -> f64 {
    let norm_ref = normalize_text(reference);
    let norm_hyp = normalize_text(hypothesis);
    token_error_rate(&norm_ref, &norm_hyp)
}

/// Raw Word Error Rate (case- and punctuation-aware).
pub fn raw_word_error_rate(reference: &str, hypothesis: &str) -> f64 {
    token_error_rate(reference, hypothesis)
}

fn token_error_rate(reference: &str, hypothesis: &str) -> f64 {
    let ref_words: Vec<&str> = reference.split_whitespace().collect();
    let hyp_words: Vec<&str> = hypothesis.split_whitespace().collect();
    if ref_words.is_empty() {
        return if hyp_words.is_empty() { 0.0 } else { 1.0 };
    }
    levenshtein(&ref_words, &hyp_words) as f64 / ref_words.len() as f64
}

/// Normalized Character Error Rate (case- and punctuation-insensitive).
pub fn char_error_rate(reference: &str, hypothesis: &str) -> f64 {
    let norm_ref = normalize_text(reference);
    let norm_hyp = normalize_text(hypothesis);
    let ref_chars: Vec<char> = norm_ref.chars().collect();
    let hyp_chars: Vec<char> = norm_hyp.chars().collect();
    if ref_chars.is_empty() {
        return if hyp_chars.is_empty() { 0.0 } else { 1.0 };
    }
    levenshtein(&ref_chars, &hyp_chars) as f64 / ref_chars.len() as f64
}

/// Score and rank measured candidates against `hardware` and `weights`.
///
/// Models exceeding `hardware.memory_ceiling_mb()` or having zero measured
/// phrases are moved into `excluded` and never ranked.
pub fn compare_candidates(
    measurements: Vec<CandidateMeasurement>,
    mut excluded: Vec<ExcludedCandidate>,
    hardware: &HardwareBudget,
    weights: ScoringWeights,
) -> ComparisonReport {
    let ceiling_mb = hardware.memory_ceiling_mb();
    let (w_acc, w_spd, w_mem) = weights.normalized();
    let mut ranked = Vec::new();

    for m in measurements {
        if ceiling_mb > 0 && m.memory_mb > ceiling_mb {
            excluded.push(ExcludedCandidate {
                engine: m.engine,
                model: m.model,
                display_name: m.display_name,
                size_bytes: m.size_bytes,
                reason: ExclusionReason::InsufficientMemory {
                    required_mb: m.memory_mb,
                    available_mb: ceiling_mb,
                },
            });
            continue;
        }

        if m.phrases.is_empty() {
            excluded.push(ExcludedCandidate {
                engine: m.engine,
                model: m.model,
                display_name: m.display_name,
                size_bytes: m.size_bytes,
                reason: ExclusionReason::InferenceFailed {
                    message: "no phrases were transcribed".to_string(),
                },
            });
            continue;
        }

        let mut phrase_scores = Vec::with_capacity(m.phrases.len());
        let mut sum_nwer = 0.0;
        let mut sum_rwer = 0.0;
        let mut sum_ncer = 0.0;
        let mut sum_latency_ms = 0.0;
        let mut sum_rtf = 0.0;

        for p in &m.phrases {
            let nwer = word_error_rate(&p.reference, &p.hypothesis);
            let rwer = raw_word_error_rate(&p.reference, &p.hypothesis);
            let ncer = char_error_rate(&p.reference, &p.hypothesis);
            let audio_secs = p.audio_duration_secs.max(0.05);
            let rtf = (p.inference_ms as f64 / 1000.0) / audio_secs;

            sum_nwer += nwer;
            sum_rwer += rwer;
            sum_ncer += ncer;
            sum_latency_ms += p.inference_ms as f64;
            sum_rtf += rtf;

            phrase_scores.push(PhraseScore {
                phrase_id: p.phrase_id.clone(),
                reference: p.reference.clone(),
                hypothesis: p.hypothesis.clone(),
                normalized_wer: nwer,
                raw_wer: rwer,
                normalized_cer: ncer,
                audio_duration_secs: p.audio_duration_secs,
                inference_ms: p.inference_ms,
                rtf,
            });
        }

        let count = m.phrases.len() as f64;
        let mean_nwer = sum_nwer / count;
        let mean_rwer = sum_rwer / count;
        let mean_ncer = sum_ncer / count;
        let mean_latency_ms = sum_latency_ms / count;
        let mean_rtf = sum_rtf / count;

        let combined_err = (0.75 * mean_nwer + 0.15 * mean_rwer + 0.10 * mean_ncer).clamp(0.0, 1.0);
        let accuracy_score = (1.0 - combined_err).clamp(0.0, 1.0);
        let speed_score = 1.0 / (1.0 + mean_rtf.max(0.0));
        let memory_score = if ceiling_mb == 0 {
            1.0
        } else {
            (1.0 - (m.memory_mb as f64 / ceiling_mb as f64).clamp(0.0, 1.0)).clamp(0.0, 1.0)
        };
        let composite_score = w_acc * accuracy_score + w_spd * speed_score + w_mem * memory_score;

        ranked.push(RankedCandidate {
            rank: 0,
            engine: m.engine,
            model: m.model,
            display_name: m.display_name,
            size_bytes: m.size_bytes,
            memory_mb: m.memory_mb,
            load_ms: m.load_ms,
            backend: m.backend,
            normalized_wer: mean_nwer,
            raw_wer: mean_rwer,
            normalized_cer: mean_ncer,
            mean_latency_ms,
            mean_rtf,
            accuracy_score,
            speed_score,
            memory_score,
            composite_score,
            tied_for_first: false,
            phrases: phrase_scores,
        });
    }

    // Sort descending by composite_score, then deterministic tie-breakers.
    ranked.sort_by(compare_ranked_candidates);

    let outcome = if ranked.is_empty() {
        let explanation = if excluded.is_empty() {
            "No candidate models were provided for calibration.".to_string()
        } else {
            format!(
                "All {} candidate model(s) were excluded (memory limits, load errors, or timeouts).",
                excluded.len()
            )
        };
        SelectionOutcome::NoEligibleCandidates { explanation }
    } else {
        let top_score = ranked[0].composite_score;
        let epsilon = weights.tie_epsilon.max(0.0);

        // Identify all candidates within tie_epsilon of the top composite score.
        let mut tied_indices: Vec<usize> = ranked
            .iter()
            .enumerate()
            .filter(|(_, c)| (top_score - c.composite_score) <= epsilon)
            .map(|(i, _)| i)
            .collect();

        if tied_indices.len() > 1 {
            // Re-sort the tied top group strictly by tie-breaking rules so the
            // suggested default is deterministic: accuracy -> speed -> memory -> name.
            let mut tied_group: Vec<RankedCandidate> =
                tied_indices.drain(..).map(|_| ranked.remove(0)).collect();
            tied_group.sort_by(tie_break_order);
            for item in &mut tied_group {
                item.tied_for_first = true;
            }
            let spread = top_score
                - tied_group
                    .iter()
                    .map(|c| c.composite_score)
                    .fold(f64::INFINITY, f64::min);
            let tied_ids: Vec<CandidateId> = tied_group
                .iter()
                .map(|c| CandidateId {
                    engine: c.engine.clone(),
                    model: c.model.clone(),
                })
                .collect();
            let suggested = tied_ids[0].clone();
            let names: Vec<String> = tied_group
                .iter()
                .map(|c| format!("{}:{}", c.engine, c.model))
                .collect();
            let explanation = format!(
                "{} finished within {:.1}% of each other (tie threshold {:.1}%). \
                 Suggested default is {}:{} based on lower WER ({:.1}%), faster RTF ({:.2}x), \
                 and memory footprint ({} MB).",
                names.join(" and "),
                spread * 100.0,
                epsilon * 100.0,
                tied_group[0].engine,
                tied_group[0].model,
                tied_group[0].normalized_wer * 100.0,
                tied_group[0].mean_rtf,
                tied_group[0].memory_mb,
            );
            tied_group.extend(ranked);
            ranked = tied_group;
            for (idx, c) in ranked.iter_mut().enumerate() {
                c.rank = idx + 1;
            }
            SelectionOutcome::Tie {
                tied: tied_ids,
                suggested,
                spread,
                explanation,
            }
        } else {
            for (idx, c) in ranked.iter_mut().enumerate() {
                c.rank = idx + 1;
            }
            let winner = &ranked[0];
            let margin = ranked
                .get(1)
                .map(|second| winner.composite_score - second.composite_score)
                .unwrap_or(1.0);
            let explanation = if let Some(second) = ranked.get(1) {
                format!(
                    "{}:{} scored {:.1}% vs {}:{} at {:.1}% (WER {:.1}%, RTF {:.2}x, ~{} MB).",
                    winner.engine,
                    winner.model,
                    winner.composite_score * 100.0,
                    second.engine,
                    second.model,
                    second.composite_score * 100.0,
                    winner.normalized_wer * 100.0,
                    winner.mean_rtf,
                    winner.memory_mb,
                )
            } else {
                format!(
                    "{}:{} was the only eligible model (score {:.1}%, WER {:.1}%, RTF {:.2}x, ~{} MB).",
                    winner.engine,
                    winner.model,
                    winner.composite_score * 100.0,
                    winner.normalized_wer * 100.0,
                    winner.mean_rtf,
                    winner.memory_mb,
                )
            };
            SelectionOutcome::Winner {
                engine: winner.engine.clone(),
                model: winner.model.clone(),
                margin,
                explanation,
            }
        }
    };

    ComparisonReport {
        ranked,
        excluded,
        outcome,
        hardware: hardware.clone(),
        weights,
        disclaimer: CALIBRATION_DISCLAIMER.to_string(),
    }
}

fn cmp_f64_asc(a: f64, b: f64) -> Ordering {
    a.partial_cmp(&b).unwrap_or(Ordering::Equal)
}

fn cmp_f64_desc(a: f64, b: f64) -> Ordering {
    b.partial_cmp(&a).unwrap_or(Ordering::Equal)
}

fn compare_ranked_candidates(a: &RankedCandidate, b: &RankedCandidate) -> Ordering {
    cmp_f64_desc(a.composite_score, b.composite_score).then_with(|| tie_break_order(a, b))
}

fn tie_break_order(a: &RankedCandidate, b: &RankedCandidate) -> Ordering {
    cmp_f64_asc(a.normalized_wer, b.normalized_wer)
        .then_with(|| cmp_f64_asc(a.mean_rtf, b.mean_rtf))
        .then_with(|| a.memory_mb.cmp(&b.memory_mb))
        .then_with(|| a.engine.cmp(&b.engine))
        .then_with(|| a.model.cmp(&b.model))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_text_handles_case_punctuation_and_contractions() {
        assert_eq!(
            normalize_text("Hello, World! Don't stop — keep going."),
            "hello world don't stop keep going"
        );
        assert_eq!(
            normalize_text("  Multiple   spaces\tand\nlines  "),
            "multiple spaces and lines"
        );
        assert_eq!(normalize_text("..."), "");
    }

    #[test]
    fn wer_and_cer_edge_cases() {
        assert_eq!(
            word_error_rate("the quick brown fox", "The quick, brown fox!"),
            0.0
        );
        assert!(raw_word_error_rate("the quick brown fox", "The quick, brown fox!") > 0.0);
        assert_eq!(word_error_rate("hello world", ""), 1.0);
        assert_eq!(word_error_rate("", ""), 0.0);
        assert_eq!(word_error_rate("", "hallucination"), 1.0);
        assert_eq!(char_error_rate("abc", "abc"), 0.0);
        assert!((char_error_rate("abcd", "abxd") - 0.25).abs() < 1e-9);
    }

    #[test]
    fn memory_exclusion_removes_oversized_models_without_ranking() {
        let budget = HardwareBudget {
            available_ram_mb: 2_000, // 75% ceiling = 1500 MB
            available_vram_mb: None,
            has_gpu: false,
            max_candidates: 4,
            max_phrase_timeout_secs: 30,
        };
        let measurements = vec![
            CandidateMeasurement {
                engine: "whisper".into(),
                model: "large-v3".into(),
                display_name: "Whisper large-v3".into(),
                size_bytes: 3_100_000_000,
                memory_mb: 3_600,
                load_ms: Some(1200),
                backend: Some("cpu".into()),
                phrases: vec![PhraseMeasurement {
                    phrase_id: "p1".into(),
                    reference: "hello world".into(),
                    hypothesis: "hello world".into(),
                    audio_duration_secs: 2.0,
                    inference_ms: 400,
                }],
            },
            CandidateMeasurement {
                engine: "whisper".into(),
                model: "base.en".into(),
                display_name: "Whisper base.en".into(),
                size_bytes: 142_000_000,
                memory_mb: 320,
                load_ms: Some(120),
                backend: Some("cpu".into()),
                phrases: vec![PhraseMeasurement {
                    phrase_id: "p1".into(),
                    reference: "hello world".into(),
                    hypothesis: "hello world".into(),
                    audio_duration_secs: 2.0,
                    inference_ms: 250,
                }],
            },
        ];

        let report = compare_candidates(measurements, vec![], &budget, ScoringWeights::DEFAULT);
        assert_eq!(report.ranked.len(), 1);
        assert_eq!(report.ranked[0].model, "base.en");
        assert_eq!(report.excluded.len(), 1);
        assert!(matches!(
            report.excluded[0].reason,
            ExclusionReason::InsufficientMemory { .. }
        ));
    }

    #[test]
    fn close_scores_are_reported_as_ties_with_deterministic_tie_breaker() {
        let budget = HardwareBudget::default();
        let make = |engine: &str, model: &str, hyp: &str, ms: u64, mem: u64| CandidateMeasurement {
            engine: engine.into(),
            model: model.into(),
            display_name: format!("{engine} {model}"),
            size_bytes: mem * 1_000_000,
            memory_mb: mem,
            load_ms: Some(100),
            backend: Some("vulkan".into()),
            phrases: vec![PhraseMeasurement {
                phrase_id: "p1".into(),
                reference: "the quick brown fox jumps over the lazy dog".into(),
                hypothesis: hyp.into(),
                audio_duration_secs: 3.0,
                inference_ms: ms,
            }],
        };

        let m1 = make(
            "whisper",
            "small.en",
            "the quick brown fox jumps over the lazy dog",
            400,
            500,
        );
        let m2 = make(
            "parakeet",
            "parakeet-ultra-Q8_0.gguf",
            "the quick brown fox jumps over the lazy dog",
            320,
            740,
        );

        let report = compare_candidates(vec![m1, m2], vec![], &budget, ScoringWeights::DEFAULT);
        match &report.outcome {
            SelectionOutcome::Tie {
                tied, suggested, ..
            } => {
                assert_eq!(tied.len(), 2);
                // Equal WER (0.0), so lower RTF (320ms vs 400ms) wins the tie-breaker.
                assert_eq!(suggested.engine, "parakeet");
                assert_eq!(suggested.model, "parakeet-ultra-Q8_0.gguf");
            }
            other => panic!("expected Tie, got {other:?}"),
        }
        assert!(report.ranked.iter().all(|c| c.tied_for_first));
    }
}
