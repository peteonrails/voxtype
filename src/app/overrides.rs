//! Apply top-level CLI flags onto a loaded `Config`. Every flag the user can
//! pass at the top level (e.g. `--clipboard`, `--model`, `--vad-threshold`)
//! that overrides a config field gets a stanza here.
//!
//! This is a Rule-3 hotspot per `docs/REFACTORING.md`: every new top-level
//! flag adds another `if let Some(...)` block. The stanzas are grouped into
//! one helper per config section, and enum-valued flags parse through the
//! enum's `FromStr` so their "Valid options" lists cannot drift. Don't
//! extract a derive-macro or builder yet; the axis of variation isn't stable.

use strum::VariantNames;
use voxtype::{config, setup, Cli};

/// Parse a comma-separated list of driver names into OutputDriver vec
fn parse_driver_order(s: &str) -> Result<Vec<config::OutputDriver>, String> {
    s.split(',')
        .map(|d| d.trim().parse::<config::OutputDriver>())
        .collect()
}

/// Apply a paired `--foo` / `--no-foo` flag set onto a boolean config field.
/// `enable` wins over `disable`; both unset leaves the field untouched.
///
/// Mirrors the `override_from_flags` helper that landed in the cli.rs split
/// (commit dece381) — same fact, expressed once.
fn apply_bool_override(target: &mut bool, enable: bool, disable: bool) {
    if enable {
        *target = true;
    } else if disable {
        *target = false;
    }
}

/// `--local-engine`, `--cloud-engine` and `--source`, before `--engine`,
/// which picks one engine outright and so wins over all three.
fn apply_dictation_flags(config: &mut config::Config, cli: &Cli) {
    use config::DictationSource;
    for (flag, value, source) in [
        ("--local-engine", &cli.local_engine, DictationSource::Local),
        ("--cloud-engine", &cli.cloud_engine, DictationSource::Cloud),
    ] {
        if let Some(name) = value {
            if let Err(why) = config.set_setup_engine(source, name) {
                eprintln!("Error: {flag}: {why}");
                std::process::exit(1);
            }
        }
    }
    if let Some(source) = cli.source.as_deref() {
        // clap's value_parser already limited it to local or cloud.
        if let Ok(source) = source.parse::<DictationSource>() {
            config.set_dictation_source(source);
        }
    }
    apply_bool_override(
        &mut config.dictation.local_fallback,
        cli.local_fallback,
        cli.no_local_fallback,
    );
    apply_bool_override(
        &mut config.dictation.fallback_on_empty,
        cli.fallback_on_empty,
        cli.no_fallback_on_empty,
    );
}

/// Point `config` at the engine and model a `transcribe --model` names.
/// Unknown or undownloaded names are an error with the fix, not a silent
/// fallback to whatever the config already uses.
fn apply_transcribe_model(config: &mut config::Config, model: &str) {
    use voxtype::model_catalog::{override_config, override_route, OverrideRoute};
    match override_route(config, model) {
        Ok(OverrideRoute::WhisperManager) => config.whisper.model = model.to_string(),
        Ok(OverrideRoute::Active) => {}
        Ok(OverrideRoute::Separate { engine, model }) => {
            *config = override_config(config, engine, &model);
        }
        Err(problem) => {
            eprintln!("Error: {problem}");
            std::process::exit(1);
        }
    }
}

/// Route `--language` to the active engine's own language setting (#860).
///
/// `VOXTYPE_LANGUAGE` was already applied when the config loaded, to the
/// engine chosen then. When `--engine` or `--model` picked another engine
/// and no `--language` was given, the variable is applied again so it
/// reaches the engine that will run, as config layering promises. The
/// engine-specific `--gguf-language` and `VOXTYPE_GGUF_LANGUAGE` stay more
/// specific than either for GGUF.
fn apply_language(
    config: &mut config::Config,
    cli: &Cli,
    engine_from_env: config::TranscriptionEngine,
) {
    let gguf_specific = config.engine == config::TranscriptionEngine::Gguf
        && (cli.gguf_language.is_some() || std::env::var_os("VOXTYPE_GGUF_LANGUAGE").is_some());
    if let Some(language) = &cli.language {
        if !(config.engine == config::TranscriptionEngine::Gguf && cli.gguf_language.is_some()) {
            config.apply_language_override(language, "--language");
        }
    } else if config.engine != engine_from_env && !gguf_specific {
        if let Ok(language) = std::env::var("VOXTYPE_LANGUAGE") {
            config.apply_language_override(&language, "VOXTYPE_LANGUAGE");
        }
    }
}

/// Apply every `cli.<flag>` onto `config` in place. Returns `top_level_model`
/// (a clone of `cli.model`) which is consumed downstream by
/// `send_record_command` so a subcommand-level `--model` can still defer to
/// the global flag when the subcommand didn't set its own.
///
/// The sections run in this order on purpose: the engine is settled before
/// the Whisper section routes `--language`, `--threads` and
/// `--on-demand-loading` to it.
pub(crate) fn apply_cli_overrides(config: &mut config::Config, cli: &Cli) -> Option<String> {
    let top_level_model = cli.model.clone();
    // The engine the config file and VOXTYPE_ENGINE chose, before --engine
    // or --model can change it. See `apply_language`.
    let engine_from_env = config.engine;
    apply_dictation_flags(config, cli);
    apply_general_overrides(config, cli);
    apply_output_mode_overrides(config, cli);
    apply_engine_overrides(config, cli);
    apply_hotkey_overrides(config, cli);
    apply_whisper_overrides(config, cli, engine_from_env);
    apply_cloud_provider_overrides(config, cli);
    apply_audio_overrides(config, cli);
    apply_output_overrides(config, cli);
    apply_llm_overrides(config, cli);
    apply_vad_overrides(config, cli);
    top_level_model
}

/// Tray, Omarchy settings plugin, streaming recovery, `[history]`, and `[api]`.
fn apply_general_overrides(config: &mut config::Config, cli: &Cli) {
    if let Some(enabled) = cli.tray {
        config.tray.enabled = enabled;
    }
    if let Some(enabled) = cli.omarchy_link_settings_plugin {
        config.omarchy.link_settings_plugin = enabled;
    }
    if let Some(enabled) = cli.streaming_recovery {
        config
            .streaming_recovery
            .get_or_insert_with(Default::default)
            .enabled = enabled;
    }
    if let Some(timeout_secs) = cli.streaming_stop_timeout_secs {
        config
            .streaming_recovery
            .get_or_insert_with(Default::default)
            .stop_timeout_secs = timeout_secs;
    }
    if let Some(commit) = cli
        .streaming_commit
        .as_deref()
        .and_then(config::StreamingCommit::parse)
    {
        config.output.streaming_commit = commit;
    }
    if let Some(path) = &cli.streaming_preview_file {
        config.output.streaming_preview_file = Some(path.clone());
    }
    if let Some(enabled) = cli.streaming_final_pass {
        config.output.streaming_final_pass = enabled;
    }
    if let Some(enabled) = cli.cohere_streaming {
        config.cohere.get_or_insert_with(Default::default).streaming = enabled;
    }
    if let Some(mode) = cli
        .parakeet_streaming
        .as_deref()
        .and_then(config::ParakeetStreamingMode::parse)
    {
        config
            .parakeet
            .get_or_insert_with(Default::default)
            .streaming = mode;
    }

    let history = config::HistoryOverrides {
        enabled: cli.history,
        paused: cli.history_paused,
        retention_days: cli.history_retention_days,
        exclude_apps: cli
            .history_exclude_apps
            .as_deref()
            .map(config::parse_history_app_list),
        record_app: cli.history_record_app,
        record_window_title: cli.history_record_window_title,
    };
    history.apply(&mut config.history);
    // The daemon re-reads [history] from disk when it changes; these still
    // win over the file afterwards.
    history.set_cli();

    config::ApiOverrides {
        enabled: cli.api,
        host: cli.api_host.clone(),
        port: cli.api_port,
        max_upload_mb: cli.api_max_upload_mb,
        max_audio_secs: cli.api_max_audio_secs,
        max_queued_requests: cli.api_max_queued_requests,
        api_key_file: cli.api_key_file.clone(),
    }
    .apply(&mut config.api);
}

