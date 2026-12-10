//! Top-level `Cli` parser struct.
//!
//! The struct lives here in isolation so the rest of the CLI tree
//! (subcommand enums) can be discovered as sibling modules under
//! `src/cli/`. The clap derive on `Cli` references `Commands`,
//! which is imported from `super`.

use clap::Parser;

use super::engine_names_csv;
use super::Commands;

fn parse_positive_f32(value: &str) -> Result<f32, String> {
    let parsed = value
        .parse::<f32>()
        .map_err(|_| format!("'{value}' is not a number"))?;
    if parsed.is_finite() && parsed > 0.0 {
        Ok(parsed)
    } else {
        Err("value must be a positive finite number".to_string())
    }
}

fn parse_eager_chunk_secs(value: &str) -> Result<f32, String> {
    let parsed = value
        .parse::<f32>()
        .map_err(|_| format!("'{value}' is not a number"))?;
    if parsed.is_finite() && (1.0..=60.0).contains(&parsed) {
        Ok(parsed)
    } else {
        Err("value must be between 1.0 and 60.0 seconds".to_string())
    }
}

fn parse_language_weights_arg(value: &str) -> Result<String, String> {
    for raw_entry in value.split(',') {
        let entry = raw_entry.trim();
        if entry.is_empty() {
            continue;
        }
        let Some((raw_lang, raw_weight)) = entry.split_once('=') else {
            return Err(format!(
                "invalid language weight entry '{entry}': expected 'LANG=WEIGHT' (e.g. en=1.0,pl=0.5)"
            ));
        };
        let lang = raw_lang.trim().to_ascii_lowercase();
        if lang.is_empty() {
            return Err("language weight key cannot be empty".to_string());
        }
        let weight_str = raw_weight.trim();
        let weight = weight_str.parse::<f32>().map_err(|_| {
            format!("invalid language weight for '{lang}': '{weight_str}' is not a number")
        })?;
        if !weight.is_finite() || weight < 0.0 {
            return Err(format!(
                "invalid language weight for '{lang}': {weight} (must be a finite non-negative number)"
            ));
        }
    }
    Ok(value.to_string())
}

#[derive(Parser)]
#[command(name = "voxtype")]
#[command(author, version = super::VERSION, about = "Push-to-talk voice-to-text for Linux")]
#[command(long_about = "\
Voxtype is a push-to-talk voice-to-text tool for Linux.\n\
Optimized for Wayland, works on X11 too.")]
#[command(after_help = "\
QUICK START:
  voxtype                        Start daemon with hotkey detection
  voxtype record toggle          Toggle recording via daemon (compositor keybinding)
  voxtype --oneshot record toggle  Zero-daemon one-shot dictation (0 MB idle RAM)
  voxtype setup model            Interactive model selection
  voxtype setup gpu              Manage GPU acceleration
  voxtype status --follow        Watch daemon status (Waybar integration)
  voxtype doctor                 Check the setup and show how to fix problems

See 'voxtype --help' for all options or 'man voxtype' for full docs.")]
#[command(after_long_help = "\
QUICK START:
  voxtype                        Start daemon with hotkey detection
  voxtype daemon                 Same as above (explicit)
  voxtype record toggle          Toggle recording via daemon (compositor keybinding)
  voxtype record start           Start recording via daemon
  voxtype record stop            Stop recording and transcribe
  voxtype record cancel          Cancel current recording
  voxtype --oneshot record toggle  Zero-daemon one-shot dictation (0 MB idle RAM)
  voxtype --oneshot record start   Start zero-daemon recording (loads model while speaking)
  voxtype --oneshot record stop    Stop zero-daemon recording, transcribe, deliver, exit
  voxtype --oneshot status         Show zero-daemon recording status ('recording' or 'idle')
  voxtype status                 Show daemon status
  voxtype setup                  Check dependencies and download models
  voxtype doctor                 Check the setup and show how to fix problems
  voxtype config                 Show current configuration

EXAMPLES:
  voxtype setup model            Interactive model selection (Whisper, Parakeet, Cohere, or GGUF)
  voxtype setup migrate          Migrate 1.x models/binaries to 2.0 single-binary GGUF
  voxtype --oneshot record toggle --paste   Zero-daemon paste dictation
  voxtype --oneshot record start --stdout   Zero-daemon foreground dictation to stdout
  voxtype transcribe --raw --plain -        Transcribe raw 16kHz s16le PCM from stdin
  voxtype setup waybar           Show Waybar integration config
  voxtype setup gpu              Check GPU acceleration status (Vulkan/Metal/CUDA/ROCm)
  voxtype config set cohere.transcript_mode clean   Switch Cohere 2.0 between verbatim and clean
  voxtype status --follow --format json   Waybar integration

See 'voxtype <command> --help' for more info on a command.
See 'man voxtype' or docs/INSTALL.md for setup instructions.")]
pub struct Cli {
    /// Path to config file
    #[arg(short, long, value_name = "FILE")]
    pub config: Option<std::path::PathBuf>,

    /// Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)
    ///
    /// Works anywhere on the command line (`voxtype --oneshot record toggle`
    /// or `voxtype record --oneshot toggle`). Captures audio immediately while
    /// loading VoxASR and TextProcessor in the background, delivers the result
    /// on stop using your configured output driver (or `--stdout` / `--exec`),
    /// and exits cleanly with zero resident memory.
    #[arg(long, global = true)]
    pub oneshot: bool,

    /// Increase verbosity (-v = debug, -vv = trace). Dictated text is only
    /// logged from debug up
    #[arg(short, long, action = clap::ArgAction::Count)]
    pub verbose: u8,

    /// Native Linux tray (enabled by default). Use --tray=false to disable.
    #[arg(long, num_args = 0..=1, default_missing_value = "true", require_equals = true)]
    pub tray: Option<bool>,

