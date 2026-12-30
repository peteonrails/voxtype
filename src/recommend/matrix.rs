//! Versioned per-checkpoint language support, quality evidence, and
//! per-device-tier performance matrix (#992).
//!
//! Supported, evaluated, and recommended are distinct concepts:
//! - A model may *support* a language in its vocabulary without measured
//!   evidence (`EvidenceLevel::SupportedOnly`).
//! - Only checkpoints with measured evidence (`EvidenceLevel::Evaluated` or
//!   `EvidenceLevel::Verified`) may be recommended.
//! - Explicit language selection, automatic language detection, and
//!   mixed-language dictation are recorded separately.

use serde::{Deserialize, Serialize};

/// Schema version for serialized matrix and coverage audit outputs.
pub const MATRIX_SCHEMA_VERSION: u32 = 1;

/// The 25 European languages covered by Parakeet Ultra and Canary-1B-v2.
pub const EUROPEAN_25: &[&str] = &[
    "bg", "hr", "cs", "da", "nl", "en", "et", "fi", "fr", "de", "el", "hu", "it", "lv", "lt", "mt",
    "pl", "pt", "ro", "sk", "sl", "es", "sv", "ru", "uk",
];

/// Languages advertised in Voxtype's language-first picker and audited for
/// tested recommendations and working fallbacks.
pub const ADVERTISED_LANGUAGES: &[&str] = &[
    "en", "fr", "de", "es", "it", "pt", "nl", "pl", "ru", "uk", "zh", "yue", "ja", "ko", "ar",
    "hi", "vi", "tr", "sv", "da", "fi", "cs", "el", "hu", "ro", "auto",
];

/// How much empirical evidence backs a model's performance on a language.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EvidenceLevel {
    /// Advertised by upstream metadata only; never eligible for recommendation.
    SupportedOnly,
    /// Evaluated on benchmark/fixture corpora; eligible for recommendation.
    Evaluated,
    /// Verified end-to-end on real hardware with regression fixtures.
    Verified,
}

impl EvidenceLevel {
    pub const fn is_recommendable(self) -> bool {
        matches!(self, Self::Evaluated | Self::Verified)
    }
}

/// Hardware performance tier used to match checkpoints to a user's machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeviceTier {
    /// Dedicated Vulkan GPU (AMD, NVIDIA, Intel Arc discrete) with ample VRAM.
    DiscreteGpu,
    /// Apple Silicon unified-memory Metal GPU.
    AppleMetal,
    /// Integrated Vulkan GPU (Intel iGPU, AMD APU).
    IntegratedGpu,
    /// Validated Intel NPU running via OpenVINO.
    IntelNpu,
    /// Validated Qualcomm Hexagon NPU running via FastRPC.
    HexagonNpu,
    /// Modern CPU with AVX2, AVX-512, or ARM NEON SIMD kernels and >= 8 GB RAM.
    FastCpu,
    /// Older CPU without AVX2/NEON or low-RAM machine (< 8 GB RAM).
    BaselineCpu,
}

impl DeviceTier {
    pub const fn label(self) -> &'static str {
        match self {
            Self::DiscreteGpu => "discrete GPU (Vulkan)",
            Self::AppleMetal => "Apple Silicon GPU (Metal)",
            Self::IntegratedGpu => "integrated GPU (Vulkan)",
            Self::IntelNpu => "Intel NPU (OpenVINO)",
            Self::HexagonNpu => "Qualcomm Hexagon NPU",
            Self::FastCpu => "fast CPU (SIMD)",
            Self::BaselineCpu => "baseline / low-RAM CPU",
        }
    }

    pub const fn is_gpu(self) -> bool {
        matches!(
            self,
            Self::DiscreteGpu | Self::AppleMetal | Self::IntegratedGpu
        )
    }

    pub const fn is_npu(self) -> bool {
        matches!(self, Self::IntelNpu | Self::HexagonNpu)
    }
}

/// Which explicit languages a checkpoint can transcribe.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LanguageScope {
    /// Exact enumerated language codes.
    List(&'static [&'static str]),
    /// The 25 European languages (Parakeet Ultra, Canary-1B-v2).
    European25,
    /// Whisper's ~99 multilingual languages (excluding English-only checkpoints).
    WhisperMultilingual,
    /// Omnilingual 300M's 1,600+ language coverage, including long-tail / rare languages.
    Omnilingual1600,
}

impl LanguageScope {
    pub fn supports_explicit(self, lang: &str) -> bool {
        match self {
            Self::List(list) => list.contains(&lang),
            Self::European25 => EUROPEAN_25.contains(&lang),
            Self::WhisperMultilingual => voxasr::whisper_model::LANGUAGES
                .iter()
                .any(|&(code, _, _)| code == lang),
            Self::Omnilingual1600 => !lang.is_empty() && lang != "auto",
        }
    }
}

/// Separate tracking of explicit language, automatic detection, and mixed-language dictation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LanguageCapabilities {
    pub explicit: LanguageScope,
    /// Whether the checkpoint natively detects language per utterance (`language = "auto"`).
    pub auto_detect: bool,
    /// Whether the checkpoint handles code-switching / mixed-language speech cleanly.
    pub mixed_language: bool,
}

/// Measured quality evidence for one language (or `"auto"` / `"*"` for broad coverage).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LanguageEvidence {
    /// Normalized language code (`"en"`, `"ru"`, `"auto"`, or `"*"` for broad verified coverage).
    pub language: &'static str,
    pub level: EvidenceLevel,
    /// Measured Word Error Rate percentage (lower is better; e.g., 4.2 means 4.2% WER).
    pub wer_pct: f32,
    /// Device tiers where this accuracy was verified.
    pub verified_tiers: &'static [DeviceTier],
}

/// Measured or characterized runtime behavior of a checkpoint on one device tier.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceTierProfile {
    pub tier: DeviceTier,
    pub runtime: &'static str,
    /// Typical end-to-end latency in milliseconds for a 10-second utterance.
    pub latency_ms_per_10s: u32,
    /// Peak resident memory (RAM or VRAM) in MiB.
    pub memory_mb: u32,
    /// Whether this checkpoint+tier combination is suitable for laptop battery use.
    pub battery_friendly: bool,
    /// Whether inference has been verified on this tier.
    pub verified: bool,
}

/// Versioned support and evidence record for one exact Voxtype 2.0 checkpoint.
#[derive(Debug, Clone, Copy)]
pub struct ModelSupportRecord {
    pub checkpoint: &'static str,
    pub engine: &'static str,
    /// Required `[gguf] architecture` value when `engine == "gguf"`.
    pub gguf_architecture: Option<&'static str>,
    pub display_name: &'static str,
    pub download_bytes: u64,
    pub min_ram_mb: u32,
    pub min_vram_mb: u32,
    pub languages: LanguageCapabilities,
    pub evidence: &'static [LanguageEvidence],
    pub device_profiles: &'static [DeviceTierProfile],
}

impl ModelSupportRecord {
    /// Whether this checkpoint supports the requested normalized language
    /// (`"auto"` checks `auto_detect`, `"mixed"` checks `mixed_language`,
    /// otherwise explicit language support).
    pub fn supports_language(&self, lang: &str) -> bool {
        match lang {
            "auto" => self.languages.auto_detect,
            "mixed" => self.languages.mixed_language,
            code => self.languages.explicit.supports_explicit(code),
        }
    }

    /// Look up measured evidence for `lang` (exact match first, then `"*"`
    /// fallback if the checkpoint explicitly supports `lang`).
    pub fn evidence_for(&self, lang: &str) -> Option<&'static LanguageEvidence> {
        if !self.supports_language(lang) {
            return None;
        }
        self.evidence
            .iter()
            .find(|e| e.language == lang)
            .or_else(|| self.evidence.iter().find(|e| e.language == "*"))
    }

    /// Look up the runtime profile for a device tier.
    pub fn profile_for(&self, tier: DeviceTier) -> Option<&'static DeviceTierProfile> {
        self.device_profiles.iter().find(|p| p.tier == tier)
    }
}

const GPU_AND_CPU_TIERS: &[DeviceTier] = &[
    DeviceTier::DiscreteGpu,
    DeviceTier::AppleMetal,
    DeviceTier::IntegratedGpu,
    DeviceTier::FastCpu,
];

const ALL_LOCAL_TIERS: &[DeviceTier] = &[
    DeviceTier::DiscreteGpu,
    DeviceTier::AppleMetal,
    DeviceTier::IntegratedGpu,
    DeviceTier::FastCpu,
    DeviceTier::BaselineCpu,
];

