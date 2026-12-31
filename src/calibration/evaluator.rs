//! Candidate model discovery and evaluation (`CandidateEvaluator` trait, #987).
//!
//! Shortlists installed local candidate models (respecting the candidate limit
//! and privacy rules: no cloud upload without consent, no automatic downloads
//! without consent), runs each candidate over the recorded calibration phrases,
//! and measures accuracy, speed, and memory footprint.

use crate::calibration::phrases::RecordedPhrase;
use crate::calibration::scoring::{
    CandidateMeasurement, ExcludedCandidate, ExclusionReason, HardwareBudget, PhraseMeasurement,
};
use crate::config::{Config, EngineLocation, TranscriptionEngine};
use crate::model_catalog::{self, ModelHealth};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::Path;
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// Policy governing network and download behavior during calibration.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct CalibrationPolicy {
    /// Whether cloud engines may be evaluated (default `false`: local-only).
    pub allow_cloud: bool,
    /// Whether missing shortlisted models may be downloaded (default `false`:
    /// never download without explicit user consent).
    pub allow_download: bool,
}

/// Description of one candidate `(engine, model)` pair considered for calibration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CandidateSpec {
    pub engine: String,
    pub model: String,
    pub display_name: String,
    pub size_bytes: u64,
    /// Estimated memory footprint in MiB (used for pre-flight budget checks
    /// and as fallback if RSS measurement is unavailable).
    pub estimated_memory_mb: u64,
    pub installed: bool,
    pub is_cloud: bool,
}

/// Result of shortlisting candidates before running inference.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CandidateShortlist {
    pub eligible: Vec<CandidateSpec>,
    pub excluded: Vec<ExcludedCandidate>,
    /// Uninstalled candidates that could be evaluated if the user consents to
    /// downloading them.
    pub needs_download: Vec<CandidateSpec>,
}

/// Parse an explicit `--candidates` list such as
/// `"whisper:base.en,parakeet:parakeet-ultra-Q8_0.gguf"`.
pub fn parse_candidate_list(spec: &str) -> Result<Vec<(String, String)>, String> {
    let mut out = Vec::new();
    for raw in spec.split(',') {
        let item = raw.trim();
        if item.is_empty() {
            continue;
        }
        let Some((engine, model)) = item.split_once(':') else {
            return Err(format!(
                "invalid candidate '{item}': expected 'engine:model' (e.g. 'whisper:base.en')"
            ));
        };
        let engine = engine.trim().to_ascii_lowercase();
        let model = model.trim().to_string();
        if engine.is_empty() || model.is_empty() {
            return Err(format!(
                "invalid candidate '{item}': both engine and model must be non-empty"
            ));
        }
        out.push((engine, model));
    }
    Ok(out)
}

/// Estimate disk size in bytes for a known catalog model.
pub fn estimate_model_size_bytes(engine: &str, model: &str) -> u64 {
    if let Some(gguf) = crate::setup::model::find_gguf_model(model) {
        return gguf.size;
    }
    if let Some(pending) = crate::setup::model::find_pending_gguf_model(model) {
        return pending.size;
    }
    if engine == "whisper" {
        if let Some(mb) = crate::setup::model::whisper_model_size_mb(model) {
            return u64::from(mb) * 1_000_000;
        }
    }
    0
}

/// Estimate working memory footprint in MiB from on-disk model size.
///
/// GGUF/GGML weights plus runtime KV/activation buffers typically occupy
/// roughly `1.25x` the weight file size plus a small 128 MiB runtime floor.
pub fn estimate_memory_mb(size_bytes: u64) -> u64 {
    let weight_mb = size_bytes / (1024 * 1024);
    if weight_mb == 0 {
        256
    } else {
        (weight_mb * 5) / 4 + 128
    }
}

/// Build a `CandidateSpec` for `(engine, model)` against `models_dir`.
pub fn inspect_candidate_in(engine: &str, model: &str, models_dir: &Path) -> CandidateSpec {
    let parsed_engine = crate::config_set::parse_engine(engine);
    let is_cloud = parsed_engine
        .map(|e| e.info().location == EngineLocation::Cloud)
        .unwrap_or(false);
    let display_engine = parsed_engine
        .map(|e| e.info().display_name)
        .unwrap_or(engine);
    let size_bytes = estimate_model_size_bytes(engine, model);
    let estimated_memory_mb = if is_cloud {
        0
    } else {
        estimate_memory_mb(size_bytes)
    };
    let installed = if is_cloud {
        true
    } else {
        model_catalog::model_health_in(models_dir, engine, model) == ModelHealth::Present
            || (engine == "whisper"
                && crate::transcribe::whisper::resolve_model_path_in(models_dir, model).is_ok())
    };
    CandidateSpec {
        engine: engine.to_string(),
        model: model.to_string(),
        display_name: format!("{display_engine} ({model})"),
        size_bytes,
        estimated_memory_mb,
        installed,
        is_cloud,
    }
}

