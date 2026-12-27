//! Deterministic language + hardware model recommender (#994).
//!
//! Given a requested language and a [`HardwareProbe`], chooses a primary
//! checkpoint and a working fallback from the evidence-backed
//! [`crate::recommend::matrix`] records, and explains the choice clearly.

use serde::{Deserialize, Serialize};

use super::matrix::{
    model_support_matrix, DeviceTier, DeviceTierProfile, EvidenceLevel, LanguageEvidence,
    ModelSupportRecord,
};
use super::probe::HardwareProbe;

/// Schema version for serialized recommendation output.
pub const RECOMMEND_SCHEMA_VERSION: u32 = 1;

/// Maximum Word Error Rate (%) allowed for a model to be recommended.
pub const MAX_RECOMMENDED_WER_PCT: f32 = 15.0;

/// One concrete model + backend + device choice.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModelPick {
    pub engine: String,
    pub model: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gguf_architecture: Option<String>,
    pub display_name: String,
    pub backend: String,
    pub device: String,
    pub download_bytes: u64,
    pub estimated_memory_mb: u32,
    pub estimated_latency_ms_per_10s: u32,
    pub wer_pct: f32,
    pub evidence_level: EvidenceLevel,
    pub reason: String,
}

/// Complete recommendation returned by [`recommend_for_language_and_hardware`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LanguageHardwareRecommendation {
    pub schema_version: u32,
    pub requested_language: String,
    pub device_tier: DeviceTier,
    pub primary: ModelPick,
    pub fallback: ModelPick,
    pub explanation: String,
    pub unavailable_accelerators: Vec<String>,
    pub probe: HardwareProbe,
}

/// Normalize a user-supplied language tag (`"en-US"`, `"zh_CN"`, `""`, `None`)
/// into a canonical lowercase code (`"en"`, `"zh"`, `"auto"`).
pub fn normalize_language(language: Option<&str>) -> String {
    let Some(raw) = language.map(str::trim).filter(|s| !s.is_empty()) else {
        return "auto".to_string();
    };
    let lower = raw.to_ascii_lowercase();
    if matches!(lower.as_str(), "auto" | "multi" | "multilingual") {
        return "auto".to_string();
    }
    lower.split(['-', '_']).next().unwrap_or(&lower).to_string()
}

/// Recommend the best model for `language` on the live machine.
pub fn recommend_for_language(language: Option<&str>) -> LanguageHardwareRecommendation {
    let probe = HardwareProbe::detect();
    recommend_for_language_and_hardware(language, &probe)
}

/// Deterministically recommend a primary model and a working fallback for
/// `language` on `probe`.
pub fn recommend_for_language_and_hardware(
    language: Option<&str>,
    probe: &HardwareProbe,
) -> LanguageHardwareRecommendation {
    let lang = normalize_language(language);
    let tier_order = fallback_tier_order(probe);

    let mut candidates = collect_candidates(&lang, probe, &tier_order);
    candidates.sort_by(|a, b| {
        a.score
            .total_cmp(&b.score)
            .then_with(|| a.record.checkpoint.cmp(b.record.checkpoint))
    });

    let best = candidates
        .first()
        .cloned()
        .unwrap_or_else(|| universal_emergency_candidate(&lang, probe));

    let primary = build_pick(&lang, &best, probe);

    // Pick a working CPU-capable fallback distinct from primary when possible.
    let cpu_tier = if probe.cpu.is_fast_cpu() {
        DeviceTier::FastCpu
    } else {
        DeviceTier::BaselineCpu
    };
    let cpu_tiers = [cpu_tier, DeviceTier::BaselineCpu, DeviceTier::FastCpu];
    let mut cpu_candidates = collect_candidates(&lang, probe, &cpu_tiers);
    cpu_candidates.sort_by(|a, b| {
        a.score
            .total_cmp(&b.score)
            .then_with(|| a.record.checkpoint.cmp(b.record.checkpoint))
    });

    let fallback_candidate = cpu_candidates
        .iter()
        .find(|c| c.record.checkpoint != primary.model)
        .or_else(|| {
            candidates
                .iter()
                .find(|c| c.record.checkpoint != primary.model)
        })
        .or_else(|| cpu_candidates.first())
        .cloned()
        .unwrap_or_else(|| universal_emergency_candidate(&lang, probe));

    let fallback = build_pick(&lang, &fallback_candidate, probe);

    let mut explanation = format!(
        "Recommended {} ({}) on {} for {}: {}",
        primary.display_name,
        primary.model,
        primary.device,
        language_label(&lang),
        primary.reason
    );
    if !probe.unavailable_reasons.is_empty() {
        explanation.push_str(" Unavailable acceleration: ");
        explanation.push_str(&probe.unavailable_reasons.join("; "));
        explanation.push('.');
    }

    LanguageHardwareRecommendation {
        schema_version: RECOMMEND_SCHEMA_VERSION,
        requested_language: lang,
        device_tier: probe.selected_tier,
        primary,
        fallback,
        explanation,
        unavailable_accelerators: probe.unavailable_reasons.clone(),
        probe: probe.clone(),
    }
}

