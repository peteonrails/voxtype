//! Exercise the same CLI/schema boundary used by graphical settings clients.

mod common;

use std::path::Path;
use std::process::Command;

const CASES: [(&str, &str, &str); 2] = [
    (
        "cohere",
        "cohere-transcribe-03-2026-Q4_K_M.gguf",
        "cohere-transcribe-q4f16",
    ),
    (
        "parakeet",
        "parakeet-ultra-Q4_K_M.gguf",
        "/models/parakeet-migraphx",
    ),
];

fn invoke(dir: &Path, args: &[&str]) -> std::process::Output {
    invoke_with_worker(dir, "worker-fixture", args)
}

/// `worker` names the fixture as a packaged worker would be named, so the
/// worker's backends are read from its name as for an installed one.
fn invoke_with_worker(dir: &Path, worker: &str, args: &[&str]) -> std::process::Output {
    let worker = dir.join(worker);
    common::write_script(&worker, "#!/bin/sh\nexit 99\n");
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_voxtype"));
    // Never a real display: a build with the GTK windows would open them.
    cmd.env_remove("DISPLAY").env_remove("WAYLAND_DISPLAY");
    for (key, _) in std::env::vars_os() {
        if key.to_string_lossy().starts_with("VOXTYPE_") {
            cmd.env_remove(key);
        }
    }
    cmd.env("HOME", dir.join("home"))
        .env("XDG_CONFIG_HOME", dir.join("config"))
        .env("XDG_DATA_HOME", dir.join("data"))
        .env("XDG_RUNTIME_DIR", dir.join("runtime"))
        .env("VOXTYPE_RUNTIME", "legacy")
        .env("VOXTYPE_GGUF_WORKER", worker)
        .arg("--config")
        .arg(dir.join("config.toml"))
        .args(args)
        .output()
        .unwrap()
}

fn cli(dir: &Path, args: &[&str]) -> String {
    let result = invoke(dir, args);
    assert!(
        result.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&result.stderr)
    );
    String::from_utf8(result.stdout).unwrap()
}

#[test]
fn fresh_cli_selection_and_schema_agree_on_gguf_defaults() {
    for (engine, expected, _) in CASES {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("config.toml"), "# Fresh config\n").unwrap();
        let models: serde_json::Value =
            serde_json::from_str(&cli(dir.path(), &["info", "models", "--json"])).unwrap();
        assert_eq!(models["engines"][engine]["default"], expected);
        let schema: serde_json::Value =
            serde_json::from_str(&cli(dir.path(), &["config", "schema", "--json"])).unwrap();
        let key = format!("{engine}.model");
        let field = schema["keys"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| f["key"] == key)
            .unwrap();
        assert_eq!(field["value"], expected);
        assert_eq!(field["compiled"], true);
        // Sparse size/header fixture is only for persistence, never inference.
        let store = dir.path().join("data/voxtype/models");
        std::fs::create_dir_all(&store).unwrap();
        let mut file = std::fs::File::create(store.join(expected)).unwrap();
        file.set_len(if engine == "cohere" {
            1_558_162_944
        } else {
            486_280_096
        })
        .unwrap();
        use std::io::Write;
        file.write_all(b"GGUF").unwrap();
        cli(dir.path(), &["config", "set", "engine", engine]);
        let source = std::fs::read_to_string(dir.path().join("config.toml")).unwrap();
        let saved: toml::Value = toml::from_str(&source).unwrap();
        assert_eq!(saved["engine"].as_str(), Some(engine));
        assert_eq!(saved[engine]["model"].as_str(), Some(expected));
        assert_eq!(cli(dir.path(), &["config", "get", &key]).trim(), expected);
        // Setting a sibling through the schema must not replace the model.
        cli(
            dir.path(),
            &["config", "set", &format!("{engine}.threads"), "2"],
        );
        assert_eq!(cli(dir.path(), &["config", "get", &key]).trim(), expected);
    }
}

#[test]
fn streaming_intent_is_not_silently_downgraded_to_batch_gguf() {
    let dir = tempfile::tempdir().unwrap();
    let model = dir.path().join("custom.gguf");
    std::fs::write(&model, b"GGUFfixture for selection, never inference").unwrap();
    let path = dir.path().join("config.toml");
    let source = format!(
        "# keep streaming intent\nengine = \"whisper\"\n[gguf]\nmodel = {:?}\narchitecture = \"gigaam\"\nstreaming = true\n",
        model.to_str().unwrap()
    );
    std::fs::write(&path, &source).unwrap();
    for args in [
        vec!["config", "set", "engine", "gguf"],
        vec!["config", "set", "gguf.model", model.to_str().unwrap()],
    ] {
        let result = invoke(dir.path(), &args);
        assert!(
            !result.status.success(),
            "streaming GGUF selection was silently accepted"
        );
        assert!(String::from_utf8_lossy(&result.stderr).contains("streaming"));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), source);
    }
}