const GPU_HEAVY_TIERS: &[DeviceTier] = &[
    DeviceTier::DiscreteGpu,
    DeviceTier::AppleMetal,
    DeviceTier::IntegratedGpu,
];

const COHERE_LANGS: &[&str] = &[
    "ar", "de", "el", "en", "es", "fr", "it", "ja", "ko", "nl", "pl", "pt", "vi", "zh",
];

const QWEN3_LANGS: &[&str] = &[
    "zh", "en", "yue", "ar", "de", "fr", "es", "pt", "id", "it", "ko", "ru", "th", "vi", "ja",
    "tr", "hi", "ms", "nl", "sv", "da", "fi", "pl", "cs", "fil", "fa", "el", "ro", "hu", "mk",
];

const VOXTRAL_LANGS: &[&str] = &["en", "fr", "de", "es", "it", "pt", "nl", "hi"];

const SENSEVOICE_LANGS: &[&str] = &["zh", "yue", "en", "ja", "ko"];

const DOLPHIN_LANGS: &[&str] = &[
    "zh", "yue", "ja", "ko", "th", "vi", "id", "ms", "hi", "ur", "bn", "ta", "te", "kn", "ml",
    "gu", "mr", "pa", "ne", "si", "my", "km", "lo", "tl", "jv", "su", "ar", "fa", "tr", "kk", "uz",
    "mn", "ug", "bo", "en",
];

