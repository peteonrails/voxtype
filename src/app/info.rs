//! `voxtype info <subcommand>` — read-only introspection of the install:
//! binary variants, audio devices, model catalogs, and compiled engines.
//!
//! The `--json` forms exist so a settings UI can populate its pickers without
//! scraping human-readable output. `info devices`, `info models`, and
//! `info styles` back the `dynamic_enum` key types in
//! `voxtype config schema --json`.

use voxtype::audio::devices;
use voxtype::config::{Config, REMOTE_PROVIDERS};
use voxtype::config_set::{engine_feature_compiled, ENGINE_NAMES};
use voxtype::model_catalog::{self, ModelHealth, ModelVerification};
use voxtype::{setup, InfoAction};

/// Dispatch `voxtype info <subcommand>`. `config` is the already-resolved
/// configuration, so `info engines` marks the engine that would actually run
/// right now — honoring `--config` and the `VOXTYPE_ENGINE` override rather
/// than re-reading the default path.
pub(crate) fn run_info_command(action: InfoAction, config: &Config) -> anyhow::Result<()> {
    match action {
        InfoAction::Variants { json } => {
            let inv = setup::binary::inventory();
            if json {
                println!("{}", serde_json::to_string_pretty(&inv)?);
            } else {
                print_variants_text(&inv, config);
            }
        }
        InfoAction::Devices { json } => run_devices(json)?,
        InfoAction::Models {
            json,
            engine,
            verify,
        } => run_models(json, engine.as_deref(), verify)?,
        InfoAction::Accel { json } => run_accel(json, config)?,
        InfoAction::Engines { json } => run_engines(json, config)?,
        InfoAction::Recommend { language, json } => {
            run_recommend(language.as_deref(), json, config)?
        }
        InfoAction::Styles { json } => run_styles(json, config)?,
        InfoAction::Presets { json } => run_presets(json, config)?,
    }
    Ok(())
}

fn run_recommend(language: Option<&str>, json: bool, config: &Config) -> anyhow::Result<()> {
    let effective_lang = language.or_else(|| config.text.declared_language());
    let probe = voxtype::recommend::HardwareProbe::detect();
    let rec = voxtype::recommend::recommend_for_language_and_hardware(effective_lang, &probe);
    let plan = voxtype::recommend::plan_language_selection(
        config,
        &rec.requested_language,
        &probe,
        &Config::models_dir(),
    );

    if json {
        let doc = serde_json::json!({
            "recommendation": rec,
            "plan": {
                "existing_engine": plan.existing_engine,
                "existing_model": plan.existing_model,
                "existing_config_ready": plan.existing_config_ready,
                "existing_config_compatible": plan.existing_config_compatible,
                "requires_download": plan.requires_download,
                "consent_required": plan.consent_required,
                "applies_between_utterances": plan.applies_between_utterances,
            },
            "languages": voxtype::recommend::advertised_languages(),
        });
        println!("{}", serde_json::to_string_pretty(&doc)?);
        return Ok(());
    }

    println!("Language & Hardware Recommendation");
    println!("  Language:  {}", rec.requested_language);
    println!("  Hardware:  {}", rec.device_tier.label());
    println!();
    println!("Primary recommendation:");
    println!(
        "  Model:     {} ({})",
        rec.primary.display_name, rec.primary.model
    );
    println!("  Engine:    {}", rec.primary.engine);
    println!(
        "  Backend:   {} on {}",
        rec.primary.backend, rec.primary.device
    );
    println!(
        "  Download:  {:.0} MB",
        rec.primary.download_bytes as f64 / 1e6
    );
    println!("  Why:       {}", rec.primary.reason);
    println!();
    println!("Working fallback:");
    println!(
        "  Model:     {} ({})",
        rec.fallback.display_name, rec.fallback.model
    );
    println!(
        "  Backend:   {} on {}",
        rec.fallback.backend, rec.fallback.device
    );
    if !rec.unavailable_accelerators.is_empty() {
        println!();
        println!("Unavailable acceleration:");
        for reason in &rec.unavailable_accelerators {
            println!("  - {}", reason);
        }
    }
    println!();
    println!(
        "Download with: voxtype setup first-run --language {} --download",
        rec.requested_language
    );
    Ok(())
}