/// `--clipboard`, `--paste` and the clipboard-restore flags.
fn apply_output_mode_overrides(config: &mut config::Config, cli: &Cli) {
    if cli.clipboard {
        config.output.mode = config::OutputMode::Clipboard;
    }
    if cli.paste {
        config.output.mode = config::OutputMode::Paste;
    }
    if cli.restore_clipboard {
        config.output.restore_clipboard = true;
    }
    if let Some(delay) = cli.restore_clipboard_delay_ms {
        config.output.restore_clipboard_delay_ms = delay;
    }
    if cli.hyprland_require_original_window {
        config.output.hyprland_require_original_window = true;
    }
}

/// `--whisper-mode`, `--model`, `--engine` and the `--gguf-*` flags.
fn apply_engine_overrides(config: &mut config::Config, cli: &Cli) {
    if let Some(ref precision) = cli.ctranslate2_compute_type {
        config.whisper.ctranslate2_compute_type = Some(precision.clone());
    }
    // Model admission must see the mode selected for this invocation.
    if let Some(ref mode) = cli.whisper_mode {
        match mode.parse::<config::WhisperMode>() {
            Ok(mode) => config.whisper.mode = Some(mode),
            Err(_) => {
                eprintln!(
                    "Error: Invalid whisper mode '{}'. Valid options: {}",
                    mode,
                    config::WhisperMode::VARIANTS.join(", ")
                );
                std::process::exit(1);
            }
        }
    }
    if let (
        Some(model),
        Some(
            voxtype::Commands::Transcribe { .. }
            | voxtype::Commands::Dictate {
                action: voxtype::DictateAction::Start(_) | voxtype::DictateAction::Toggle(_),
            },
        ),
    ) = (&cli.model, &cli.command)
    {
        // `transcribe` and `dictate start|toggle` run this one recording with
        // the named model, so the name picks its engine exactly as a
        // per-recording override does in the daemon, instead of only setting
        // [whisper] model and leaving a Parakeet/Cohere config unchanged.
        apply_transcribe_model(config, model);
    } else if let (
        true,
        Some(model),
        Some(voxtype::Commands::Record {
            action: voxtype::RecordAction::Start { .. } | voxtype::RecordAction::Toggle { .. },
        }),
    ) = (cli.oneshot, &cli.model, &cli.command)
    {
        apply_transcribe_model(config, model);
    } else if let Some(ref model) = cli.model {
        // Another engine's model selects that engine too. A Whisper name
        // only sets [whisper] model, as it always has, so scripts that pass
        // one alongside another engine keep working.
        let other_engine = voxtype::model_catalog::resolve_model(model)
            .filter(|r| r.engine != "whisper")
            .and_then(|r| {
                r.engine
                    .parse::<config::TranscriptionEngine>()
                    .ok()
                    .map(|engine| (engine, r.model))
            });
        if setup::model::is_valid_model(model) {
            config.whisper.model = model.clone();
        } else if let Some((engine, resolved)) = other_engine {
            config.set_model_for(engine, &resolved);
        } else if config.whisper.effective_mode() == config::WhisperMode::Ctranslate2 {
            // CTranslate2 uses explicitly provisioned directories, which are
            // deliberately absent from the whisper.cpp download catalog.
            config.whisper.model = model.clone();
        } else if matches!(cli.command, Some(voxtype::Commands::Record { .. })) {
            // `record` forwards the name to the daemon, which rejects an unknown
            // one with its own error; a "using default" warning would contradict it.
        } else {
            let default_model = &config.whisper.model;
            tracing::warn!(
                "Unknown model '{}', using default model '{}'",
                model,
                default_model
            );
            // Send desktop notification
            voxtype::notification::send_sync(
                "Voxtype: Invalid Model",
                &format!("Unknown model '{}', using '{}'", model, default_model),
            );
        }
    }
    if let Some(ref engine) = cli.engine {
        match engine.parse::<config::TranscriptionEngine>() {
            Ok(e) => config.select_engine(e),
            Err(_) => {
                eprintln!(
                    "Error: Invalid engine '{}'. Valid options: {}",
                    engine,
                    voxtype::cli::engine_names_csv()
                );
                std::process::exit(1);
            }
        }
    }
    if cli.gguf_model.is_some()
        || cli.gguf_architecture.is_some()
        || cli.gguf_language.is_some()
        || cli.gguf_backend.is_some()
        || cli.gguf_streaming
    {
        let gguf = config.gguf.get_or_insert_with(config::GgufConfig::default);
        if let Some(model) = &cli.gguf_model {
            gguf.model = model.clone();
        }
        if let Some(architecture) = &cli.gguf_architecture {
            gguf.architecture = architecture.clone();
        }
        if let Some(language) = &cli.gguf_language {
            gguf.language = language.clone();
        }
        if let Some(backend) = &cli.gguf_backend {
            gguf.gguf_backend = backend.clone();
        }
        if cli.gguf_streaming {
            gguf.streaming = true;
        }
        if let Err(message) = voxtype::model_selection::validate_gguf_choice(
            &gguf.model,
            &gguf.architecture,
            &gguf.language,
            gguf.streaming,
        ) {
            eprintln!("Error: {message}");
            std::process::exit(1);
        }
    }
}

/// Hotkey overrides.
fn apply_hotkey_overrides(config: &mut config::Config, cli: &Cli) {
    if let Some(ref hotkey) = cli.hotkey {
        config.hotkey.key = hotkey.clone();
    }
    if let Some(ref additional_hotkeys) = cli.additional_hotkey {
        config.hotkey.additional_keys = additional_hotkeys
            .iter()
            .map(|k| k.trim())
            .filter(|k| !k.is_empty())
            .map(str::to_string)
            .collect();
    }
    if cli.toggle {
        config.hotkey.mode = config::ActivationMode::Toggle;
    }
    if cli.no_hotkey {
        config.hotkey.enabled = false;
    }
    if let Some(ref cancel_key) = cli.cancel_key {
        config.hotkey.cancel_key = Some(cancel_key.clone());
    }
    if let Some(ref paste_last_key) = cli.paste_last_key {
        config.hotkey.paste_last_key = Some(paste_last_key.clone());
    }
    if let Some(ref model_modifier) = cli.model_modifier {
        config.hotkey.model_modifier = Some(model_modifier.clone());
    }
}

