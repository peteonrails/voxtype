//! `voxtype keys set|remove|status|check`: the default key file of each cloud
//! engine and remote Whisper preset that reads its API key through the shared
//! resolver (`voxtype::config::credentials`). Never prints or logs a key.

use std::io::{IsTerminal, Read};

use voxtype::cli::KeysAction;
use voxtype::config::{
    credentials::KeySpec, remote_provider, Config, EngineLocation, TranscriptionEngine, WhisperMode,
};

/// Remote Whisper preset key specs so `voxtype keys set <preset>` works for
/// every hosted preset and custom OpenAI-compatible server.
struct PresetSpec {
    id: &'static str,
    key: KeySpec,
}

const PRESET_SPECS: &[PresetSpec] = &[
    PresetSpec {
        id: "groq",
        key: KeySpec {
            provider: "Groq",
            section: "groq",
            env_vars: &["VOXTYPE_GROQ_API_KEY", "GROQ_API_KEY"],
            credential: None,
        },
    },
    PresetSpec {
        id: "openai",
        key: KeySpec {
            provider: "OpenAI",
            section: "openai",
            env_vars: &["VOXTYPE_OPENAI_API_KEY", "OPENAI_API_KEY"],
            credential: None,
        },
    },
    PresetSpec {
        id: "together",
        key: KeySpec {
            provider: "Together",
            section: "together",
            env_vars: &["VOXTYPE_TOGETHER_API_KEY", "TOGETHER_API_KEY"],
            credential: None,
        },
    },
    PresetSpec {
        id: "mistral",
        key: KeySpec {
            provider: "Mistral",
            section: "mistral",
            env_vars: &["VOXTYPE_MISTRAL_API_KEY", "MISTRAL_API_KEY"],
            credential: None,
        },
    },
    PresetSpec {
        id: "aiapi_network",
        key: KeySpec {
            provider: "AI API",
            section: "aiapi_network",
            env_vars: &["VOXTYPE_AIAPI_NETWORK_API_KEY", "AIAPI_NETWORK_API_KEY"],
            credential: None,
        },
    },
    PresetSpec {
        id: "custom",
        key: KeySpec {
            provider: "Your own server",
            section: "custom",
            env_vars: &["VOXTYPE_WHISPER_API_KEY"],
            credential: None,
        },
    },
];

/// A resolved target for `voxtype keys`: either a cloud engine or a remote
/// Whisper preset (`groq`, `openai`, `together`, `mistral`, `aiapi_network`,
/// `custom`).
#[derive(Clone, Copy)]
enum KeyTarget {
    Engine(TranscriptionEngine, &'static KeySpec),
    Preset(&'static PresetSpec),
}

impl KeyTarget {
    fn id(self) -> &'static str {
        match self {
            KeyTarget::Engine(engine, _) => engine.name(),
            KeyTarget::Preset(preset) => preset.id,
        }
    }

    fn spec(self) -> &'static KeySpec {
        match self {
            KeyTarget::Engine(_, spec) => spec,
            KeyTarget::Preset(preset) => &preset.key,
        }
    }

    fn configured_key_file(self, config: &Config) -> Option<&str> {
        match self {
            KeyTarget::Engine(engine, _) => config.section(engine).and_then(|s| s.api_key_file()),
            KeyTarget::Preset(_) => None,
        }
    }
}

/// Print `message` and exit with `code`: 2 for anything the command can fix,
/// 1 for filesystem or network errors.
fn fail(message: &str, code: i32, json: bool, id: Option<&str>) -> ! {
    if json {
        let out = serde_json::json!({
            "id": id,
            "ok": false,
            "error": message,
        });
        println!("{out}");
    } else {
        eprintln!("error: {message}");
    }
    std::process::exit(code);
}

/// Every engine and preset that reads a key through the resolver, in order.
fn all_key_targets() -> Vec<KeyTarget> {
    use strum::IntoEnumIterator;
    let mut targets: Vec<KeyTarget> = TranscriptionEngine::iter()
        .filter_map(|engine| {
            engine
                .info()
                .key
                .map(|spec| KeyTarget::Engine(engine, spec))
        })
        .collect();
    for preset in PRESET_SPECS {
        targets.push(KeyTarget::Preset(preset));
    }
    targets
}