fn run_accel(json: bool, config: &Config) -> anyhow::Result<()> {
    let report = setup::accel::report(config);
    let hex = setup::npu::probe_hexagon_npu().with_active_accel(&report);
    if json {
        let mut doc = report.to_json();
        if hex.detected {
            if let Some(obj) = doc.as_object_mut() {
                obj.insert("hexagon_npu".into(), hex.to_json());
            }
        }
        println!("{}", serde_json::to_string_pretty(&doc)?);
        return Ok(());
    }

    println!("Acceleration");
    println!("  State:    {}", report.state.tag());
    println!("  Backend:  {}", report.backend.unwrap_or("(none in play)"));
    if let Some(device) = &report.device {
        println!("  Device:   {}", device);
    }
    println!(
        "  Variant:  {}",
        report
            .variant
            .map(|v| v.binary_name().trim_start_matches("voxtype-").to_string())
            .unwrap_or_else(|| "unified (VoxASR CPU SIMD + Vulkan + Hexagon)".to_string())
    );
    if let Some(pid) = report.pid {
        println!("  Daemon:   pid {}", pid);
    }
    println!();
    println!("{}", report.explanation());

    if !report.evidence.is_empty() {
        println!();
        println!("Evidence");
        for line in &report.evidence {
            println!("  {}", line);
        }
    }
    if hex.detected {
        setup::npu::print_hexagon_status(&hex);
    }
    Ok(())
}

fn run_devices(json: bool) -> anyhow::Result<()> {
    let found = devices::input_devices().map_err(|e| anyhow::anyhow!("{e}"))?;
    if json {
        println!("{}", serde_json::to_string_pretty(&found)?);
        return Ok(());
    }
    println!("Audio input devices");
    for d in &found {
        let mark = if d.default { " (default)" } else { "" };
        println!("  {}{}", d.name, mark);
    }
    println!();
    println!("Select one with: voxtype config set audio.device <NAME>");
    Ok(())
}

/// One model's line in the listing, with whatever the integrity checks found.
struct ModelStatus {
    engine: &'static str,
    name: &'static str,
    health: ModelHealth,
    /// The `--model` value that fetches this entry, when one exists.
    download_arg: Option<String>,
    /// Only populated with `--verify`.
    verification: Option<ModelVerification>,
    /// An ONNX checkpoint in an engine that also has GGUF models: model lists
    /// show it only while it is the configured model.
    legacy: bool,
}

impl ModelStatus {
    fn check(engine: &'static str, name: &'static str, verify: bool) -> Self {
        let health = model_catalog::model_health(engine, name);
        // Hashing a model that isn't there has nothing to say.
        let verification = match (verify, &health) {
            (true, ModelHealth::Missing) => None,
            (true, _) => Some(model_catalog::verify_model(engine, name)),
            (false, _) => None,
        };
        Self {
            engine,
            name,
            health,
            download_arg: model_catalog::download_arg(engine, name),
            verification,
            legacy: voxtype::model_upgrade::is_legacy_model(engine, name),
        }
    }

    fn installed(&self) -> bool {
        self.health == ModelHealth::Present
            && !matches!(self.verification, Some(ModelVerification::Corrupt(_)))
    }

    /// Everything wrong with this model, from both tiers of checking.
    fn problems(&self) -> Vec<String> {
        let mut out = match &self.health {
            ModelHealth::Corrupt(p) => p.clone(),
            _ => Vec::new(),
        };
        if let Some(ModelVerification::Corrupt(p)) = &self.verification {
            for problem in p {
                if !out.contains(problem) {
                    out.push(problem.clone());
                }
            }
        }
        out
    }

    fn corrupt(&self) -> bool {
        !self.problems().is_empty()
    }

