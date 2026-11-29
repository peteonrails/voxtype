//! `voxtype setup remote`: pick a hosted speech-to-text provider preset.
//!
//! Writes `[whisper] mode = "remote"` and `remote_provider` through the same
//! path as `voxtype config set`, and explains where the API key goes. It
//! never asks for the key itself, so the key never passes through a prompt,
//! the shell history or config.toml unless the user puts it there.

use std::path::PathBuf;

use crate::config::{remote_provider, Config, RemoteProvider, WhisperMode, REMOTE_PROVIDERS};
use crate::config_set;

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
    super::print_success(&format!(
        "Whisper now uses {} ({}) in {}",
        preset.name,
        preset.endpoint,
        written.display()
    ));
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
    println!("  install -d -m 700 ~/.config/voxtype/keys");
    println!("  install -m 600 /dev/null ~/.config/voxtype/keys/{}", p.id);
    println!("  $EDITOR ~/.config/voxtype/keys/{}", p.id);
    println!(
        "Create the key in your account with the provider ({}).",
        p.docs_url
    );
}
