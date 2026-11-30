//! `voxtype keys set|remove|status`: the default key file of each cloud
//! engine that reads its API key through the shared resolver
//! (`voxtype::config::credentials`). Never prints or logs a key.

use std::io::{IsTerminal, Read};

use voxtype::cli::KeysAction;
use voxtype::config::{credentials::KeySpec, Config, EngineLocation, TranscriptionEngine};

/// Print `message` and exit with `code`: 2 for anything the command can fix,
/// 1 for filesystem errors.
fn fail(message: &str, code: i32) -> ! {
    eprintln!("error: {message}");
    std::process::exit(code);
}

/// Every engine that reads a key through the resolver, in declaration order.
fn key_engines() -> Vec<(TranscriptionEngine, &'static KeySpec)> {
    use strum::IntoEnumIterator;
    TranscriptionEngine::iter()
        .filter_map(|engine| engine.info().key.map(|spec| (engine, spec)))
        .collect()
}

/// The resolver spec of `name`, or why it has no key file.
fn key_spec(name: &str) -> Result<(TranscriptionEngine, &'static KeySpec), String> {
    let Ok(engine) = name.trim().parse::<TranscriptionEngine>() else {
        return Err(format!(
            "Unknown engine '{name}'. Engines with a key file: {}",
            listed()
        ));
    };
    if let Some(spec) = engine.info().key {
        return Ok((engine, spec));
    }
    let info = engine.info();
    Err(match (engine, info.location) {
        (TranscriptionEngine::Soniox, _) => {
            "Soniox reads its key from SONIOX_API_KEY or [soniox] api_key, not from a key file"
                .to_string()
        }
        (_, EngineLocation::Local) => {
            format!(
                "{} runs on this machine and takes no API key",
                info.display_name
            )
        }
        (_, EngineLocation::Cloud) => format!("{} takes no key file", info.display_name),
    })
}

fn listed() -> String {
    let names: Vec<&str> = key_engines().iter().map(|(e, _)| e.name()).collect();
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

pub(crate) fn run(config: &Config, action: KeysAction) -> anyhow::Result<()> {
    match action {
        KeysAction::Set { engine } => {
            let (engine, spec) = key_spec(&engine).unwrap_or_else(|why| fail(&why, 2));
            let key = read_key().unwrap_or_else(|e| fail(&format!("reading stdin: {e}"), 1));
            let path = spec.save_default_with(&key, env).unwrap_or_else(|why| {
                use voxtype::config::credentials::SaveError;
                let code = if matches!(why, SaveError::Io(_)) {
                    1
                } else {
                    2
                };
                fail(&why.to_string(), code)
            });
            println!("Saved the {} key to {}", spec.provider, path.display());
            let key_file = config.section(engine).and_then(|s| s.api_key_file());
            if let Some(winner) = spec.status_with(key_file, env).overrides_default_file {
                eprintln!(
                    "warning: {winner} is set and wins over this file. Remove it to use the saved key."
                );
            }
        }
        KeysAction::Remove { engine } => {
            let (engine, spec) = key_spec(&engine).unwrap_or_else(|why| fail(&why, 2));
            match spec.remove_default_with(env) {
                Ok(true) => println!("Removed the {} key file", spec.provider),
                Ok(false) => println!("There is no {} key file", spec.provider),
                Err(why) => fail(&why, 1),
            }
            let key_file = config.section(engine).and_then(|s| s.api_key_file());
            let status = spec.status_with(key_file, env);
            if status.ready {
                eprintln!(
                    "note: a {} key is still found, from {}",
                    spec.provider,
                    status.from.unwrap_or_default()
                );
            }
        }
        KeysAction::Status { engine, json } => {
            let engines = match engine {
                Some(name) => vec![key_spec(&name).unwrap_or_else(|why| fail(&why, 2))],
                None => key_engines(),
            };
            let statuses: Vec<_> = engines
                .iter()
                .map(|(engine, spec)| {
                    let key_file = config.section(*engine).and_then(|s| s.api_key_file());
                    spec.status_with(key_file, env)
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