    /// On Omarchy, link the packaged Settings panel on daemon start (enabled
    /// by default). Use --omarchy-link-settings-plugin=false to opt out.
    #[arg(
        long,
        value_name = "BOOL",
        num_args = 0..=1,
        default_missing_value = "true",
        require_equals = true
    )]
    pub omarchy_link_settings_plugin: Option<bool>,

    /// Quiet mode (errors only)
    #[arg(short, long)]
    pub quiet: bool,

    // -- Transcription (engine-agnostic) --
    /// Override transcription model
    #[arg(
        long,
        value_name = "MODEL",
        help_heading = "Transcription",
        long_help = "Override model for transcription.\n\
        Whisper: tiny, base, small, medium, large-v3, large-v3-turbo (and .en variants).\n\
        Parakeet: parakeet-ultra-Q8_0.gguf, parakeet-tdt-0.6b-v3-Q8_0.gguf.\n\
        Cohere: cohere-transcribe-03-2026-Q4_K_M.gguf (set cohere.transcript_mode = clean|verbatim).\n\
        TinyASR: en-ru-uk.tzf, en-es-it-pt.tzf, fr-de.tzf, ... (37 compact .tzf packs).\n\
        Other engines take the .gguf filenames from `voxtype info models`.\n\
        With `record start`, applies to that one recording on any engine."
    )]
    pub model: Option<String>,

    /// Override transcription engine
    #[arg(
        long,
        value_name = "ENGINE",
        help_heading = "Transcription",
        long_help = format!("Override transcription engine: {}", engine_names_csv()),
    )]
    pub engine: Option<String>,

    /// Dictate with the local or the cloud setup
    #[arg(
        long,
        value_name = "SOURCE",
        help_heading = "Transcription",
        value_parser = ["local", "cloud"],
        long_help = "Dictate with the local or the cloud setup, overriding [dictation] source.\n\
        local runs [dictation] local_engine, a model on this machine; cloud runs\n\
        [dictation] cloud_engine, which sends audio to a provider. A source with no\n\
        engine never falls back to the other one.\n\
        Example: voxtype --source cloud daemon"
    )]
    pub source: Option<String>,

    /// Engine of the local setup
    #[arg(
        long,
        value_name = "ENGINE",
        help_heading = "Transcription",
        long_help = "Engine of the local setup, overriding [dictation] local_engine. Active\n\
        2.0 local engines: whisper, parakeet, cohere, gguf, tinyasr. Retired 1.x ONNX engines\n\
        (moonshine, sensevoice, paraformer, dolphin, omnilingual) are kept for config\n\
        migration via `voxtype setup migrate`. Its settings stay in its own table."
    )]
    pub local_engine: Option<String>,

    /// Engine of the cloud setup
    #[arg(
        long,
        value_name = "ENGINE",
        help_heading = "Transcription",
        long_help = "Engine of the cloud setup, overriding [dictation] cloud_engine. A cloud\n\
        engine (soniox, ...), or remote for Whisper's OpenAI-compatible remote mode\n\
        ([whisper] remote_endpoint). `voxtype info engines` lists what this build has."
    )]
    pub cloud_engine: Option<String>,

    /// Fall back to [dictation] local_engine on transient cloud failures
    #[arg(
        long,
        help_heading = "Transcription",
        conflicts_with = "no_local_fallback",
        hide_short_help = true,
        long_help = "Fall back to [dictation] local_engine (such as Parakeet or local Whisper)\n\
        when a cloud provider fails transiently (network error, timeout, 408/429/5xx).\n\
        Applies to every cloud engine (ElevenLabs, Deepgram, xAI, AssemblyAI, Soniox,\n\
        Voxtype Cloud, and Whisper remote). Overrides [dictation] local_fallback."
    )]
    pub local_fallback: bool,

    /// Disable cloud-to-local fallback (overrides [dictation] local_fallback)
    #[arg(
        long,
        help_heading = "Transcription",
        conflicts_with = "local_fallback",
        hide_short_help = true
    )]
    pub no_local_fallback: bool,

    /// Also fall back locally when a cloud provider returns an empty transcript
    #[arg(
        long,
        help_heading = "Transcription",
        conflicts_with = "no_fallback_on_empty",
        hide_short_help = true
    )]
    pub fallback_on_empty: bool,

    /// Do not fall back on empty cloud transcripts (overrides [dictation] fallback_on_empty)
    #[arg(
        long,
        help_heading = "Transcription",
        conflicts_with = "fallback_on_empty",
        hide_short_help = true
    )]
    pub no_fallback_on_empty: bool,

    /// Recover lost streaming dictation with the configured batch backend
    /// (enabled by default). Use --streaming-recovery=false to disable.
    #[arg(
        long,
        value_name = "BOOL",
        help_heading = "Streaming",
        num_args = 0..=1,
        default_missing_value = "true",
        require_equals = true
    )]
    pub streaming_recovery: Option<bool>,

    /// Maximum seconds (1-120, built-in default 30) to wait for a streaming
    /// backend to finish after stop before recovering the dictation.
    #[arg(
        long,
        value_name = "SECS",
        help_heading = "Streaming",
        hide_short_help = true,
        value_parser = clap::value_parser!(u64).range(1..=120)
    )]
    pub streaming_stop_timeout_secs: Option<u64>,

    /// When streamed text is output: live types each segment as you speak
    /// (no post-processing); on_stop transcribes live but types nothing
    /// until you stop, then processes, post-processes and outputs the whole
    /// transcript once (or use VOXTYPE_STREAMING_COMMIT env var)
    #[arg(
        long,
        value_name = "WHEN",
        value_parser = ["live", "on_stop"],
        help_heading = "Streaming"
    )]
    pub streaming_commit: Option<String>,

    /// Mirror what a streaming session has heard so far to this file, for an
    /// OSD or status bar; "auto" is $XDG_RUNTIME_DIR/voxtype/live_text (or
    /// use VOXTYPE_STREAMING_PREVIEW_FILE env var)
    #[arg(long, value_name = "PATH", help_heading = "Streaming")]
    pub streaming_preview_file: Option<String>,
    /// With --streaming-commit on_stop: transcribe the whole recording again
    /// on stop with the engine's batch path, and output that instead of the
    /// streamed text (or use VOXTYPE_STREAMING_FINAL_PASS env var). Use
    /// --streaming-final-pass=false to output the streamed text.
    #[arg(
        long,
        value_name = "BOOL",
        help_heading = "Streaming",
        num_args = 0..=1,
        default_missing_value = "true",
        require_equals = true
    )]
    pub streaming_final_pass: Option<bool>,

    /// Enable Cohere sliding-window streaming via shared [streaming] tuning
    /// (or use VOXTYPE_COHERE_STREAMING env var). Use --cohere-streaming=false to disable.
    #[arg(
        long,
        value_name = "BOOL",
        help_heading = "Streaming",
        hide_short_help = true,
        num_args = 0..=1,
        default_missing_value = "true",
        require_equals = true
    )]
    pub cohere_streaming: Option<bool>,

    /// Parakeet streaming mode: false, true (auto: native for streaming-trained
    /// checkpoints, sliding-window for TDT/Ultra), native, or window
    /// (or use VOXTYPE_PARAKEET_STREAMING env var)
    #[arg(
        long,
        value_name = "MODE",
        value_parser = ["false", "true", "native", "window"],
        help_heading = "Streaming",
        hide_short_help = true
    )]
    pub parakeet_streaming: Option<String>,

    /// GGUF checkpoint path for the shared native engine
    #[arg(
        long,
        value_name = "FILE",
        help_heading = "GGUF",
        hide_short_help = true
    )]
    pub gguf_model: Option<String>,

    /// Expected GGUF general.architecture value
    #[arg(
        long,
        value_name = "ARCH",
        help_heading = "GGUF",
        hide_short_help = true
    )]
    pub gguf_architecture: Option<String>,

    /// Language hint for the selected GGUF checkpoint
    #[arg(
        long,
        value_name = "LANG",
        help_heading = "GGUF",
        hide_short_help = true
    )]
    pub gguf_language: Option<String>,

    /// VoxASR compute backend: auto, cpu, cpu_accel, vulkan, hexagon, metal, cuda, or rocm
    #[arg(
        long,
        value_name = "BACKEND",
        help_heading = "GGUF",
        hide_short_help = true
    )]
    pub gguf_backend: Option<String>,

    /// Enable live streaming for streaming-capable GGUF checkpoints (e.g. moonshine_streaming)
    #[arg(long, help_heading = "GGUF", hide_short_help = true)]
    pub gguf_streaming: bool,

    /// Language for the active engine (e.g., en, fr, auto, or for Whisper: en,fr,de)
    #[arg(
        long,
        value_name = "LANG",
        help_heading = "Transcription",
        long_help = "Language for the active transcription engine. Sets that engine's own\n\
        language setting, overriding VOXTYPE_LANGUAGE and the config file:\n\
        \n  whisper     whisper.language: a code, auto, or a set such as en,fr,de\n  \
        cohere      cohere.language: auto (2.0 models) or ar de el en es fr it ja ko nl pl pt vi zh\n  \
        gguf        gguf.language (--gguf-language is more specific and wins)\n  \
        tinyasr     tinyasr.language: auto, a pack language code (e.g. en, sr-Latn), or a list (en,ru)\n  \
        sensevoice  sensevoice.language: auto, zh, en, ja, ko or yue\n  \
        openvino    openvino.language: a code or auto\n  \
        soniox      soniox.language_hints: a code or a set; auto clears the hints\n\
        \n\
        Parakeet, Moonshine, Paraformer, Dolphin and Omnilingual have no language\n\
        setting: their model decides, and the flag is ignored with a warning. A value\n\
        the engine cannot take (auto for Cohere, a set for a one-language engine) is\n\
        also ignored with a warning, keeping the configured language.\n\
        \n\
        Example: voxtype --engine cohere --language de daemon"
    )]
    pub language: Option<String>,

    /// Translate non-English speech to English
    #[arg(long, help_heading = "Transcription")]
    pub translate: bool,

    /// Number of CPU threads for inference
    #[arg(long, value_name = "N", help_heading = "Transcription")]
    pub threads: Option<usize>,

    /// Run transcription in a subprocess to release GPU memory after each recording
    #[arg(long, help_heading = "Transcription", hide_short_help = true)]
    pub gpu_isolation: bool,

    /// GPU device index for multi-GPU systems (e.g., 1 for discrete GPU)
    #[arg(
        long,
        value_name = "INDEX",
        help_heading = "Transcription",
        hide_short_help = true
    )]
    pub gpu_device: Option<i32>,

    /// Fail instead of transcribing on the CPU when a GPU build finds no GPU
    #[arg(long, help_heading = "Transcription", hide_short_help = true)]
    pub gpu_required: bool,

    /// Load model on-demand when recording starts instead of keeping it loaded
    #[arg(long, help_heading = "Transcription", hide_short_help = true)]
    pub on_demand_loading: bool,

    /// Unload resident local models after this many idle seconds (0 = never;
    /// reloads lazily on the next recording while preserving streaming; or use
    /// VOXTYPE_UNLOAD_AFTER_IDLE_SECS env var)
    #[arg(
        long,
        value_name = "SECS",
        value_parser = clap::value_parser!(u64).range(0..=86400),
        help_heading = "Transcription",
        hide_short_help = true
    )]
    pub unload_after_idle_secs: Option<u64>,

    /// Secondary model for difficult audio (used with --model-modifier)
    #[arg(
        long,
        value_name = "MODEL",
        help_heading = "Transcription",
        hide_short_help = true
    )]
    pub secondary_model: Option<String>,

    /// Enable eager input processing (transcribe chunks while recording continues;
    /// applies to any batch engine; or use VOXTYPE_EAGER_ENABLED env var)
    #[arg(long, help_heading = "Transcription", hide_short_help = true)]
    pub eager_processing: bool,

    /// Nominal chunk length in seconds (1.0-60.0) for eager input processing
    /// (or use VOXTYPE_EAGER_CHUNK_SECS env var)
    #[arg(
        long,
        value_name = "SECS",
        value_parser = parse_eager_chunk_secs,
        help_heading = "Transcription",
        hide_short_help = true
    )]
    pub eager_chunk_secs: Option<f32>,

    // -- Whisper-specific --
    /// Disable context window optimization for short recordings
    #[arg(long, help_heading = "Whisper", hide_short_help = true)]
    pub no_whisper_context_optimization: bool,

    /// Per-language score multipliers for constrained Whisper language detection
    /// (e.g. en=1.0,pl=0.5; repeatable; or use VOXTYPE_LANGUAGE_WEIGHTS)
    #[arg(
        long,
        value_name = "LANG=WEIGHT[,...]",
        value_parser = parse_language_weights_arg,
        help_heading = "Whisper",
        hide_short_help = true
    )]
    pub language_weights: Option<Vec<String>>,

    /// Initial prompt to provide context for transcription
    #[arg(
        long,
        value_name = "PROMPT",
        help_heading = "Whisper",
        hide_short_help = true,
        long_help = "Initial prompt to provide context for transcription.\n\
        Hints at terminology, proper nouns, or formatting conventions."
    )]
    pub initial_prompt: Option<String>,

    /// Enable flash attention for reduced GPU memory usage and faster inference
    #[arg(long, help_heading = "Whisper", hide_short_help = true)]
    pub flash_attention: bool,

    /// Native CTranslate2 CPU precision (requires --features ctranslate2)
    #[arg(long, env = "VOXTYPE_CTRANSLATE2_COMPUTE_TYPE", value_parser = ["auto", "int8", "float32"], help_heading = "Whisper", hide_short_help = true)]
    pub ctranslate2_compute_type: Option<String>,

    /// Whisper execution mode: local, remote, cli, or ctranslate2
    #[arg(
        long,
        value_name = "MODE",
        env = "VOXTYPE_WHISPER_MODE",
        help_heading = "Whisper",
        hide_short_help = true
    )]
    pub whisper_mode: Option<String>,

    /// Remote server endpoint URL (for remote whisper mode)
    #[arg(
        long,
        value_name = "URL",
        help_heading = "Whisper",
        hide_short_help = true
    )]
    pub remote_endpoint: Option<String>,

    /// Hosted provider preset for remote mode: fills in the endpoint, model
    /// and API key variable (e.g. GROQ_API_KEY). Explicit --remote-* flags win
    #[arg(
        long,
        value_name = "PROVIDER",
        value_parser = ["groq", "openai", "together", "mistral"],
        help_heading = "Whisper",
        hide_short_help = true
    )]
    pub remote_provider: Option<String>,

    /// Request path appended to the remote endpoint, for servers that don't
    /// use the OpenAI paths (e.g. /inference for a stock whisper.cpp server)
    #[arg(
        long,
        value_name = "PATH",
        help_heading = "Whisper",
        hide_short_help = true
    )]
    pub remote_path: Option<String>,

    /// Model name to send to remote server
    #[arg(
        long,
        value_name = "MODEL",
        help_heading = "Whisper",
        hide_short_help = true
    )]
    pub remote_model: Option<String>,

    /// Keyword hints for OpenAI gpt-transcribe models (comma-separated or repeatable;
    /// or use VOXTYPE_REMOTE_KEYWORDS)
    #[arg(
        long,
        value_name = "KEYWORDS",
        help_heading = "Whisper",
        hide_short_help = true
    )]
    pub remote_keywords: Option<Vec<String>>,

    /// API key for remote server (or use VOXTYPE_WHISPER_API_KEY env var)
    #[arg(
        long,
        value_name = "KEY",
        help_heading = "Whisper",
        hide_short_help = true
    )]
    pub remote_api_key: Option<String>,

    /// File holding the remote API key, so it stays out of config.toml and
    /// shell history
    #[arg(
        long,
        value_name = "FILE",
        help_heading = "Whisper",
        hide_short_help = true
    )]
    pub remote_api_key_file: Option<String>,

    /// Timeout in seconds for remote transcription requests (default: 30)
    #[arg(
        long,
        value_name = "SECS",
        help_heading = "Whisper",
        hide_short_help = true
    )]
    pub remote_timeout_secs: Option<u64>,

    /// Send language=auto explicitly when language is "auto" (needed by
    /// whisper.cpp's server, rejected by OpenAI). Use
    /// --remote-send-auto-language=false to override a config or env setting.
    #[arg(
        long,
        value_name = "BOOL",
        num_args = 0..=1,
        default_missing_value = "true",
        require_equals = true,
        help_heading = "Whisper",
        hide_short_help = true
    )]
    pub remote_send_auto_language: Option<bool>,

    /// Transcribe locally with [whisper] model when the remote server is
    /// unreachable (connection, timeout, 5xx, 408, 429), instead of failing
    #[arg(long, help_heading = "Whisper", hide_short_help = true)]
    pub remote_fallback: bool,
    /// Audio format uploaded to a remote server: wav (default) or opus
    #[arg(
        long,
        value_name = "FORMAT",
        value_parser = ["wav", "opus"],
        help_heading = "Whisper",
        hide_short_help = true
    )]
    pub remote_audio_format: Option<String>,

    /// Ogg Opus bitrate in kbps for remote uploads (default: 32)
    #[arg(
        long,
        value_name = "KBPS",
        value_parser = clap::value_parser!(u32).range(6..=300),
        help_heading = "Whisper",
        hide_short_help = true
    )]
    pub remote_opus_bitrate_kbps: Option<u32>,

    // -- Soniox --
    /// API key for Soniox (or use SONIOX_API_KEY env var)
    #[arg(
        long,
        value_name = "KEY",
        help_heading = "Soniox",
        hide_short_help = true
    )]
    pub soniox_api_key: Option<String>,

    /// Soniox data-residency region of your API key's project: us, eu, jp, in
    /// (or use VOXTYPE_SONIOX_REGION env var)
    #[arg(
        long,
        value_name = "REGION",
        value_parser = ["us", "eu", "jp", "in"],
        help_heading = "Soniox",
        hide_short_help = true
    )]
    pub soniox_region: Option<String>,

    // -- Deepgram --
    /// File holding the Deepgram API key (or use VOXTYPE_DEEPGRAM_API_KEY_FILE).
    /// DEEPGRAM_API_KEY or VOXTYPE_DEEPGRAM_API_KEY, when set, take precedence
    #[arg(
        long,
        value_name = "PATH",
        help_heading = "Deepgram",
        hide_short_help = true
    )]
    pub deepgram_api_key_file: Option<String>,
    // -- xAI --
    /// File holding the xAI API key (or use VOXTYPE_XAI_API_KEY_FILE).
    /// XAI_API_KEY or VOXTYPE_XAI_API_KEY, when set, take precedence
    #[arg(
        long,
        value_name = "PATH",
        help_heading = "xAI",
        hide_short_help = true
    )]
    pub xai_api_key_file: Option<String>,

    /// xAI speech-to-text endpoint (or use VOXTYPE_XAI_ENDPOINT).
    /// Default: https://api.x.ai/v1/stt
    #[arg(long, value_name = "URL", help_heading = "xAI", hide_short_help = true)]
    pub xai_endpoint: Option<String>,

    /// Enable xAI inverse text normalization / formatting (or use
    /// VOXTYPE_XAI_FORMAT). Use --xai-format=false to disable.
    #[arg(
        long,
        value_name = "BOOL",
        num_args = 0..=1,
        default_missing_value = "true",
        require_equals = true,
        help_heading = "xAI",
        hide_short_help = true
    )]
    pub xai_format: Option<bool>,

    /// Timeout in seconds for xAI speech-to-text requests (or use
    /// VOXTYPE_XAI_TIMEOUT_SECS)
    #[arg(
        long,
        value_name = "SECS",
        help_heading = "xAI",
        hide_short_help = true
    )]
    pub xai_timeout_secs: Option<u64>,

    // -- AssemblyAI --
    /// File holding the AssemblyAI API key (or use VOXTYPE_ASSEMBLYAI_API_KEY_FILE).
    /// ASSEMBLYAI_API_KEY or VOXTYPE_ASSEMBLYAI_API_KEY, when set, take precedence
    #[arg(
        long,
        value_name = "PATH",
        help_heading = "AssemblyAI",
        hide_short_help = true
    )]
    pub assemblyai_api_key_file: Option<String>,

    /// Type AssemblyAI's cleaned-up transcript (true, the default) or the
    /// words as spoken (false) (or use VOXTYPE_ASSEMBLYAI_CLEANUP)
    #[arg(
        long,
        value_name = "BOOL",
        help_heading = "AssemblyAI",
        hide_short_help = true
    )]
    pub assemblyai_cleanup: Option<bool>,

    /// AssemblyAI Dictation API endpoint (or use VOXTYPE_ASSEMBLYAI_ENDPOINT).
    /// Default: https://dictation.assemblyai.com/v1/transcribe
    #[arg(
        long,
        value_name = "URL",
        help_heading = "AssemblyAI",
        hide_short_help = true
    )]
    pub assemblyai_endpoint: Option<String>,

    /// Timeout in seconds for AssemblyAI requests (or use
    /// VOXTYPE_ASSEMBLYAI_TIMEOUT_SECS)
    #[arg(
        long,
        value_name = "SECS",
        help_heading = "AssemblyAI",
        hide_short_help = true
    )]
    pub assemblyai_timeout_secs: Option<u64>,

    /// Context for AssemblyAI's transcription, such as the topic or how
    /// names are spelled, up to 6000 characters (or use
    /// VOXTYPE_ASSEMBLYAI_STT_PROMPT)
    #[arg(
        long,
        value_name = "TEXT",
        help_heading = "AssemblyAI",
        hide_short_help = true
    )]
    pub assemblyai_stt_prompt: Option<String>,

    /// Replace AssemblyAI's default cleanup task, e.g. "Rewrite as a bulleted
    /// list" (or use VOXTYPE_ASSEMBLYAI_LLM_INSTRUCTION)
    #[arg(
        long,
        value_name = "TEXT",
        help_heading = "AssemblyAI",
        hide_short_help = true
    )]
    pub assemblyai_llm_instruction: Option<String>,

    /// How AssemblyAI cleans up the transcript: smart (its default) or fast
    /// (or use VOXTYPE_ASSEMBLYAI_REWRITE_MODE)
    #[arg(
        long,
        value_name = "MODE",
        value_parser = ["smart", "fast"],
        help_heading = "AssemblyAI",
        hide_short_help = true
    )]
    pub assemblyai_rewrite_mode: Option<String>,
    // -- ElevenLabs --
    /// File holding the ElevenLabs API key (or use VOXTYPE_ELEVENLABS_API_KEY_FILE).
    /// ELEVENLABS_API_KEY or VOXTYPE_ELEVENLABS_API_KEY, when set, take precedence
    #[arg(
        long,
        value_name = "PATH",
        help_heading = "ElevenLabs",
        hide_short_help = true
    )]
    pub elevenlabs_api_key_file: Option<String>,

    /// ElevenLabs API region
    #[arg(
        long,
        value_name = "REGION",
        value_parser = ["global", "us", "eu", "india", "singapore"],
        help_heading = "ElevenLabs",
        hide_short_help = true
    )]
    pub elevenlabs_region: Option<String>,

    /// Language hint for ElevenLabs (ISO 639-1 or ISO 639-3)
    #[arg(
        long,
        value_name = "LANG",
        help_heading = "ElevenLabs",
        hide_short_help = true
    )]
    pub elevenlabs_language: Option<String>,

    /// Additional language hints for ElevenLabs mixed-language speech (comma-separated, e.g., ru,de)
    #[arg(
        long,
        value_name = "LANGS",
        help_heading = "ElevenLabs",
        hide_short_help = true
    )]
    pub elevenlabs_secondary_languages: Option<String>,

    /// ElevenLabs dictation mode: batch, realtime, or partials
    #[arg(
        long,
        value_name = "MODE",
        value_parser = ["batch", "realtime", "partials"],
        help_heading = "ElevenLabs",
        hide_short_help = true
    )]
    pub elevenlabs_mode: Option<String>,

    /// ElevenLabs model for batch transcription (e.g., scribe_v3)
    #[arg(
        long,
        value_name = "MODEL",
        help_heading = "ElevenLabs",
        hide_short_help = true
    )]
    pub elevenlabs_model: Option<String>,

    /// ElevenLabs model for realtime and partials modes (e.g., scribe_v3_live)
    #[arg(
        long,
        value_name = "MODEL",
        help_heading = "ElevenLabs",
        hide_short_help = true
    )]
    pub elevenlabs_realtime_model: Option<String>,

    /// When ElevenLabs commits realtime segments: vad or manual
    #[arg(
        long,
        value_name = "STRATEGY",
        value_parser = ["vad", "manual"],
        help_heading = "ElevenLabs",
        hide_short_help = true
    )]
    pub elevenlabs_commit_strategy: Option<String>,

    /// Remove provider-detected filler words, false starts, and disfluencies
    #[arg(
        long,
        help_heading = "ElevenLabs",
        hide_short_help = true,
        conflicts_with = "elevenlabs_verbatim"
    )]
    pub elevenlabs_no_verbatim: bool,

    /// Preserve filler words, false starts, and disfluencies
    #[arg(
        long,
        help_heading = "ElevenLabs",
        hide_short_help = true,
        conflicts_with = "elevenlabs_no_verbatim"
    )]
    pub elevenlabs_verbatim: bool,

    /// Seconds of silence before ElevenLabs commits a realtime segment
    #[arg(
        long,
        value_name = "SECS",
        value_parser = parse_positive_f32,
        help_heading = "ElevenLabs",
        hide_short_help = true
    )]
    pub elevenlabs_vad_silence_threshold_secs: Option<f32>,

    // -- Voxtype Cloud --
    /// Let Voxtype Cloud use a [voxtype-cloud] endpoint other than
    /// https://api.voxtype.io. That server receives your license key, so
    /// only use this for one you trust (or use
    /// VOXTYPE_CLOUD_ALLOW_CUSTOM_ENDPOINT=1)
    #[arg(long, help_heading = "Voxtype Cloud", hide_short_help = true)]
    pub voxtype_cloud_allow_custom_endpoint: bool,

    /// Seconds Voxtype Cloud waits for one request (default 180, or use
    /// VOXTYPE_CLOUD_TIMEOUT_SECS)
    #[arg(
        long,
        value_name = "SECS",
        value_parser = clap::value_parser!(u64).range(5..=600),
        help_heading = "Voxtype Cloud",
        hide_short_help = true
    )]
    pub voxtype_cloud_timeout_secs: Option<u64>,

    // -- Hotkey --
    /// Override hotkey (e.g., SCROLLLOCK, PAUSE, F13, MEDIA, WEV_234, EVTEST_226)
    #[arg(long, value_name = "KEY", help_heading = "Hotkey")]
    pub hotkey: Option<String>,

    /// Additional hotkey(s) bound to the same action (repeatable or comma-separated, e.g., RIGHTALT,F13)
    #[arg(
        long,
        value_name = "KEY",
        value_delimiter = ',',
        help_heading = "Hotkey"
    )]
    pub additional_hotkey: Option<Vec<String>>,

    /// Use toggle mode (press to start/stop) instead of push-to-talk (hold to record)
    #[arg(long, help_heading = "Hotkey")]
    pub toggle: bool,

    /// Disable built-in hotkey detection (use compositor keybindings instead)
    #[arg(long, help_heading = "Hotkey")]
    pub no_hotkey: bool,

    /// Cancel key for aborting recording or transcription (e.g., ESC, BACKSPACE, F12)
    #[arg(long, value_name = "KEY", help_heading = "Hotkey")]
    pub cancel_key: Option<String>,

    /// Key that pastes the last dictation again (e.g., CTRL+ALT+V, F9); needs history on
    #[arg(long, value_name = "KEY", help_heading = "Hotkey")]
    pub paste_last_key: Option<String>,

    /// Modifier key for secondary model selection (e.g., LEFTSHIFT)
    #[arg(long, value_name = "KEY", help_heading = "Hotkey")]
    pub model_modifier: Option<String>,

    // -- Audio --
    /// Audio input device name (or "default" for system default)
    #[arg(long, value_name = "DEVICE", help_heading = "Audio")]
    pub audio_device: Option<String>,

    /// Maximum recording duration in seconds (safety limit)
    #[arg(
        long,
        value_name = "SECS",
        help_heading = "Audio",
        hide_short_help = true
    )]
    pub max_duration: Option<u32>,

    /// Enable audio feedback sounds (beeps when recording starts/stops)
    #[arg(long, help_heading = "Audio")]
    pub audio_feedback: bool,

    /// Disable audio feedback sounds
    #[arg(
        long,
        help_heading = "Audio",
        hide_short_help = true,
        conflicts_with = "audio_feedback"
    )]
    pub no_audio_feedback: bool,

    /// Keep the audio of a recording whose transcription failed (default)
    #[arg(
        long,
        help_heading = "Audio",
        hide_short_help = true,
        long_help = "Keep the audio of a recording whose transcription failed, so it can be \
        retried with 'voxtype transcribe <file>'. This is the default. The 20 most recent \
        are kept in ~/.local/state/voxtype/failed-audio/, readable only by you."
    )]
    pub keep_failed_recordings: bool,

    /// Don't keep the audio of a recording whose transcription failed
    #[arg(
        long,
        help_heading = "Audio",
        hide_short_help = true,
        conflicts_with = "keep_failed_recordings",
        long_help = "Don't write the audio of a failed transcription to disk (overrides \
        config and environment). A dictation whose transcription fails is then lost."
    )]
    pub no_keep_failed_recordings: bool,

    /// Pause MPRIS media players during recording
    #[arg(long, help_heading = "Audio", hide_short_help = true)]
    pub pause_media: bool,

    /// Lower active media volume during recording instead of pausing it
    #[arg(long, help_heading = "Audio", hide_short_help = true)]
    pub duck_media: bool,

    /// Percent of its current amplitude ducked media keeps (50 = half, -6 dB)
    #[arg(
        long,
        value_name = "PERCENT",
        help_heading = "Audio",
        hide_short_help = true
    )]
    pub duck_media_volume: Option<u8>,

    /// Milliseconds to fade ducked media down and back up (0 = instant)
    #[arg(
        long,
        value_name = "MS",
        help_heading = "Audio",
        hide_short_help = true
    )]
    pub duck_media_fade_ms: Option<u32>,

    /// Stop a recording when the microphone delivers only exact digital silence
    #[arg(long, help_heading = "Audio", hide_short_help = true)]
    pub dead_input_check: bool,

    /// Keep recording even when the microphone delivers only digital silence
    #[arg(
        long,
        help_heading = "Audio",
        hide_short_help = true,
        conflicts_with = "dead_input_check"
    )]
    pub no_dead_input_check: bool,

    /// Milliseconds of all-zero microphone input before the recording is stopped
    #[arg(
        long,
        value_name = "MS",
        help_heading = "Audio",
        hide_short_help = true
    )]
    pub dead_input_window: Option<u32>,

    /// Microphone level, in dBFS, that ends the silent-input check early
    #[arg(
        long,
        value_name = "DBFS",
        help_heading = "Audio",
        hide_short_help = true,
        allow_hyphen_values = true
    )]
    pub dead_input_threshold: Option<f32>,

    /// Wait for input device warm-up before signaling recording start (overrides a config that disables it; on by default)
    #[arg(long, help_heading = "Audio", hide_short_help = true)]
    pub wait_for_device: bool,

    /// Start immediately without waiting for input device warm-up
    #[arg(
        long,
        help_heading = "Audio",
        hide_short_help = true,
        conflicts_with = "wait_for_device",
        long_help = "Start immediately without waiting for input device warm-up.\n\
        By default, voxtype delays the recording-start cue (sound, OSD, notification)\n\
        until the input device delivers real audio, because devices resuming from\n\
        idle suspend produce ~0.5s of silence in which speech is lost."
    )]
    pub no_wait_for_device: bool,

    /// Keep the microphone stream open for up to SECS seconds (0-120) after a dictation ends
    #[arg(
        long,
        value_name = "SECS",
        help_heading = "Audio",
        hide_short_help = true,
        value_parser = clap::value_parser!(u64).range(0..=120),
        long_help = "Keep the microphone capture stream open for up to SECS seconds (0-120)\n\
        after a dictation stops or cancels cleanly so back-to-back takes reuse the\n\
        warm stream without a PipeWire wake-up gap (0 disables). Note: the desktop\n\
        microphone privacy indicator stays active while the stream is warm."
    )]
    pub warm_mic_secs: Option<u64>,

    /// Rolling in-memory pre-roll audio (0-2000 ms) prepended on warm microphone starts
    #[arg(
        long,
        value_name = "MS",
        help_heading = "Audio",
        hide_short_help = true,
        value_parser = clap::value_parser!(u32).range(0..=2000),
        long_help = "Milliseconds (0-2000, default 250) of rolling in-memory audio kept\n\
        while the microphone stream is warm and prepended to the next take.\n\
        Cold starts never include pre-roll."
    )]
    pub pre_roll_ms: Option<u32>,

    // -- Output (delivery, timing, file output, hooks) --
    /// Force clipboard mode (don't try to type)
    #[arg(long, help_heading = "Output")]
    pub clipboard: bool,

    /// Force paste mode (clipboard + Ctrl+V)
    #[arg(long, help_heading = "Output")]
    pub paste: bool,

    /// Restore clipboard after paste mode
    #[arg(
        long,
        help_heading = "Output",
        long_help = "Restore clipboard content after paste mode completes.\n\
        Saves clipboard before transcription and restores it after paste."
    )]
    pub restore_clipboard: bool,

    /// Delay in milliseconds after paste before restoring clipboard (default: 200)
    #[arg(
        long,
        value_name = "MS",
        help_heading = "Output",
        hide_short_help = true
    )]
    pub restore_clipboard_delay_ms: Option<u32>,

    /// Require the original Hyprland window to still be active before pasting
    #[arg(
        long,
        help_heading = "Output",
        hide_short_help = true,
        long_help = "Only send the Hyprland paste shortcut if the window that was active when\n\
        recording started is still active and physical modifiers are released.\n\
        If focus moved, the window cannot be verified, or the Hyprland guard is\n\
        unavailable, leaves the transcript on the clipboard without changing focus\n\
        or falling back to alternate keystroke injection.\n\
        Env: VOXTYPE_HYPRLAND_REQUIRE_ORIGINAL_WINDOW"
    )]
    pub hyprland_require_original_window: bool,

    /// Output driver order (comma-separated)
    #[arg(
        long,
        value_name = "DRIVERS",
        help_heading = "Output",
        long_help = "Output driver order (comma-separated).\n\
        Available: uinput, wtype, eitype, portal, dotool, xdotool, kwtype, kwin-type, ydotool, clipboard, xclip, hyprland, fcitx5, wl-ime-type.\n\
        Paste mode uses the keystroke drivers in this order (wtype, eitype,\n\
        ydotool, hyprland). hyprland sends the paste keystroke through\n\
        Hyprland's own dispatcher; it is paste-only and opt-in.\n\
        uinput is an exclusive Linux type-mode driver (requires the uinput\n\
        build feature); it never uses the clipboard.\n\
        Env: VOXTYPE_DRIVER_ORDER\n\
        Example: --driver=ydotool,wtype,clipboard\n\
        Example: --paste --driver=hyprland,wtype"
    )]
    pub driver: Option<String>,

    /// Auto-submit (press Enter) after outputting transcribed text
    #[arg(long, help_heading = "Output")]
    pub auto_submit: bool,

    /// Disable auto-submit (overrides config auto_submit = true)
    #[arg(
        long,
        conflicts_with = "auto_submit",
        help_heading = "Output",
        hide_short_help = true
    )]
    pub no_auto_submit: bool,

    /// Fall back to clipboard if typing fails
    #[arg(long, help_heading = "Output")]
    pub fallback_to_clipboard: bool,

    /// Disable clipboard fallback
    #[arg(
        long,
        conflicts_with = "fallback_to_clipboard",
        help_heading = "Output",
        hide_short_help = true
    )]
    pub no_fallback_to_clipboard: bool,

    /// Keep the text of a transcription that could not be delivered (default)
    #[arg(
        long,
        help_heading = "Output",
        hide_short_help = true,
        long_help = "Keep the text of a transcription no output method could deliver, so it \
        can be recovered. This is the default. The 200 most recent are kept in \
        ~/.local/state/voxtype/undelivered/, readable only by you, and the failure \
        notification names the file."
    )]
    pub keep_undelivered_text: bool,

    /// Don't keep the text of a transcription that could not be delivered
    #[arg(
        long,
        help_heading = "Output",
        hide_short_help = true,
        conflicts_with = "keep_undelivered_text",
        long_help = "Don't save the text of an undelivered transcription to a file, and \
        don't quote it in the failure notification (overrides config and environment). \
        A dictation that can't be typed or copied is then lost."
    )]
    pub no_keep_undelivered_text: bool,

    /// Keystroke for paste mode (e.g., ctrl+v, shift+insert, ctrl+shift+v), or
    /// "auto" (the default) for ctrl+v in GUI apps and --paste-keys-terminal in
    /// terminals
    #[arg(
        long,
        value_name = "KEYS",
        help_heading = "Output",
        hide_short_help = true
    )]
    pub paste_keys: Option<String>,

    /// Keystroke for paste mode when the focused window is a terminal
    /// (default: ctrl+shift+v; detected on Hyprland, Sway and niri)
    #[arg(
        long,
        value_name = "KEYS",
        help_heading = "Output",
        hide_short_help = true
    )]
    pub paste_keys_terminal: Option<String>,

    /// File path for file output mode
    #[arg(long, value_name = "PATH", help_heading = "Output")]
    pub file_path: Option<std::path::PathBuf>,

    /// File write mode: overwrite or append
    #[arg(
        long,
        value_name = "MODE",
        help_heading = "Output",
        hide_short_help = true
    )]
    pub file_mode: Option<String>,

    /// Delay before typing starts (ms), helps prevent first character drop
    #[arg(
        long,
        value_name = "MS",
        help_heading = "Output",
        hide_short_help = true
    )]
    pub pre_type_delay: Option<u32>,

    /// DEPRECATED: Use --pre-type-delay instead
    #[arg(long, value_name = "MS", hide = true)]
    pub wtype_delay: Option<u32>,

    /// Prefix wtype output with a Shift key press/release
    #[arg(
        long,
        help_heading = "Output",
        hide_short_help = true,
        long_help = "Prefix wtype output with a Shift key press/release.\n\
        Workaround for apps (e.g., Discord) that drop the first CJK character."
    )]
    pub wtype_shift_prefix: bool,

    /// Delay between typed characters in milliseconds (0 = fastest)
    #[arg(
        long,
        value_name = "MS",
        help_heading = "Output",
        hide_short_help = true
    )]
    pub type_delay: Option<u32>,

    /// Keyboard layout for dotool (e.g., de, fr)
    #[arg(
        long,
        value_name = "LAYOUT",
        help_heading = "Output",
        hide_short_help = true
    )]
    pub dotool_xkb_layout: Option<String>,

    /// Keyboard layout variant for dotool (e.g., nodeadkeys)
    #[arg(
        long,
        value_name = "VARIANT",
        help_heading = "Output",
        hide_short_help = true
    )]
    pub dotool_xkb_variant: Option<String>,

    /// Layout assigned to the Voxtype virtual keyboard (native uinput driver)
    #[arg(long, value_name = "LAYOUT", help_heading = "Output")]
    pub uinput_xkb_layout: Option<String>,

    /// Variant assigned to the Voxtype virtual keyboard (native uinput driver)
    #[arg(long, value_name = "VARIANT", help_heading = "Output")]
    pub uinput_xkb_variant: Option<String>,

    /// Device readiness hook; receives the compiled native XKB keymap on stdin
    #[arg(long, value_name = "COMMAND", help_heading = "Output")]
    pub uinput_ready_command: Option<String>,

    /// Keyboard layout for eitype (e.g., de, ru, us). Passed as `-l <LAYOUT>`.
    /// Overrides any layout derived from the transcribed language.
    #[arg(
        long,
        value_name = "LAYOUT",
        help_heading = "Output",
        hide_short_help = true
    )]
    pub eitype_xkb_layout: Option<String>,

    /// Keyboard layout variant for eitype (e.g., dvorak, colemak)
    #[arg(
        long,
        value_name = "VARIANT",
        help_heading = "Output",
        hide_short_help = true
    )]
    pub eitype_xkb_variant: Option<String>,

    /// Command to run before typing output (e.g., compositor submap switch)
    #[arg(
        long,
        value_name = "CMD",
        help_heading = "Output",
        hide_short_help = true
    )]
    pub pre_output_command: Option<String>,

    /// Command to run after typing output (e.g., reset compositor submap)
    #[arg(
        long,
        value_name = "CMD",
        help_heading = "Output",
        hide_short_help = true
    )]
    pub post_output_command: Option<String>,

    /// Command to run when recording starts (e.g., switch to compositor submap)
    #[arg(
        long,
        value_name = "CMD",
        help_heading = "Output",
        hide_short_help = true
    )]
    pub pre_recording_command: Option<String>,

    /// Wait for modifier keys (Ctrl/Alt/Shift/Super) to be released before typing
    #[arg(
        long,
        help_heading = "Output",
        hide_short_help = true,
        long_help = "Wait for modifier keys (Ctrl/Alt/Shift/Super) to be released before typing.\n\
        Prevents transcribed text from triggering compositor or application keybindings\n\
        when the hotkey is still held. Needs to read /dev/input (the 'input' group);\n\
        without it the guard is skipped. Compositor submaps (voxtype setup compositor)\n\
        avoid the problem without that access."
    )]
    pub wait_for_modifier_release: bool,

    /// Disable waiting for modifier release (overrides config)
    #[arg(
        long,
        conflicts_with = "wait_for_modifier_release",
        help_heading = "Output",
        hide_short_help = true
    )]
    pub no_wait_for_modifier_release: bool,

    /// Maximum milliseconds to wait for modifier release before falling back to clipboard
    #[arg(
        long,
        value_name = "MS",
        help_heading = "Output",
        hide_short_help = true
    )]
    pub modifier_release_timeout_ms: Option<u64>,

    /// Maximum milliseconds to wait for wl-ime-type to commit each chunk (default: 2000)
    #[arg(
        long,
        value_name = "MS",
        help_heading = "Output",
        hide_short_help = true
    )]
    pub wl_ime_type_timeout_ms: Option<u64>,

    // -- Text Processing --
    /// Enable English-only trained disfluency cleanup (local model required)
    #[arg(long, help_heading = "Text Processing")]
    pub lard_disfluency: bool,

    /// Disable trained disfluency cleanup
    #[arg(
        long,
        conflicts_with = "lard_disfluency",
        help_heading = "Text Processing"
    )]
    pub no_lard_disfluency: bool,

    /// Local LARD VXDF model file (never downloaded at startup)
    #[arg(long, value_name = "FILE", help_heading = "Text Processing")]
    pub lard_model_path: Option<std::path::PathBuf>,

    /// Language you dictate in, for text cleanup (e.g. en, en-US, pt-BR, auto)
    #[arg(
        long,
        value_name = "LANG",
        help_heading = "Text Processing",
        long_help = "The language you dictate in, for text cleanup that depends on it (LARD\n\
        disfluency cleanup is English-only). Set it when a multilingual model detects\n\
        the language automatically: an engine language that is set, or a model that\n\
        only writes one language, already answers the question and wins over this.\n\
        It is not sent to the transcription engine; --language is the engine's hint.\n\
        Use a code such as en, en-US or pt-BR, or auto to declare nothing."
    )]
    pub text_language: Option<String>,

    /// Restore punctuation and casing for plain CTC transcription engines
    #[arg(
        long,
        help_heading = "Text Processing",
        long_help = "Restore punctuation, sentence boundaries, and letter casing for engines that emit plain CTC text. Has no effect on engines such as Whisper, Parakeet TDT, and Cohere that already supply punctuation and casing. Requires 'voxtype setup punctuation'."
    )]
    pub punctuation_casing: bool,

    /// Disable punctuation and casing restoration (overrides config)
    #[arg(
        long,
        conflicts_with = "punctuation_casing",
        help_heading = "Text Processing",
        hide_short_help = true
    )]
    pub no_punctuation_casing: bool,

    /// Enable spoken punctuation conversion (e.g., say "period" to get ".")
    #[arg(long, help_heading = "Text Processing")]
    pub spoken_punctuation: bool,

    /// Disable spoken punctuation conversion (overrides config and environment)
    #[arg(
        long,
        conflicts_with = "spoken_punctuation",
        help_heading = "Text Processing",
        hide_short_help = true
    )]
    pub no_spoken_punctuation: bool,

    /// Collapse repeated starts, stutters, and explicit retractions (off by default)
    #[arg(long, help_heading = "Text Processing")]
    pub collapse_restarts: bool,

    /// Disable restart collapsing (overrides config and environment)
    #[arg(
        long,
        conflicts_with = "collapse_restarts",
        help_heading = "Text Processing",
        hide_short_help = true
    )]
    pub no_collapse_restarts: bool,

    /// Repair premature sentence breaks using deterministic rules (off by default)
    #[arg(long, help_heading = "Text Processing")]
    pub repair_sentence_breaks: bool,

    /// Disable sentence-break repair (overrides config and environment)
    #[arg(
        long,
        conflicts_with = "repair_sentence_breaks",
        help_heading = "Text Processing",
        hide_short_help = true
    )]
    pub no_repair_sentence_breaks: bool,

    /// Format dictated quantities, money, and times (off by default; requires itn)
    #[arg(long, help_heading = "Text Processing")]
    pub format_numbers: bool,

    /// Disable number formatting (overrides config and environment)
    #[arg(
        long,
        conflicts_with = "format_numbers",
        help_heading = "Text Processing",
        hide_short_help = true
    )]
    pub no_format_numbers: bool,

    /// Convert newlines to Shift+Enter instead of regular Enter
    #[arg(long, help_heading = "Text Processing")]
    pub shift_enter_newlines: bool,

    /// Disable Shift+Enter newlines (overrides config)
    #[arg(
        long,
        conflicts_with = "shift_enter_newlines",
        help_heading = "Text Processing",
        hide_short_help = true
    )]
    pub no_shift_enter_newlines: bool,

    /// Enable smart auto-submit (say "submit" to press Enter)
    #[arg(long, help_heading = "Text Processing")]
    pub smart_auto_submit: bool,

    /// Disable smart auto-submit (overrides config)
    #[arg(
        long,
        conflicts_with = "smart_auto_submit",
        help_heading = "Text Processing",
        hide_short_help = true
    )]
    pub no_smart_auto_submit: bool,

    /// Filter common filler words ("uh", "um", "er", ...) from transcribed text
    #[arg(long, help_heading = "Text Processing")]
    pub filter_fillers: bool,

    /// Disable filler-word filtering (overrides config)
    #[arg(
        long,
        conflicts_with = "filter_fillers",
        help_heading = "Text Processing",
        hide_short_help = true
    )]
    pub no_filter_fillers: bool,

    /// Remove the punctuation the model adds, keeping spoken punctuation
    #[arg(long, help_heading = "Text Processing")]
    pub strip_model_punctuation: bool,

    /// Keep the punctuation the model adds (overrides config)
    #[arg(
        long,
        conflicts_with = "strip_model_punctuation",
        help_heading = "Text Processing",
        hide_short_help = true
    )]
    pub no_strip_model_punctuation: bool,

    /// Text to append after each transcription (e.g., " " for trailing space)
    #[arg(
        long,
        value_name = "TEXT",
        help_heading = "Text Processing",
        hide_short_help = true,
        long_help = "Text to append after each transcription (e.g., \" \" for a trailing space).\n\
        Appended before auto_submit. Useful for separating sentences when dictating incrementally."
    )]
    pub append_text: Option<String>,

    // -- VAD --
    /// Enable Voice Activity Detection (filter silence before transcription)
    #[arg(long, help_heading = "VAD")]
    pub vad: bool,

    /// VAD speech detection threshold (0.0-1.0, default: 0.5).
    /// Lower = more sensitive, Higher = less sensitive
    #[arg(
        long,
        value_name = "THRESHOLD",
        help_heading = "VAD",
        hide_short_help = true
    )]
    pub vad_threshold: Option<f32>,

    /// VAD backend: auto, energy, whisper
    #[arg(
        long,
        value_name = "BACKEND",
        help_heading = "VAD",
        hide_short_help = true
    )]
    pub vad_backend: Option<String>,

    /// Minimum speech duration in milliseconds for VAD
    #[arg(long, value_name = "MS", help_heading = "VAD", hide_short_help = true)]
    pub vad_min_speech_ms: Option<u32>,

    /// Score Silero VAD incrementally during batch recording to reduce stop latency
    #[arg(
        long,
        help_heading = "VAD",
        hide_short_help = true,
        long_help = "Score Silero VAD incrementally on live capture chunks during normal batch\n\
        recording so stop-time VAD only needs to finish the trailing tail.\n\
        Applies only when the Whisper/Silero VAD backend is active; falls back\n\
        transparently to a full VAD pass if chunks are dropped or the audio\n\
        prefix does not match.\n\
        Env: VOXTYPE_VAD_STREAMING_CHECK"
    )]
    pub vad_streaming_check: bool,

    // -- Local LLM --
    /// Enable configured post-processing (overrides [output] post_process_enabled = false)
    #[arg(
        long,
        help_heading = "Output",
        hide_short_help = true,
        long_help = "Enable configured post-processing commands or model cleanup\n\
        ([output] post_process_enabled = true).\n\
        Env: VOXTYPE_POST_PROCESS"
    )]
    pub post_process: bool,

    /// Disable all post-processing without removing config entries
    #[arg(
        long,
        conflicts_with = "post_process",
        help_heading = "Output",
        hide_short_help = true,
        long_help = "Disable [output.post_process], profile post_process_command, and\n\
        meeting post-processing without removing their config entries\n\
        ([output] post_process_enabled = false).\n\
        Env: VOXTYPE_POST_PROCESS=false"
    )]
    pub no_post_process: bool,

    /// Dictation cleanup backend: command, omarchy or openai (models add ~2-6 s per dictation)
    #[arg(
        long,
        value_name = "BACKEND",
        env = "VOXTYPE_POST_PROCESS_BACKEND",
        value_parser = ["command", "omarchy", "openai"],
        help_heading = "Output",
        hide_short_help = true,
        long_help = "Who cleans up each dictation before it is typed ([output.post_process] backend).\n\
        command (default): the post-process command, as before.\n\
        omarchy: the text model Omarchy runs on this machine (`omarchy models`). Voxtype\n\
        never starts one; with none running, the original text is typed.\n\
        openai: any OpenAI-compatible server (--post-process-url, --post-process-model).\n\
        WARNING: the model backends add roughly 2 to 6 seconds to every dictation.\n\
        On a timeout or any failure the original text is typed."
    )]
    pub post_process_backend: Option<String>,

    /// Model for the post-process model backend (Omarchy recipe or model id)
    #[arg(
        long,
        value_name = "MODEL",
        env = "VOXTYPE_POST_PROCESS_MODEL",
        help_heading = "Output",
        hide_short_help = true
    )]
    pub post_process_model: Option<String>,

    /// Server URL for the openai post-process backend, including /v1
    #[arg(
        long,
        value_name = "URL",
        env = "VOXTYPE_POST_PROCESS_URL",
        help_heading = "Output",
        hide_short_help = true
    )]
    pub post_process_url: Option<String>,

    /// File holding the API key for the openai post-process backend
    #[arg(
        long,
        value_name = "FILE",
        env = "VOXTYPE_POST_PROCESS_API_KEY_FILE",
        help_heading = "Output",
        hide_short_help = true
    )]
    pub post_process_api_key_file: Option<String>,

    /// Instructions for the post-process model backend (replaces the built-in prompt)
    #[arg(
        long,
        value_name = "TEXT",
        env = "VOXTYPE_POST_PROCESS_PROMPT",
        help_heading = "Output",
        hide_short_help = true
    )]
    pub post_process_prompt: Option<String>,

    /// Reasoning effort for the openai post-process backend (e.g. none, minimal, low)
    #[arg(
        long,
        value_name = "EFFORT",
        env = "VOXTYPE_POST_PROCESS_REASONING_EFFORT",
        help_heading = "Output",
        hide_short_help = true
    )]
    pub post_process_reasoning_effort: Option<String>,

    /// Meeting summary backend: disabled, local, remote, omarchy, openai
    #[arg(
        long,
        value_name = "BACKEND",
        env = "VOXTYPE_SUMMARY_BACKEND",
        value_parser = ["disabled", "agent", "local", "remote", "omarchy", "openai"],
        help_heading = "Meeting",
        hide_short_help = true,
        long_help = "Backend for meeting summaries ([meeting.summary] backend).\n\
        omarchy: the text model Omarchy runs on this machine. It also answers\n\
        `meeting ask` with no agent consent, since nothing leaves the machine.\n\
        Voxtype never starts a model; with none running, summaries and asks fall\n\
        back to your agent or Ollama as before.\n\
        openai: any OpenAI-compatible server (--summary-openai-url, --summary-openai-model).\n\
        It answers asks only when the server is on this machine."
    )]
    pub summary_backend: Option<String>,

    /// Omarchy recipe for the omarchy summary backend (default: last started)
    #[arg(
        long,
        value_name = "RECIPE",
        env = "VOXTYPE_SUMMARY_OMARCHY_MODEL",
        help_heading = "Meeting",
        hide_short_help = true
    )]
    pub summary_omarchy_model: Option<String>,

    /// Server URL for the openai summary backend, including /v1
    #[arg(
        long,
        value_name = "URL",
        env = "VOXTYPE_SUMMARY_OPENAI_URL",
        help_heading = "Meeting",
        hide_short_help = true
    )]
    pub summary_openai_url: Option<String>,

    /// Model id for the openai summary backend
    #[arg(
        long,
        value_name = "MODEL",
        env = "VOXTYPE_SUMMARY_OPENAI_MODEL",
        help_heading = "Meeting",
        hide_short_help = true
    )]
    pub summary_openai_model: Option<String>,

    /// File holding the API key for the openai summary backend
    #[arg(
        long,
        value_name = "FILE",
        env = "VOXTYPE_SUMMARY_OPENAI_API_KEY_FILE",
        help_heading = "Meeting",
        hide_short_help = true
    )]
    pub summary_openai_api_key_file: Option<String>,

    // -- History --
    /// Record dictations to history. Use --history=false to turn it off for
    /// this run.
    #[arg(
        long,
        value_name = "BOOL",
        num_args = 0..=1,
        default_missing_value = "true",
        require_equals = true,
        help_heading = "History",
        long_help = "Record each dictation, including failed and cancelled ones, to\n\
        ~/.local/share/voxtype/history/ ([history] enabled). --history=false\n\
        turns it off for this run. Browse it with `voxtype history`."
    )]
    pub history: Option<bool>,

    /// Pause history: nothing dictated is written until resumed
    #[arg(
        long,
        value_name = "BOOL",
        num_args = 0..=1,
        default_missing_value = "true",
        require_equals = true,
        help_heading = "History",
        hide_short_help = true
    )]
    pub history_paused: Option<bool>,

    /// Days of history to keep (0 keeps it forever; default 30)
    #[arg(
        long,
        value_name = "DAYS",
        help_heading = "History",
        hide_short_help = true
    )]
    pub history_retention_days: Option<u32>,

    /// Comma-separated apps never recorded to history
    #[arg(
        long,
        value_name = "APPS",
        help_heading = "History",
        hide_short_help = true,
        long_help = "Comma-separated apps whose dictations are never recorded, matched\n\
        against the focused window's class (case, spaces and dots ignored).\n\
        Replaces the built-in list: KeePassXC, Bitwarden, 1Password, Proton Pass.\n\
        Example: --history-exclude-apps \"KeePassXC,Signal\""
    )]
    pub history_exclude_apps: Option<String>,

    /// Record which app each dictation went to (default true)
    #[arg(
        long,
        value_name = "BOOL",
        num_args = 0..=1,
        default_missing_value = "true",
        require_equals = true,
        help_heading = "History",
        hide_short_help = true
    )]
    pub history_record_app: Option<bool>,

    /// Also record the focused window's title (default false)
    #[arg(
        long,
        value_name = "BOOL",
        num_args = 0..=1,
        default_missing_value = "true",
        require_equals = true,
        help_heading = "History",
        hide_short_help = true
    )]
    pub history_record_window_title: Option<bool>,

    // -- Local API --
    /// Serve the OpenAI-compatible speech-to-text API from the daemon. Use
    /// --api=false to turn it off for this run.
    #[arg(
        long,
        value_name = "BOOL",
        num_args = 0..=1,
        default_missing_value = "true",
        require_equals = true,
        help_heading = "Local API",
        long_help = "Serve an OpenAI-compatible speech-to-text API from the daemon\n\
        ([api] enabled): POST /v1/audio/transcriptions and GET /v1/models,\n\
        using the model the daemon already has loaded. Listens on\n\
        http://127.0.0.1:8573 unless --api-host/--api-port say otherwise.\n\
        Example: voxtype --api daemon\n\
        Then: curl http://127.0.0.1:8573/v1/audio/transcriptions -F file=@a.wav -F model=whisper-1"
    )]
    pub api: Option<bool>,

    /// Address the local API listens on (default 127.0.0.1)
    #[arg(
        long,
        value_name = "ADDR",
        help_heading = "Local API",
        hide_short_help = true,
        long_help = "IP address the local API listens on ([api] host). The default,\n\
        127.0.0.1, accepts connections from this machine only. Any other\n\
        address exposes an API with no authentication to the network.\n\
        Example: --api-host ::1"
    )]
    pub api_host: Option<String>,

    /// TCP port the local API listens on (default 8573)
    #[arg(
        long,
        value_name = "PORT",
        help_heading = "Local API",
        hide_short_help = true
    )]
    pub api_port: Option<u16>,

    /// Largest upload the local API accepts, in MB (default 25)
    #[arg(
        long,
        value_name = "MB",
        value_parser = clap::value_parser!(u32).range(1..=2048),
        help_heading = "Local API",
        hide_short_help = true
    )]
    pub api_max_upload_mb: Option<u32>,

    /// Longest audio the local API transcribes, in seconds (default 600)
    #[arg(
        long,
        value_name = "SECS",
        value_parser = clap::value_parser!(u32).range(1..=86_400),
        help_heading = "Local API",
        hide_short_help = true
    )]
    pub api_max_audio_secs: Option<u32>,

    /// Local API requests that may wait for a busy model (default 4)
    #[arg(
        long,
        value_name = "N",
        help_heading = "Local API",
        hide_short_help = true,
        long_help = "How many local API requests may wait while another API request is\n\
        transcribing ([api] max_queued_requests). Requests past this get\n\
        HTTP 429. 0 turns waiting off: a second request is refused at once."
    )]
    pub api_max_queued_requests: Option<u32>,

    /// File holding the bearer key local API clients must send
    #[arg(
        long,
        value_name = "FILE",
        help_heading = "Local API",
        hide_short_help = true,
        long_help = "File holding the bearer key local API clients must send ([api]\n\
        api_key_file). With a key set, every request except /healthz needs\n\
        `Authorization: Bearer <key>`. Without one the API needs no key. The\n\
        key can also come from VOXTYPE_LOCAL_API_KEY, the systemd credential\n\
        voxtype-local-api-key, or ~/.config/voxtype/keys/local-api.\n\
        Example: --api-key-file ~/.config/voxtype/keys/local-api"
    )]
    pub api_key_file: Option<String>,

    #[command(subcommand)]
    pub command: Option<Commands>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::*;
    use clap::Parser;

    // =========================================================================
    // Engine flag tests
    // =========================================================================

    /// build.rs compiles this file without the crate, so the flag lists its
    /// regions literally. Keep it in step with the config's list.
    #[test]
    fn soniox_region_flag_matches_config_regions() {
        use clap::CommandFactory;
        let cmd = Cli::command();
        let arg = cmd
            .get_arguments()
            .find(|a| a.get_id() == "soniox_region")
            .expect("--soniox-region");
        let values: Vec<String> = arg
            .get_possible_values()
            .iter()
            .map(|v| v.get_name().to_string())
            .collect();
        assert_eq!(values, crate::config::SONIOX_REGIONS);
        let cli = Cli::parse_from(["voxtype", "--soniox-region", "eu"]);
        assert_eq!(cli.soniox_region.as_deref(), Some("eu"));
        assert!(Cli::try_parse_from(["voxtype", "--soniox-region", "mars"]).is_err());
    }

    #[test]
    fn remote_audio_upload_flags_parse_and_validate() {
        let cli = Cli::parse_from([
            "voxtype",
            "--remote-audio-format",
            "opus",
            "--remote-opus-bitrate-kbps",
            "24",
        ]);
        assert_eq!(cli.remote_audio_format.as_deref(), Some("opus"));
        assert_eq!(cli.remote_opus_bitrate_kbps, Some(24));

        assert!(Cli::try_parse_from(["voxtype", "--remote-audio-format", "mp3"]).is_err());
        for value in ["6", "300"] {
            let cli = Cli::parse_from(["voxtype", "--remote-opus-bitrate-kbps", value]);
            assert_eq!(cli.remote_opus_bitrate_kbps, value.parse().ok());
        }
        for value in ["5", "301"] {
            assert!(Cli::try_parse_from(["voxtype", "--remote-opus-bitrate-kbps", value]).is_err());
        }
    }

    #[test]
    fn remote_keywords_flag_accepts_csv_and_repeatable_values() {
        let absent = Cli::parse_from(["voxtype"]);
        assert!(absent.remote_keywords.is_none());

        let csv = Cli::parse_from(["voxtype", "--remote-keywords", "Voxtype, PipeWire"]);
        assert_eq!(
            csv.remote_keywords,
            Some(vec!["Voxtype, PipeWire".to_string()])
        );

        let repeated = Cli::parse_from([
            "voxtype",
            "--remote-keywords",
            "Voxtype",
            "--remote-keywords",
            "PipeWire",
        ]);
        assert_eq!(
            repeated.remote_keywords,
            Some(vec!["Voxtype".to_string(), "PipeWire".to_string()])
        );
    }

    #[test]
    fn language_weights_flag_parses_and_rejects_invalid_weights() {
        let absent = Cli::parse_from(["voxtype"]);
        assert!(absent.language_weights.is_none());

        let csv = Cli::parse_from(["voxtype", "--language-weights", "en=1.0,pl=0.5"]);
        assert_eq!(
            csv.language_weights,
            Some(vec!["en=1.0,pl=0.5".to_string()])
        );

        let repeated = Cli::parse_from([
            "voxtype",
            "--language-weights",
            "en=1.0",
            "--language-weights",
            "pl=0.5",
        ]);
        assert_eq!(
            repeated.language_weights,
            Some(vec!["en=1.0".to_string(), "pl=0.5".to_string()])
        );

        for bad in [
            "pl=-0.5", "pl=NaN", "pl=inf", "pl=-inf", "pl", "=1.0", "pl=x",
        ] {
            assert!(
                Cli::try_parse_from(["voxtype", "--language-weights", bad]).is_err(),
                "expected CLI rejection for '{bad}'"
            );
        }
    }

    #[test]
    fn keep_failed_recordings_flags_parse_and_conflict() {
        let cli = Cli::parse_from(["voxtype"]);
        assert!(!cli.keep_failed_recordings && !cli.no_keep_failed_recordings);
        let cli = Cli::parse_from(["voxtype", "--no-keep-failed-recordings"]);
        assert!(cli.no_keep_failed_recordings);
        let cli = Cli::parse_from(["voxtype", "--keep-failed-recordings"]);
        assert!(cli.keep_failed_recordings);
        assert!(Cli::try_parse_from([
            "voxtype",
            "--keep-failed-recordings",
            "--no-keep-failed-recordings"
        ])
        .is_err());
    }

    #[test]
    fn warm_mic_and_pre_roll_flags_parse_and_validate_bounds() {
        let cli = Cli::parse_from(["voxtype"]);
        assert_eq!(cli.warm_mic_secs, None);
        assert_eq!(cli.pre_roll_ms, None);

        let cli = Cli::parse_from(["voxtype", "--warm-mic-secs", "30", "--pre-roll-ms", "400"]);
        assert_eq!(cli.warm_mic_secs, Some(30));
        assert_eq!(cli.pre_roll_ms, Some(400));

        assert!(Cli::try_parse_from(["voxtype", "--warm-mic-secs", "121"]).is_err());
        assert!(Cli::try_parse_from(["voxtype", "--pre-roll-ms", "2001"]).is_err());
    }

    #[test]
    fn keep_undelivered_text_flags_parse_and_conflict() {
        let cli = Cli::parse_from(["voxtype"]);
        assert!(!cli.keep_undelivered_text && !cli.no_keep_undelivered_text);
        let cli = Cli::parse_from(["voxtype", "--no-keep-undelivered-text"]);
        assert!(cli.no_keep_undelivered_text);
        let cli = Cli::parse_from(["voxtype", "--keep-undelivered-text"]);
        assert!(cli.keep_undelivered_text);
        assert!(Cli::try_parse_from([
            "voxtype",
            "--keep-undelivered-text",
            "--no-keep-undelivered-text"
        ])
        .is_err());
    }

    #[test]
    fn test_engine_flag_whisper() {
        let cli = Cli::parse_from(["voxtype", "--engine", "whisper"]);
        assert_eq!(cli.engine, Some("whisper".to_string()));
    }

    #[test]
    fn test_engine_flag_parakeet() {
        let cli = Cli::parse_from(["voxtype", "--engine", "parakeet"]);
        assert_eq!(cli.engine, Some("parakeet".to_string()));
    }

    #[test]
    fn profile_config_commands_parse() {
        use crate::cli::ConfigAction;
        let cli = Cli::parse_from([
            "voxtype",
            "config",
            "set",
            "profiles.cs.engine",
            "whisper",
            "--json",
        ]);
        match cli.command {
            Some(Commands::Config {
                action:
                    Some(ConfigAction::Set {
                        key,
                        value,
                        stdin,
                        json,
                    }),
            }) => {
                assert_eq!(
                    (key.as_str(), value.as_deref(), stdin, json),
                    ("profiles.cs.engine", Some("whisper"), false, true)
                );
            }
            _ => panic!("expected config set"),
        }
        let cli = Cli::parse_from(["voxtype", "config", "rename-profile", "cs", "czech"]);
        assert!(matches!(
            cli.command,
            Some(Commands::Config {
                action: Some(ConfigAction::RenameProfile { json: false, .. })
            })
        ));
        let cli = Cli::parse_from(["voxtype", "config", "unset", "profiles.cs", "--json"]);
        assert!(matches!(
            cli.command,
            Some(Commands::Config {
                action: Some(ConfigAction::Unset { json: true, .. })
            })
        ));
    }

    #[test]
    fn dictation_flags_parse() {
        let cli = Cli::parse_from([
            "voxtype",
            "--source",
            "cloud",
            "--local-engine",
            "parakeet",
            "--cloud-engine",
            "remote",
            "daemon",
        ]);
        assert_eq!(cli.source.as_deref(), Some("cloud"));
        assert_eq!(cli.local_engine.as_deref(), Some("parakeet"));
        assert_eq!(cli.cloud_engine.as_deref(), Some("remote"));
        assert!(Cli::try_parse_from(["voxtype", "--source", "sideways"]).is_err());
    }

    #[test]
    fn test_engine_flag_not_set() {
        let cli = Cli::parse_from(["voxtype"]);
        assert!(cli.engine.is_none());
    }

    #[test]
    fn test_engine_flag_with_daemon_command() {
        let cli = Cli::parse_from(["voxtype", "--engine", "parakeet", "daemon"]);
        assert_eq!(cli.engine, Some("parakeet".to_string()));
        assert!(matches!(cli.command, Some(Commands::Daemon)));
    }

    #[test]
    fn test_engine_flag_with_model_flag() {
        let cli = Cli::parse_from(["voxtype", "--engine", "whisper", "--model", "large-v3"]);
        assert_eq!(cli.engine, Some("whisper".to_string()));
        assert_eq!(cli.model, Some("large-v3".to_string()));
    }

    #[test]
    fn test_engine_flag_case_preserved() {
        // The CLI should preserve case as-is; main.rs handles case-insensitive matching
        let cli = Cli::parse_from(["voxtype", "--engine", "PARAKEET"]);
        assert_eq!(cli.engine, Some("PARAKEET".to_string()));
    }

    // =========================================================================
    // Driver flag tests
    // =========================================================================

    #[test]
    fn test_driver_flag() {
        let cli = Cli::parse_from(["voxtype", "--driver=ydotool,wtype"]);
        assert_eq!(cli.driver, Some("ydotool,wtype".to_string()));
    }

    #[test]
    fn test_driver_flag_single() {
        let cli = Cli::parse_from(["voxtype", "--driver=ydotool"]);
        assert_eq!(cli.driver, Some("ydotool".to_string()));
    }

    #[test]
    fn history_flags_parse() {
        let cli = Cli::parse_from([
            "voxtype",
            "--history",
            "--history-paused=false",
            "--history-retention-days",
            "0",
            "--history-exclude-apps",
            "KeePassXC,Signal",
            "--history-record-window-title",
        ]);
        assert_eq!(cli.history, Some(true));
        assert_eq!(cli.history_paused, Some(false));
        assert_eq!(cli.history_retention_days, Some(0));
        assert_eq!(
            cli.history_exclude_apps.as_deref(),
            Some("KeePassXC,Signal")
        );
        assert_eq!(cli.history_record_app, None);
        assert_eq!(cli.history_record_window_title, Some(true));

        let cli = Cli::parse_from(["voxtype", "--history=false"]);
        assert_eq!(cli.history, Some(false));
        let cli = Cli::parse_from(["voxtype"]);
        assert_eq!(cli.history, None);
    }

    #[test]
    fn api_flags_parse() {
        let cli = Cli::parse_from([
            "voxtype",
            "--api",
            "--api-host",
            "::1",
            "--api-port",
            "9100",
            "--api-max-upload-mb",
            "10",
            "--api-max-queued-requests",
            "0",
            "daemon",
        ]);
        assert_eq!(cli.api, Some(true));
        assert_eq!(cli.api_host.as_deref(), Some("::1"));
        assert_eq!(cli.api_port, Some(9100));
        assert_eq!(cli.api_max_upload_mb, Some(10));
        assert_eq!(cli.api_max_audio_secs, None);
        assert_eq!(cli.api_max_queued_requests, Some(0));
        assert_eq!(cli.api_key_file, None);

        let cli = Cli::parse_from(["voxtype", "--api=false"]);
        assert_eq!(cli.api, Some(false));
        assert!(Cli::try_parse_from(["voxtype", "--api-max-upload-mb", "0"]).is_err());
    }

    #[test]
    fn test_driver_flag_not_set() {
        let cli = Cli::parse_from(["voxtype"]);
        assert!(cli.driver.is_none());
    }

    // =========================================================================
    // Transcribe engine flag tests
    // =========================================================================

    #[test]
    fn test_transcribe_engine_flag() {
        let cli = Cli::parse_from(["voxtype", "transcribe", "test.wav", "--engine", "moonshine"]);
        match cli.command {
            Some(Commands::Transcribe { file, engine, .. }) => {
                assert_eq!(file, std::path::PathBuf::from("test.wav"));
                assert_eq!(engine, Some("moonshine".to_string()));
            }
            _ => panic!("Expected Transcribe command"),
        }
    }

    #[test]
    fn test_transcribe_engine_flag_not_set() {
        let cli = Cli::parse_from(["voxtype", "transcribe", "test.wav"]);
        match cli.command {
            Some(Commands::Transcribe { engine, .. }) => {
                assert!(engine.is_none());
            }
            _ => panic!("Expected Transcribe command"),
        }
    }

    #[test]
    fn test_transcribe_engine_whisper() {
        let cli = Cli::parse_from(["voxtype", "transcribe", "test.wav", "--engine", "whisper"]);
        match cli.command {
            Some(Commands::Transcribe { engine, .. }) => {
                assert_eq!(engine, Some("whisper".to_string()));
            }
            _ => panic!("Expected Transcribe command"),
        }
    }

    #[test]
    fn streaming_recovery_flags_parse() {
        let cli = Cli::parse_from([
            "voxtype",
            "--streaming-recovery=false",
            "--streaming-stop-timeout-secs",
            "10",
        ]);
        assert_eq!(cli.streaming_recovery, Some(false));
        assert_eq!(cli.streaming_stop_timeout_secs, Some(10));

        let cli = Cli::parse_from(["voxtype", "--streaming-recovery"]);
        assert_eq!(cli.streaming_recovery, Some(true));
        assert_eq!(cli.streaming_stop_timeout_secs, None);

        let cli = Cli::parse_from(["voxtype"]);
        assert_eq!(cli.streaming_recovery, None);
    }

    #[test]
    fn streaming_final_pass_flag_parses() {
        let cli = Cli::parse_from(["voxtype", "--streaming-final-pass"]);
        assert_eq!(cli.streaming_final_pass, Some(true));
        let cli = Cli::parse_from(["voxtype", "--streaming-final-pass=false"]);
        assert_eq!(cli.streaming_final_pass, Some(false));
        assert_eq!(Cli::parse_from(["voxtype"]).streaming_final_pass, None);
    }

    #[test]
    fn cohere_and_parakeet_streaming_flags_parse() {
        let cli = Cli::parse_from(["voxtype", "--cohere-streaming"]);
        assert_eq!(cli.cohere_streaming, Some(true));
        let cli = Cli::parse_from(["voxtype", "--cohere-streaming=false"]);
        assert_eq!(cli.cohere_streaming, Some(false));

        for mode in ["false", "true", "native", "window"] {
            let cli = Cli::parse_from(["voxtype", "--parakeet-streaming", mode]);
            assert_eq!(cli.parakeet_streaming.as_deref(), Some(mode));
        }
        assert!(Cli::try_parse_from(["voxtype", "--parakeet-streaming", "bogus"]).is_err());
    }

    #[test]
    fn streaming_commit_flag_offers_the_config_choices() {
        use clap::CommandFactory;
        let cmd = Cli::command();
        let arg = cmd
            .get_arguments()
            .find(|a| a.get_id() == "streaming_commit")
            .expect("--streaming-commit");
        let values: Vec<String> = arg
            .get_possible_values()
            .iter()
            .map(|v| v.get_name().to_string())
            .collect();
        assert_eq!(values, crate::config::STREAMING_COMMIT_CHOICES);

        let cli = Cli::parse_from(["voxtype", "--streaming-commit", "on_stop"]);
        assert_eq!(cli.streaming_commit.as_deref(), Some("on_stop"));
        let cli = Cli::parse_from(["voxtype", "--streaming-commit=live"]);
        assert_eq!(cli.streaming_commit.as_deref(), Some("live"));
        assert_eq!(Cli::parse_from(["voxtype"]).streaming_commit, None);
        assert!(Cli::try_parse_from(["voxtype", "--streaming-commit", "true"]).is_err());
    }

    #[test]
    fn streaming_stop_timeout_matches_config_range() {
        for value in ["1", "120"] {
            let cli = Cli::parse_from(["voxtype", "--streaming-stop-timeout-secs", value]);
            assert_eq!(cli.streaming_stop_timeout_secs, value.parse().ok());
        }
        for value in ["0", "121"] {
            assert!(
                Cli::try_parse_from(["voxtype", "--streaming-stop-timeout-secs", value]).is_err(),
                "--streaming-stop-timeout-secs {value} was accepted"
            );
        }
    }

    #[test]
    fn test_learn_default_is_selection() {
        let cli = Cli::parse_from(["voxtype", "learn"]);
        match cli.command {
            Some(Commands::Learn {
                from_selection,
                from_clipboard,
                from_stdin,
            }) => {
                assert!(!from_selection);
                assert!(!from_clipboard);
                assert!(!from_stdin);
            }
            _ => panic!("Expected Learn command"),
        }
    }

    #[test]
    fn eager_flags_parse_and_validate_range() {
        let cli = Cli::parse_from(["voxtype", "--eager-processing", "--eager-chunk-secs", "3.5"]);
        assert!(cli.eager_processing);
        assert_eq!(cli.eager_chunk_secs, Some(3.5));

        for bad in ["0", "0.5", "61", "abc"] {
            assert!(
                Cli::try_parse_from(["voxtype", "--eager-chunk-secs", bad]).is_err(),
                "--eager-chunk-secs {bad} should be rejected"
            );
        }
    }

    #[test]
    fn unload_after_idle_secs_flag_parses() {
        let cli = Cli::parse_from(["voxtype", "--unload-after-idle-secs", "900"]);
        assert_eq!(cli.unload_after_idle_secs, Some(900));
        let cli_zero = Cli::parse_from(["voxtype", "--unload-after-idle-secs", "0"]);
        assert_eq!(cli_zero.unload_after_idle_secs, Some(0));
        assert_eq!(Cli::parse_from(["voxtype"]).unload_after_idle_secs, None);
        assert!(Cli::try_parse_from(["voxtype", "--unload-after-idle-secs", "86401"]).is_err());
    }

    #[test]
    fn test_learn_from_stdin() {
        let cli = Cli::parse_from(["voxtype", "learn", "--from-stdin"]);
        match cli.command {
            Some(Commands::Learn { from_stdin, .. }) => assert!(from_stdin),
            _ => panic!("Expected Learn command"),
        }
    }
}