/// Discover and shortlist candidate models to evaluate.
///
/// - If `explicit` is provided, inspects those `(engine, model)` pairs.
/// - Otherwise discovers installed local models across supported catalog
///   engines, prioritizing the currently configured local model first.
/// - Enforces [`CalibrationPolicy`] (cloud models excluded unless
///   `allow_cloud`, missing models never downloaded unless `allow_download`),
///   [`HardwareBudget::memory_ceiling_mb`], and `hardware.max_candidates`.
pub fn build_shortlist(
    config: &Config,
    explicit: Option<&[(String, String)]>,
    models_dir: &Path,
    hardware: &HardwareBudget,
    policy: CalibrationPolicy,
) -> CandidateShortlist {
    let raw_specs: Vec<CandidateSpec> = if let Some(pairs) = explicit {
        pairs
            .iter()
            .map(|(e, m)| inspect_candidate_in(e, m, models_dir))
            .collect()
    } else {
        discover_installed_candidates(config, models_dir)
    };

    filter_shortlist(raw_specs, hardware, policy)
}

/// Filter an already-constructed list of `CandidateSpec`s through policy,
/// memory budget, and candidate limit rules. Useful for both production
/// discovery and offline unit tests.
pub fn filter_shortlist(
    specs: Vec<CandidateSpec>,
    hardware: &HardwareBudget,
    policy: CalibrationPolicy,
) -> CandidateShortlist {
    let ceiling_mb = hardware.memory_ceiling_mb();
    let max_candidates = hardware.max_candidates.max(1);
    let mut eligible = Vec::new();
    let mut excluded = Vec::new();
    let mut needs_download = Vec::new();

    for spec in specs {
        if spec.is_cloud && !policy.allow_cloud {
            excluded.push(ExcludedCandidate {
                engine: spec.engine,
                model: spec.model,
                display_name: spec.display_name,
                size_bytes: spec.size_bytes,
                reason: ExclusionReason::CloudNotConsented,
            });
            continue;
        }

        if !spec.is_cloud && ceiling_mb > 0 && spec.estimated_memory_mb > ceiling_mb {
            excluded.push(ExcludedCandidate {
                engine: spec.engine,
                model: spec.model,
                display_name: spec.display_name,
                size_bytes: spec.size_bytes,
                reason: ExclusionReason::InsufficientMemory {
                    required_mb: spec.estimated_memory_mb,
                    available_mb: ceiling_mb,
                },
            });
            continue;
        }

        if !spec.installed {
            if policy.allow_download {
                needs_download.push(spec);
            } else {
                let download_hint = model_catalog::download_command(&spec.engine, &spec.model);
                excluded.push(ExcludedCandidate {
                    engine: spec.engine,
                    model: spec.model,
                    display_name: spec.display_name,
                    size_bytes: spec.size_bytes,
                    reason: ExclusionReason::NotInstalled { download_hint },
                });
            }
            continue;
        }

        if eligible.len() < max_candidates {
            eligible.push(spec);
        }
    }

    CandidateShortlist {
        eligible,
        excluded,
        needs_download,
    }
}

fn discover_installed_candidates(config: &Config, models_dir: &Path) -> Vec<CandidateSpec> {
    let mut seen = std::collections::HashSet::new();
    let mut found = Vec::new();

    // Put the currently configured local model first so the user always sees
    // how their existing setup compares.
    let current_engine = config.engine.name();
    let current_model = config.model_name();
    if config.engine.info().location == EngineLocation::Local && !current_model.is_empty() {
        let spec = inspect_candidate_in(current_engine, current_model, models_dir);
        if spec.installed && seen.insert((spec.engine.clone(), spec.model.clone())) {
            found.push(spec);
        }
    }

    for &engine in model_catalog::CATALOG_ENGINES {
        for model in model_catalog::supported_model_catalog(engine) {
            if seen.contains(&(engine.to_string(), model.to_string())) {
                continue;
            }
            let spec = inspect_candidate_in(engine, model, models_dir);
            if spec.installed {
                seen.insert((spec.engine.clone(), spec.model.clone()));
                found.push(spec);
            }
        }
    }

    found
}

