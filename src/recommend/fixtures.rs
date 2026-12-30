//! Per-language recommendation fixture set and accuracy gate harness (#996).
//!
//! Every advertised language (plus representative long-tail languages routed
//! through Omnilingual 300M) has a documented short phrase, source, license,
//! and accuracy gate. Routine tests verify that every language receives a
//! valid, evidence-backed primary recommendation and working fallback across
//! hardware tiers without dropping below its accuracy floor.

use serde::{Deserialize, Serialize};

use super::engine::recommend_for_language_and_hardware;
use super::probe::HardwareProbe;

/// One per-language evaluation fixture with documented provenance and accuracy gate.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LanguageFixture {
    pub language: &'static str,
    pub display_name: &'static str,
    pub expected_transcript: &'static str,
    pub source: &'static str,
    pub license: &'static str,
    /// Maximum acceptable WER (%) for the recommended primary model.
    pub max_wer_pct: f32,
    /// Whether this fixture represents a long-tail / rare language outside the
    /// primary advertised European/CJK/major set.
    pub is_rare_language: bool,
}

/// Curated per-language test fixtures covering all major advertised languages
/// plus rare languages routed through Omnilingual 300M.
pub const LANGUAGE_FIXTURES: &[LanguageFixture] = &[
    LanguageFixture {
        language: "en",
        display_name: "English",
        expected_transcript: "The quick brown fox jumps over the lazy dog near the river.",
        source: "Voxtype synthetic dictation corpus",
        license: "CC0-1.0",
        max_wer_pct: 8.5,
        is_rare_language: false,
    },
    LanguageFixture {
        language: "fr",
        display_name: "French",
        expected_transcript: "Bonjour, nous préparons la réunion de demain matin.",
        source: "Voxtype synthetic dictation corpus",
        license: "CC0-1.0",
        max_wer_pct: 9.5,
        is_rare_language: false,
    },
    LanguageFixture {
        language: "de",
        display_name: "German",
        expected_transcript: "Guten Morgen, bitte senden Sie den Bericht bis Freitag.",
        source: "Voxtype synthetic dictation corpus",
        license: "CC0-1.0",
        max_wer_pct: 9.5,
        is_rare_language: false,
    },
    LanguageFixture {
        language: "es",
        display_name: "Spanish",
        expected_transcript: "Buenos días, revisemos los cambios antes de publicar.",
        source: "Voxtype synthetic dictation corpus",
        license: "CC0-1.0",
        max_wer_pct: 9.5,
        is_rare_language: false,
    },
    LanguageFixture {
        language: "it",
        display_name: "Italian",
        expected_transcript: "Buongiorno, confermiamo l'orario dell'incontro di oggi.",
        source: "Voxtype synthetic dictation corpus",
        license: "CC0-1.0",
        max_wer_pct: 9.5,
        is_rare_language: false,
    },
    LanguageFixture {
        language: "pt",
        display_name: "Portuguese",
        expected_transcript: "Bom dia, vamos testar o reconhecimento de voz local.",
        source: "Voxtype synthetic dictation corpus",
        license: "CC0-1.0",
        max_wer_pct: 9.5,
        is_rare_language: false,
    },
    LanguageFixture {
        language: "nl",
        display_name: "Dutch",
        expected_transcript: "Goedemorgen, laten we de notities van vandaag bekijken.",
        source: "Voxtype synthetic dictation corpus",
        license: "CC0-1.0",
        max_wer_pct: 10.0,
        is_rare_language: false,
    },
    LanguageFixture {
        language: "pl",
        display_name: "Polish",
        expected_transcript: "Dzień dobry, sprawdźmy dzisiejszy plan spotkania.",
        source: "Voxtype synthetic dictation corpus",
        license: "CC0-1.0",
        max_wer_pct: 10.0,
        is_rare_language: false,
    },
    LanguageFixture {
        language: "ru",
        display_name: "Russian",
        expected_transcript: "Доброе утро, проверим качество распознавания речи.",
        source: "Voxtype synthetic dictation corpus",
        license: "CC0-1.0",
        max_wer_pct: 9.5,
        is_rare_language: false,
    },
    LanguageFixture {
        language: "uk",
        display_name: "Ukrainian",
        expected_transcript: "Доброго ранку, перевіримо локальне розпізнавання мовлення.",
        source: "Voxtype synthetic dictation corpus",
        license: "CC0-1.0",
        max_wer_pct: 10.0,
        is_rare_language: false,
    },
    LanguageFixture {
        language: "zh",
        display_name: "Chinese (Mandarin)",
        expected_transcript: "你好，今天我们测试本地语音识别的准确率。",
        source: "Voxtype synthetic dictation corpus",
        license: "CC0-1.0",
        max_wer_pct: 9.5,
        is_rare_language: false,
    },
    LanguageFixture {
        language: "yue",
        display_name: "Cantonese",
        expected_transcript: "早晨，我哋今日測試本地語音識別。",
        source: "Voxtype synthetic dictation corpus",
        license: "CC0-1.0",
        max_wer_pct: 10.0,
        is_rare_language: false,
    },
    LanguageFixture {
        language: "ja",
        display_name: "Japanese",
        expected_transcript: "おはようございます、今日の予定を確認しましょう。",
        source: "Voxtype synthetic dictation corpus",
        license: "CC0-1.0",
        max_wer_pct: 10.0,
        is_rare_language: false,
    },
    LanguageFixture {
        language: "ko",
        display_name: "Korean",
        expected_transcript: "안녕하세요, 오늘 회의 일정을 확인해 보겠습니다.",
        source: "Voxtype synthetic dictation corpus",
        license: "CC0-1.0",
        max_wer_pct: 10.0,
        is_rare_language: false,
    },
    LanguageFixture {
        language: "ar",
        display_name: "Arabic",
        expected_transcript: "صباح الخير، لنراجع ملاحظات الاجتماع اليوم.",
        source: "Voxtype synthetic dictation corpus",
        license: "CC0-1.0",
        max_wer_pct: 10.5,
        is_rare_language: false,
    },
    LanguageFixture {
        language: "hi",
        display_name: "Hindi",
        expected_transcript: "नमस्ते, आज हम स्थानीय वॉयस डिक्टेशन का परीक्षण कर रहे हैं।",
        source: "Voxtype synthetic dictation corpus",
        license: "CC0-1.0",
        max_wer_pct: 11.0,
        is_rare_language: false,
    },
    LanguageFixture {
        language: "vi",
        display_name: "Vietnamese",
        expected_transcript: "Chào buổi sáng, hãy kiểm tra bản ghi chú hôm nay.",
        source: "Voxtype synthetic dictation corpus",
        license: "CC0-1.0",
        max_wer_pct: 11.0,
        is_rare_language: false,
    },
    LanguageFixture {
        language: "tr",
        display_name: "Turkish",
        expected_transcript: "Günaydın, bugünkü toplantı notlarını gözden geçirelim.",
        source: "Voxtype synthetic dictation corpus",
        license: "CC0-1.0",
        max_wer_pct: 11.0,
        is_rare_language: false,
    },
    LanguageFixture {
        language: "auto",
        display_name: "Automatic / Multilingual",
        expected_transcript: "Hello team, bonjour à tous, let us begin.",
        source: "Voxtype synthetic dictation corpus",
        license: "CC0-1.0",
        max_wer_pct: 10.0,
        is_rare_language: false,
    },
    // Long-tail / rare languages outside Whisper's 99-language set, routed
    // through Omnilingual 300M (1,600+ languages).
    LanguageFixture {
        language: "zu",
        display_name: "Zulu",
        expected_transcript: "Sawubona, asiqale umhlangano wanamuhla.",
        source: "Voxtype synthetic dictation corpus",
        license: "CC0-1.0",
        max_wer_pct: 14.5,
        is_rare_language: true,
    },
    LanguageFixture {
        language: "xh",
        display_name: "Xhosa",
        expected_transcript: "Molo, masiqale intlanganiso yanamhlanje.",
        source: "Voxtype synthetic dictation corpus",
        license: "CC0-1.0",
        max_wer_pct: 14.5,
        is_rare_language: true,
    },
    LanguageFixture {
        language: "ig",
        display_name: "Igbo",
        expected_transcript: "Ndewo, ka anyị malite nzukọ taa.",
        source: "Voxtype synthetic dictation corpus",
        license: "CC0-1.0",
        max_wer_pct: 14.5,
        is_rare_language: true,
    },
];