#[derive(Clone)]
struct ScoredCandidate {
    record: &'static ModelSupportRecord,
    evidence: &'static LanguageEvidence,
    profile: &'static DeviceTierProfile,
    score: f64,
}

/// Ordered list of device tiers this machine can actually execute on, best first.
fn fallback_tier_order(probe: &HardwareProbe) -> Vec<DeviceTier> {
    let mut order = Vec::new();
    let cpu_tier = if probe.cpu.is_fast_cpu() {
        DeviceTier::FastCpu
    } else {
        DeviceTier::BaselineCpu
    };

    let push_if_usable = |order: &mut Vec<DeviceTier>, tier: DeviceTier| {
        if !order.contains(&tier) && probe.best_usable_device_for(tier).is_some() {
            order.push(tier);
        }
    };

    // Start with the probe's selected tier, then walk down verified usable tiers.
    push_if_usable(&mut order, probe.selected_tier);
    push_if_usable(&mut order, DeviceTier::DiscreteGpu);
    push_if_usable(&mut order, DeviceTier::AppleMetal);
    push_if_usable(&mut order, DeviceTier::IntegratedGpu);
    push_if_usable(&mut order, DeviceTier::IntelNpu);
    push_if_usable(&mut order, DeviceTier::HexagonNpu);
    if !order.contains(&cpu_tier) {
        order.push(cpu_tier);
    }
    if !order.contains(&DeviceTier::BaselineCpu) {
        order.push(DeviceTier::BaselineCpu);
    }
    order
}

fn collect_candidates(
    lang: &str,
    probe: &HardwareProbe,
    tier_order: &[DeviceTier],
) -> Vec<ScoredCandidate> {
    let gpu_vram = probe.best_gpu_vram_mb().unwrap_or(0);
    let ram_mb = probe.cpu.total_ram_mb;
    let mut out = Vec::new();

    for record in model_support_matrix() {
        let Some(evidence) = record.evidence_for(lang) else {
            continue;
        };
        if !evidence.level.is_recommendable() || evidence.wer_pct > MAX_RECOMMENDED_WER_PCT {
            continue;
        }
        // Memory guard: never recommend a model that exceeds system RAM.
        if u64::from(record.min_ram_mb) > ram_mb {
            continue;
        }

        // Find the best usable tier profile for this record.
        let Some((tier_rank, profile)) = tier_order.iter().enumerate().find_map(|(idx, &tier)| {
            let profile = record.profile_for(tier)?;
            if tier.is_gpu() && gpu_vram > 0 && u64::from(record.min_vram_mb) > gpu_vram {
                return None;
            }
            // On an NPU tier, only pick profiles that are actually verified or
            // explicitly runnable when the NPU itself is verified usable.
            if tier.is_npu() && probe.best_usable_device_for(tier).is_none() {
                return None;
            }
            Some((idx, profile))
        }) else {
            continue;
        };

        let score = score_candidate(record, evidence, profile, tier_rank, probe);
        out.push(ScoredCandidate {
            record,
            evidence,
            profile,
            score,
        });
    }

    out
}

