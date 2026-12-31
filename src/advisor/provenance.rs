//! Effective-setting provenance tracking for the Configuration Advisor (#1012).
//!
//! Reports each inspected setting alongside where its effective value came
//! from: `cli`, `env`, `config_file`, or `default`. Pure and side-effect-free.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value as Json};

use crate::config::{Config, TranscriptionEngine};

/// Where an effective setting's value came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SettingSource {
    Default,
    ConfigFile,
    Env,
    Cli,
}

impl SettingSource {
    pub const fn label(self) -> &'static str {
        match self {
            SettingSource::Default => "default",
            SettingSource::ConfigFile => "config file",
            SettingSource::Env => "environment",
            SettingSource::Cli => "CLI flag",
        }
    }
}

/// One effective setting reported by the advisor.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EffectiveSetting {
    pub key: String,
    pub value: Json,
    pub source: SettingSource,
    /// Specific env var name or CLI flag when `source` is `Env` or `Cli`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_detail: Option<String>,
}

/// Snapshot of CLI flags that override advisor-inspected settings.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CliOverrides {
    pub engine: Option<String>,
    pub model: Option<String>,
    pub language: Option<String>,
    pub output_mode: Option<String>,
    pub driver_order: Option<String>,
    pub gpu_isolation: Option<bool>,
    pub on_demand_loading: Option<bool>,
}

impl CliOverrides {
    /// Extract advisor-relevant overrides from parsed [`crate::Cli`].
    pub fn from_cli(cli: &crate::Cli) -> Self {
        let output_mode = if cli.clipboard {
            Some("--clipboard".to_string())
        } else if cli.paste {
            Some("--paste".to_string())
        } else {
            None
        };
        let gpu_isolation = cli.gpu_isolation.then_some(true);
        let on_demand_loading = cli.on_demand_loading.then_some(true);
        Self {
            engine: cli.engine.clone(),
            model: cli.model.clone(),
            language: cli.language.clone(),
            output_mode,
            driver_order: cli.driver.clone(),
            gpu_isolation,
            on_demand_loading,
        }
    }
}

fn toml_has_key(table: Option<&toml::Table>, dotted: &str) -> bool {
    let Some(mut cur) = table else {
        return false;
    };
    let parts: Vec<&str> = dotted.split('.').collect();
    for (idx, part) in parts.iter().enumerate() {
        let Some(val) = cur.get(*part) else {
            return false;
        };
        if idx + 1 == parts.len() {
            return true;
        }
        let Some(next) = val.as_table() else {
            return false;
        };
        cur = next;
    }
    false
}

fn resolve_source(
    dotted: &str,
    file_table: Option<&toml::Table>,
    env_vars: &[&str],
    env_lookup: &dyn Fn(&str) -> Option<String>,
    cli_flag: Option<&str>,
) -> (SettingSource, Option<String>) {
    if let Some(flag) = cli_flag {
        return (SettingSource::Cli, Some(flag.to_string()));
    }
    for &var in env_vars {
        if let Some(val) = env_lookup(var) {
            if !val.trim().is_empty() {
                return (SettingSource::Env, Some(var.to_string()));
            }
        }
    }
    if toml_has_key(file_table, dotted) {
        return (SettingSource::ConfigFile, None);
    }
    (SettingSource::Default, None)
}

