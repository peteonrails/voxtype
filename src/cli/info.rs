//! `voxtype info` subcommand actions.

use clap::Subcommand;

#[derive(Subcommand)]
pub enum InfoAction {
    /// [Deprecated in 2.0] Show single-binary status (2.0 removed 1.x multi-binary variants)
    Variants {
        /// Emit machine-readable JSON instead of human-readable text
        #[arg(long)]
        json: bool,
    },

    /// List audio capture devices
    ///
    /// The values accepted by `voxtype config set audio.device`. The
    /// synthetic `default` entry follows the system default at record time.
    Devices {
        /// Emit machine-readable JSON instead of human-readable text
        #[arg(long)]
        json: bool,
    },

    /// List downloadable models per engine and which are installed
    ///
    /// Every listing runs a cheap integrity check: file sizes against the
    /// manifest recorded at download time, the ggml header for Whisper, and
    /// the size and GGUF header for GGUF models. A model that fails is
    /// reported as not installed.
    Models {
        /// Emit machine-readable JSON instead of human-readable text
        #[arg(long)]
        json: bool,

        /// Restrict output to one engine
        #[arg(long, value_name = "NAME")]
        engine: Option<String>,

        /// Also hash installed models against available publisher checksums
        /// or recorded manifests. Thorough and slow: it reads every byte of
        /// every model, which is minutes for a full models directory.
        #[arg(long)]
        verify: bool,
    },

    /// Report whether the running daemon is GPU-accelerated
    ///
    /// Answers from observation, not configuration: VRAM held by the daemon's
    /// process, the GPU markers in its journal, and the variant of the binary
    /// behind its PID. When the evidence doesn't decide, the state is
    /// `unknown` rather than a guess.
    Accel {
        /// Emit machine-readable JSON instead of human-readable text
        #[arg(long)]
        json: bool,
    },

    /// List transcription engines and which are compiled into this binary
    Engines {
        /// Emit machine-readable JSON instead of human-readable text
        #[arg(long)]
        json: bool,
    },

    /// List the hosted provider presets for Whisper remote mode
    ///
    /// The values `[whisper] remote_provider` accepts, with each preset's
    /// endpoint, default model, where it looks for its API key, and whether
    /// one is found (`ready`), judged as if the preset were selected with
    /// the rest of the current config. Environment variables are read in
    /// this shell, which may differ from the voxtype service's. The key
    /// itself is never printed.
    Presets {
        /// Emit machine-readable JSON instead of human-readable text
        #[arg(long)]
        json: bool,
    },

    /// Recommend the best local model for a language on this machine's hardware
    ///
    /// Probes usable accelerators (Vulkan GPUs, Apple Metal, Intel/Hexagon NPUs,
    /// CPU SIMD) and selects an evidence-backed primary model and working
    /// fallback from the Voxtype 2.0 model matrix.
    Recommend {
        /// Target language code (e.g. en, fr, de, ru, zh, ja, auto).
        /// Defaults to the configured dictation language or `auto`.
        #[arg(long, value_name = "CODE")]
        language: Option<String>,

        /// Emit machine-readable JSON instead of human-readable text
        #[arg(long)]
        json: bool,
    },

    /// List installed OSD styles (Quickshell frontend)
    ///
    /// The values `voxtype config set osd.style` accepts: the built-in
    /// default plus every style package found in ~/.config/voxtype/osd,
    /// ~/.local/share/voxtype/osd, and /usr/share/voxtype/osd. A user copy
    /// shadows a system package with the same name.
    Styles {
        /// Emit machine-readable JSON instead of human-readable text
        #[arg(long)]
        json: bool,
    },
}