/// Deterministic calibration-style scorer (#994):
/// 1. Language accuracy (WER) dominates.
/// 2. Verified exact-language evidence beats wildcard/evaluated-only evidence.
/// 3. Running on the primary accelerated tier beats falling back to CPU.
/// 4. Latency, memory footprint, and battery suitability break ties cleanly.
fn score_candidate(
    record: &ModelSupportRecord,
    evidence: &LanguageEvidence,
    profile: &DeviceTierProfile,
    tier_rank: usize,
    probe: &HardwareProbe,
) -> f64 {
    let mut score = f64::from(evidence.wer_pct) * 100.0;

    // Prefer verified evidence and exact-language measurements over wildcards.
    if evidence.level == EvidenceLevel::Verified {
        score -= 25.0;
    }
    if evidence.language != "*" {
        score -= 35.0;
    }

    // Prefer running on the machine's best usable tier rather than falling back.
    score += (tier_rank as f64) * 90.0;

    // Latency (ms for a 10s utterance) and memory footprint.
    score += f64::from(profile.latency_ms_per_10s) * 0.12;
    score += f64::from(profile.memory_mb) * 0.015;

    // Battery suitability on laptops running on battery.
    if probe.on_battery && !profile.battery_friendly {
        score += 85.0;
    }

    // Slight preference for smaller downloads when everything else is equal.
    score += (record.download_bytes as f64 / 1e9) * 8.0;

    score
}

fn universal_emergency_candidate(lang: &str, probe: &HardwareProbe) -> ScoredCandidate {
    let record = super::matrix::find_model_record("omnilingual-300m-Q8_0.gguf")
        .filter(|r| r.supports_language(lang))
        .or_else(|| super::matrix::find_model_record("base"))
        .expect("matrix always includes base and omnilingual-300m-Q8_0.gguf");
    let evidence = record.evidence_for(lang).unwrap_or(&record.evidence[0]);
    let profile = record
        .profile_for(DeviceTier::BaselineCpu)
        .or_else(|| record.profile_for(DeviceTier::FastCpu))
        .unwrap_or(&record.device_profiles[0]);
    ScoredCandidate {
        record,
        evidence,
        profile,
        score: score_candidate(record, evidence, profile, 10, probe),
    }
}

fn build_pick(lang: &str, candidate: &ScoredCandidate, probe: &HardwareProbe) -> ModelPick {
    let device = probe
        .best_usable_device_for(candidate.profile.tier)
        .map(|d| format!("{} ({})", d.device_id, d.name))
        .unwrap_or_else(|| candidate.profile.tier.label().to_string());

    let size_mb = candidate.record.download_bytes / 1_000_000;
    let reason = format!(
        "~{:.1}% WER for {}, ~{} ms per 10s clip on {}, ~{} MB download ({} memory)",
        candidate.evidence.wer_pct,
        language_label(lang),
        candidate.profile.latency_ms_per_10s,
        candidate.profile.tier.label(),
        size_mb,
        if candidate.profile.memory_mb >= 1024 {
            format!("{:.1} GB", f64::from(candidate.profile.memory_mb) / 1024.0)
        } else {
            format!("{} MB", candidate.profile.memory_mb)
        }
    );

    ModelPick {
        engine: candidate.record.engine.to_string(),
        model: candidate.record.checkpoint.to_string(),
        gguf_architecture: candidate.record.gguf_architecture.map(str::to_string),
        display_name: candidate.record.display_name.to_string(),
        backend: candidate.profile.runtime.to_string(),
        device,
        download_bytes: candidate.record.download_bytes,
        estimated_memory_mb: candidate.profile.memory_mb,
        estimated_latency_ms_per_10s: candidate.profile.latency_ms_per_10s,
        wer_pct: candidate.evidence.wer_pct,
        evidence_level: candidate.evidence.level,
        reason,
    }
}