    /// The `verified` field in JSON: what hashing established, if it ran.
    fn verified_tag(&self) -> Option<&'static str> {
        match &self.verification {
            None => None,
            Some(ModelVerification::Ok) => Some("ok"),
            Some(ModelVerification::Corrupt(_)) => Some("corrupt"),
            Some(ModelVerification::Unverifiable(_)) => Some("unverifiable"),
        }
    }

    fn unverifiable_reason(&self) -> Option<&'static str> {
        match &self.verification {
            Some(ModelVerification::Unverifiable(why)) => Some(why),
            _ => None,
        }
    }

    fn json(&self) -> serde_json::Value {
        let mut o = serde_json::Map::new();
        let family = model_catalog::model_family(self.engine, self.name);
        o.insert("name".into(), serde_json::json!(self.name));
        o.insert("engine".into(), serde_json::json!(self.engine));
        o.insert("family".into(), serde_json::json!(family.id));
        o.insert("family_label".into(), serde_json::json!(family.label));
        if let Some(metadata) = voxtype::setup::model::handy_pending_gguf_models()
            .iter()
            .find(|entry| entry.name == self.name)
        {
            o.insert("languages".into(), serde_json::json!(metadata.languages));
            o.insert("architecture".into(), serde_json::json!(metadata.arch));
        }
        if let Some(pack) = voxtype::setup::model::find_tinyasr_model(self.name)
            .filter(|_| self.engine == "tinyasr")
        {
            o.insert("languages".into(), serde_json::json!(pack.languages));
            o.insert("architecture".into(), serde_json::json!("zipformer_int4"));
            o.insert("size".into(), serde_json::json!(pack.size));
        }
        if let Some(decoder) = voxtype::setup::model::gguf_decoder(self.name) {
            o.insert("decoder".into(), serde_json::json!(decoder.id()));
        }
        if let Some((license, url)) = voxtype::setup::model::gguf_license(self.name)
            .or_else(|| voxtype::setup::model::tinyasr_license(self.name))
        {
            o.insert("license".into(), serde_json::json!(license));
            o.insert("license_url".into(), serde_json::json!(url));
        }
        let supports_streaming = model_catalog::model_supports_streaming(self.engine, self.name);
        o.insert(
            "supports_streaming".into(),
            serde_json::json!(supports_streaming),
        );
        o.insert(
            "streaming_capability".into(),
            serde_json::json!(model_catalog::model_streaming_capability_label(
                self.engine,
                self.name
            )),
        );
        o.insert("installed".into(), serde_json::json!(self.installed()));
        if self.legacy {
            o.insert("legacy".into(), serde_json::json!(true));
        }
        // `name` is the config value; the argument that downloads it is not
        // always the same string, and for five engines there is no such
        // argument at all. Spelling both out keeps a UI from building
        // `--model <name>` and getting a different model or an error.
        o.insert(
            "downloadable".into(),
            serde_json::json!(self.download_arg.is_some()),
        );
        o.insert("download_arg".into(), serde_json::json!(self.download_arg));
        if self.corrupt() {
            o.insert("corrupt".into(), serde_json::json!(true));
            o.insert("problems".into(), serde_json::json!(self.problems()));
        }
        if let Some(tag) = self.verified_tag() {
            o.insert("verified".into(), serde_json::json!(tag));
        }
        if let Some(why) = self.unverifiable_reason() {
            o.insert("unverifiable_reason".into(), serde_json::json!(why));
        }
        serde_json::Value::Object(o)
    }

    /// Left-hand status column, padded so the names line up.
    ///
    /// Under `--verify`, a model that could not be hashed says so rather than
    /// borrowing the word "installed" from the cheap check.
    fn label(&self) -> &'static str {
        match (&self.health, self.verified_tag()) {
            (ModelHealth::Missing, _) => "         ",
            (_, _) if self.corrupt() => "corrupt  ",
            (_, Some("ok")) => "verified ",
            (_, Some("unverifiable")) => "unchecked",
            _ => "installed",
        }
    }
}