/// Resolve `name` to an engine or remote preset key spec.
fn resolve_target(name: &str) -> Result<KeyTarget, String> {
    let trimmed = name.trim();
    let lower = trimmed.to_ascii_lowercase();
    if let Some(preset) = PRESET_SPECS.iter().find(|p| p.id == lower) {
        return Ok(KeyTarget::Preset(preset));
    }
    let Ok(engine) = lower.parse::<TranscriptionEngine>() else {
        return Err(format!(
            "Unknown engine or preset '{trimmed}'. Supported targets: {}",
            listed()
        ));
    };
    if let Some(spec) = engine.info().key {
        return Ok(KeyTarget::Engine(engine, spec));
    }
    let info = engine.info();
    Err(match info.location {
        EngineLocation::Local => format!(
            "{} runs on this machine and takes no API key",
            info.display_name
        ),
        EngineLocation::Cloud => format!("{} takes no key file", info.display_name),
    })
}

fn listed() -> String {
    let names: Vec<&str> = all_key_targets().iter().map(|t| t.id()).collect();
    if names.is_empty() {
        "none in this build".to_string()
    } else {
        names.join(", ")
    }
}

fn env(var: &str) -> Option<String> {
    std::env::var(var).ok()
}

/// Read the key: all of stdin from a pipe or file, one line from a
/// terminal (with a prompt on stderr, nothing echoed back).
fn read_key() -> std::io::Result<String> {
    let stdin = std::io::stdin();
    if stdin.is_terminal() {
        eprint!("Paste the API key, then press Enter: ");
        let mut line = String::new();
        stdin.read_line(&mut line)?;
        Ok(line)
    } else {
        let mut all = String::new();
        stdin.lock().read_to_string(&mut all)?;
        Ok(all)
    }
}

/// Classify a provider error returned during `voxtype keys check` into one of
/// the shared state words ("Needs a key", "Key rejected", or "Check failed").
fn classify_check_error(message: &str) -> (&'static str, i32) {
    let lower = message.to_ascii_lowercase();
    if lower.contains("api key required")
        || lower.contains("no api key")
        || lower.contains("needs a key")
    {
        ("Needs a key", 2)
    } else if lower.contains("401")
        || lower.contains("403")
        || lower.contains("unauthorized")
        || lower.contains("forbidden")
        || lower.contains("authentication")
        || lower.contains("invalid api key")
        || lower.contains("invalid_api_key")
        || lower.contains("missing_permissions")
        || lower.contains("wrong region")
    {
        ("Key rejected", 2)
    } else {
        ("Check failed", 1)
    }
}

/// Build a temporary config to probe `target` with a short silent clip.
fn build_check_config(config: &Config, target: KeyTarget) -> Result<Config, String> {
    let mut probe = config.clone();
    match target {
        KeyTarget::Engine(engine, _) => {
            probe.engine = engine;
            if engine == TranscriptionEngine::Soniox {
                if let Some(ref mut sx) = probe.soniox {
                    sx.async_api = true;
                }
            }
            Ok(probe)
        }
        KeyTarget::Preset(preset) => {
            probe.engine = TranscriptionEngine::Whisper;
            probe.whisper.mode = Some(WhisperMode::Remote);
            if let Some(provider) = remote_provider(preset.id) {
                // Probe what a dictation uses: the endpoint, model and key
                // lookup of the preset, not leftovers from another server.
                probe.whisper.remote_provider = Some(provider.id.to_string());
                probe.whisper.remote_endpoint = None;
                probe.whisper.remote_path = None;
                probe.whisper.remote_model = None;
                probe.whisper.remote_api_key = None;
                probe.whisper.translate = false;
                if probe.whisper.remote_api_key_file.is_none() && preset.key.resolve(None).is_err()
                {
                    return Err(format!("{} API key required", preset.key.provider));
                }
                return Ok(probe);
            }
            if probe
                .whisper
                .remote_endpoint
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .is_none()
            {
                return Err(
                    "Set [whisper] remote_endpoint before checking your own server".to_string(),
                );
            }
            if let Ok(key) = preset.key.resolve(None) {
                probe.whisper.remote_api_key = Some(key.expose().to_string());
            }
            Ok(probe)
        }
    }
}