/// Whisper overrides, plus the typing delays and `--language`, which
/// `apply_language` routes to the active engine.
fn apply_whisper_overrides(
    config: &mut config::Config,
    cli: &Cli,
    engine_from_env: config::TranscriptionEngine,
) {
    if let Some(delay) = cli.pre_type_delay {
        config.output.pre_type_delay_ms = delay;
        config.output.pre_type_delay_ms_explicit = true;
    }
    if let Some(delay) = cli.wtype_delay {
        tracing::warn!("--wtype-delay is deprecated, use --pre-type-delay instead");
        config.output.pre_type_delay_ms = delay;
        config.output.pre_type_delay_ms_explicit = true;
    }
    if cli.no_whisper_context_optimization {
        config.whisper.context_window_optimization = false;
    }
    if let Some(ref prompt) = cli.initial_prompt {
        config.whisper.initial_prompt = Some(prompt.clone());
        config.whisper.clear_override_initial_prompt();
    }
    apply_language(config, cli, engine_from_env);
    if let Some(ref raw_weights) = cli.language_weights {
        let mut merged = std::collections::BTreeMap::new();
        for entry in raw_weights {
            match config::parse_language_weights(entry) {
                Ok(parsed) => merged.extend(parsed),
                Err(err) => {
                    eprintln!("Error: Invalid --language-weights: {err}");
                    std::process::exit(2);
                }
            }
        }
        config.whisper.language_weights = merged;
    }
    if cli.translate {
        config.whisper.translate = true;
        config.whisper.clear_override_translate();
    }
    if let Some(threads) = cli.threads {
        if config.engine == config::TranscriptionEngine::Gguf {
            config.gguf.get_or_insert_with(Default::default).threads = Some(threads);
        } else if config.engine == config::TranscriptionEngine::TinyAsr {
            config.tinyasr.get_or_insert_with(Default::default).threads = Some(threads);
        } else {
            config.whisper.threads = Some(threads);
        }
    }
    if cli.gpu_isolation {
        config.whisper.gpu_isolation = true;
    }
    if let Some(gpu_device) = cli.gpu_device {
        config.whisper.gpu_device = Some(gpu_device);
    }
    if cli.gpu_required {
        config.whisper.gpu_required = true;
    }
    if cli.flash_attention {
        config.whisper.flash_attention = true;
    }
    if cli.on_demand_loading {
        if config.engine == config::TranscriptionEngine::Gguf {
            config
                .gguf
                .get_or_insert_with(Default::default)
                .on_demand_loading = true;
        } else if config.engine == config::TranscriptionEngine::TinyAsr {
            config
                .tinyasr
                .get_or_insert_with(Default::default)
                .on_demand_loading = true;
        } else {
            config.whisper.on_demand_loading = true;
        }
    }
    if let Some(secs) = cli.unload_after_idle_secs {
        config.set_unload_after_idle_secs(secs);
    }
    if let Some(ref model) = cli.secondary_model {
        config.whisper.secondary_model = Some(model.clone());
    }
    if cli.eager_processing {
        config.eager_mut_seeded().enabled = true;
    }
    if let Some(chunk_secs) = cli.eager_chunk_secs {
        config.eager_mut_seeded().chunk_secs = chunk_secs;
    }
    if let Some(ref endpoint) = cli.remote_endpoint {
        config.whisper.remote_endpoint = Some(endpoint.clone());
    }
    if let Some(ref model) = cli.remote_model {
        config.whisper.remote_model = Some(model.clone());
    }
    if let Some(ref raw_keywords) = cli.remote_keywords {
        config.whisper.remote_keywords = raw_keywords
            .iter()
            .flat_map(|entry| config::parse_remote_keywords(entry))
            .collect();
    }
    if let Some(ref provider) = cli.remote_provider {
        config.whisper.remote_provider = Some(provider.clone());
    }
    if let Some(ref file) = cli.remote_api_key_file {
        config.whisper.remote_api_key_file = Some(file.clone());
    }
    if let Some(ref path) = cli.remote_path {
        config.whisper.remote_path = Some(path.clone());
    }
    if let Some(ref key) = cli.remote_api_key {
        config.whisper.remote_api_key = Some(key.clone());
    }
    if let Some(secs) = cli.remote_timeout_secs {
        config.whisper.remote_timeout_secs = Some(secs);
    }
    if let Some(send_auto) = cli.remote_send_auto_language {
        config.whisper.remote_send_auto_language = send_auto;
    }
    if cli.remote_fallback {
        config.whisper.remote_fallback = true;
    }
    if let Some(ref format) = cli.remote_audio_format {
        config.whisper.remote_audio_format = match format.to_lowercase().as_str() {
            "wav" => config::RemoteAudioFormat::Wav,
            "opus" => config::RemoteAudioFormat::Opus,
            _ => {
                eprintln!(
                    "Error: Invalid remote audio format '{}'. Valid options: wav, opus",
                    format
                );
                std::process::exit(1);
            }
        };
    }
    if let Some(kbps) = cli.remote_opus_bitrate_kbps {
        config.whisper.remote_opus_bitrate_kbps = kbps.clamp(6, 300);
    }
}