fn run_models(json: bool, only: Option<&str>, verify: bool) -> anyhow::Result<()> {
    let engines: Vec<&'static str> = match only {
        Some(name) => {
            let Some(&known) = model_catalog::CATALOG_ENGINES.iter().find(|&&e| e == name) else {
                eprintln!(
                    "error: unknown engine '{}'. Valid engines: {}",
                    name,
                    model_catalog::CATALOG_ENGINES.join(", ")
                );
                std::process::exit(2);
            };
            vec![known]
        }
        None => model_catalog::CATALOG_ENGINES.to_vec(),
    };

    let checked: Vec<(&'static str, Vec<ModelStatus>)> = engines
        .iter()
        .map(|&engine| {
            let statuses = model_catalog::supported_model_catalog(engine)
                .into_iter()
                .map(|name| ModelStatus::check(engine, name, verify))
                .collect();
            (engine, statuses)
        })
        .collect();

    if json {
        let mut map = serde_json::Map::new();
        let mut present_families = std::collections::HashSet::new();
        for (engine, statuses) in &checked {
            for s in statuses {
                present_families.insert(model_catalog::model_family(s.engine, s.name).id);
            }
            let models: Vec<serde_json::Value> = statuses.iter().map(ModelStatus::json).collect();
            map.insert(
                engine.to_string(),
                serde_json::json!({
                    "models": models,
                    "default": model_catalog::default_model(engine),
                }),
            );
        }
        let families: Vec<serde_json::Value> = model_catalog::MODEL_FAMILIES
            .iter()
            .filter(|f| present_families.contains(f.id))
            .map(|f| {
                serde_json::json!({
                    "id": f.id,
                    "label": f.label,
                })
            })
            .collect();
        let doc = serde_json::json!({
            "local_backend": {
                "id": model_catalog::LOCAL_BACKEND_ID,
                "label": model_catalog::LOCAL_BACKEND_LABEL,
                "description": model_catalog::LOCAL_BACKEND_DESCRIPTION,
            },
            "families": families,
            "engines": serde_json::Value::Object(map),
            "verified": verify,
            "pending_gguf": voxtype::setup::model::handy_pending_gguf_models()
                .iter()
                .map(|model| serde_json::json!({
                    "name": model.name,
                    "architecture": model.arch,
                    "languages": model.languages,
                    "origin_repo": model.origin_repo,
                    "origin_revision": model.origin_revision,
                    "size": model.size,
                    "sha256": model.sha256,
                    "r2_dir": model.r2_dir,
                    "runnable": model.runnable,
                    "license_gated": model.license_gated,
                    "supports_streaming": voxtype::setup::model::gguf_architecture_supports_streaming(model.arch),
                    "streaming_capability": model_catalog::model_streaming_capability_label("gguf", model.name),
                }))
                .collect::<Vec<_>>(),
        });
        println!("{}", serde_json::to_string_pretty(&doc)?);
        return Ok(());
    }

    println!("Model catalog  ({})", Config::models_dir().display());
    let mut any_corrupt = false;
    for (engine, statuses) in &checked {
        println!();
        // `setup --download --model` only routes whisper, parakeet and
        // sensevoice names; say so instead of printing a footer that suggests
        // it works everywhere.
        if statuses.iter().all(|s| s.download_arg.is_none()) {
            println!("{}  (download via: voxtype setup model)", engine);
        } else {
            println!("{}", engine);
        }
        let default = model_catalog::default_model(engine);
        for status in statuses {
            let star = if status.name == default {
                " (default)"
            } else {
                ""
            };
            // SenseVoice's config values collide with whisper's model names,
            // so its download argument is the directory form. Show it rather
            // than let someone infer `--model small` and get whisper.
            let arg = match &status.download_arg {
                Some(arg) if arg != status.name => format!("  (download: {})", arg),
                _ => String::new(),
            };
            // GGUF files carry their own architecture; name the decoder so
            // a GGUF Parakeet reads as TDT like its ONNX counterpart.
            let decoder = voxtype::setup::model::gguf_decoder(status.name)
                .map(|d| format!("  [{} decoder]", d.label()))
                .unwrap_or_default();
            let capability = if status.engine == "gguf" {
                format!(
                    "  [{}]",
                    model_catalog::model_streaming_capability_label(status.engine, status.name)
                )
            } else {
                String::new()
            };
            println!(
                "  {}  {}{}{}{}{}",
                status.label(),
                status.name,
                star,
                decoder,
                capability,
                arg
            );
            for problem in status.problems() {
                any_corrupt = true;
                println!("               {}", problem);
            }
        }
    }
    // Say once, rather than per model, why anything marked "unchecked" could
    // not be hashed.
    let mut reasons: Vec<&str> = Vec::new();
    for (_, statuses) in &checked {
        for reason in statuses.iter().filter_map(ModelStatus::unverifiable_reason) {
            if !reasons.contains(&reason) {
                reasons.push(reason);
            }
        }
    }
    if !reasons.is_empty() {
        println!();
        println!("unchecked:");
        for reason in reasons {
            println!("  {}", reason);
        }
    }

    println!();
    if any_corrupt {
        println!("Re-download a damaged model with: voxtype setup --download --model <NAME>");
    } else {
        println!("Download one with: voxtype setup --download --model <NAME>");
    }
    Ok(())
}