pub(crate) fn run(config: &Config, action: KeysAction) -> anyhow::Result<()> {
    match action {
        KeysAction::Set { engine, json } => {
            let target =
                resolve_target(&engine).unwrap_or_else(|why| fail(&why, 2, json, Some(&engine)));
            let spec = target.spec();
            let key = read_key().unwrap_or_else(|e| {
                fail(&format!("reading stdin: {e}"), 1, json, Some(target.id()))
            });
            let path = spec.save_default_with(&key, env).unwrap_or_else(|why| {
                use voxtype::config::credentials::SaveError;
                let code = if matches!(why, SaveError::Io(_)) {
                    1
                } else {
                    2
                };
                fail(&why.to_string(), code, json, Some(target.id()));
            });
            let key_file = target.configured_key_file(config);
            let overrides = spec.status_with(key_file, env).overrides_default_file;
            if json {
                let out = serde_json::json!({
                    "id": target.id(),
                    "provider": spec.provider,
                    "ok": true,
                    "saved": true,
                    "path": path.to_string_lossy(),
                    "overrides_default_file": overrides,
                });
                println!("{out}");
            } else {
                println!("Saved the {} key to {}", spec.provider, path.display());
                if let Some(winner) = overrides {
                    eprintln!(
                        "warning: {winner} is set and wins over this file. Remove it to use the saved key."
                    );
                }
            }
        }
        KeysAction::Remove { engine, json } => {
            let target =
                resolve_target(&engine).unwrap_or_else(|why| fail(&why, 2, json, Some(&engine)));
            let spec = target.spec();
            let removed = spec
                .remove_default_with(env)
                .unwrap_or_else(|why| fail(&why, 1, json, Some(target.id())));
            let key_file = target.configured_key_file(config);
            let status = spec.status_with(key_file, env);
            if json {
                let out = serde_json::json!({
                    "id": target.id(),
                    "provider": spec.provider,
                    "ok": true,
                    "removed": removed,
                    "still_ready": status.ready,
                    "from": status.from,
                });
                println!("{out}");
            } else {
                if removed {
                    println!("Removed the {} key file", spec.provider);
                } else {
                    println!("There is no {} key file", spec.provider);
                }
                if status.ready {
                    eprintln!(
                        "note: a {} key is still found, from {}",
                        spec.provider,
                        status.from.unwrap_or_default()
                    );
                }
            }
        }
        KeysAction::Check { engine, json } => {
            let target =
                resolve_target(&engine).unwrap_or_else(|why| fail(&why, 2, json, Some(&engine)));
            let spec = target.spec();
            let probe_config = build_check_config(config, target).unwrap_or_else(|why| {
                let (state, code) = classify_check_error(&why);
                if json {
                    println!(
                        "{}",
                        serde_json::json!({
                            "id": target.id(),
                            "provider": spec.provider,
                            "ok": false,
                            "state": state,
                            "error": why,
                        })
                    );
                    std::process::exit(code);
                }
                fail(&why, code, false, Some(target.id()));
            });
            let transcriber = voxtype::transcribe::create_transcriber(&probe_config)
                .unwrap_or_else(|err| {
                    let msg = err.to_string();
                    let (state, code) = classify_check_error(&msg);
                    if json {
                        println!(
                            "{}",
                            serde_json::json!({
                                "id": target.id(),
                                "provider": spec.provider,
                                "ok": false,
                                "state": state,
                                "error": msg,
                            })
                        );
                        std::process::exit(code);
                    }
                    fail(&msg, code, false, Some(target.id()));
                });
            // 0.5s of 16 kHz mono silence: minimal billed clip that exercises
            // authentication and region routing end-to-end.
            let silence = vec![0.0_f32; 8_000];
            match transcriber.transcribe(&silence) {
                Ok(_) => {
                    if json {
                        println!(
                            "{}",
                            serde_json::json!({
                                "id": target.id(),
                                "provider": spec.provider,
                                "ok": true,
                                "state": "Ready",
                                "message": format!("{} accepted the key.", spec.provider),
                            })
                        );
                    } else {
                        println!("{} accepted the key.", spec.provider);
                    }
                }
                Err(err) => {
                    let msg = err.to_string();
                    let (state, code) = classify_check_error(&msg);
                    if json {
                        println!(
                            "{}",
                            serde_json::json!({
                                "id": target.id(),
                                "provider": spec.provider,
                                "ok": false,
                                "state": state,
                                "error": msg,
                            })
                        );
                        std::process::exit(code);
                    }
                    fail(&msg, code, false, Some(target.id()));
                }
            }
        }
        KeysAction::Status { engine, json } => {
            let targets =
                match engine {
                    Some(name) => vec![resolve_target(&name)
                        .unwrap_or_else(|why| fail(&why, 2, json, Some(&name)))],
                    None => all_key_targets(),
                };
            let statuses: Vec<_> = targets
                .iter()
                .map(|target| {
                    let key_file = target.configured_key_file(config);
                    target.spec().status_with(key_file, env)
                })
                .collect();
            if json {
                println!("{}", serde_json::to_string_pretty(&statuses)?);
                return Ok(());
            }
            if statuses.is_empty() {
                println!("No engine in this build reads an API key file.");
            }
            for status in statuses {
                match (&status.source, &status.from) {
                    (Some(source), Some(from)) => {
                        println!("{:<12} key from {from} ({source})", status.id)
                    }
                    _ => println!(
                        "{:<12} no usable key: {}",
                        status.id,
                        status.problem.unwrap_or_default()
                    ),
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_target_accepts_presets_and_soniox() {
        for id in [
            "groq",
            "openai",
            "together",
            "mistral",
            "aiapi_network",
            "custom",
            "soniox",
        ] {
            let target = resolve_target(id).unwrap_or_else(|e| panic!("{id}: {e}"));
            assert_eq!(target.id(), id);
        }
        assert!(resolve_target("whisper").is_err());
        assert!(resolve_target("nonexistent").is_err());
    }

    /// The check once had its own endpoints, already ending in
    /// /audio/transcriptions, so the path was appended twice and a good
    /// key came back as a 404 (#1287).
    #[test]
    fn preset_check_probes_the_preset_and_not_leftover_settings() {
        for provider in voxtype::config::REMOTE_PROVIDERS {
            let mut config = Config::default();
            config.whisper.remote_endpoint = Some("https://old.example/v1".to_string());
            config.whisper.remote_path = Some("/old".to_string());
            config.whisper.remote_model = Some("old-model".to_string());
            config.whisper.remote_api_key = Some("old-key".to_string());
            config.whisper.remote_api_key_file = Some("/tmp/key".to_string());
            let target = resolve_target(provider.id).unwrap();
            let probe = build_check_config(&config, target).unwrap().whisper;
            assert_eq!(probe.mode, Some(WhisperMode::Remote), "{}", provider.id);
            assert_eq!(probe.remote_provider.as_deref(), Some(provider.id));
            assert_eq!(probe.remote_endpoint, None, "{}", provider.id);
            assert_eq!(probe.remote_path, None, "{}", provider.id);
            assert_eq!(probe.remote_model, None, "{}", provider.id);
            assert_eq!(probe.remote_api_key, None, "{}", provider.id);
        }
    }

    #[test]
    fn classify_check_error_maps_to_shared_state_words() {
        assert_eq!(
            classify_check_error("Groq API key required"),
            ("Needs a key", 2)
        );
        assert_eq!(
            classify_check_error("HTTP 401 Unauthorized: invalid api key"),
            ("Key rejected", 2)
        );
        assert_eq!(
            classify_check_error("connection timed out"),
            ("Check failed", 1)
        );
    }
}