/// Compute provenance for all advisor-inspected effective settings.
///
/// Pure function: takes the resolved [`Config`], the parsed raw TOML table
/// from disk (if a config file exists), an env-lookup closure, and any CLI
/// overrides.
pub fn collect_effective_settings(
    config: &Config,
    file_table: Option<&toml::Table>,
    env_lookup: &dyn Fn(&str) -> Option<String>,
    cli: &CliOverrides,
) -> Vec<EffectiveSetting> {
    let mut out = Vec::new();

    // 1. engine
    let (src, detail) = resolve_source(
        "engine",
        file_table,
        &["VOXTYPE_ENGINE"],
        env_lookup,
        cli.engine.as_deref().map(|_| "--engine"),
    );
    out.push(EffectiveSetting {
        key: "engine".into(),
        value: json!(config.engine.name()),
        source: src,
        source_detail: detail,
    });

    // 2. active model (<engine>.model)
    let engine_name = config.engine.name();
    let model_key = format!("{engine_name}.model");
    let model_env: &[&str] = match config.engine {
        TranscriptionEngine::Whisper => &["VOXTYPE_MODEL", "VOXTYPE_WHISPER_MODEL"],
        TranscriptionEngine::Parakeet => &["VOXTYPE_MODEL", "VOXTYPE_PARAKEET_MODEL"],
        TranscriptionEngine::Cohere => &["VOXTYPE_MODEL", "VOXTYPE_COHERE_MODEL"],
        TranscriptionEngine::Gguf => &["VOXTYPE_GGUF_MODEL", "VOXTYPE_MODEL"],
        TranscriptionEngine::TinyAsr => &["VOXTYPE_TINYASR_MODEL", "VOXTYPE_MODEL"],
        TranscriptionEngine::OpenVino => &["VOXTYPE_OPENVINO_MODEL", "VOXTYPE_MODEL"],
        _ => &["VOXTYPE_MODEL"],
    };
    let (src, detail) = resolve_source(
        &model_key,
        file_table,
        model_env,
        env_lookup,
        cli.model.as_deref().map(|_| "--model"),
    );
    out.push(EffectiveSetting {
        key: model_key,
        value: json!(config.model_name()),
        source: src,
        source_detail: detail,
    });

    // 3. active language
    let lang_key = match config.engine {
        TranscriptionEngine::Whisper => "whisper.language",
        TranscriptionEngine::Cohere => "cohere.language",
        TranscriptionEngine::Gguf => "gguf.language",
        TranscriptionEngine::TinyAsr => "tinyasr.language",
        _ => "text.language",
    };
    let lang_env: &[&str] = match config.engine {
        TranscriptionEngine::Gguf => &["VOXTYPE_GGUF_LANGUAGE", "VOXTYPE_LANGUAGE"],
        TranscriptionEngine::TinyAsr => &["VOXTYPE_TINYASR_LANGUAGE", "VOXTYPE_LANGUAGE"],
        _ => &["VOXTYPE_LANGUAGE"],
    };
    let (src, detail) = resolve_source(
        lang_key,
        file_table,
        lang_env,
        env_lookup,
        cli.language.as_deref().map(|_| "--language"),
    );
    let lang_value = config
        .active_language()
        .or_else(|| config.text.declared_language())
        .unwrap_or("auto");
    out.push(EffectiveSetting {
        key: lang_key.into(),
        value: json!(lang_value),
        source: src,
        source_detail: detail,
    });

    // 4. output.mode
    let (src, detail) = resolve_source(
        "output.mode",
        file_table,
        &["VOXTYPE_OUTPUT_MODE"],
        env_lookup,
        cli.output_mode.as_deref(),
    );
    out.push(EffectiveSetting {
        key: "output.mode".into(),
        value: json!(format!("{:?}", config.output.mode).to_ascii_lowercase()),
        source: src,
        source_detail: detail,
    });

    // 5. output.driver_order
    let (src, detail) = resolve_source(
        "output.driver_order",
        file_table,
        &["VOXTYPE_DRIVER_ORDER"],
        env_lookup,
        cli.driver_order.as_deref().map(|_| "--driver"),
    );
    let driver_order_val = match &config.output.driver_order {
        Some(list) => json!(list.iter().map(|d| d.to_string()).collect::<Vec<_>>()),
        None => Json::Null,
    };
    out.push(EffectiveSetting {
        key: "output.driver_order".into(),
        value: driver_order_val,
        source: src,
        source_detail: detail,
    });

    // 6. whisper.gpu_isolation
    let (src, detail) = resolve_source(
        "whisper.gpu_isolation",
        file_table,
        &["VOXTYPE_GPU_ISOLATION"],
        env_lookup,
        cli.gpu_isolation.map(|v| {
            if v {
                "--gpu-isolation"
            } else {
                "--no-gpu-isolation"
            }
        }),
    );
    out.push(EffectiveSetting {
        key: "whisper.gpu_isolation".into(),
        value: json!(config.whisper.gpu_isolation),
        source: src,
        source_detail: detail,
    });

    // 7. whisper.on_demand_loading
    let (src, detail) = resolve_source(
        "whisper.on_demand_loading",
        file_table,
        &["VOXTYPE_ON_DEMAND_LOADING"],
        env_lookup,
        cli.on_demand_loading.map(|v| {
            if v {
                "--on-demand-loading"
            } else {
                "--no-on-demand-loading"
            }
        }),
    );
    out.push(EffectiveSetting {
        key: "whisper.on_demand_loading".into(),
        value: json!(config.whisper.on_demand_loading),
        source: src,
        source_detail: detail,
    });

    // 8. GGUF backend (when active engine uses GGUF)
    if let Some((gguf_key, gguf_val)) = active_gguf_backend_setting(config) {
        let (src, detail) = resolve_source(
            gguf_key,
            file_table,
            &["VOXTYPE_GGUF_BACKEND"],
            env_lookup,
            None,
        );
        out.push(EffectiveSetting {
            key: gguf_key.into(),
            value: json!(gguf_val),
            source: src,
            source_detail: detail,
        });
    }

    // 9. inference.device (if set or defaulted)
    let (src, detail) = resolve_source(
        "inference.device",
        file_table,
        &["VOXTYPE_INFERENCE_DEVICE"],
        env_lookup,
        None,
    );
    out.push(EffectiveSetting {
        key: "inference.device".into(),
        value: json!(config.inference.device),
        source: src,
        source_detail: detail,
    });

    // 10. inference.gpu_release
    let (src, detail) = resolve_source(
        "inference.gpu_release",
        file_table,
        &["VOXTYPE_GPU_RELEASE"],
        env_lookup,
        None,
    );
    out.push(EffectiveSetting {
        key: "inference.gpu_release".into(),
        value: json!(config.inference.gpu_release),
        source: src,
        source_detail: detail,
    });

    out
}

/// Active engine's `gguf_backend` key and value, when applicable.
pub fn active_gguf_backend_setting(config: &Config) -> Option<(&'static str, String)> {
    match config.engine {
        TranscriptionEngine::Parakeet => Some((
            "parakeet.gguf_backend",
            config
                .parakeet
                .as_ref()
                .map(|p| p.gguf_backend.clone())
                .unwrap_or_else(|| "auto".to_string()),
        )),
        TranscriptionEngine::Cohere => Some((
            "cohere.gguf_backend",
            config
                .cohere
                .as_ref()
                .map(|c| c.gguf_backend.clone())
                .unwrap_or_else(|| "auto".to_string()),
        )),
        TranscriptionEngine::Gguf => Some((
            "gguf.gguf_backend",
            config
                .gguf
                .as_ref()
                .map(|g| g.gguf_backend.clone())
                .unwrap_or_else(|| "auto".to_string()),
        )),
        _ => None,
    }
}