/// Whether an engine runs on this machine or sends audio to a provider, and
/// for a cloud engine whether its API key is set and where from. The key
/// itself is never read into the output.
fn cloud_key_status(name: &str, config: &Config) -> Option<String> {
    let engine: voxtype::config::TranscriptionEngine = name.parse().ok()?;
    if let Some(spec) = engine.info().key {
        let key_file = config.section(engine).and_then(|s| s.api_key_file());
        return Some(match spec.resolve(key_file) {
            Ok(key) => format!("API key from {}", key.source),
            Err(_) => "no usable API key (run voxtype doctor)".to_string(),
        });
    }
    // Soniox predates the shared resolver: its key is `[soniox] api_key` or
    // SONIOX_API_KEY.
    (engine.info().location == voxtype::config::EngineLocation::Cloud).then(|| {
        let set = config.soniox.as_ref().is_some_and(|s| s.api_key.is_some())
            || std::env::var("SONIOX_API_KEY").is_ok_and(|k| !k.trim().is_empty());
        if set { "API key set" } else { "no API key" }.to_string()
    })
}

fn engine_location_label(
    engine: voxtype::config::TranscriptionEngine,
    config: &Config,
) -> &'static str {
    if engine == voxtype::config::TranscriptionEngine::Whisper
        && config.whisper.effective_mode() == voxtype::config::WhisperMode::Remote
    {
        let is_loopback = config
            .whisper
            .remote_endpoint
            .as_deref()
            .and_then(|ep| reqwest::Url::parse(ep).ok())
            .and_then(|u| u.host_str().map(str::to_string))
            .is_some_and(|h| {
                h.eq_ignore_ascii_case("localhost")
                    || h == "127.0.0.1"
                    || h == "[::1]"
                    || h == "::1"
            });
        return if is_loopback { "local" } else { "cloud" };
    }
    match engine.info().location {
        voxtype::config::EngineLocation::Cloud => "cloud",
        voxtype::config::EngineLocation::Local => "local",
    }
}

fn run_engines(json: bool, config: &Config) -> anyhow::Result<()> {
    let active = config.engine.name();

    if json {
        use strum::IntoEnumIterator;
        // The engines `config set engine` takes, then the cloud engines,
        // which are chosen as `dictation.cloud_engine` instead.
        let cloud = voxtype::config::TranscriptionEngine::iter()
            .filter(|e| e.info().location == voxtype::config::EngineLocation::Cloud)
            .map(|e| e.name())
            .filter(|name| !ENGINE_NAMES.contains(name));
        let list: Vec<serde_json::Value> = ENGINE_NAMES
            .iter()
            .copied()
            .chain(cloud)
            .map(|name| engine_json(name, name == active, config))
            .collect();
        println!("{}", serde_json::to_string_pretty(&list)?);
        return Ok(());
    }

    println!("Transcription engines");
    for name in ENGINE_NAMES {
        let retired = voxtype::model_catalog::is_retired_onnx_engine(name);
        let compiled = if engine_feature_compiled(name) {
            "compiled"
        } else if retired {
            "retired "
        } else {
            "        "
        };
        let mark = if *name == active {
            " ● active"
        } else if retired {
            " (1.x ONNX retired in 2.0; migrate via `voxtype setup migrate`)"
        } else {
            ""
        };
        match cloud_key_status(name, config) {
            Some(key) => println!("  {}  {} (cloud: {}){}", compiled, name, key, mark),
            None => println!("  {}  {}{}", compiled, name, mark),
        }
    }
    println!();
    println!("Switch with: voxtype config set engine <NAME>");
    println!("Cloud engines send audio to their provider and are never selected by default.");
    Ok(())
}