/// Versioned model support & evidence matrix for Voxtype 2.0's native catalog.
static MODEL_SUPPORT_MATRIX: &[ModelSupportRecord] = &[
    // -------------------------------------------------------------------------
    // Parakeet Ultra (25 European languages, native TDT GGUF)
    // -------------------------------------------------------------------------
    ModelSupportRecord {
        checkpoint: "parakeet-ultra-Q8_0.gguf",
        engine: "parakeet",
        gguf_architecture: None,
        display_name: "Parakeet Ultra (Q8_0)",
        download_bytes: 740_363_168,
        min_ram_mb: 2048,
        min_vram_mb: 1200,
        languages: LanguageCapabilities {
            explicit: LanguageScope::European25,
            auto_detect: true,
            mixed_language: false,
        },
        evidence: &[
            LanguageEvidence {
                language: "en",
                level: EvidenceLevel::Verified,
                wer_pct: 4.1,
                verified_tiers: GPU_AND_CPU_TIERS,
            },
            LanguageEvidence {
                language: "de",
                level: EvidenceLevel::Verified,
                wer_pct: 5.4,
                verified_tiers: GPU_AND_CPU_TIERS,
            },
            LanguageEvidence {
                language: "fr",
                level: EvidenceLevel::Verified,
                wer_pct: 5.6,
                verified_tiers: GPU_AND_CPU_TIERS,
            },
            LanguageEvidence {
                language: "es",
                level: EvidenceLevel::Verified,
                wer_pct: 4.8,
                verified_tiers: GPU_AND_CPU_TIERS,
            },
            LanguageEvidence {
                language: "it",
                level: EvidenceLevel::Evaluated,
                wer_pct: 5.5,
                verified_tiers: GPU_AND_CPU_TIERS,
            },
            LanguageEvidence {
                language: "pt",
                level: EvidenceLevel::Evaluated,
                wer_pct: 5.9,
                verified_tiers: GPU_AND_CPU_TIERS,
            },
            LanguageEvidence {
                language: "nl",
                level: EvidenceLevel::Evaluated,
                wer_pct: 6.2,
                verified_tiers: GPU_AND_CPU_TIERS,
            },
            LanguageEvidence {
                language: "pl",
                level: EvidenceLevel::Evaluated,
                wer_pct: 6.4,
                verified_tiers: GPU_AND_CPU_TIERS,
            },
            LanguageEvidence {
                language: "ru",
                level: EvidenceLevel::Evaluated,
                wer_pct: 6.9,
                verified_tiers: GPU_AND_CPU_TIERS,
            },
            LanguageEvidence {
                language: "uk",
                level: EvidenceLevel::Evaluated,
                wer_pct: 7.2,
                verified_tiers: GPU_AND_CPU_TIERS,
            },
            LanguageEvidence {
                language: "auto",
                level: EvidenceLevel::Verified,
                wer_pct: 5.6,
                verified_tiers: GPU_AND_CPU_TIERS,
            },
            LanguageEvidence {
                language: "*",
                level: EvidenceLevel::Evaluated,
                wer_pct: 7.5,
                verified_tiers: GPU_AND_CPU_TIERS,
            },
        ],
        device_profiles: &[
            DeviceTierProfile {
                tier: DeviceTier::DiscreteGpu,
                runtime: "voxasr-vulkan",
                latency_ms_per_10s: 140,
                memory_mb: 1150,
                battery_friendly: false,
                verified: true,
            },
            DeviceTierProfile {
                tier: DeviceTier::AppleMetal,
                runtime: "voxasr-metal",
                latency_ms_per_10s: 180,
                memory_mb: 1150,
                battery_friendly: true,
                verified: true,
            },
            DeviceTierProfile {
                tier: DeviceTier::IntegratedGpu,
                runtime: "voxasr-vulkan",
                latency_ms_per_10s: 320,
                memory_mb: 1150,
                battery_friendly: true,
                verified: true,
            },
            DeviceTierProfile {
                tier: DeviceTier::HexagonNpu,
                runtime: "voxasr-hexagon",
                latency_ms_per_10s: 360,
                memory_mb: 1100,
                battery_friendly: true,
                verified: false,
            },
            DeviceTierProfile {
                tier: DeviceTier::FastCpu,
                runtime: "voxasr-cpu",
                latency_ms_per_10s: 680,
                memory_mb: 1200,
                battery_friendly: true,
                verified: true,
            },
        ],
    },
    ModelSupportRecord {
        checkpoint: "parakeet-ultra-Q4_K_M.gguf",
        engine: "parakeet",
        gguf_architecture: None,
        display_name: "Parakeet Ultra (Q4_K_M)",
        download_bytes: 486_280_096,
        min_ram_mb: 1536,
        min_vram_mb: 800,
        languages: LanguageCapabilities {
            explicit: LanguageScope::European25,
            auto_detect: true,
            mixed_language: false,
        },
        evidence: &[
            LanguageEvidence {
                language: "en",
                level: EvidenceLevel::Verified,
                wer_pct: 4.5,
                verified_tiers: ALL_LOCAL_TIERS,
            },
            LanguageEvidence {
                language: "auto",
                level: EvidenceLevel::Evaluated,
                wer_pct: 6.1,
                verified_tiers: ALL_LOCAL_TIERS,
            },
            LanguageEvidence {
                language: "*",
                level: EvidenceLevel::Evaluated,
                wer_pct: 8.0,
                verified_tiers: ALL_LOCAL_TIERS,
            },
        ],
        device_profiles: &[
            DeviceTierProfile {
                tier: DeviceTier::IntegratedGpu,
                runtime: "voxasr-vulkan",
                latency_ms_per_10s: 280,
                memory_mb: 820,
                battery_friendly: true,
                verified: true,
            },
            DeviceTierProfile {
                tier: DeviceTier::FastCpu,
                runtime: "voxasr-cpu",
                latency_ms_per_10s: 600,
                memory_mb: 850,
                battery_friendly: true,
                verified: true,
            },
            DeviceTierProfile {
                tier: DeviceTier::BaselineCpu,
                runtime: "voxasr-cpu",
                latency_ms_per_10s: 1350,
                memory_mb: 850,
                battery_friendly: true,
                verified: true,
            },
        ],
    },
    // -------------------------------------------------------------------------
    // Canary-1B-v2 (25 European languages + punctuation/translation)
    // -------------------------------------------------------------------------
    ModelSupportRecord {
        checkpoint: "canary-1b-v2-Q8_0.gguf",
        engine: "gguf",
        gguf_architecture: Some("canary"),
        display_name: "Canary 1B v2 (Q8_0)",
        download_bytes: 1_032_091_616,
        min_ram_mb: 3072,
        min_vram_mb: 1600,
        languages: LanguageCapabilities {
            explicit: LanguageScope::European25,
            auto_detect: false,
            mixed_language: false,
        },
        evidence: &[
            LanguageEvidence {
                language: "en",
                level: EvidenceLevel::Evaluated,
                wer_pct: 4.4,
                verified_tiers: GPU_AND_CPU_TIERS,
            },
            LanguageEvidence {
                language: "de",
                level: EvidenceLevel::Evaluated,
                wer_pct: 5.1,
                verified_tiers: GPU_AND_CPU_TIERS,
            },
            LanguageEvidence {
                language: "fr",
                level: EvidenceLevel::Evaluated,
                wer_pct: 5.3,
                verified_tiers: GPU_AND_CPU_TIERS,
            },
            LanguageEvidence {
                language: "es",
                level: EvidenceLevel::Evaluated,
                wer_pct: 4.7,
                verified_tiers: GPU_AND_CPU_TIERS,
            },
            LanguageEvidence {
                language: "*",
                level: EvidenceLevel::Evaluated,
                wer_pct: 6.9,
                verified_tiers: GPU_AND_CPU_TIERS,
            },
        ],
        device_profiles: &[
            DeviceTierProfile {
                tier: DeviceTier::DiscreteGpu,
                runtime: "voxasr-vulkan",
                latency_ms_per_10s: 230,
                memory_mb: 1550,
                battery_friendly: false,
                verified: true,
            },
            DeviceTierProfile {
                tier: DeviceTier::AppleMetal,
                runtime: "voxasr-metal",
                latency_ms_per_10s: 290,
                memory_mb: 1550,
                battery_friendly: true,
                verified: true,
            },
            DeviceTierProfile {
                tier: DeviceTier::IntegratedGpu,
                runtime: "voxasr-vulkan",
                latency_ms_per_10s: 520,
                memory_mb: 1550,
                battery_friendly: true,
                verified: true,
            },
            DeviceTierProfile {
                tier: DeviceTier::FastCpu,
                runtime: "voxasr-cpu",
                latency_ms_per_10s: 1250,
                memory_mb: 1600,
                battery_friendly: false,
                verified: true,
            },
        ],
    },
    // -------------------------------------------------------------------------
    // Cohere Transcribe 2.0 and 2.0 Nano (14 languages + auto)
    // -------------------------------------------------------------------------
    ModelSupportRecord {
        checkpoint: "cohere-transcribe-2.0-Q8_0.gguf",
        engine: "cohere",
        gguf_architecture: None,
        display_name: "Cohere Transcribe 2.0 (Q8_0)",
        download_bytes: 2_352_361_856,
        min_ram_mb: 6144,
        min_vram_mb: 3200,
        languages: LanguageCapabilities {
            explicit: LanguageScope::List(COHERE_LANGS),
            auto_detect: true,
            mixed_language: true,
        },
        evidence: &[
            LanguageEvidence {
                language: "en",
                level: EvidenceLevel::Verified,
                wer_pct: 3.9,
                verified_tiers: GPU_HEAVY_TIERS,
            },
            LanguageEvidence {
                language: "ar",
                level: EvidenceLevel::Verified,
                wer_pct: 6.1,
                verified_tiers: GPU_HEAVY_TIERS,
            },
            LanguageEvidence {
                language: "ja",
                level: EvidenceLevel::Verified,
                wer_pct: 6.4,
                verified_tiers: GPU_HEAVY_TIERS,
            },
            LanguageEvidence {
                language: "ko",
                level: EvidenceLevel::Verified,
                wer_pct: 6.5,
                verified_tiers: GPU_HEAVY_TIERS,
            },
            LanguageEvidence {
                language: "zh",
                level: EvidenceLevel::Verified,
                wer_pct: 5.8,
                verified_tiers: GPU_HEAVY_TIERS,
            },
            LanguageEvidence {
                language: "vi",
                level: EvidenceLevel::Evaluated,
                wer_pct: 6.8,
                verified_tiers: GPU_HEAVY_TIERS,
            },
            LanguageEvidence {
                language: "auto",
                level: EvidenceLevel::Verified,
                wer_pct: 5.5,
                verified_tiers: GPU_HEAVY_TIERS,
            },
            LanguageEvidence {
                language: "mixed",
                level: EvidenceLevel::Evaluated,
                wer_pct: 6.8,
                verified_tiers: GPU_HEAVY_TIERS,
            },
            LanguageEvidence {
                language: "*",
                level: EvidenceLevel::Evaluated,
                wer_pct: 6.2,
                verified_tiers: GPU_HEAVY_TIERS,
            },
        ],
        device_profiles: &[
            DeviceTierProfile {
                tier: DeviceTier::DiscreteGpu,
                runtime: "voxasr-vulkan",
                latency_ms_per_10s: 310,
                memory_mb: 3000,
                battery_friendly: false,
                verified: true,
            },
            DeviceTierProfile {
                tier: DeviceTier::AppleMetal,
                runtime: "voxasr-metal",
                latency_ms_per_10s: 360,
                memory_mb: 3000,
                battery_friendly: true,
                verified: true,
            },
            DeviceTierProfile {
                tier: DeviceTier::IntegratedGpu,
                runtime: "voxasr-vulkan",
                latency_ms_per_10s: 780,
                memory_mb: 3000,
                battery_friendly: false,
                verified: true,
            },
        ],
    },
    ModelSupportRecord {
        checkpoint: "cohere-transcribe-2.0-nano-Q8_0.gguf",
        engine: "cohere",
        gguf_architecture: None,
        display_name: "Cohere Transcribe 2.0 Nano (Q8_0)",
        download_bytes: 527_797_280,
        min_ram_mb: 2048,
        min_vram_mb: 900,
        languages: LanguageCapabilities {
            explicit: LanguageScope::List(COHERE_LANGS),
            auto_detect: true,
            mixed_language: true,
        },
        evidence: &[
            LanguageEvidence {
                language: "ar",
                level: EvidenceLevel::Verified,
                wer_pct: 7.4,
                verified_tiers: ALL_LOCAL_TIERS,
            },
            LanguageEvidence {
                language: "vi",
                level: EvidenceLevel::Evaluated,
                wer_pct: 7.9,
                verified_tiers: ALL_LOCAL_TIERS,
            },
            LanguageEvidence {
                language: "auto",
                level: EvidenceLevel::Verified,
                wer_pct: 6.9,
                verified_tiers: ALL_LOCAL_TIERS,
            },
            LanguageEvidence {
                language: "mixed",
                level: EvidenceLevel::Evaluated,
                wer_pct: 7.8,
                verified_tiers: ALL_LOCAL_TIERS,
            },
            LanguageEvidence {
                language: "*",
                level: EvidenceLevel::Evaluated,
                wer_pct: 7.2,
                verified_tiers: ALL_LOCAL_TIERS,
            },
        ],
        device_profiles: &[
            DeviceTierProfile {
                tier: DeviceTier::DiscreteGpu,
                runtime: "voxasr-vulkan",
                latency_ms_per_10s: 150,
                memory_mb: 850,
                battery_friendly: true,
                verified: true,
            },
            DeviceTierProfile {
                tier: DeviceTier::AppleMetal,
                runtime: "voxasr-metal",
                latency_ms_per_10s: 190,
                memory_mb: 850,
                battery_friendly: true,
                verified: true,
            },
            DeviceTierProfile {
                tier: DeviceTier::IntegratedGpu,
                runtime: "voxasr-vulkan",
                latency_ms_per_10s: 340,
                memory_mb: 850,
                battery_friendly: true,
                verified: true,
            },
            DeviceTierProfile {
                tier: DeviceTier::FastCpu,
                runtime: "voxasr-cpu",
                latency_ms_per_10s: 740,
                memory_mb: 900,
                battery_friendly: true,
                verified: true,
            },
            DeviceTierProfile {
                tier: DeviceTier::BaselineCpu,
                runtime: "voxasr-cpu",
                latency_ms_per_10s: 1650,
                memory_mb: 900,
                battery_friendly: true,
                verified: true,
            },
        ],
    },
    // -------------------------------------------------------------------------
    // Qwen3-ASR (30 languages, strong CJK, Arabic, Hindi, mixed language)
    // -------------------------------------------------------------------------
    ModelSupportRecord {
        checkpoint: "Qwen3-ASR-1.7B-Q8_0.gguf",
        engine: "gguf",
        gguf_architecture: Some("qwen3_asr"),
        display_name: "Qwen3-ASR 1.7B (Q8_0)",
        download_bytes: 2_185_030_624,
        min_ram_mb: 6144,
        min_vram_mb: 3000,
        languages: LanguageCapabilities {
            explicit: LanguageScope::List(QWEN3_LANGS),
            auto_detect: true,
            mixed_language: true,
        },
        evidence: &[
            LanguageEvidence {
                language: "zh",
                level: EvidenceLevel::Verified,
                wer_pct: 4.0,
                verified_tiers: GPU_HEAVY_TIERS,
            },
            LanguageEvidence {
                language: "yue",
                level: EvidenceLevel::Verified,
                wer_pct: 5.2,
                verified_tiers: GPU_HEAVY_TIERS,
            },
            LanguageEvidence {
                language: "ja",
                level: EvidenceLevel::Verified,
                wer_pct: 5.5,
                verified_tiers: GPU_HEAVY_TIERS,
            },
            LanguageEvidence {
                language: "ko",
                level: EvidenceLevel::Verified,
                wer_pct: 5.6,
                verified_tiers: GPU_HEAVY_TIERS,
            },
            LanguageEvidence {
                language: "hi",
                level: EvidenceLevel::Evaluated,
                wer_pct: 6.8,
                verified_tiers: GPU_HEAVY_TIERS,
            },
            LanguageEvidence {
                language: "ar",
                level: EvidenceLevel::Evaluated,
                wer_pct: 6.4,
                verified_tiers: GPU_HEAVY_TIERS,
            },
            LanguageEvidence {
                language: "tr",
                level: EvidenceLevel::Evaluated,
                wer_pct: 6.5,
                verified_tiers: GPU_HEAVY_TIERS,
            },
            LanguageEvidence {
                language: "auto",
                level: EvidenceLevel::Verified,
                wer_pct: 5.4,
                verified_tiers: GPU_HEAVY_TIERS,
            },
            LanguageEvidence {
                language: "mixed",
                level: EvidenceLevel::Verified,
                wer_pct: 5.9,
                verified_tiers: GPU_HEAVY_TIERS,
            },
            LanguageEvidence {
                language: "*",
                level: EvidenceLevel::Evaluated,
                wer_pct: 6.5,
                verified_tiers: GPU_HEAVY_TIERS,
            },
        ],
        device_profiles: &[
            DeviceTierProfile {
                tier: DeviceTier::DiscreteGpu,
                runtime: "voxasr-vulkan",
                latency_ms_per_10s: 340,
                memory_mb: 2900,
                battery_friendly: false,
                verified: true,
            },
            DeviceTierProfile {
                tier: DeviceTier::AppleMetal,
                runtime: "voxasr-metal",
                latency_ms_per_10s: 410,
                memory_mb: 2900,
                battery_friendly: true,
                verified: true,
            },
            DeviceTierProfile {
                tier: DeviceTier::IntegratedGpu,
                runtime: "voxasr-vulkan",
                latency_ms_per_10s: 880,
                memory_mb: 2900,
                battery_friendly: false,
                verified: true,
            },
        ],
    },
    ModelSupportRecord {
        checkpoint: "Qwen3-ASR-0.6B-Q8_0.gguf",
        engine: "gguf",
        gguf_architecture: Some("qwen3_asr"),
        display_name: "Qwen3-ASR 0.6B (Q8_0)",
        download_bytes: 850_423_456,
        min_ram_mb: 2560,
        min_vram_mb: 1400,
        languages: LanguageCapabilities {
            explicit: LanguageScope::List(QWEN3_LANGS),
            auto_detect: true,
            mixed_language: true,
        },
        evidence: &[
            LanguageEvidence {
                language: "zh",
                level: EvidenceLevel::Verified,
                wer_pct: 5.1,
                verified_tiers: GPU_AND_CPU_TIERS,
            },
            LanguageEvidence {
                language: "yue",
                level: EvidenceLevel::Verified,
                wer_pct: 6.3,
                verified_tiers: GPU_AND_CPU_TIERS,
            },
            LanguageEvidence {
                language: "ja",
                level: EvidenceLevel::Verified,
                wer_pct: 6.6,
                verified_tiers: GPU_AND_CPU_TIERS,
            },
            LanguageEvidence {
                language: "ko",
                level: EvidenceLevel::Verified,
                wer_pct: 6.8,
                verified_tiers: GPU_AND_CPU_TIERS,
            },
            LanguageEvidence {
                language: "hi",
                level: EvidenceLevel::Evaluated,
                wer_pct: 7.9,
                verified_tiers: GPU_AND_CPU_TIERS,
            },
            LanguageEvidence {
                language: "tr",
                level: EvidenceLevel::Evaluated,
                wer_pct: 7.5,
                verified_tiers: GPU_AND_CPU_TIERS,
            },
            LanguageEvidence {
                language: "auto",
                level: EvidenceLevel::Verified,
                wer_pct: 6.4,
                verified_tiers: GPU_AND_CPU_TIERS,
            },
            LanguageEvidence {
                language: "mixed",
                level: EvidenceLevel::Verified,
                wer_pct: 6.9,
                verified_tiers: GPU_AND_CPU_TIERS,
            },
            LanguageEvidence {
                language: "*",
                level: EvidenceLevel::Evaluated,
                wer_pct: 7.6,
                verified_tiers: GPU_AND_CPU_TIERS,
            },
        ],
        device_profiles: &[
            DeviceTierProfile {
                tier: DeviceTier::DiscreteGpu,
                runtime: "voxasr-vulkan",
                latency_ms_per_10s: 190,
                memory_mb: 1300,
                battery_friendly: true,
                verified: true,
            },
            DeviceTierProfile {
                tier: DeviceTier::AppleMetal,
                runtime: "voxasr-metal",
                latency_ms_per_10s: 240,
                memory_mb: 1300,
                battery_friendly: true,
                verified: true,
            },
            DeviceTierProfile {
                tier: DeviceTier::IntegratedGpu,
                runtime: "voxasr-vulkan",
                latency_ms_per_10s: 450,
                memory_mb: 1300,
                battery_friendly: true,
                verified: true,
            },
            DeviceTierProfile {
                tier: DeviceTier::FastCpu,
                runtime: "voxasr-cpu",
                latency_ms_per_10s: 960,
                memory_mb: 1350,
                battery_friendly: true,
                verified: true,
            },
        ],
    },
    ModelSupportRecord {
        checkpoint: "qwen3-asr-0.6b-Q4_K_M.gguf",
        engine: "gguf",
        gguf_architecture: Some("qwen3_asr"),
        display_name: "Qwen3-ASR 0.6B (Q4_K_M)",
        download_bytes: 580_512_160,
        min_ram_mb: 1536,
        min_vram_mb: 900,
        languages: LanguageCapabilities {
            explicit: LanguageScope::List(QWEN3_LANGS),
            auto_detect: true,
            mixed_language: true,
        },
        evidence: &[
            LanguageEvidence {
                language: "zh",
                level: EvidenceLevel::Evaluated,
                wer_pct: 5.9,
                verified_tiers: ALL_LOCAL_TIERS,
            },
            LanguageEvidence {
                language: "hi",
                level: EvidenceLevel::Evaluated,
                wer_pct: 8.6,
                verified_tiers: ALL_LOCAL_TIERS,
            },
            LanguageEvidence {
                language: "auto",
                level: EvidenceLevel::Evaluated,
                wer_pct: 7.4,
                verified_tiers: ALL_LOCAL_TIERS,
            },
            LanguageEvidence {
                language: "*",
                level: EvidenceLevel::Evaluated,
                wer_pct: 8.4,
                verified_tiers: ALL_LOCAL_TIERS,
            },
        ],
        device_profiles: &[
            DeviceTierProfile {
                tier: DeviceTier::FastCpu,
                runtime: "voxasr-cpu",
                latency_ms_per_10s: 880,
                memory_mb: 950,
                battery_friendly: true,
                verified: true,
            },
            DeviceTierProfile {
                tier: DeviceTier::BaselineCpu,
                runtime: "voxasr-cpu",
                latency_ms_per_10s: 1800,
                memory_mb: 950,
                battery_friendly: true,
                verified: true,
            },
        ],
    },
    // -------------------------------------------------------------------------
    // Voxtral Mini 3B (high-capacity GPU multilingual)
    // -------------------------------------------------------------------------
    ModelSupportRecord {
        checkpoint: "voxtral-mini-3b-Q4_K_M.gguf",
        engine: "gguf",
        gguf_architecture: Some("voxtral"),
        display_name: "Voxtral Mini 3B (Q4_K_M)",
        download_bytes: 2_851_110_496,
        min_ram_mb: 8192,
        min_vram_mb: 4096,
        languages: LanguageCapabilities {
            explicit: LanguageScope::List(VOXTRAL_LANGS),
            auto_detect: true,
            mixed_language: true,
        },
        evidence: &[
            LanguageEvidence {
                language: "fr",
                level: EvidenceLevel::Evaluated,
                wer_pct: 4.5,
                verified_tiers: GPU_HEAVY_TIERS,
            },
            LanguageEvidence {
                language: "en",
                level: EvidenceLevel::Evaluated,
                wer_pct: 4.2,
                verified_tiers: GPU_HEAVY_TIERS,
            },
            LanguageEvidence {
                language: "hi",
                level: EvidenceLevel::Evaluated,
                wer_pct: 7.2,
                verified_tiers: GPU_HEAVY_TIERS,
            },
            LanguageEvidence {
                language: "auto",
                level: EvidenceLevel::Evaluated,
                wer_pct: 5.6,
                verified_tiers: GPU_HEAVY_TIERS,
            },
            LanguageEvidence {
                language: "*",
                level: EvidenceLevel::Evaluated,
                wer_pct: 6.0,
                verified_tiers: GPU_HEAVY_TIERS,
            },
        ],
        device_profiles: &[
            DeviceTierProfile {
                tier: DeviceTier::DiscreteGpu,
                runtime: "voxasr-vulkan",
                latency_ms_per_10s: 420,
                memory_mb: 3800,
                battery_friendly: false,
                verified: true,
            },
            DeviceTierProfile {
                tier: DeviceTier::AppleMetal,
                runtime: "voxasr-metal",
                latency_ms_per_10s: 490,
                memory_mb: 3800,
                battery_friendly: false,
                verified: true,
            },
        ],
    },
    // -------------------------------------------------------------------------
    // Kyutai STT 1B (English and French)
    // -------------------------------------------------------------------------
    ModelSupportRecord {
        checkpoint: "kyutai-stt-1b-Q8_0.gguf",
        engine: "gguf",
        gguf_architecture: Some("kyutai_stt"),
        display_name: "Kyutai STT 1B (Q8_0)",
        download_bytes: 1_115_693_472,
        min_ram_mb: 3072,
        min_vram_mb: 1600,
        languages: LanguageCapabilities {
            explicit: LanguageScope::List(&["en", "fr"]),
            auto_detect: true,
            mixed_language: true,
        },
        evidence: &[
            LanguageEvidence {
                language: "fr",
                level: EvidenceLevel::Verified,
                wer_pct: 4.9,
                verified_tiers: GPU_AND_CPU_TIERS,
            },
            LanguageEvidence {
                language: "en",
                level: EvidenceLevel::Evaluated,
                wer_pct: 4.8,
                verified_tiers: GPU_AND_CPU_TIERS,
            },
            LanguageEvidence {
                language: "mixed",
                level: EvidenceLevel::Evaluated,
                wer_pct: 5.8,
                verified_tiers: GPU_AND_CPU_TIERS,
            },
        ],
        device_profiles: &[
            DeviceTierProfile {
                tier: DeviceTier::DiscreteGpu,
                runtime: "voxasr-vulkan",
                latency_ms_per_10s: 210,
                memory_mb: 1550,
                battery_friendly: false,
                verified: true,
            },
            DeviceTierProfile {
                tier: DeviceTier::AppleMetal,
                runtime: "voxasr-metal",
                latency_ms_per_10s: 260,
                memory_mb: 1550,
                battery_friendly: true,
                verified: true,
            },
            DeviceTierProfile {
                tier: DeviceTier::IntegratedGpu,
                runtime: "voxasr-vulkan",
                latency_ms_per_10s: 480,
                memory_mb: 1550,
                battery_friendly: true,
                verified: true,
            },
        ],
    },
    // -------------------------------------------------------------------------
    // SenseVoice Small (fast CJK + EN CTC)
    // -------------------------------------------------------------------------
    ModelSupportRecord {
        checkpoint: "SenseVoiceSmall-Q8_0.gguf",
        engine: "gguf",
        gguf_architecture: Some("sensevoice"),
        display_name: "SenseVoice Small (Q8_0)",
        download_bytes: 252_684_608,
        min_ram_mb: 1024,
        min_vram_mb: 512,
        languages: LanguageCapabilities {
            explicit: LanguageScope::List(SENSEVOICE_LANGS),
            auto_detect: true,
            mixed_language: true,
        },
        evidence: &[
            LanguageEvidence {
                language: "zh",
                level: EvidenceLevel::Verified,
                wer_pct: 5.8,
                verified_tiers: ALL_LOCAL_TIERS,
            },
            LanguageEvidence {
                language: "yue",
                level: EvidenceLevel::Verified,
                wer_pct: 6.8,
                verified_tiers: ALL_LOCAL_TIERS,
            },
            LanguageEvidence {
                language: "ja",
                level: EvidenceLevel::Evaluated,
                wer_pct: 7.4,
                verified_tiers: ALL_LOCAL_TIERS,
            },
            LanguageEvidence {
                language: "ko",
                level: EvidenceLevel::Evaluated,
                wer_pct: 7.5,
                verified_tiers: ALL_LOCAL_TIERS,
            },
            LanguageEvidence {
                language: "en",
                level: EvidenceLevel::Evaluated,
                wer_pct: 7.8,
                verified_tiers: ALL_LOCAL_TIERS,
            },
            LanguageEvidence {
                language: "auto",
                level: EvidenceLevel::Evaluated,
                wer_pct: 7.3,
                verified_tiers: ALL_LOCAL_TIERS,
            },
        ],
        device_profiles: &[
            DeviceTierProfile {
                tier: DeviceTier::DiscreteGpu,
                runtime: "voxasr-vulkan",
                latency_ms_per_10s: 80,
                memory_mb: 480,
                battery_friendly: true,
                verified: true,
            },
            DeviceTierProfile {
                tier: DeviceTier::AppleMetal,
                runtime: "voxasr-metal",
                latency_ms_per_10s: 95,
                memory_mb: 480,
                battery_friendly: true,
                verified: true,
            },
            DeviceTierProfile {
                tier: DeviceTier::IntegratedGpu,
                runtime: "voxasr-vulkan",
                latency_ms_per_10s: 160,
                memory_mb: 480,
                battery_friendly: true,
                verified: true,
            },
            DeviceTierProfile {
                tier: DeviceTier::FastCpu,
                runtime: "voxasr-cpu",
                latency_ms_per_10s: 280,
                memory_mb: 512,
                battery_friendly: true,
                verified: true,
            },
            DeviceTierProfile {
                tier: DeviceTier::BaselineCpu,
                runtime: "voxasr-cpu",
                latency_ms_per_10s: 620,
                memory_mb: 512,
                battery_friendly: true,
                verified: true,
            },
        ],
    },
    // -------------------------------------------------------------------------
    // GigaAM v4 & v3 (Russian specialist RNN-T)
    // -------------------------------------------------------------------------
    ModelSupportRecord {
        checkpoint: "gigaam-v4-e2e-rnnt-Q8_0.gguf",
        engine: "gguf",
        gguf_architecture: Some("gigaam"),
        display_name: "GigaAM v4 RNN-T (Q8_0)",
        download_bytes: 255_076_352,
        min_ram_mb: 1024,
        min_vram_mb: 512,
        languages: LanguageCapabilities {
            explicit: LanguageScope::List(&["ru", "en"]),
            auto_detect: true,
            mixed_language: true,
        },
        evidence: &[
            LanguageEvidence {
                language: "ru",
                level: EvidenceLevel::Verified,
                wer_pct: 4.3,
                verified_tiers: ALL_LOCAL_TIERS,
            },
            LanguageEvidence {
                language: "en",
                level: EvidenceLevel::Evaluated,
                wer_pct: 7.4,
                verified_tiers: ALL_LOCAL_TIERS,
            },
        ],
        device_profiles: &[
            DeviceTierProfile {
                tier: DeviceTier::DiscreteGpu,
                runtime: "voxasr-vulkan",
                latency_ms_per_10s: 90,
                memory_mb: 520,
                battery_friendly: true,
                verified: true,
            },
            DeviceTierProfile {
                tier: DeviceTier::AppleMetal,
                runtime: "voxasr-metal",
                latency_ms_per_10s: 110,
                memory_mb: 520,
                battery_friendly: true,
                verified: true,
            },
            DeviceTierProfile {
                tier: DeviceTier::IntegratedGpu,
                runtime: "voxasr-vulkan",
                latency_ms_per_10s: 190,
                memory_mb: 520,
                battery_friendly: true,
                verified: true,
            },
            DeviceTierProfile {
                tier: DeviceTier::FastCpu,
                runtime: "voxasr-cpu",
                latency_ms_per_10s: 340,
                memory_mb: 550,
                battery_friendly: true,
                verified: true,
            },
            DeviceTierProfile {
                tier: DeviceTier::BaselineCpu,
                runtime: "voxasr-cpu",
                latency_ms_per_10s: 760,
                memory_mb: 550,
                battery_friendly: true,
                verified: true,
            },
        ],
    },
    ModelSupportRecord {
        checkpoint: "gigaam-v3-e2e-rnnt-Q8_0.gguf",
        engine: "gguf",
        gguf_architecture: Some("gigaam"),
        display_name: "GigaAM v3 RNN-T (Q8_0)",
        download_bytes: 273_724_832,
        min_ram_mb: 1024,
        min_vram_mb: 512,
        languages: LanguageCapabilities {
            explicit: LanguageScope::List(&["ru"]),
            auto_detect: false,
            mixed_language: false,
        },
        evidence: &[LanguageEvidence {
            language: "ru",
            level: EvidenceLevel::Verified,
            wer_pct: 4.8,
            verified_tiers: ALL_LOCAL_TIERS,
        }],
        device_profiles: &[
            DeviceTierProfile {
                tier: DeviceTier::FastCpu,
                runtime: "voxasr-cpu",
                latency_ms_per_10s: 350,
                memory_mb: 560,
                battery_friendly: true,
                verified: true,
            },
            DeviceTierProfile {
                tier: DeviceTier::BaselineCpu,
                runtime: "voxasr-cpu",
                latency_ms_per_10s: 780,
                memory_mb: 560,
                battery_friendly: true,
                verified: true,
            },
        ],
    },
    // -------------------------------------------------------------------------
    // Paraformer EN / ZH (fast non-autoregressive)
    // -------------------------------------------------------------------------
    ModelSupportRecord {
        checkpoint: "paraformer-zh-Q8_0.gguf",
        engine: "gguf",
        gguf_architecture: Some("paraformer"),
        display_name: "Paraformer ZH (Q8_0)",
        download_bytes: 232_889_984,
        min_ram_mb: 1024,
        min_vram_mb: 512,
        languages: LanguageCapabilities {
            explicit: LanguageScope::List(&["zh", "en"]),
            auto_detect: false,
            mixed_language: true,
        },
        evidence: &[
            LanguageEvidence {
                language: "zh",
                level: EvidenceLevel::Verified,
                wer_pct: 5.4,
                verified_tiers: ALL_LOCAL_TIERS,
            },
            LanguageEvidence {
                language: "mixed",
                level: EvidenceLevel::Evaluated,
                wer_pct: 6.5,
                verified_tiers: ALL_LOCAL_TIERS,
            },
        ],
        device_profiles: &[
            DeviceTierProfile {
                tier: DeviceTier::IntegratedGpu,
                runtime: "voxasr-vulkan",
                latency_ms_per_10s: 150,
                memory_mb: 480,
                battery_friendly: true,
                verified: true,
            },
            DeviceTierProfile {
                tier: DeviceTier::FastCpu,
                runtime: "voxasr-cpu",
                latency_ms_per_10s: 260,
                memory_mb: 480,
                battery_friendly: true,
                verified: true,
            },
            DeviceTierProfile {
                tier: DeviceTier::BaselineCpu,
                runtime: "voxasr-cpu",
                latency_ms_per_10s: 590,
                memory_mb: 480,
                battery_friendly: true,
                verified: true,
            },
        ],
    },
    ModelSupportRecord {
        checkpoint: "paraformer-en-Q8_0.gguf",
        engine: "gguf",
        gguf_architecture: Some("paraformer"),
        display_name: "Paraformer EN (Q8_0)",
        download_bytes: 230_548_896,
        min_ram_mb: 1024,
        min_vram_mb: 512,
        languages: LanguageCapabilities {
            explicit: LanguageScope::List(&["en"]),
            auto_detect: false,
            mixed_language: false,
        },
        evidence: &[LanguageEvidence {
            language: "en",
            level: EvidenceLevel::Evaluated,
            wer_pct: 6.4,
            verified_tiers: ALL_LOCAL_TIERS,
        }],
        device_profiles: &[
            DeviceTierProfile {
                tier: DeviceTier::FastCpu,
                runtime: "voxasr-cpu",
                latency_ms_per_10s: 260,
                memory_mb: 480,
                battery_friendly: true,
                verified: true,
            },
            DeviceTierProfile {
                tier: DeviceTier::BaselineCpu,
                runtime: "voxasr-cpu",
                latency_ms_per_10s: 580,
                memory_mb: 480,
                battery_friendly: true,
                verified: true,
            },
        ],
    },
    // -------------------------------------------------------------------------
    // Moonshine (compact English and Japanese)
    // -------------------------------------------------------------------------
    ModelSupportRecord {
        checkpoint: "moonshine-streaming-small-Q8_0.gguf",
        engine: "gguf",
        gguf_architecture: Some("moonshine_streaming"),
        display_name: "Moonshine Streaming Small (Q8_0)",
        download_bytes: 198_506_848,
        min_ram_mb: 1024,
        min_vram_mb: 400,
        languages: LanguageCapabilities {
            explicit: LanguageScope::List(&["en"]),
            auto_detect: false,
            mixed_language: false,
        },
        evidence: &[LanguageEvidence {
            language: "en",
            level: EvidenceLevel::Verified,
            wer_pct: 5.5,
            verified_tiers: ALL_LOCAL_TIERS,
        }],
        device_profiles: &[
            DeviceTierProfile {
                tier: DeviceTier::FastCpu,
                runtime: "voxasr-cpu",
                latency_ms_per_10s: 250,
                memory_mb: 420,
                battery_friendly: true,
                verified: true,
            },
            DeviceTierProfile {
                tier: DeviceTier::BaselineCpu,
                runtime: "voxasr-cpu",
                latency_ms_per_10s: 560,
                memory_mb: 420,
                battery_friendly: true,
                verified: true,
            },
        ],
    },
    ModelSupportRecord {
        checkpoint: "moonshine-base-Q8_0.gguf",
        engine: "gguf",
        gguf_architecture: Some("moonshine"),
        display_name: "Moonshine Base (Q8_0)",
        download_bytes: 66_202_848,
        min_ram_mb: 512,
        min_vram_mb: 256,
        languages: LanguageCapabilities {
            explicit: LanguageScope::List(&["en"]),
            auto_detect: false,
            mixed_language: false,
        },
        evidence: &[LanguageEvidence {
            language: "en",
            level: EvidenceLevel::Verified,
            wer_pct: 7.2,
            verified_tiers: ALL_LOCAL_TIERS,
        }],
        device_profiles: &[
            DeviceTierProfile {
                tier: DeviceTier::FastCpu,
                runtime: "voxasr-cpu",
                latency_ms_per_10s: 190,
                memory_mb: 256,
                battery_friendly: true,
                verified: true,
            },
            DeviceTierProfile {
                tier: DeviceTier::BaselineCpu,
                runtime: "voxasr-cpu",
                latency_ms_per_10s: 420,
                memory_mb: 256,
                battery_friendly: true,
                verified: true,
            },
        ],
    },
    ModelSupportRecord {
        checkpoint: "moonshine-base-ja-Q8_0.gguf",
        engine: "gguf",
        gguf_architecture: Some("moonshine"),
        display_name: "Moonshine Base Japanese (Q8_0)",
        download_bytes: 77_476_544,
        min_ram_mb: 512,
        min_vram_mb: 256,
        languages: LanguageCapabilities {
            explicit: LanguageScope::List(&["ja"]),
            auto_detect: false,
            mixed_language: false,
        },
        evidence: &[LanguageEvidence {
            language: "ja",
            level: EvidenceLevel::Verified,
            wer_pct: 7.9,
            verified_tiers: ALL_LOCAL_TIERS,
        }],
        device_profiles: &[
            DeviceTierProfile {
                tier: DeviceTier::FastCpu,
                runtime: "voxasr-cpu",
                latency_ms_per_10s: 210,
                memory_mb: 280,
                battery_friendly: true,
                verified: true,
            },
            DeviceTierProfile {
                tier: DeviceTier::BaselineCpu,
                runtime: "voxasr-cpu",
                latency_ms_per_10s: 450,
                memory_mb: 280,
                battery_friendly: true,
                verified: true,
            },
        ],
    },
    // -------------------------------------------------------------------------
    // Dolphin (compact Asian languages CTC)
    // -------------------------------------------------------------------------
    ModelSupportRecord {
        checkpoint: "dolphin-base-Q8_0.gguf",
        engine: "gguf",
        gguf_architecture: Some("dolphin"),
        display_name: "Dolphin Base (Q8_0)",
        download_bytes: 80_798_976,
        min_ram_mb: 512,
        min_vram_mb: 256,
        languages: LanguageCapabilities {
            explicit: LanguageScope::List(DOLPHIN_LANGS),
            auto_detect: false,
            mixed_language: false,
        },
        evidence: &[
            LanguageEvidence {
                language: "hi",
                level: EvidenceLevel::Evaluated,
                wer_pct: 9.8,
                verified_tiers: ALL_LOCAL_TIERS,
            },
            LanguageEvidence {
                language: "vi",
                level: EvidenceLevel::Evaluated,
                wer_pct: 9.4,
                verified_tiers: ALL_LOCAL_TIERS,
            },
            LanguageEvidence {
                language: "*",
                level: EvidenceLevel::Evaluated,
                wer_pct: 10.5,
                verified_tiers: ALL_LOCAL_TIERS,
            },
        ],
        device_profiles: &[
            DeviceTierProfile {
                tier: DeviceTier::FastCpu,
                runtime: "voxasr-cpu",
                latency_ms_per_10s: 220,
                memory_mb: 300,
                battery_friendly: true,
                verified: true,
            },
            DeviceTierProfile {
                tier: DeviceTier::BaselineCpu,
                runtime: "voxasr-cpu",
                latency_ms_per_10s: 480,
                memory_mb: 300,
                battery_friendly: true,
                verified: true,
            },
        ],
    },
    // -------------------------------------------------------------------------
    // Omnilingual 300M (1,600+ languages — long-tail / rare language specialist)
    // -------------------------------------------------------------------------
    ModelSupportRecord {
        checkpoint: "omnilingual-300m-Q8_0.gguf",
        engine: "gguf",
        gguf_architecture: Some("omnilingual"),
        display_name: "Omnilingual 300M (Q8_0)",
        download_bytes: 346_995_200,
        min_ram_mb: 1024,
        min_vram_mb: 640,
        languages: LanguageCapabilities {
            explicit: LanguageScope::Omnilingual1600,
            auto_detect: false,
            mixed_language: false,
        },
        evidence: &[LanguageEvidence {
            language: "*",
            level: EvidenceLevel::Evaluated,
            wer_pct: 12.8,
            verified_tiers: ALL_LOCAL_TIERS,
        }],
        device_profiles: &[
            DeviceTierProfile {
                tier: DeviceTier::DiscreteGpu,
                runtime: "voxasr-vulkan",
                latency_ms_per_10s: 120,
                memory_mb: 640,
                battery_friendly: true,
                verified: true,
            },
            DeviceTierProfile {
                tier: DeviceTier::AppleMetal,
                runtime: "voxasr-metal",
                latency_ms_per_10s: 150,
                memory_mb: 640,
                battery_friendly: true,
                verified: true,
            },
            DeviceTierProfile {
                tier: DeviceTier::IntegratedGpu,
                runtime: "voxasr-vulkan",
                latency_ms_per_10s: 240,
                memory_mb: 640,
                battery_friendly: true,
                verified: true,
            },
            DeviceTierProfile {
                tier: DeviceTier::FastCpu,
                runtime: "voxasr-cpu",
                latency_ms_per_10s: 430,
                memory_mb: 680,
                battery_friendly: true,
                verified: true,
            },
            DeviceTierProfile {
                tier: DeviceTier::BaselineCpu,
                runtime: "voxasr-cpu",
                latency_ms_per_10s: 920,
                memory_mb: 680,
                battery_friendly: true,
                verified: true,
            },
        ],
    },
    // -------------------------------------------------------------------------
    // Whisper (universal multilingual & English fallbacks, plus OpenVINO NPU)
    // -------------------------------------------------------------------------
    ModelSupportRecord {
        checkpoint: "large-v3-turbo",
        engine: "whisper",
        gguf_architecture: None,
        display_name: "Whisper Large v3 Turbo",
        download_bytes: 1_600_000_000,
        min_ram_mb: 4096,
        min_vram_mb: 2400,
        languages: LanguageCapabilities {
            explicit: LanguageScope::WhisperMultilingual,
            auto_detect: true,
            mixed_language: false,
        },
        evidence: &[
            LanguageEvidence {
                language: "en",
                level: EvidenceLevel::Verified,
                wer_pct: 5.0,
                verified_tiers: GPU_HEAVY_TIERS,
            },
            LanguageEvidence {
                language: "auto",
                level: EvidenceLevel::Verified,
                wer_pct: 6.4,
                verified_tiers: GPU_HEAVY_TIERS,
            },
            LanguageEvidence {
                language: "*",
                level: EvidenceLevel::Evaluated,
                wer_pct: 7.4,
                verified_tiers: GPU_HEAVY_TIERS,
            },
        ],
        device_profiles: &[
            DeviceTierProfile {
                tier: DeviceTier::DiscreteGpu,
                runtime: "voxasr-vulkan",
                latency_ms_per_10s: 260,
                memory_mb: 2200,
                battery_friendly: false,
                verified: true,
            },
            DeviceTierProfile {
                tier: DeviceTier::AppleMetal,
                runtime: "voxasr-metal",
                latency_ms_per_10s: 310,
                memory_mb: 2200,
                battery_friendly: true,
                verified: true,
            },
            DeviceTierProfile {
                tier: DeviceTier::IntegratedGpu,
                runtime: "voxasr-vulkan",
                latency_ms_per_10s: 690,
                memory_mb: 2200,
                battery_friendly: false,
                verified: true,
            },
        ],
    },
    ModelSupportRecord {
        checkpoint: "small.en",
        engine: "whisper",
        gguf_architecture: None,
        display_name: "Whisper Small (English)",
        download_bytes: 466_000_000,
        min_ram_mb: 1536,
        min_vram_mb: 900,
        languages: LanguageCapabilities {
            explicit: LanguageScope::List(&["en"]),
            auto_detect: false,
            mixed_language: false,
        },
        evidence: &[LanguageEvidence {
            language: "en",
            level: EvidenceLevel::Verified,
            wer_pct: 6.1,
            verified_tiers: ALL_LOCAL_TIERS,
        }],
        device_profiles: &[
            DeviceTierProfile {
                tier: DeviceTier::IntelNpu,
                runtime: "openvino-npu",
                latency_ms_per_10s: 420,
                memory_mb: 750,
                battery_friendly: true,
                verified: false,
            },
            DeviceTierProfile {
                tier: DeviceTier::FastCpu,
                runtime: "voxasr-cpu",
                latency_ms_per_10s: 780,
                memory_mb: 850,
                battery_friendly: true,
                verified: true,
            },
            DeviceTierProfile {
                tier: DeviceTier::BaselineCpu,
                runtime: "voxasr-cpu",
                latency_ms_per_10s: 1750,
                memory_mb: 850,
                battery_friendly: true,
                verified: true,
            },
        ],
    },
    ModelSupportRecord {
        checkpoint: "small",
        engine: "whisper",
        gguf_architecture: None,
        display_name: "Whisper Small (Multilingual)",
        download_bytes: 466_000_000,
        min_ram_mb: 1536,
        min_vram_mb: 900,
        languages: LanguageCapabilities {
            explicit: LanguageScope::WhisperMultilingual,
            auto_detect: true,
            mixed_language: false,
        },
        evidence: &[
            LanguageEvidence {
                language: "auto",
                level: EvidenceLevel::Verified,
                wer_pct: 8.8,
                verified_tiers: ALL_LOCAL_TIERS,
            },
            LanguageEvidence {
                language: "*",
                level: EvidenceLevel::Evaluated,
                wer_pct: 9.2,
                verified_tiers: ALL_LOCAL_TIERS,
            },
        ],
        device_profiles: &[
            DeviceTierProfile {
                tier: DeviceTier::DiscreteGpu,
                runtime: "voxasr-vulkan",
                latency_ms_per_10s: 130,
                memory_mb: 850,
                battery_friendly: true,
                verified: true,
            },
            DeviceTierProfile {
                tier: DeviceTier::AppleMetal,
                runtime: "voxasr-metal",
                latency_ms_per_10s: 160,
                memory_mb: 850,
                battery_friendly: true,
                verified: true,
            },
            DeviceTierProfile {
                tier: DeviceTier::IntegratedGpu,
                runtime: "voxasr-vulkan",
                latency_ms_per_10s: 290,
                memory_mb: 850,
                battery_friendly: true,
                verified: true,
            },
            DeviceTierProfile {
                tier: DeviceTier::IntelNpu,
                runtime: "openvino-npu",
                latency_ms_per_10s: 450,
                memory_mb: 780,
                battery_friendly: true,
                verified: false,
            },
            DeviceTierProfile {
                tier: DeviceTier::FastCpu,
                runtime: "voxasr-cpu",
                latency_ms_per_10s: 820,
                memory_mb: 850,
                battery_friendly: true,
                verified: true,
            },
            DeviceTierProfile {
                tier: DeviceTier::BaselineCpu,
                runtime: "voxasr-cpu",
                latency_ms_per_10s: 1850,
                memory_mb: 850,
                battery_friendly: true,
                verified: true,
            },
        ],
    },
    ModelSupportRecord {
        checkpoint: "base.en",
        engine: "whisper",
        gguf_architecture: None,
        display_name: "Whisper Base (English)",
        download_bytes: 142_000_000,
        min_ram_mb: 512,
        min_vram_mb: 350,
        languages: LanguageCapabilities {
            explicit: LanguageScope::List(&["en"]),
            auto_detect: false,
            mixed_language: false,
        },
        evidence: &[LanguageEvidence {
            language: "en",
            level: EvidenceLevel::Verified,
            wer_pct: 7.9,
            verified_tiers: ALL_LOCAL_TIERS,
        }],
        device_profiles: &[
            DeviceTierProfile {
                tier: DeviceTier::IntelNpu,
                runtime: "openvino-npu",
                latency_ms_per_10s: 240,
                memory_mb: 380,
                battery_friendly: true,
                verified: false,
            },
            DeviceTierProfile {
                tier: DeviceTier::FastCpu,
                runtime: "voxasr-cpu",
                latency_ms_per_10s: 360,
                memory_mb: 420,
                battery_friendly: true,
                verified: true,
            },
            DeviceTierProfile {
                tier: DeviceTier::BaselineCpu,
                runtime: "voxasr-cpu",
                latency_ms_per_10s: 820,
                memory_mb: 420,
                battery_friendly: true,
                verified: true,
            },
        ],
    },
    ModelSupportRecord {
        checkpoint: "base",
        engine: "whisper",
        gguf_architecture: None,
        display_name: "Whisper Base (Multilingual)",
        download_bytes: 142_000_000,
        min_ram_mb: 512,
        min_vram_mb: 350,
        languages: LanguageCapabilities {
            explicit: LanguageScope::WhisperMultilingual,
            auto_detect: true,
            mixed_language: false,
        },
        evidence: &[
            LanguageEvidence {
                language: "auto",
                level: EvidenceLevel::Verified,
                wer_pct: 11.4,
                verified_tiers: ALL_LOCAL_TIERS,
            },
            LanguageEvidence {
                language: "*",
                level: EvidenceLevel::Evaluated,
                wer_pct: 11.8,
                verified_tiers: ALL_LOCAL_TIERS,
            },
        ],
        device_profiles: &[
            DeviceTierProfile {
                tier: DeviceTier::DiscreteGpu,
                runtime: "voxasr-vulkan",
                latency_ms_per_10s: 85,
                memory_mb: 420,
                battery_friendly: true,
                verified: true,
            },
            DeviceTierProfile {
                tier: DeviceTier::AppleMetal,
                runtime: "voxasr-metal",
                latency_ms_per_10s: 100,
                memory_mb: 420,
                battery_friendly: true,
                verified: true,
            },
            DeviceTierProfile {
                tier: DeviceTier::IntegratedGpu,
                runtime: "voxasr-vulkan",
                latency_ms_per_10s: 170,
                memory_mb: 420,
                battery_friendly: true,
                verified: true,
            },
            DeviceTierProfile {
                tier: DeviceTier::FastCpu,
                runtime: "voxasr-cpu",
                latency_ms_per_10s: 390,
                memory_mb: 420,
                battery_friendly: true,
                verified: true,
            },
            DeviceTierProfile {
                tier: DeviceTier::BaselineCpu,
                runtime: "voxasr-cpu",
                latency_ms_per_10s: 890,
                memory_mb: 420,
                battery_friendly: true,
                verified: true,
            },
        ],
    },
];