fn language_label(code: &str) -> &str {
    match code {
        "auto" => "automatic multilingual detection",
        "en" => "English",
        "fr" => "French",
        "de" => "German",
        "es" => "Spanish",
        "it" => "Italian",
        "pt" => "Portuguese",
        "nl" => "Dutch",
        "pl" => "Polish",
        "ru" => "Russian",
        "uk" => "Ukrainian",
        "zh" => "Chinese (Mandarin)",
        "yue" => "Cantonese",
        "ja" => "Japanese",
        "ko" => "Korean",
        "ar" => "Arabic",
        "hi" => "Hindi",
        "vi" => "Vietnamese",
        "tr" => "Turkish",
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::recommend::probe::{AcceleratorKind, DeviceUsability, ProbedDevice};

    #[test]
    fn normalize_language_handles_regions_and_auto() {
        assert_eq!(normalize_language(None), "auto");
        assert_eq!(normalize_language(Some("")), "auto");
        assert_eq!(normalize_language(Some("auto")), "auto");
        assert_eq!(normalize_language(Some("en-US")), "en");
        assert_eq!(normalize_language(Some("de_AT")), "de");
        assert_eq!(normalize_language(Some("zh-CN")), "zh");
    }

    #[test]
    fn discrete_gpu_picks_strong_language_specialists() {
        let gpu = HardwareProbe::synthetic_discrete_gpu("AMD Radeon RX 7800 XT", 16_384);

        let en = recommend_for_language_and_hardware(Some("en"), &gpu);
        assert_eq!(en.device_tier, DeviceTier::DiscreteGpu);
        assert!(
            matches!(
                en.primary.model.as_str(),
                "parakeet-ultra-Q8_0.gguf" | "cohere-transcribe-2.0-Q8_0.gguf"
            ),
            "unexpected en pick: {}",
            en.primary.model
        );
        assert_ne!(en.primary.model, en.fallback.model);

        let ru = recommend_for_language_and_hardware(Some("ru"), &gpu);
        assert_eq!(ru.primary.model, "gigaam-v4-e2e-rnnt-Q8_0.gguf");

        let zh = recommend_for_language_and_hardware(Some("zh"), &gpu);
        assert_eq!(zh.primary.model, "Qwen3-ASR-1.7B-Q8_0.gguf");

        let rare = recommend_for_language_and_hardware(Some("zu"), &gpu);
        assert_eq!(rare.primary.model, "omnilingual-300m-Q8_0.gguf");
    }

    #[test]
    fn low_ram_baseline_cpu_avoids_heavy_models() {
        let low_ram = HardwareProbe::synthetic_baseline_cpu(2048);

        let en = recommend_for_language_and_hardware(Some("en"), &low_ram);
        assert_eq!(en.device_tier, DeviceTier::BaselineCpu);
        assert!(en.primary.estimated_memory_mb <= 1024);
        assert_eq!(en.primary.backend, "voxasr-cpu");

        let ja = recommend_for_language_and_hardware(Some("ja"), &low_ram);
        assert!(ja.primary.estimated_memory_mb <= 1024);
    }

    #[test]
    fn recommendation_is_deterministic_across_repeated_calls() {
        let gpu = HardwareProbe::synthetic_discrete_gpu("NVIDIA RTX 4080", 16_384);
        let first = recommend_for_language_and_hardware(Some("fr"), &gpu);
        let second = recommend_for_language_and_hardware(Some("fr"), &gpu);
        assert_eq!(first, second);
    }

    #[test]
    fn explanation_mentions_unavailable_acceleration_when_gpu_is_broken() {
        let cpu = HardwareProbe::synthetic_fast_cpu(16_384).cpu;
        let probe = HardwareProbe::from_parts(
            vec![
                ProbedDevice {
                    kind: AcceleratorKind::DiscreteGpu,
                    name: "Intel Arc A770".to_string(),
                    vendor: "Intel".to_string(),
                    driver: "Vulkan 1.3".to_string(),
                    runtime: "voxasr-vulkan".to_string(),
                    device_id: "vulkan:0".to_string(),
                    memory_mb: Some(16_384),
                    free_memory_mb: Some(16_384),
                    usability: DeviceUsability::Unusable,
                    inference_verified: false,
                    reason: Some("quarantined after driver crash".to_string()),
                },
                ProbedDevice {
                    kind: AcceleratorKind::Cpu,
                    name: "CPU (avx2, 8 cores)".to_string(),
                    vendor: "x86_64".to_string(),
                    driver: "native".to_string(),
                    runtime: "voxasr-cpu".to_string(),
                    device_id: "cpu".to_string(),
                    memory_mb: Some(16_384),
                    free_memory_mb: Some(12_288),
                    usability: DeviceUsability::Usable,
                    inference_verified: true,
                    reason: None,
                },
            ],
            cpu,
            false,
        );
        let rec = recommend_for_language_and_hardware(Some("en"), &probe);
        assert!(rec.explanation.contains("Unavailable acceleration"));
        assert!(rec.explanation.contains("Intel Arc A770"));
        assert_eq!(rec.unavailable_accelerators.len(), 1);
    }
}