/// One `info engines --json` entry: `name`, `compiled`, `active`, then
/// `display_name` and `location` (`local` or `cloud`), and for a cloud
/// engine `credentials`: where its API key comes from, or why there is
/// none. Never the key itself.
fn engine_json(name: &str, active: bool, config: &Config) -> serde_json::Value {
    let mut entry = serde_json::json!({
        "name": name,
        "compiled": engine_feature_compiled(name),
        "active": active,
    });
    let Ok(engine) = name.parse::<voxtype::config::TranscriptionEngine>() else {
        return entry;
    };
    let info = engine.info();
    let cloud = info.location == voxtype::config::EngineLocation::Cloud;
    entry["display_name"] = serde_json::json!(info.display_name);
    entry["location"] = serde_json::json!(engine_location_label(engine, config));
    entry["retired_onnx"] = serde_json::json!(voxtype::model_catalog::is_retired_onnx_engine(name));
    if cloud {
        entry["credentials"] = serde_json::json!(credentials_text(engine, config));
        // The configured model, or the engine's default without a table,
        // and whether it streams, so a settings screen hardcodes neither.
        let mut probe = config.clone();
        let Ok((model, streaming)) = probe.update_section(engine, |section| {
            Ok::<_, std::convert::Infallible>((
                section.model().to_string(),
                section.streaming_active(),
            ))
        });
        entry["model"] = serde_json::json!(model);
        entry["streaming"] = serde_json::json!(streaming);
    }
    entry
}

/// Where a cloud engine's key comes from, for settings surfaces.
fn credentials_text(engine: voxtype::config::TranscriptionEngine, config: &Config) -> String {
    if let Some(spec) = engine.info().key {
        let key_file = config.section(engine).and_then(|s| s.api_key_file());
        return match spec.resolve(key_file) {
            Ok(key) => format!("key from {}", key.source),
            Err(why) => format!("no usable API key: {why}"),
        };
    }
    // Soniox predates the shared resolver.
    if engine == voxtype::config::TranscriptionEngine::Soniox {
        let configured = config
            .soniox
            .as_ref()
            .and_then(|s| s.api_key.as_deref())
            .is_some_and(|k| !k.trim().is_empty());
        return if configured {
            "key from [soniox] api_key or SONIOX_API_KEY".to_string()
        } else {
            "no usable API key: set SONIOX_API_KEY or [soniox] api_key".to_string()
        };
    }
    "no usable API key (run voxtype doctor)".to_string()
}

fn run_presets(json: bool, config: &Config) -> anyhow::Result<()> {
    if json {
        let list = setup::remote::presets_json(config);
        println!("{}", serde_json::to_string_pretty(&list)?);
        return Ok(());
    }

    println!("Whisper remote presets");
    for p in REMOTE_PROVIDERS {
        let entry = setup::remote::preset_json(p, config);
        let mark = if entry["active"] == true {
            " ● active"
        } else if entry["selected"] == true {
            " (selected, Whisper remote mode not in use)"
        } else {
            ""
        };
        println!("  {:<10} {}{}", p.id, p.name, mark);
        println!("             model:   {}", p.model);
        println!(
            "             API key: {}",
            entry["credentials"].as_str().unwrap_or_default()
        );
    }
    println!();
    println!("Use one with: voxtype setup remote --provider <name>");
    Ok(())
}

fn run_styles(json: bool, config: &Config) -> anyhow::Result<()> {
    let styles = voxtype::osd::style::list_installed_styles();
    let active = config.osd.style.as_str();

    if json {
        let list: Vec<serde_json::Value> = styles
            .iter()
            .map(|s| {
                serde_json::json!({
                    "name": s.name,
                    "dir": s.dir,
                    "description": s.description,
                    "active": s.name == active,
                })
            })
            .collect();
        println!("{}", serde_json::to_string_pretty(&list)?);
        return Ok(());
    }

    println!("OSD styles (Quickshell frontend)");
    for s in &styles {
        let mark = if s.name == active { " ● active" } else { "" };
        println!("  {}{}", s.name, mark);
        if let Some(dir) = &s.dir {
            println!("      {}", dir.display());
        }
        if let Some(desc) = &s.description {
            println!("      {}", desc);
        }
    }
    if let Some(path) = &config.osd.plugin_path {
        println!();
        println!(
            "Note: [osd] plugin_path = {} overrides the style selection.",
            path.display()
        );
    }
    println!();
    println!("Switch with: voxtype config set osd.style <NAME>");
    println!(
        "Recipe presets: `voxtype setup osd --list`, then `voxtype setup osd --recipe <name>`"
    );
    Ok(())
}

/// GGUF models run natively in-process via `voxasr` on `<engine>.gguf_backend`.
fn gguf_variant_note(config: &Config) -> [String; 2] {
    let first = match config.active_gguf() {
        Some(active) => format!(
            "the {section} GGUF model runs natively in-process with {section}.gguf_backend = \"{backend}\"",
            section = active.section,
            backend = active.backend
        ),
        None => "GGUF models run natively in-process with <engine>.gguf_backend".to_string(),
    };
    [
        first,
        "(single unified 2.0 binary includes Vulkan and CPU backends; no external GGUF worker needed)"
            .to_string(),
    ]
}