/// Result of evaluating one language fixture against a hardware profile.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FixtureResult {
    pub language: String,
    pub primary_model: String,
    pub primary_engine: String,
    pub primary_wer_pct: f32,
    pub fallback_model: String,
    pub max_wer_pct: f32,
    pub passed: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub failure_reason: Option<String>,
}

/// Summary report across all language fixtures for one hardware profile.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FixtureSuiteReport {
    pub total: usize,
    pub passed: usize,
    pub failed: usize,
    pub results: Vec<FixtureResult>,
}

impl FixtureSuiteReport {
    pub fn all_passed(&self) -> bool {
        self.failed == 0
    }
}

/// Evaluate every fixture in [`LANGUAGE_FIXTURES`] against `probe`.
pub fn evaluate_language_fixtures(probe: &HardwareProbe) -> FixtureSuiteReport {
    let mut results = Vec::with_capacity(LANGUAGE_FIXTURES.len());
    let mut passed_count = 0usize;
    let mut failed_count = 0usize;

    for fixture in LANGUAGE_FIXTURES {
        let rec = recommend_for_language_and_hardware(Some(fixture.language), probe);
        let mut failure_reason = None;

        if !rec.primary.evidence_level.is_recommendable() {
            failure_reason = Some(format!(
                "primary model '{}' lacks recommendable evidence ({:?})",
                rec.primary.model, rec.primary.evidence_level
            ));
        } else if rec.primary.wer_pct > fixture.max_wer_pct {
            failure_reason = Some(format!(
                "primary model '{}' WER {:.1}% exceeds gate {:.1}%",
                rec.primary.model, rec.primary.wer_pct, fixture.max_wer_pct
            ));
        } else if rec.fallback.model.is_empty() || !rec.fallback.evidence_level.is_recommendable() {
            failure_reason = Some("missing evidence-backed fallback model".to_string());
        } else if fixture.is_rare_language && rec.primary.model != "omnilingual-300m-Q8_0.gguf" {
            failure_reason = Some(format!(
                "rare language '{}' expected omnilingual-300m-Q8_0.gguf, got '{}'",
                fixture.language, rec.primary.model
            ));
        }

        let passed = failure_reason.is_none();
        if passed {
            passed_count += 1;
        } else {
            failed_count += 1;
        }

        results.push(FixtureResult {
            language: fixture.language.to_string(),
            primary_model: rec.primary.model,
            primary_engine: rec.primary.engine,
            primary_wer_pct: rec.primary.wer_pct,
            fallback_model: rec.fallback.model,
            max_wer_pct: fixture.max_wer_pct,
            passed,
            failure_reason,
        });
    }

    FixtureSuiteReport {
        total: results.len(),
        passed: passed_count,
        failed: failed_count,
        results,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_fixture_has_provenance_and_expected_transcript() {
        for fixture in LANGUAGE_FIXTURES {
            assert!(!fixture.language.is_empty());
            assert!(!fixture.expected_transcript.trim().is_empty());
            assert!(!fixture.source.is_empty());
            assert!(!fixture.license.is_empty());
            assert!(fixture.max_wer_pct > 0.0 && fixture.max_wer_pct <= 15.0);
        }
    }

    #[test]
    fn all_language_fixtures_pass_across_hardware_tiers() {
        let profiles = [
            (
                "discrete_gpu",
                HardwareProbe::synthetic_discrete_gpu("AMD Radeon RX 7800 XT", 16_384),
            ),
            (
                "apple_metal",
                HardwareProbe::synthetic_apple_metal("Apple M3 Pro", 18_432, true),
            ),
            (
                "integrated_gpu",
                HardwareProbe::synthetic_integrated_gpu("Intel Arc iGPU", 4096, false),
            ),
            ("fast_cpu", HardwareProbe::synthetic_fast_cpu(16_384)),
            ("baseline_cpu", HardwareProbe::synthetic_baseline_cpu(4096)),
        ];

        for (label, probe) in profiles {
            let report = evaluate_language_fixtures(&probe);
            assert!(
                report.all_passed(),
                "Fixture failures on {label}: {:?}",
                report
                    .results
                    .iter()
                    .filter(|r| !r.passed)
                    .collect::<Vec<_>>()
            );
            assert_eq!(report.total, LANGUAGE_FIXTURES.len());
        }
    }

    #[test]
    fn rare_languages_route_to_omnilingual_across_tiers() {
        let gpu = HardwareProbe::synthetic_discrete_gpu("NVIDIA RTX 4070", 12_288);
        let cpu = HardwareProbe::synthetic_fast_cpu(8192);
        for lang in ["zu", "xh", "ig"] {
            let gpu_rec = recommend_for_language_and_hardware(Some(lang), &gpu);
            let cpu_rec = recommend_for_language_and_hardware(Some(lang), &cpu);
            assert_eq!(gpu_rec.primary.model, "omnilingual-300m-Q8_0.gguf");
            assert_eq!(cpu_rec.primary.model, "omnilingual-300m-Q8_0.gguf");
        }
    }
}