#[test]
fn validate_selection_rejects_streaming_gguf_even_without_restart_flag() {
    let dir = tempfile::tempdir().unwrap();
    let model = dir.path().join("custom.gguf");
    std::fs::write(&model, b"GGUFfixture for selection, never inference").unwrap();
    let path = dir.path().join("config.toml");
    let source = format!(
        "engine = \"gguf\"\n[gguf]\nmodel = {:?}\narchitecture = \"gigaam\"\nstreaming = true\n",
        model.to_str().unwrap()
    );
    std::fs::write(&path, &source).unwrap();
    let result = invoke(dir.path(), &["config", "validate-selection"]);
    assert!(
        !result.status.success(),
        "incompatible streaming selection reported ready"
    );
    assert!(String::from_utf8_lossy(&result.stderr).contains("streaming"));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), source);
}

#[test]
fn parakeet_gguf_accepts_native_streaming_in_v2() {
    let dir = tempfile::tempdir().unwrap();
    let model = dir.path().join("custom.gguf");
    std::fs::write(&model, b"GGUFfixture for selection, never inference").unwrap();
    let path = dir.path().join("config.toml");
    let source = format!(
        "engine = \"parakeet\"\n[parakeet]\nmodel = {:?}\nstreaming = true\n",
        model.to_str().unwrap()
    );
    std::fs::write(&path, &source).unwrap();
    let result = invoke(dir.path(), &["config", "validate-selection"]);
    assert!(
        result.status.success(),
        "2.0 native Parakeet GGUF streaming must validate cleanly: {}",
        String::from_utf8_lossy(&result.stderr)
    );
}

#[test]
fn moonshine_streaming_gguf_accepts_streaming_and_reports_capability() {
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path().join("data/voxtype/models");
    std::fs::create_dir_all(&store).unwrap();
    let model_name = "moonshine-streaming-small-Q8_0.gguf";
    let mut file = std::fs::File::create(store.join(model_name)).unwrap();
    file.set_len(198_506_848).unwrap();
    use std::io::Write;
    file.write_all(b"GGUF").unwrap();

    let path = dir.path().join("config.toml");
    std::fs::write(
        &path,
        format!(
            "engine = \"gguf\"\n[gguf]\nmodel = {:?}\narchitecture = \"moonshine_streaming\"\nlanguage = \"en\"\nstreaming = true\n",
            model_name
        ),
    )
    .unwrap();

    let result = invoke(dir.path(), &["config", "validate-selection"]);
    assert!(
        result.status.success(),
        "Moonshine Streaming Small with streaming = true must validate cleanly: {}",
        String::from_utf8_lossy(&result.stderr)
    );

    let models: serde_json::Value =
        serde_json::from_str(&cli(dir.path(), &["info", "models", "--json"])).unwrap();
    let gguf_models = models["engines"]["gguf"]["models"].as_array().unwrap();
    let ms = gguf_models
        .iter()
        .find(|m| m["name"] == model_name)
        .expect("moonshine-streaming-small in info models --json");
    assert_eq!(ms["supports_streaming"], true);
    assert_eq!(ms["streaming_capability"], "streaming + offline");

    let base = gguf_models
        .iter()
        .find(|m| m["name"] == "moonshine-base-Q8_0.gguf")
        .expect("moonshine-base in info models --json");
    assert_eq!(base["supports_streaming"], false);
    assert_eq!(base["streaming_capability"], "offline only");
}

/// voxtype-bin-rc left /usr/bin/voxtype on voxtype-avx512, whose worker has
#[test]
fn legacy_cli_selection_and_schema_do_not_migrate_explicit_models() {
    for (engine, _, model) in CASES {
        let dir = tempfile::tempdir().unwrap();
        let source = format!("# Explicit legacy configuration\nengine = \"{engine}\"\n[{engine}]\nmodel = \"{model}\" # pinned\nthreads = 6\non_demand_loading = true\n");
        let path = dir.path().join("config.toml");
        std::fs::write(&path, &source).unwrap();
        let result = invoke(dir.path(), &["config", "set", "engine", engine]);
        assert!(
            !result.status.success(),
            "uninstalled or unsupported legacy model must not be committed"
        );
        let schema: serde_json::Value =
            serde_json::from_str(&cli(dir.path(), &["config", "schema", "--json"])).unwrap();
        let key = format!("{engine}.model");
        let field = schema["keys"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| f["key"] == key)
            .unwrap();
        assert_eq!(field["value"], model);
        assert_eq!(cli(dir.path(), &["config", "get", &key]).trim(), model);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), source);
    }
}