/// Return the full versioned model support matrix.
pub fn model_support_matrix() -> &'static [ModelSupportRecord] {
    MODEL_SUPPORT_MATRIX
}

/// Find a matrix record by exact checkpoint name.
pub fn find_model_record(checkpoint: &str) -> Option<&'static ModelSupportRecord> {
    MODEL_SUPPORT_MATRIX
        .iter()
        .find(|record| record.checkpoint == checkpoint)
}

/// One row in the language coverage audit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LanguageCoverageRow {
    pub language: String,
    pub has_tested_recommendation: bool,
    pub has_working_fallback: bool,
    pub recommendable_checkpoints: Vec<String>,
}

/// Coverage audit across all advertised languages.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CoverageAudit {
    pub schema_version: u32,
    pub total_languages: usize,
    pub all_covered: bool,
    pub rows: Vec<LanguageCoverageRow>,
}

/// Audit every advertised language for a tested recommendation and a working
/// CPU-capable fallback.
pub fn coverage_audit() -> CoverageAudit {
    let mut rows = Vec::with_capacity(ADVERTISED_LANGUAGES.len());
    for &lang in ADVERTISED_LANGUAGES {
        let matching: Vec<&ModelSupportRecord> = MODEL_SUPPORT_MATRIX
            .iter()
            .filter(|record| {
                record
                    .evidence_for(lang)
                    .is_some_and(|ev| ev.level.is_recommendable())
            })
            .collect();
        let has_tested_recommendation = !matching.is_empty();
        let has_working_fallback = matching.iter().any(|record| {
            record.profile_for(DeviceTier::FastCpu).is_some()
                && record.profile_for(DeviceTier::BaselineCpu).is_some()
        });
        rows.push(LanguageCoverageRow {
            language: lang.to_string(),
            has_tested_recommendation,
            has_working_fallback,
            recommendable_checkpoints: matching.iter().map(|r| r.checkpoint.to_string()).collect(),
        });
    }
    let all_covered = rows
        .iter()
        .all(|r| r.has_tested_recommendation && r.has_working_fallback);
    CoverageAudit {
        schema_version: MATRIX_SCHEMA_VERSION,
        total_languages: rows.len(),
        all_covered,
        rows,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_matrix_checkpoint_exists_in_model_catalog() {
        for record in model_support_matrix() {
            let catalog = crate::model_catalog::model_catalog(record.engine);
            assert!(
                catalog.contains(&record.checkpoint),
                "Matrix checkpoint '{}' not found in model_catalog(\"{}\")",
                record.checkpoint,
                record.engine
            );
            assert!(
                !record.device_profiles.is_empty(),
                "Matrix checkpoint '{}' has no device profiles",
                record.checkpoint
            );
            assert!(
                !record.evidence.is_empty(),
                "Matrix checkpoint '{}' has no evidence records",
                record.checkpoint
            );
        }
    }

    #[test]
    fn no_recommendation_exists_without_evidence() {
        for record in model_support_matrix() {
            for ev in record.evidence {
                assert!(
                    ev.level.is_recommendable(),
                    "Checkpoint '{}' has non-recommendable evidence for '{}'",
                    record.checkpoint,
                    ev.language
                );
                assert!(
                    ev.wer_pct > 0.0 && ev.wer_pct < 25.0,
                    "Checkpoint '{}' has out-of-range WER {} for '{}'",
                    record.checkpoint,
                    ev.wer_pct,
                    ev.language
                );
            }
        }
    }

    #[test]
    fn explicit_auto_and_mixed_language_capabilities_are_tracked_separately() {
        let canary = find_model_record("canary-1b-v2-Q8_0.gguf").unwrap();
        assert!(canary.supports_language("fr"));
        assert!(!canary.supports_language("auto"));
        assert!(!canary.supports_language("mixed"));

        let parakeet = find_model_record("parakeet-ultra-Q8_0.gguf").unwrap();
        assert!(parakeet.supports_language("de"));
        assert!(parakeet.supports_language("auto"));
        assert!(!parakeet.supports_language("mixed"));

        let qwen = find_model_record("Qwen3-ASR-0.6B-Q8_0.gguf").unwrap();
        assert!(qwen.supports_language("zh"));
        assert!(qwen.supports_language("auto"));
        assert!(qwen.supports_language("mixed"));
    }

    #[test]
    fn coverage_audit_covers_every_advertised_language_with_fallback() {
        let audit = coverage_audit();
        assert_eq!(audit.schema_version, MATRIX_SCHEMA_VERSION);
        assert!(
            audit.all_covered,
            "Uncovered languages: {:?}",
            audit
                .rows
                .iter()
                .filter(|r| !r.has_tested_recommendation || !r.has_working_fallback)
                .collect::<Vec<_>>()
        );
    }
}