/// Cloud provider overrides (Soniox, Deepgram, xAI, AssemblyAI, ElevenLabs,
/// and Voxtype Cloud).
fn apply_cloud_provider_overrides(config: &mut config::Config, cli: &Cli) {
    if let Some(ref key) = cli.soniox_api_key {
        config
            .soniox
            .get_or_insert_with(config::SonioxConfig::default)
            .api_key = Some(key.clone());
    }
    if let Some(ref region) = cli.soniox_region {
        config
            .soniox
            .get_or_insert_with(config::SonioxConfig::default)
            .region = region.clone();
    }
    if let Some(ref path) = cli.deepgram_api_key_file {
        config
            .deepgram
            .get_or_insert_with(config::DeepgramConfig::default)
            .api_key_file = Some(path.clone());
    }
    if let Some(ref path) = cli.xai_api_key_file {
        config
            .xai
            .get_or_insert_with(config::XaiConfig::default)
            .api_key_file = Some(path.clone());
    }
    if let Some(ref endpoint) = cli.xai_endpoint {
        config
            .xai
            .get_or_insert_with(config::XaiConfig::default)
            .endpoint = Some(endpoint.clone());
    }
    if let Some(format) = cli.xai_format {
        config
            .xai
            .get_or_insert_with(config::XaiConfig::default)
            .format = format;
    }
    if let Some(secs) = cli.xai_timeout_secs {
        config
            .xai
            .get_or_insert_with(config::XaiConfig::default)
            .timeout_secs = Some(secs);
    }
    if let Some(ref path) = cli.assemblyai_api_key_file {
        config
            .assemblyai
            .get_or_insert_with(config::AssemblyAiConfig::default)
            .api_key_file = Some(path.clone());
    }
    if let Some(cleanup) = cli.assemblyai_cleanup {
        config
            .assemblyai
            .get_or_insert_with(config::AssemblyAiConfig::default)
            .cleanup = cleanup;
    }
    if let Some(ref endpoint) = cli.assemblyai_endpoint {
        config
            .assemblyai
            .get_or_insert_with(config::AssemblyAiConfig::default)
            .endpoint = endpoint.clone();
    }
    if let Some(secs) = cli.assemblyai_timeout_secs {
        config
            .assemblyai
            .get_or_insert_with(config::AssemblyAiConfig::default)
            .timeout_secs = secs;
    }
    if let Some(ref prompt) = cli.assemblyai_stt_prompt {
        config
            .assemblyai
            .get_or_insert_with(config::AssemblyAiConfig::default)
            .stt_prompt = Some(prompt.clone());
    }
    if let Some(ref instruction) = cli.assemblyai_llm_instruction {
        config
            .assemblyai
            .get_or_insert_with(config::AssemblyAiConfig::default)
            .llm_instruction = Some(instruction.clone());
    }
    if let Some(ref mode) = cli.assemblyai_rewrite_mode {
        config
            .assemblyai
            .get_or_insert_with(config::AssemblyAiConfig::default)
            .rewrite_mode = Some(mode.clone());
    }

    // ElevenLabs overrides. Any provider-specific CLI flag materializes the
    // optional section so source builds can be configured without TOML.
    if cli.elevenlabs_api_key_file.is_some()
        || cli.elevenlabs_region.is_some()
        || cli.elevenlabs_language.is_some()
        || cli.elevenlabs_secondary_languages.is_some()
        || cli.elevenlabs_mode.is_some()
        || cli.elevenlabs_model.is_some()
        || cli.elevenlabs_realtime_model.is_some()
        || cli.elevenlabs_commit_strategy.is_some()
        || cli.elevenlabs_no_verbatim
        || cli.elevenlabs_verbatim
        || cli.elevenlabs_vad_silence_threshold_secs.is_some()
    {
        let elevenlabs = config
            .elevenlabs
            .get_or_insert_with(config::ElevenLabsConfig::default);
        if let Some(ref path) = cli.elevenlabs_api_key_file {
            elevenlabs.api_key_file = Some(path.clone());
        }
        if let Some(ref region) = cli.elevenlabs_region {
            // Clap validates this closed set before overrides are applied.
            elevenlabs.region = region
                .parse::<config::ElevenLabsRegion>()
                .expect("validated ElevenLabs region");
        }
        if let Some(ref language) = cli.elevenlabs_language {
            elevenlabs.set_language_code(language);
        }
        if let Some(ref languages) = cli.elevenlabs_secondary_languages {
            elevenlabs.set_secondary_language_codes_csv(languages);
        }
        if let Some(ref mode) = cli.elevenlabs_mode {
            elevenlabs.mode = mode
                .parse::<config::ElevenLabsMode>()
                .expect("validated ElevenLabs mode");
        }
        if let Some(ref model) = cli.elevenlabs_model {
            elevenlabs.model = model.clone();
        }
        if let Some(ref model) = cli.elevenlabs_realtime_model {
            elevenlabs.realtime_model = model.clone();
        }
        if let Some(ref strategy) = cli.elevenlabs_commit_strategy {
            elevenlabs.commit_strategy = strategy
                .parse::<config::ElevenLabsCommitStrategy>()
                .expect("validated ElevenLabs commit strategy");
        }
        apply_bool_override(
            &mut elevenlabs.no_verbatim,
            cli.elevenlabs_no_verbatim,
            cli.elevenlabs_verbatim,
        );
        if let Some(value) = cli.elevenlabs_vad_silence_threshold_secs {
            elevenlabs
                .set_vad_silence_threshold_secs(value)
                .expect("validated ElevenLabs VAD silence threshold");
        }
    }

    if cli.voxtype_cloud_allow_custom_endpoint {
        config
            .voxtype_cloud
            .get_or_insert_with(config::VoxtypeCloudConfig::default)
            .allow_custom_endpoint = true;
    }
    if let Some(secs) = cli.voxtype_cloud_timeout_secs {
        config
            .voxtype_cloud
            .get_or_insert_with(config::VoxtypeCloudConfig::default)
            .timeout_secs = Some(secs);
    }
}

/// Audio overrides.
fn apply_audio_overrides(config: &mut config::Config, cli: &Cli) {
    if let Some(ref device) = cli.audio_device {
        config.audio.device = device.clone();
    }
    if let Some(max_dur) = cli.max_duration {
        config.audio.max_duration_secs = max_dur;
    }
    apply_bool_override(
        &mut config.audio.feedback.enabled,
        cli.audio_feedback,
        cli.no_audio_feedback,
    );
    apply_bool_override(
        &mut config.audio.keep_failed_recordings,
        cli.keep_failed_recordings,
        cli.no_keep_failed_recordings,
    );
    if cli.pause_media {
        config.audio.pause_media = true;
    }
    if cli.duck_media {
        config.audio.duck_media = true;
    }
    if let Some(volume) = cli.duck_media_volume {
        config.audio.duck_media_volume_percent = volume.min(150);
    }
    if let Some(fade_ms) = cli.duck_media_fade_ms {
        config.audio.duck_media_fade_ms = fade_ms;
    }
    apply_bool_override(
        &mut config.audio.dead_input.enabled,
        cli.dead_input_check,
        cli.no_dead_input_check,
    );
    if let Some(window_ms) = cli.dead_input_window {
        config.audio.dead_input.window_ms = window_ms;
    }
    if let Some(threshold) = cli.dead_input_threshold {
        config.audio.dead_input.threshold_dbfs = threshold;
    }
    apply_bool_override(
        &mut config.audio.wait_for_device,
        cli.wait_for_device,
        cli.no_wait_for_device,
    );
    if let Some(secs) = cli.warm_mic_secs {
        config.audio.warm_mic_secs = secs.min(config::MAX_WARM_MIC_SECS);
    }
    if let Some(ms) = cli.pre_roll_ms {
        config.audio.pre_roll_ms = ms.min(config::MAX_PRE_ROLL_MS);
    }
}