/// Trait for evaluating a single candidate model on recorded calibration phrases.
pub trait CandidateEvaluator: Send + Sync {
    fn evaluate(
        &self,
        candidate: &CandidateSpec,
        takes: &[RecordedPhrase],
        timeout: Duration,
    ) -> Result<CandidateMeasurement, ExclusionReason>;
}

/// Evaluate all eligible candidates in `shortlist` using `evaluator`, returning
/// measured candidates and combined exclusions.
pub fn evaluate_shortlist<E: CandidateEvaluator>(
    shortlist: &CandidateShortlist,
    takes: &[RecordedPhrase],
    hardware: &HardwareBudget,
    evaluator: &E,
) -> (Vec<CandidateMeasurement>, Vec<ExcludedCandidate>) {
    let timeout = Duration::from_secs(hardware.max_phrase_timeout_secs.max(1));
    let mut measurements = Vec::new();
    let mut excluded = shortlist.excluded.clone();

    for candidate in &shortlist.eligible {
        match evaluator.evaluate(candidate, takes, timeout) {
            Ok(measurement) => measurements.push(measurement),
            Err(reason) => excluded.push(ExcludedCandidate {
                engine: candidate.engine.clone(),
                model: candidate.model.clone(),
                display_name: candidate.display_name.clone(),
                size_bytes: candidate.size_bytes,
                reason,
            }),
        }
    }

    (measurements, excluded)
}

/// Real candidate evaluator backed by Voxtype's `create_engine_transcriber`
/// (`voxasr` in-process GGUF/GGML engines).
pub struct VoxtypeTranscriberEvaluator {
    base_config: Config,
    policy: CalibrationPolicy,
}

impl VoxtypeTranscriberEvaluator {
    pub fn new(base_config: Config, policy: CalibrationPolicy) -> Self {
        Self {
            base_config,
            policy,
        }
    }

    fn config_for_candidate(&self, candidate: &CandidateSpec) -> Result<Config, ExclusionReason> {
        let engine = candidate
            .engine
            .parse::<TranscriptionEngine>()
            .map_err(|_| ExclusionReason::UnsupportedBackend {
                message: format!("unknown engine '{}'", candidate.engine),
            })?;
        if engine.info().location == EngineLocation::Cloud && !self.policy.allow_cloud {
            return Err(ExclusionReason::CloudNotConsented);
        }
        let mut cfg = self.base_config.clone();
        cfg.engine = engine;
        match engine {
            TranscriptionEngine::Whisper => {
                cfg.whisper.model = candidate.model.clone();
                cfg.whisper.mode = Some(crate::config::WhisperMode::Local);
                cfg.whisper.gpu_isolation = false;
            }
            TranscriptionEngine::Parakeet => {
                let mut p = cfg.parakeet.unwrap_or_default();
                p.model = candidate.model.clone();
                cfg.parakeet = Some(p);
            }
            TranscriptionEngine::Cohere => {
                let mut c = cfg.cohere.unwrap_or_default();
                c.model = candidate.model.clone();
                cfg.cohere = Some(c);
            }
            TranscriptionEngine::Gguf => {
                let mut g = cfg.gguf.unwrap_or_default();
                g.model = candidate.model.clone();
                if let Some(meta) = crate::setup::model::find_pending_gguf_model(&candidate.model) {
                    g.architecture = meta.arch.to_string();
                }
                cfg.gguf = Some(g);
            }
            TranscriptionEngine::TinyAsr => {
                let mut t = cfg.tinyasr.unwrap_or_default();
                t.model = candidate.model.clone();
                cfg.tinyasr = Some(t);
            }
            TranscriptionEngine::Moonshine => {
                let mut m = cfg.moonshine.unwrap_or_default();
                m.model = candidate.model.clone();
                cfg.moonshine = Some(m);
            }
            TranscriptionEngine::SenseVoice => {
                let mut s = cfg.sensevoice.unwrap_or_default();
                s.model = candidate.model.clone();
                cfg.sensevoice = Some(s);
            }
            TranscriptionEngine::Paraformer => {
                let mut p = cfg.paraformer.unwrap_or_default();
                p.model = candidate.model.clone();
                cfg.paraformer = Some(p);
            }
            TranscriptionEngine::Dolphin => {
                let mut d = cfg.dolphin.unwrap_or_default();
                d.model = candidate.model.clone();
                cfg.dolphin = Some(d);
            }
            TranscriptionEngine::Omnilingual => {
                let mut o = cfg.omnilingual.unwrap_or_default();
                o.model = candidate.model.clone();
                cfg.omnilingual = Some(o);
            }
            _ => {
                return Err(ExclusionReason::UnsupportedBackend {
                    message: format!("calibration does not support engine '{}'", candidate.engine),
                });
            }
        }
        Ok(cfg)
    }
}