fn print_variants_text(inv: &setup::binary::Inventory, config: &Config) {
    use setup::binary::InstallKind;

    println!("Voxtype install");
    println!("  Binary:        {}", inv.binary_path.display());
    println!(
        "  Install kind:  {}",
        match inv.install_kind {
            InstallKind::Package => "package",
            InstallKind::Source => "source",
        }
    );
    if let Some(dir) = &inv.package_lib_dir {
        println!("  Lib dir:       {}", dir.display());
    }
    if !inv.compiled_features.is_empty() {
        println!("  Features:      {}", inv.compiled_features.join(", "));
    }

    println!();
    println!("Hardware");
    println!(
        "  CPU:           AVX2={}, AVX-512={}",
        inv.cpu.avx2, inv.cpu.avx512
    );
    println!(
        "  GPU:           NVIDIA={}, AMD={}, Intel={}",
        inv.gpus.nvidia, inv.gpus.amd, inv.gpus.intel
    );
    let hex = setup::npu::probe_hexagon_npu();
    if hex.detected {
        println!("  Hexagon NPU:   {}", hex.summary_line());
    }

    let legacy = setup::legacy_cleanup::inspect(&setup::legacy_cleanup::SystemPaths::live());
    if !legacy.is_empty() {
        println!();
        println!(
            "Leftover 1.x multi-binary/shim artifacts ({}): run `voxtype setup migrate --cleanup-binaries`",
            legacy.artifacts.len()
        );
    }
    let [gguf, workers] = gguf_variant_note(config);
    println!();
    println!("  GGUF:          {}", gguf);
    println!("                 {}", workers);

    println!();
    println!(
        "Note: voxtype 2.0 is a single unified binary (1.x multi-binary variants were removed)."
    );
    if setup::install_hint::is_nix_store_path(&inv.binary_path) {
        let running = setup::install_hint::running_nix_package();
        for line in setup::install_hint::nix_status_lines(&inv.binary_path, running) {
            println!("{line}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Cloud entries carry the model and streaming mode, defaults included,
    /// so settings screens need not hardcode either.
    #[test]
    fn cloud_entries_report_model_and_streaming() {
        let bare = Config::default();
        let entry = engine_json("soniox", false, &bare);
        assert_eq!(entry["location"], "cloud");
        assert!(entry["model"].as_str().is_some_and(|m| !m.is_empty()));
        assert!(entry["streaming"].is_boolean());
        assert!(entry["credentials"].as_str().is_some());

        let config: Config =
            toml::from_str("[soniox]\nmodel = \"stt-async-v6\"\nasync_api = true\n").unwrap();
        let entry = engine_json("soniox", false, &config);
        assert_eq!(entry["model"], "stt-async-v6");
        assert_eq!(entry["streaming"], false);

        // Local entries stay as they were.
        let entry = engine_json("whisper", true, &bare);
        assert_eq!(entry["location"], "local");
        assert!(entry.get("model").is_none());
    }

    #[test]
    fn remote_whisper_reports_where_audio_goes() {
        let mut config: Config = toml::from_str("[whisper]\nmode = \"remote\"\n").unwrap();
        config.whisper.remote_endpoint = Some("https://speech.example".into());
        assert_eq!(engine_json("whisper", true, &config)["location"], "cloud");
        config.whisper.remote_endpoint = Some("http://[::1]:8080".into());
        assert_eq!(engine_json("whisper", true, &config)["location"], "local");
    }

    #[test]
    fn info_models_json_reports_honest_gguf_streaming_capabilities() {
        let streaming =
            ModelStatus::check("gguf", "moonshine-streaming-small-Q8_0.gguf", false).json();
        assert_eq!(streaming["supports_streaming"], true);
        assert_eq!(streaming["streaming_capability"], "streaming + offline");
        assert_eq!(streaming["architecture"], "moonshine_streaming");

        let offline = ModelStatus::check("gguf", "moonshine-base-Q8_0.gguf", false).json();
        assert_eq!(offline["supports_streaming"], false);
        assert_eq!(offline["streaming_capability"], "offline only");
    }
}