/// Output overrides, including the `[text]` processing flags.
fn apply_output_overrides(config: &mut config::Config, cli: &Cli) {
    if let Some(ref append_text) = cli.append_text {
        config.output.append_text = Some(append_text.clone());
    }
    if cli.wtype_shift_prefix {
        config.output.wtype_shift_prefix = true;
    }
    if let Some(ref driver_str) = cli.driver {
        match parse_driver_order(driver_str) {
            Ok(drivers) => {
                config.output.driver_order = Some(drivers);
            }
            Err(e) => {
                eprintln!("Error: {}", e);
                std::process::exit(1);
            }
        }
    }
    apply_bool_override(
        &mut config.output.auto_submit,
        cli.auto_submit,
        cli.no_auto_submit,
    );
    apply_bool_override(
        &mut config.output.shift_enter_newlines,
        cli.shift_enter_newlines,
        cli.no_shift_enter_newlines,
    );
    apply_bool_override(
        &mut config.text.smart_auto_submit,
        cli.smart_auto_submit,
        cli.no_smart_auto_submit,
    );
    if let Some(delay) = cli.type_delay {
        config.output.type_delay_ms = delay;
    }
    apply_bool_override(
        &mut config.output.fallback_to_clipboard,
        cli.fallback_to_clipboard,
        cli.no_fallback_to_clipboard,
    );
    apply_bool_override(
        &mut config.output.keep_undelivered_text,
        cli.keep_undelivered_text,
        cli.no_keep_undelivered_text,
    );
    apply_bool_override(
        &mut config.text.lard_disfluency,
        cli.lard_disfluency,
        cli.no_lard_disfluency,
    );
    if let Some(path) = &cli.lard_model_path {
        config.text.lard_model_path = Some(path.clone());
    }
    if let Some(language) = &cli.text_language {
        if let Err(message) = config.text.set_language(language) {
            eprintln!("Error: --text-language: {message}");
            std::process::exit(1);
        }
    }
    apply_bool_override(
        &mut config.text.punctuation_casing,
        cli.punctuation_casing,
        cli.no_punctuation_casing,
    );
    apply_bool_override(
        &mut config.text.spoken_punctuation,
        cli.spoken_punctuation,
        cli.no_spoken_punctuation,
    );
    apply_bool_override(
        &mut config.text.collapse_restarts,
        cli.collapse_restarts,
        cli.no_collapse_restarts,
    );
    apply_bool_override(
        &mut config.text.repair_sentence_breaks,
        cli.repair_sentence_breaks,
        cli.no_repair_sentence_breaks,
    );
    apply_bool_override(
        &mut config.text.format_numbers,
        cli.format_numbers,
        cli.no_format_numbers,
    );
    apply_bool_override(
        &mut config.text.filter_filler_words,
        cli.filter_fillers,
        cli.no_filter_fillers,
    );
    apply_bool_override(
        &mut config.text.strip_model_punctuation,
        cli.strip_model_punctuation,
        cli.no_strip_model_punctuation,
    );
    if let Some(ref keys) = cli.paste_keys {
        config.output.paste_keys = Some(keys.clone());
    }
    if let Some(ref keys) = cli.paste_keys_terminal {
        config.output.paste_keys_terminal = Some(keys.clone());
    }
    if let Some(ref layout) = cli.dotool_xkb_layout {
        config.output.dotool_xkb_layout = Some(layout.clone());
    }
    if let Some(ref variant) = cli.dotool_xkb_variant {
        config.output.dotool_xkb_variant = Some(variant.clone());
    }
    if let Some(ref layout) = cli.uinput_xkb_layout {
        config.output.uinput_xkb_layout = Some(layout.clone());
    }
    if let Some(ref variant) = cli.uinput_xkb_variant {
        config.output.uinput_xkb_variant = Some(variant.clone());
    }
    if let Some(ref command) = cli.uinput_ready_command {
        config.output.uinput_ready_command = Some(command.clone());
    }

    if let Some(ref layout) = cli.eitype_xkb_layout {
        config.output.eitype_xkb_layout = Some(layout.clone());
    }
    if let Some(ref variant) = cli.eitype_xkb_variant {
        config.output.eitype_xkb_variant = Some(variant.clone());
    }
    if let Some(ref path) = cli.file_path {
        config.output.file_path = Some(path.clone());
    }
    if let Some(ref mode) = cli.file_mode {
        match mode.parse::<config::FileMode>() {
            Ok(mode) => config.output.file_mode = mode,
            Err(_) => {
                eprintln!(
                    "Error: Invalid file mode '{}'. Valid options: {}",
                    mode,
                    config::FileMode::VARIANTS.join(", ")
                );
                std::process::exit(1);
            }
        }
    }
    if let Some(ref cmd) = cli.pre_output_command {
        config.output.pre_output_command = Some(cmd.clone());
    }
    if let Some(ref cmd) = cli.post_output_command {
        config.output.post_output_command = Some(cmd.clone());
    }
    if let Some(ref cmd) = cli.pre_recording_command {
        config.output.pre_recording_command = Some(cmd.clone());
    }
    apply_bool_override(
        &mut config.output.wait_for_modifier_release,
        cli.wait_for_modifier_release,
        cli.no_wait_for_modifier_release,
    );
    if let Some(ms) = cli.modifier_release_timeout_ms {
        config.output.modifier_release_timeout_ms = ms;
    }
    if let Some(ms) = cli.wl_ime_type_timeout_ms {
        config.output.wl_ime_type_timeout_ms = ms;
    }
}

/// VAD overrides.
fn apply_vad_overrides(config: &mut config::Config, cli: &Cli) {
    if cli.vad {
        config.vad.enabled = true;
    }
    if let Some(threshold) = cli.vad_threshold {
        config.vad.threshold = threshold.clamp(0.0, 1.0);
    }
    if let Some(ref backend) = cli.vad_backend {
        config.vad.backend = match backend.parse::<config::VadBackend>() {
            Ok(backend) => backend,
            Err(_) => {
                eprintln!(
                    "Unknown VAD backend '{}'. Valid options: {}",
                    backend,
                    config::VadBackend::VARIANTS.join(", ")
                );
                std::process::exit(1);
            }
        };
    }
    if let Some(min_speech) = cli.vad_min_speech_ms {
        config.vad.min_speech_duration_ms = min_speech;
    }
    if cli.vad_streaming_check {
        config.vad.streaming_check = true;
    }
}