impl CandidateEvaluator for VoxtypeTranscriberEvaluator {
    fn evaluate(
        &self,
        candidate: &CandidateSpec,
        takes: &[RecordedPhrase],
        timeout: Duration,
    ) -> Result<CandidateMeasurement, ExclusionReason> {
        let cfg = self.config_for_candidate(candidate)?;
        let rss_before_mb = current_process_rss_mb();
        let load_started = Instant::now();
        let transcriber = crate::transcribe::create_engine_transcriber(&cfg).map_err(|e| {
            ExclusionReason::LoadFailed {
                message: e.to_string(),
            }
        })?;
        let load_ms = load_started.elapsed().as_millis() as u64;
        let meta = transcriber.runtime_metadata();

        let mut phrase_results = Vec::with_capacity(takes.len());
        let transcriber: std::sync::Arc<dyn crate::transcribe::Transcriber> =
            std::sync::Arc::from(transcriber);

        for take in takes {
            let t = std::sync::Arc::clone(&transcriber);
            let samples = take.samples.clone();
            let (tx, rx) = mpsc::channel();
            let started = Instant::now();
            std::thread::spawn(move || {
                let res = t.transcribe(&samples);
                let _ = tx.send(res);
            });

            match rx.recv_timeout(timeout) {
                Ok(Ok(hypothesis)) => {
                    let inference_ms = started.elapsed().as_millis() as u64;
                    phrase_results.push(PhraseMeasurement {
                        phrase_id: take.phrase.id.clone(),
                        reference: take.phrase.text.clone(),
                        hypothesis,
                        audio_duration_secs: take.duration_secs(),
                        inference_ms,
                    });
                }
                Ok(Err(e)) => {
                    return Err(ExclusionReason::InferenceFailed {
                        message: e.to_string(),
                    });
                }
                Err(_) => {
                    return Err(ExclusionReason::TimedOut {
                        elapsed_ms: started.elapsed().as_millis() as u64,
                        limit_ms: timeout.as_millis() as u64,
                    });
                }
            }
        }

        let rss_after_mb = current_process_rss_mb();
        let measured_delta_mb = match (rss_before_mb, rss_after_mb) {
            (Some(before), Some(after)) if after > before + 16 => Some(after - before),
            _ => None,
        };
        let memory_mb = measured_delta_mb.unwrap_or(candidate.estimated_memory_mb);

        Ok(CandidateMeasurement {
            engine: candidate.engine.clone(),
            model: candidate.model.clone(),
            display_name: candidate.display_name.clone(),
            size_bytes: candidate.size_bytes,
            memory_mb,
            load_ms: meta.model_load_ms.or(Some(load_ms)),
            backend: meta.backend,
            phrases: phrase_results,
        })
    }
}

/// Read current process RSS in MiB on Linux (`/proc/self/statm`).
fn current_process_rss_mb() -> Option<u64> {
    #[cfg(target_os = "linux")]
    {
        let statm = std::fs::read_to_string("/proc/self/statm").ok()?;
        let rss_pages = statm.split_whitespace().nth(1)?.parse::<u64>().ok()?;
        let page_size = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
        if page_size <= 0 {
            return None;
        }
        Some((rss_pages * page_size as u64) / (1024 * 1024))
    }
    #[cfg(not(target_os = "linux"))]
    {
        None
    }
}

/// Scripted behavior for one candidate in [`MockEvaluator`].
#[derive(Debug, Clone)]
pub enum MockBehavior {
    /// Produce `(phrase_id -> hypothesis)` transcripts with fixed latency and memory.
    Succeed {
        transcripts: HashMap<String, String>,
        latency_ms_per_phrase: u64,
        memory_mb: u64,
        load_ms: u64,
        backend: Option<String>,
    },
    /// Simulate a load failure or timeout.
    Fail(ExclusionReason),
}

/// Deterministic offline evaluator for unit tests and fixture benchmarks.
#[derive(Debug, Default)]
pub struct MockEvaluator {
    behaviors: HashMap<(String, String), MockBehavior>,
}

impl MockEvaluator {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_candidate(
        mut self,
        engine: impl Into<String>,
        model: impl Into<String>,
        behavior: MockBehavior,
    ) -> Self {
        self.behaviors
            .insert((engine.into(), model.into()), behavior);
        self
    }
}

