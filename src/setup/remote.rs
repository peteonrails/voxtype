//! `voxtype setup remote`: pick a hosted speech-to-text provider preset.
//!
//! Writes `[whisper] mode = "remote"` and `remote_provider` through the same
//! path as `voxtype config set`, and explains where the API key goes. It
//! never asks for the key itself, so the key never passes through a prompt,
//! the shell history or config.toml unless the user puts it there.

use std::path::PathBuf;

use crate::config::{
    remote_provider, Config, RemoteProvider, TranscriptionEngine, WhisperMode, REMOTE_PROVIDERS,
};
use crate::config_set;

/// Every preset as JSON, for `voxtype info presets --json` and the
/// `remote_presets` array of `voxtype config schema --json`.
pub fn presets_json(config: &Config) -> serde_json::Value {
    serde_json::Value::Array(
        REMOTE_PROVIDERS
            .iter()
            .map(|p| preset_json(p, config))
            .collect(),
    )
}

/// One preset as JSON. `ready` and `credentials` answer as if the preset
/// were selected with the rest of `config` unchanged. The key itself is
/// never included. Fields are documented under `remote_provider` in
/// docs/CONFIGURATION.md and are only ever added to, never renamed.
pub fn preset_json(p: &'static RemoteProvider, config: &Config) -> serde_json::Value {
    let status = crate::transcribe::remote::preset_key_status(&config.whisper, p);
    let selected = config
        .whisper
        .remote_provider
        .as_deref()
        .and_then(remote_provider)
        .is_some_and(|s| s.id == p.id);
    let active = selected
        && config.engine == TranscriptionEngine::Whisper
        && config.whisper.effective_mode() == WhisperMode::Remote;
    serde_json::json!({
        "id": p.id,
        "display_name": p.name,
        "location": "cloud",
        "endpoint": p.endpoint,
        "model": p.model,
        "translation_model": p.translation_model,
        "docs_url": p.docs_url,
        "env_vars": p.key_env,
        "key_file": crate::transcribe::remote::preset_default_key_file(p)
            .map(|path| path.to_string_lossy().into_owned()),
        "systemd_credential": format!("voxtype-{}-api-key", p.id),
        "credentials": match &status {
            Ok(source) => format!("key from {source}"),
            Err(why) => format!("no usable API key: {why}"),
        },
        "ready": status.is_ok(),
        "selected": selected,
        "active": active,
    })
}

/// Print every preset with its endpoint, default model and key variable.
pub fn list() {
    println!("Remote speech-to-text providers\n");
    for p in REMOTE_PROVIDERS {
        println!("  {:<10} {}", p.id, p.name);
        println!("             endpoint: {}", p.endpoint);
        println!("             model:    {}", p.model);
        println!("             API key:  {}", p.api_key_env());
        println!("             docs:     {}", p.docs_url);
    }
    println!();
    println!("Use one with: voxtype setup remote --provider <name>");
    println!("Your audio is sent to the provider you pick and billed to your account there.");
}

/// Switch Whisper to remote mode with `id`'s preset.
pub fn enable(path: PathBuf, id: &str) -> anyhow::Result<()> {
    let preset = remote_provider(id).ok_or_else(|| anyhow::anyhow!("unknown provider '{id}'"))?;
    let mut written = None;
    for (key, value) in [
        ("engine", "whisper"),
        ("whisper.mode", "remote"),
        ("whisper.remote_provider", preset.id),
    ] {
        let out = config_set::set_key(path.clone(), key, value)
            .map_err(|e| anyhow::anyhow!("could not set {key}: {e}"))?;
        written = Some(out.path);
    }
    let written = written.unwrap_or(path);
    let existing_endpoint = crate::config::load_config(Some(&written))
        .ok()
        .and_then(|c| c.whisper.remote_endpoint)
        .filter(|e| !e.trim().is_empty());
    let effective = existing_endpoint.as_deref().unwrap_or(preset.endpoint);
    super::print_success(&format!(
        "Whisper now uses {} ({}) in {}",
        preset.name,
        effective,
        written.display()
    ));
    if let Some(ep) = existing_endpoint {
        super::print_info(&format!(
            "Note: [whisper] remote_endpoint is set to {ep}, which overrides {}'s default URL ({}). \
             Unset remote_endpoint if you want requests to go directly to {}.",
            preset.name, preset.endpoint, preset.name
        ));
    }
    println!();
    print_key_instructions(preset);
    println!();
    println!(
        "Settings you set yourself (remote_endpoint, remote_model) still win over the preset."
    );
    println!("Restart voxtype to apply: systemctl --user restart voxtype");
    Ok(())
}

/// Switch Whisper back to local transcription. The preset stays in the
/// config so `--provider` is not needed to switch back.
pub fn disable(path: PathBuf) -> anyhow::Result<()> {
    let out = config_set::set_key(path, "whisper.mode", "local")
        .map_err(|e| anyhow::anyhow!("could not set whisper.mode: {e}"))?;
    super::print_success(&format!(
        "Whisper transcribes locally again ({})",
        out.path.display()
    ));
    println!("Restart voxtype to apply: systemctl --user restart voxtype");
    Ok(())
}