/// `--post-process-*` and `--summary-*` (and their VOXTYPE_ variables).
fn apply_llm_overrides(config: &mut config::Config, cli: &Cli) {
    apply_bool_override(
        &mut config.output.post_process_enabled,
        cli.post_process,
        cli.no_post_process,
    );
    let any_post_process = cli.post_process_backend.is_some()
        || cli.post_process_model.is_some()
        || cli.post_process_url.is_some()
        || cli.post_process_api_key_file.is_some()
        || cli.post_process_prompt.is_some()
        || cli.post_process_reasoning_effort.is_some();
    if any_post_process {
        let pp = config
            .output
            .post_process
            .get_or_insert_with(Default::default);
        if let Some(backend) = &cli.post_process_backend {
            pp.backend = backend.clone();
        }
        if let Some(model) = &cli.post_process_model {
            pp.model = Some(model.clone());
        }
        if let Some(url) = &cli.post_process_url {
            pp.url = Some(url.clone());
        }
        if let Some(file) = &cli.post_process_api_key_file {
            pp.api_key_file = Some(file.clone());
        }
        if let Some(prompt) = &cli.post_process_prompt {
            pp.prompt = Some(prompt.clone());
        }
        if let Some(effort) = &cli.post_process_reasoning_effort {
            pp.reasoning_effort = Some(effort.clone());
        }
    }
    let summary = &mut config.meeting.summary;
    if let Some(backend) = &cli.summary_backend {
        summary.backend = backend.clone();
    }
    if let Some(model) = &cli.summary_omarchy_model {
        summary.omarchy_model = Some(model.clone());
    }
    if let Some(url) = &cli.summary_openai_url {
        summary.openai_url = Some(url.clone());
    }
    if let Some(model) = &cli.summary_openai_model {
        summary.openai_model = Some(model.clone());
    }
    if let Some(file) = &cli.summary_openai_api_key_file {
        summary.openai_api_key_file = Some(file.clone());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;

    #[test]
    fn remote_flags_override_the_whisper_config() {
        let cli = Cli::parse_from([
            "voxtype",
            "--remote-path",
            "/inference",
            "--remote-timeout-secs",
            "90",
            "--remote-send-auto-language",
            "--remote-fallback",
        ]);
        let mut config = config::Config::default();
        apply_cli_overrides(&mut config, &cli);
        assert_eq!(config.whisper.remote_path.as_deref(), Some("/inference"));
        assert_eq!(config.whisper.remote_timeout_secs, Some(90));
        assert!(config.whisper.remote_send_auto_language);
        assert!(config.whisper.remote_fallback);
    }

    #[test]
    fn absent_remote_flags_leave_the_config_alone() {
        let cli = Cli::parse_from(["voxtype"]);
        let mut config = config::Config::default();
        config.whisper.remote_timeout_secs = Some(45);
        config.whisper.remote_send_auto_language = true;
        apply_cli_overrides(&mut config, &cli);
        assert_eq!(config.whisper.remote_timeout_secs, Some(45));
        assert!(config.whisper.remote_send_auto_language);
        assert_eq!(config.whisper.remote_path, None);
        assert!(!config.whisper.remote_fallback);
    }

    use std::ffi::OsString;
    use std::sync::Mutex;

    static ENV_MUTEX: Mutex<()> = Mutex::new(());
    const ELEVENLABS_ENV_VARS: [&str; 10] = [
        "VOXTYPE_ELEVENLABS_API_KEY_FILE",
        "VOXTYPE_ELEVENLABS_REGION",
        "VOXTYPE_ELEVENLABS_LANGUAGE",
        "VOXTYPE_ELEVENLABS_SECONDARY_LANGUAGES",
        "VOXTYPE_ELEVENLABS_MODE",
        "VOXTYPE_ELEVENLABS_MODEL",
        "VOXTYPE_ELEVENLABS_REALTIME_MODEL",
        "VOXTYPE_ELEVENLABS_COMMIT_STRATEGY",
        "VOXTYPE_ELEVENLABS_NO_VERBATIM",
        "VOXTYPE_ELEVENLABS_VAD_SILENCE_THRESHOLD_SECS",
    ];

    struct EnvRestore(Vec<(&'static str, Option<OsString>)>);

    impl EnvRestore {
        fn set(values: &[(&'static str, Option<&str>)]) -> Self {
            let originals = ELEVENLABS_ENV_VARS
                .iter()
                .map(|name| (*name, std::env::var_os(name)))
                .collect();

            for name in ELEVENLABS_ENV_VARS {
                std::env::remove_var(name);
            }
            for (name, value) in values {
                if let Some(value) = value {
                    std::env::set_var(name, value);
                }
            }

            Self(originals)
        }
    }

    impl Drop for EnvRestore {
        fn drop(&mut self) {
            for (name, value) in self.0.drain(..) {
                match value {
                    Some(value) => std::env::set_var(name, value),
                    None => std::env::remove_var(name),
                }
            }
        }
    }

    fn load_without_config_file() -> config::Config {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("missing.toml");
        config::load_config(Some(&missing)).unwrap()
    }

    #[test]
    fn elevenlabs_environment_materializes_and_layers_all_values() {
        let _lock = ENV_MUTEX
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        let _env = EnvRestore::set(&[
            (
                "VOXTYPE_ELEVENLABS_API_KEY_FILE",
                Some("/env/elevenlabs.key"),
            ),
            ("VOXTYPE_ELEVENLABS_REGION", Some("eu")),
            ("VOXTYPE_ELEVENLABS_LANGUAGE", Some("  en  ")),
            ("VOXTYPE_ELEVENLABS_MODE", Some("partials")),
            ("VOXTYPE_ELEVENLABS_MODEL", Some("scribe_env")),
            ("VOXTYPE_ELEVENLABS_REALTIME_MODEL", Some("scribe_env_live")),
            ("VOXTYPE_ELEVENLABS_COMMIT_STRATEGY", Some("manual")),
            ("VOXTYPE_ELEVENLABS_NO_VERBATIM", Some("true")),
            ("VOXTYPE_ELEVENLABS_VAD_SILENCE_THRESHOLD_SECS", Some("0.8")),
        ]);

        let config = load_without_config_file();
        let elevenlabs = config.elevenlabs.expect("environment creates section");
        assert_eq!(
            (
                elevenlabs.api_key_file.as_deref(),
                elevenlabs.region,
                elevenlabs.language_code.as_deref(),
                elevenlabs.mode,
                elevenlabs.model.as_str(),
                elevenlabs.realtime_model.as_str(),
                elevenlabs.commit_strategy,
                elevenlabs.no_verbatim,
                elevenlabs.vad_silence_threshold_secs,
            ),
            (
                Some("/env/elevenlabs.key"),
                config::ElevenLabsRegion::Eu,
                Some("en"),
                config::ElevenLabsMode::Partials,
                "scribe_env",
                "scribe_env_live",
                config::ElevenLabsCommitStrategy::Manual,
                true,
                0.8,
            )
        );
    }

    #[test]
    fn elevenlabs_mode_flag_materializes_absent_section() {
        let _lock = ENV_MUTEX
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        let _env = EnvRestore::set(&[]);
        let mut config = load_without_config_file();
        assert!(config.elevenlabs.is_none());

        let cli = Cli::try_parse_from([
            "voxtype",
            "--elevenlabs-region",
            "us",
            "--elevenlabs-mode",
            "batch",
        ])
        .unwrap();
        apply_cli_overrides(&mut config, &cli);

        let elevenlabs = config.elevenlabs.expect("CLI creates section");
        assert_eq!(
            (elevenlabs.region, elevenlabs.mode),
            (config::ElevenLabsRegion::Us, config::ElevenLabsMode::Batch,)
        );
    }

    #[test]
    fn elevenlabs_cleanup_flags_materialize_absent_section() {
        let _lock = ENV_MUTEX
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        let _env = EnvRestore::set(&[]);
        let mut config = load_without_config_file();
        assert!(config.elevenlabs.is_none());

        let cli = Cli::try_parse_from([
            "voxtype",
            "--elevenlabs-commit-strategy",
            "manual",
            "--elevenlabs-no-verbatim",
        ])
        .unwrap();
        apply_cli_overrides(&mut config, &cli);

        let elevenlabs = config.elevenlabs.expect("CLI creates section");
        assert_eq!(
            (elevenlabs.commit_strategy, elevenlabs.no_verbatim),
            (config::ElevenLabsCommitStrategy::Manual, true)
        );
    }

    #[test]
    fn elevenlabs_cli_overrides_environment_values() {
        let _lock = ENV_MUTEX
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        let _env = EnvRestore::set(&[
            (
                "VOXTYPE_ELEVENLABS_API_KEY_FILE",
                Some("/env/elevenlabs.key"),
            ),
            ("VOXTYPE_ELEVENLABS_REGION", Some("eu")),
            ("VOXTYPE_ELEVENLABS_LANGUAGE", Some("fr")),
            ("VOXTYPE_ELEVENLABS_MODE", Some("batch")),
            ("VOXTYPE_ELEVENLABS_MODEL", Some("scribe_env")),
            ("VOXTYPE_ELEVENLABS_REALTIME_MODEL", Some("scribe_env_live")),
            ("VOXTYPE_ELEVENLABS_COMMIT_STRATEGY", Some("vad")),
            ("VOXTYPE_ELEVENLABS_NO_VERBATIM", Some("false")),
            ("VOXTYPE_ELEVENLABS_VAD_SILENCE_THRESHOLD_SECS", Some("1.2")),
        ]);

        let mut config = load_without_config_file();
        let cli = Cli::try_parse_from([
            "voxtype",
            "--engine",
            "elevenlabs",
            "--elevenlabs-api-key-file",
            "/cli/elevenlabs.key",
            "--elevenlabs-region",
            "singapore",
            "--elevenlabs-language",
            "  de  ",
            "--elevenlabs-mode",
            "realtime",
            "--elevenlabs-model",
            "scribe_cli",
            "--elevenlabs-realtime-model",
            "scribe_cli_live",
            "--elevenlabs-commit-strategy",
            "manual",
            "--elevenlabs-no-verbatim",
            "--elevenlabs-vad-silence-threshold-secs",
            "0.6",
        ])
        .unwrap();

        apply_cli_overrides(&mut config, &cli);

        let engine = config.engine;
        let elevenlabs = config.elevenlabs.expect("CLI keeps section materialized");
        assert_eq!(
            (
                engine,
                elevenlabs.api_key_file.as_deref(),
                elevenlabs.region,
                elevenlabs.language_code.as_deref(),
                elevenlabs.mode,
                elevenlabs.model.as_str(),
                elevenlabs.realtime_model.as_str(),
                elevenlabs.commit_strategy,
                elevenlabs.no_verbatim,
                elevenlabs.vad_silence_threshold_secs,
            ),
            (
                config::TranscriptionEngine::ElevenLabs,
                Some("/cli/elevenlabs.key"),
                config::ElevenLabsRegion::Singapore,
                Some("de"),
                config::ElevenLabsMode::Realtime,
                "scribe_cli",
                "scribe_cli_live",
                config::ElevenLabsCommitStrategy::Manual,
                true,
                0.6,
            )
        );
    }

    #[test]
    fn elevenlabs_verbatim_flag_overrides_true_configuration() {
        let _lock = ENV_MUTEX
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        let _env = EnvRestore::set(&[]);
        let mut config = load_without_config_file();
        config.elevenlabs = Some(config::ElevenLabsConfig {
            no_verbatim: true,
            ..config::ElevenLabsConfig::default()
        });
        let cli = Cli::try_parse_from(["voxtype", "--elevenlabs-verbatim"]).unwrap();

        apply_cli_overrides(&mut config, &cli);

        assert!(!config.elevenlabs.unwrap().no_verbatim);
    }

    #[test]
    fn elevenlabs_cli_rejects_conflicting_cleanup_flags_and_invalid_values() {
        assert!(Cli::try_parse_from([
            "voxtype",
            "--elevenlabs-no-verbatim",
            "--elevenlabs-verbatim",
        ])
        .is_err());
        assert!(
            Cli::try_parse_from(["voxtype", "--elevenlabs-commit-strategy", "automatic",]).is_err()
        );
        assert!(Cli::try_parse_from(["voxtype", "--elevenlabs-mode", "continuous",]).is_err());
        for invalid in ["0", "-0.1", "NaN", "inf"] {
            assert!(Cli::try_parse_from([
                "voxtype",
                "--elevenlabs-vad-silence-threshold-secs",
                invalid,
            ])
            .is_err());
        }
    }

    #[test]
    fn invalid_environment_commit_strategy_retains_default_and_materializes_section() {
        let _lock = ENV_MUTEX
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        let _env = EnvRestore::set(&[("VOXTYPE_ELEVENLABS_COMMIT_STRATEGY", Some("automatic"))]);

        let elevenlabs = load_without_config_file()
            .elevenlabs
            .expect("provider environment materializes section");
        assert_eq!(
            elevenlabs.commit_strategy,
            config::ElevenLabsCommitStrategy::Vad
        );
    }
}

#[cfg(test)]
mod dictation_flag_tests {
    use super::*;
    use clap::Parser;

    fn resolved(toml: &str) -> config::Config {
        let mut config: config::Config = toml::from_str(toml).unwrap();
        config.resolve_dictation();
        config
    }

    #[test]
    fn source_flag_flips_and_engine_flag_wins() {
        let base = "engine = \"parakeet\"\n[dictation]\ncloud_engine = \"soniox\"\n";
        let mut config = resolved(base);
        apply_cli_overrides(
            &mut config,
            &Cli::parse_from(["voxtype", "--source", "cloud"]),
        );
        assert_eq!(config.engine, config::TranscriptionEngine::Soniox);

        // --engine names one engine outright, over --source.
        let mut config = resolved(base);
        apply_cli_overrides(
            &mut config,
            &Cli::parse_from(["voxtype", "--source", "cloud", "--engine", "whisper"]),
        );
        assert_eq!(config.engine, config::TranscriptionEngine::Whisper);
        assert_eq!(config.dictation_source(), config::DictationSource::Local);

        let mut config = resolved(base);
        apply_cli_overrides(
            &mut config,
            &Cli::parse_from(["voxtype", "--local-engine", "whisper"]),
        );
        assert_eq!(config.engine, config::TranscriptionEngine::Whisper);
    }

    #[test]
    fn remote_send_auto_language_false_overrides_config() {
        let cli = Cli::parse_from(["voxtype", "--remote-send-auto-language=false"]);
        let mut config = config::Config::default();
        config.whisper.remote_send_auto_language = true;
        apply_cli_overrides(&mut config, &cli);
        assert!(!config.whisper.remote_send_auto_language);
    }

    #[test]
    fn remote_upload_flags_override_the_whisper_config() {
        let cli = Cli::parse_from([
            "voxtype",
            "--remote-audio-format",
            "opus",
            "--remote-opus-bitrate-kbps",
            "24",
        ]);
        let mut config = config::Config::default();
        apply_cli_overrides(&mut config, &cli);
        assert_eq!(
            config.whisper.remote_audio_format,
            config::RemoteAudioFormat::Opus
        );
        assert_eq!(config.whisper.remote_opus_bitrate_kbps, 24);
    }

    #[test]
    fn absent_remote_upload_flags_leave_the_config_alone() {
        let cli = Cli::parse_from(["voxtype"]);
        let mut config = config::Config::default();
        config.whisper.remote_audio_format = config::RemoteAudioFormat::Opus;
        config.whisper.remote_opus_bitrate_kbps = 48;
        apply_cli_overrides(&mut config, &cli);
        assert_eq!(
            config.whisper.remote_audio_format,
            config::RemoteAudioFormat::Opus
        );
        assert_eq!(config.whisper.remote_opus_bitrate_kbps, 48);
    }

    #[test]
    fn remote_keywords_flag_overrides_config_with_csv_repeatable_and_empty() {
        let mut config = config::Config::default();
        config.whisper.remote_keywords = vec!["Old".into()];

        // Absent flag preserves existing config.
        let cli = Cli::parse_from(["voxtype"]);
        apply_cli_overrides(&mut config, &cli);
        assert_eq!(config.whisper.remote_keywords, vec!["Old"]);

        // Comma-separated and repeated flags merge and trim.
        let cli = Cli::parse_from([
            "voxtype",
            "--remote-keywords",
            " Voxtype , , PipeWire ",
            "--remote-keywords",
            "Hyprland",
        ]);
        apply_cli_overrides(&mut config, &cli);
        assert_eq!(
            config.whisper.remote_keywords,
            vec!["Voxtype", "PipeWire", "Hyprland"]
        );

        // Explicit empty flag clears configured keywords.
        let cli = Cli::parse_from(["voxtype", "--remote-keywords", ""]);
        apply_cli_overrides(&mut config, &cli);
        assert!(config.whisper.remote_keywords.is_empty());
    }

    #[test]
    fn language_weights_flag_overrides_config_with_csv_repeatable_and_empty() {
        let mut config = config::Config::default();
        config.whisper.language_weights.insert("fr".into(), 0.25);

        // Absent flag preserves existing config.
        let cli = Cli::parse_from(["voxtype"]);
        apply_cli_overrides(&mut config, &cli);
        assert_eq!(config.whisper.language_weights.get("fr"), Some(&0.25));

        // Comma-separated and repeated flags merge and normalize keys.
        let cli = Cli::parse_from([
            "voxtype",
            "--language-weights",
            "EN=1.0,pl=0.5",
            "--language-weights",
            "de=0.0",
        ]);
        apply_cli_overrides(&mut config, &cli);
        assert_eq!(
            config.whisper.language_weights,
            std::collections::BTreeMap::from([
                ("de".to_string(), 0.0),
                ("en".to_string(), 1.0),
                ("pl".to_string(), 0.5),
            ])
        );

        // Explicit empty flag clears configured weights.
        let cli = Cli::parse_from(["voxtype", "--language-weights", ""]);
        apply_cli_overrides(&mut config, &cli);
        assert!(config.whisper.language_weights.is_empty());
    }

    #[test]
    fn hotkey_flag_overrides_only_primary_key_preserving_additional_keys() {
        let mut config = config::Config::default();
        config.hotkey.key = "INSERT".to_string();
        config.hotkey.additional_keys = vec!["RIGHTALT".to_string()];

        let cli = Cli::parse_from(["voxtype", "--hotkey", "F13"]);
        apply_cli_overrides(&mut config, &cli);

        assert_eq!(config.hotkey.key, "F13");
        assert_eq!(config.hotkey.additional_keys, vec!["RIGHTALT"]);
        assert_eq!(config.hotkey.all_keys(), vec!["F13", "RIGHTALT"]);
    }

    #[test]
    fn additional_hotkey_flag_accepts_repeatable_comma_separated_and_empty() {
        let mut config = config::Config::default();
        config.hotkey.key = "INSERT".to_string();
        config.hotkey.additional_keys = vec!["PAUSE".to_string()];

        // Absent flag leaves existing additional_keys intact
        let cli = Cli::parse_from(["voxtype"]);
        apply_cli_overrides(&mut config, &cli);
        assert_eq!(config.hotkey.additional_keys, vec!["PAUSE"]);

        // Repeatable flags
        let cli = Cli::parse_from([
            "voxtype",
            "--additional-hotkey",
            "RIGHTALT",
            "--additional-hotkey",
            "F13",
        ]);
        apply_cli_overrides(&mut config, &cli);
        assert_eq!(config.hotkey.key, "INSERT");
        assert_eq!(config.hotkey.additional_keys, vec!["RIGHTALT", "F13"]);

        // Comma-separated values
        let cli = Cli::parse_from(["voxtype", "--additional-hotkey", " RIGHTALT , F14 "]);
        apply_cli_overrides(&mut config, &cli);
        assert_eq!(config.hotkey.additional_keys, vec!["RIGHTALT", "F14"]);

        // Empty string clears additional_keys
        let cli = Cli::parse_from(["voxtype", "--additional-hotkey", ""]);
        apply_cli_overrides(&mut config, &cli);
        assert!(config.hotkey.additional_keys.is_empty());
    }

    #[test]
    fn vad_streaming_check_flag_enables_incremental_vad() {
        let mut config = config::Config::default();
        assert!(!config.vad.streaming_check);

        let cli = Cli::parse_from(["voxtype"]);
        apply_cli_overrides(&mut config, &cli);
        assert!(!config.vad.streaming_check);

        let cli = Cli::parse_from(["voxtype", "--vad-streaming-check"]);
        apply_cli_overrides(&mut config, &cli);
        assert!(config.vad.streaming_check);
    }

    #[test]
    fn post_process_flags_override_global_switch() {
        let mut config = config::Config::default();
        assert!(config.output.post_process_enabled);

        let cli = Cli::parse_from(["voxtype", "--no-post-process"]);
        apply_cli_overrides(&mut config, &cli);
        assert!(!config.output.post_process_enabled);

        let cli = Cli::parse_from(["voxtype", "--post-process"]);
        apply_cli_overrides(&mut config, &cli);
        assert!(config.output.post_process_enabled);

        assert!(Cli::try_parse_from(["voxtype", "--post-process", "--no-post-process"]).is_err());
    }

    #[test]
    fn warm_mic_and_pre_roll_cli_overrides_apply() {
        let mut config = config::Config::default();
        assert_eq!(config.audio.warm_mic_secs, 0);
        assert_eq!(config.audio.pre_roll_ms, 250);

        let cli = Cli::parse_from(["voxtype", "--warm-mic-secs", "45", "--pre-roll-ms", "500"]);
        apply_cli_overrides(&mut config, &cli);
        assert_eq!(config.audio.warm_mic_secs, 45);
        assert_eq!(config.audio.pre_roll_ms, 500);
    }

    #[test]
    fn cli_flags_win_over_whisper_per_model_overrides() {
        let dir = tempfile::TempDir::new().unwrap();
        let breeze = dir.path().join("ggml-breeze-asr-25-q8_0.bin");
        std::fs::write(&breeze, b"stub").unwrap();
        let breeze_str = breeze.to_string_lossy().into_owned();

        let base_toml = r#"
[whisper]
model = "large-v3-turbo"
language = "en"

[whisper.overrides."ggml-breeze-asr-25-q8_0.bin"]
language = "zh"
initial_prompt = "以下是繁體中文的句子。"
translate = false
"#;

        // `voxtype --model <breeze> transcribe audio.wav` inherits per-model overrides.
        let mut cfg: config::Config = toml::from_str(base_toml).unwrap();
        let cli = Cli::parse_from(["voxtype", "--model", &breeze_str, "transcribe", "a.wav"]);
        apply_cli_overrides(&mut cfg, &cli);
        let eff = cfg.whisper.effective_for_model(&cfg.whisper.model);
        assert_eq!(eff.language, config::LanguageConfig::Single("zh".into()));
        assert_eq!(
            eff.initial_prompt.as_deref(),
            Some("以下是繁體中文的句子。")
        );
        assert!(!eff.translate);

        // Explicit CLI --language, --initial-prompt, and --translate win over [whisper.overrides].
        let mut cfg: config::Config = toml::from_str(base_toml).unwrap();
        let cli = Cli::parse_from([
            "voxtype",
            "--model",
            &breeze_str,
            "--language",
            "ja",
            "--initial-prompt",
            "CLI prompt",
            "--translate",
            "transcribe",
            "a.wav",
        ]);
        apply_cli_overrides(&mut cfg, &cli);
        let eff = cfg.whisper.effective_for_model(&cfg.whisper.model);
        assert_eq!(eff.language, config::LanguageConfig::Single("ja".into()));
        assert_eq!(eff.initial_prompt.as_deref(), Some("CLI prompt"));
        assert!(eff.translate);

    }

    #[test]
    fn ctranslate2_flags_and_cross_engine_model_override_work() {
        let mut config = config::Config::default();
        let cli = Cli::parse_from([
            "voxtype",
            "--whisper-mode",
            "ctranslate2",
            "--model",
            "/abs/ct2-dir",
            "--ctranslate2-compute-type",
            "int8",
        ]);
        apply_cli_overrides(&mut config, &cli);
        assert_eq!(config.whisper.mode, Some(config::WhisperMode::Ctranslate2));
        assert_eq!(config.whisper.model, "/abs/ct2-dir");
        assert_eq!(
            config.whisper.ctranslate2_compute_type.as_deref(),
            Some("int8")
        );

        // With whisper.mode = ctranslate2 configured, another engine's catalog
        // model still selects that engine rather than setting whisper.model.
        let mut cross_config = config::Config::default();
        cross_config.whisper.mode = Some(config::WhisperMode::Ctranslate2);
        let cli = Cli::parse_from(["voxtype", "--model", "parakeet-tdt-0.6b-v3"]);
        apply_cli_overrides(&mut cross_config, &cli);
        assert_eq!(cross_config.engine, config::TranscriptionEngine::Parakeet);
        assert_eq!(
            cross_config.parakeet.as_ref().unwrap().model,
            "parakeet-tdt-0.6b-v3"
        );
        assert_eq!(cross_config.whisper.model, "base.en");
    }
}