impl CandidateEvaluator for MockEvaluator {
    fn evaluate(
        &self,
        candidate: &CandidateSpec,
        takes: &[RecordedPhrase],
        timeout: Duration,
    ) -> Result<CandidateMeasurement, ExclusionReason> {
        let key = (candidate.engine.clone(), candidate.model.clone());
        let Some(behavior) = self.behaviors.get(&key) else {
            return Err(ExclusionReason::LoadFailed {
                message: format!("no mock behavior registered for {}:{}", key.0, key.1),
            });
        };

        match behavior {
            MockBehavior::Fail(reason) => Err(reason.clone()),
            MockBehavior::Succeed {
                transcripts,
                latency_ms_per_phrase,
                memory_mb,
                load_ms,
                backend,
            } => {
                let limit_ms = timeout.as_millis() as u64;
                if *latency_ms_per_phrase > limit_ms {
                    return Err(ExclusionReason::TimedOut {
                        elapsed_ms: *latency_ms_per_phrase,
                        limit_ms,
                    });
                }
                let phrases = takes
                    .iter()
                    .map(|take| {
                        let hypothesis = transcripts
                            .get(&take.phrase.id)
                            .cloned()
                            .unwrap_or_default();
                        PhraseMeasurement {
                            phrase_id: take.phrase.id.clone(),
                            reference: take.phrase.text.clone(),
                            hypothesis,
                            audio_duration_secs: take.duration_secs(),
                            inference_ms: *latency_ms_per_phrase,
                        }
                    })
                    .collect();

                Ok(CandidateMeasurement {
                    engine: candidate.engine.clone(),
                    model: candidate.model.clone(),
                    display_name: candidate.display_name.clone(),
                    size_bytes: candidate.size_bytes,
                    memory_mb: *memory_mb,
                    load_ms: Some(*load_ms),
                    backend: backend.clone(),
                    phrases,
                })
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_candidate_list_validates_format() {
        let parsed =
            parse_candidate_list("whisper:base.en, parakeet:parakeet-ultra-Q8_0.gguf").unwrap();
        assert_eq!(
            parsed,
            vec![
                ("whisper".to_string(), "base.en".to_string()),
                (
                    "parakeet".to_string(),
                    "parakeet-ultra-Q8_0.gguf".to_string()
                ),
            ]
        );
        assert!(parse_candidate_list("missing-colon").is_err());
        assert!(parse_candidate_list("whisper:").is_err());
    }

    #[test]
    fn shortlist_enforces_privacy_no_autodownload_and_candidate_limit() {
        let specs = vec![
            CandidateSpec {
                engine: "deepgram".into(),
                model: "nova-3".into(),
                display_name: "Deepgram".into(),
                size_bytes: 0,
                estimated_memory_mb: 0,
                installed: true,
                is_cloud: true,
            },
            CandidateSpec {
                engine: "whisper".into(),
                model: "medium.en".into(),
                display_name: "Whisper medium.en".into(),
                size_bytes: 1_500_000_000,
                estimated_memory_mb: 1_900,
                installed: false,
                is_cloud: false,
            },
            CandidateSpec {
                engine: "whisper".into(),
                model: "tiny.en".into(),
                display_name: "Whisper tiny.en".into(),
                size_bytes: 39_000_000,
                estimated_memory_mb: 256,
                installed: true,
                is_cloud: false,
            },
            CandidateSpec {
                engine: "whisper".into(),
                model: "base.en".into(),
                display_name: "Whisper base.en".into(),
                size_bytes: 142_000_000,
                estimated_memory_mb: 320,
                installed: true,
                is_cloud: false,
            },
            CandidateSpec {
                engine: "whisper".into(),
                model: "small.en".into(),
                display_name: "Whisper small.en".into(),
                size_bytes: 466_000_000,
                estimated_memory_mb: 700,
                installed: true,
                is_cloud: false,
            },
        ];

        let budget = HardwareBudget {
            available_ram_mb: 8_192,
            available_vram_mb: None,
            has_gpu: false,
            max_candidates: 2,
            max_phrase_timeout_secs: 30,
        };

        let shortlist = filter_shortlist(specs, &budget, CalibrationPolicy::default());
        assert_eq!(shortlist.eligible.len(), 2);
        assert_eq!(shortlist.eligible[0].model, "tiny.en");
        assert_eq!(shortlist.eligible[1].model, "base.en");
        assert!(shortlist.needs_download.is_empty());
        assert_eq!(shortlist.excluded.len(), 2);
        assert!(matches!(
            shortlist.excluded[0].reason,
            ExclusionReason::CloudNotConsented
        ));
        assert!(matches!(
            shortlist.excluded[1].reason,
            ExclusionReason::NotInstalled { .. }
        ));
    }
}