/// Show what remote mode would use, and where the key would come from.
/// The key itself is never printed.
pub fn show_status(config: &Config) {
    let w = &config.whisper;
    println!("Remote transcription\n");
    let mode = w.effective_mode();
    if mode == WhisperMode::Remote {
        super::print_success("Whisper mode: remote");
    } else {
        super::print_info(&format!(
            "Whisper mode: {} (remote settings below are not in use)",
            match mode {
                WhisperMode::Local => "local",
                WhisperMode::Remote => "remote",
                WhisperMode::Cli => "cli",
                WhisperMode::Ctranslate2 => "ctranslate2",
            }
        ));
    }
    let preset = w
        .remote_provider
        .as_deref()
        .map(|id| (id, remote_provider(id)));
    match preset {
        None => println!("  Provider: custom (no preset)"),
        Some((_, Some(p))) => println!("  Provider: {} ({})", p.name, p.id),
        Some((id, None)) => super::print_failure(&format!(
            "Provider: '{id}' is not a known preset (see voxtype setup remote --list)"
        )),
    }
    let preset = preset.and_then(|(_, p)| p);
    let endpoint = w
        .remote_endpoint
        .as_deref()
        .or(preset.map(|p| p.endpoint))
        .unwrap_or("(unset)");
    let model = w
        .remote_model
        .as_deref()
        .or(preset.map(|p| p.model))
        .unwrap_or("whisper-1");
    println!("  Endpoint: {endpoint}");
    println!("  Model:    {model}");
    println!("  API key:  {}", key_source(config, preset));
}

/// Whether the remote transcriber can be built, which covers the endpoint,
/// the preset and the key. Environment variables are read in this shell;
/// the voxtype service sees its own environment.
fn key_source(config: &Config, _preset: Option<&RemoteProvider>) -> String {
    match crate::transcribe::remote::RemoteTranscriber::new(&config.whisper) {
        Ok(_) => "found (environment checked in this shell)".to_string(),
        Err(e) => format!("problem: {e}"),
    }
}

fn print_key_instructions(p: &RemoteProvider) {
    let upper = p.id.to_ascii_uppercase();
    println!("API key: voxtype looks for it in this order and uses the first it finds:");
    println!("  1. VOXTYPE_{upper}_API_KEY");
    println!("  2. {}", p.api_key_env());
    println!("  3. the file named by [whisper] remote_api_key_file");
    println!(
        "  4. $CREDENTIALS_DIRECTORY/voxtype-{}-api-key (systemd LoadCredential=)",
        p.id
    );
    println!("  5. ~/.config/voxtype/keys/{}", p.id);
    println!("An explicit [whisper] remote_api_key or VOXTYPE_WHISPER_API_KEY still comes first.");
    println!();
    println!("The simplest way keeps the key out of config.toml and needs no other setting:");
    println!(
        "  KEY_FILE=\"${{XDG_CONFIG_HOME:-$HOME/.config}}/voxtype/keys/{}\"",
        p.id
    );
    println!("  install -d -m 700 \"$(dirname \"$KEY_FILE\")\"");
    println!("  (umask 077; touch \"$KEY_FILE\") && $EDITOR \"$KEY_FILE\"");
    println!(
        "Create the key in your account with the provider ({}).",
        p.docs_url
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presets_json_lists_every_preset_without_the_key() {
        let mut config = Config {
            engine: TranscriptionEngine::Whisper,
            whisper: crate::config::WhisperConfig {
                mode: Some(WhisperMode::Remote),
                remote_provider: Some("groq".to_string()),
                remote_endpoint: Some("https://proxy.example.com/v1".to_string()),
                remote_api_key: Some("sk-secret-in-config".to_string()),
                ..Default::default()
            },
            ..Default::default()
        };

        let doc = presets_json(&config);
        let list = doc.as_array().unwrap();
        assert_eq!(list.len(), REMOTE_PROVIDERS.len());
        for entry in list {
            for field in [
                "id",
                "display_name",
                "endpoint",
                "model",
                "docs_url",
                "credentials",
                "systemd_credential",
            ] {
                assert!(entry[field].is_string(), "{field} in {entry}");
            }
            assert_eq!(entry["location"], "cloud");
            assert!(entry["env_vars"].is_array());
            assert!(entry["ready"].is_boolean());
            assert!(!entry.to_string().contains("sk-secret"), "{entry}");
        }
        let groq = &list[0];
        assert_eq!(groq["id"], "groq");
        assert_eq!(groq["env_vars"][1], "GROQ_API_KEY");
        assert_eq!(groq["ready"], true);
        assert_eq!(groq["credentials"], "key from [whisper] remote_api_key");
        assert_eq!(groq["selected"], true);
        assert_eq!(groq["active"], true);
        assert_eq!(list[1]["selected"], false);
        assert_eq!(list[1]["active"], false);
        assert!(
            list[1]["translation_model"].is_null(),
            "openai can't translate"
        );

        config.whisper.mode = Some(WhisperMode::Local);
        let groq = preset_json(&REMOTE_PROVIDERS[0], &config);
        assert_eq!(groq["selected"], true);
        assert_eq!(groq["active"], false);
    }

    #[cfg(unix)]
    #[test]
    fn non_utf8_key_file_path_serializes_without_panicking() {
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt;
        let path = PathBuf::from(OsStr::from_bytes(b"/tmp/bad-\xff-home/voxtype/keys/groq"));
        let val = serde_json::json!({
            "key_file": Some(path).map(|p| p.to_string_lossy().into_owned()),
        });
        assert!(val["key_file"].is_string());
    }
}
