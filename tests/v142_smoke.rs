use std::fs;
use std::io::Write;
use std::process::{Command, Stdio};

fn voxtype_bin() -> &'static str {
    env!("CARGO_BIN_EXE_voxtype")
}

#[test]
fn learn_from_stdin_teaches_replacement_and_preserves_comments() {
    let tmp = tempfile::tempdir().unwrap();
    let rt_dir = tmp.path().join("run");
    let cfg_dir = tmp.path().join("config").join("voxtype");
    fs::create_dir_all(rt_dir.join("voxtype")).unwrap();
    fs::create_dir_all(&cfg_dir).unwrap();

    let cfg_path = cfg_dir.join("config.toml");
    fs::write(
        &cfg_path,
        "# User comment must survive\n[text]\nspoken_punctuation = false\n",
    )
    .unwrap();
    fs::write(
        rt_dir.join("voxtype").join("last-transcript"),
        "I use foxtype every day.",
    )
    .unwrap();

    let mut child = Command::new(voxtype_bin())
        .args(["--config"])
        .arg(&cfg_path)
        .args(["learn", "--from-stdin"])
        .env("XDG_RUNTIME_DIR", &rt_dir)
        .env("XDG_CONFIG_HOME", tmp.path().join("config"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();

    child
        .stdin
        .take()
        .unwrap()
        .write_all(b"I use voxtype every day.\n")
        .unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(
        out.status.success(),
        "learn failed: stdout={} stderr={}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );

    let saved = fs::read_to_string(&cfg_path).unwrap();
    assert!(saved.contains("# User comment must survive"));
    assert!(saved.contains("[text.replacements]"));
    assert!(saved.contains("foxtype = \"voxtype\""));
}

#[test]
fn learn_from_stdin_rejects_unrelated_text() {
    let tmp = tempfile::tempdir().unwrap();
    let rt_dir = tmp.path().join("run");
    let cfg_dir = tmp.path().join("config").join("voxtype");
    fs::create_dir_all(rt_dir.join("voxtype")).unwrap();
    fs::create_dir_all(&cfg_dir).unwrap();

    let cfg_path = cfg_dir.join("config.toml");
    fs::write(&cfg_path, "[text]\n").unwrap();
    fs::write(
        rt_dir.join("voxtype").join("last-transcript"),
        "alpha beta gamma delta",
    )
    .unwrap();

    let mut child = Command::new(voxtype_bin())
        .args(["--config"])
        .arg(&cfg_path)
        .args(["learn", "--from-stdin"])
        .env("XDG_RUNTIME_DIR", &rt_dir)
        .env("XDG_CONFIG_HOME", tmp.path().join("config"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();

    child
        .stdin
        .take()
        .unwrap()
        .write_all(b"completely different unrelated sentence\n")
        .unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(
        !out.status.success(),
        "unrelated text must exit non-zero, got stdout={}",
        String::from_utf8_lossy(&out.stdout)
    );
}

#[test]
fn setup_model_list_groups_models_across_engines() {
    let tmp = tempfile::tempdir().unwrap();
    let data_home = tmp.path().join("data");
    let models_dir = data_home.join("voxtype").join("models");
    fs::create_dir_all(&models_dir).unwrap();

    // Whisper model fixture (valid ggml magic header)
    let mut whisper = b"lmgg".to_vec();
    whisper.extend_from_slice(&[0u8; 60]);
    fs::write(models_dir.join("ggml-base.en.bin"), whisper).unwrap();
    // Parakeet GGUF model fixture (valid GGUF header + catalog size)
    let mut parakeet = fs::File::create(models_dir.join("parakeet-ultra-Q8_0.gguf")).unwrap();
    parakeet.set_len(740_363_168).unwrap();
    parakeet.write_all(b"GGUF").unwrap();

    let out = Command::new(voxtype_bin())
        .args(["setup", "model", "--list"])
        .env("XDG_DATA_HOME", &data_home)
        .env("XDG_CONFIG_HOME", tmp.path().join("config"))
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "setup model --list failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        stdout.contains("Whisper:"),
        "missing Whisper heading:\n{stdout}"
    );
    assert!(stdout.contains("base.en"), "missing base.en:\n{stdout}");
    assert!(
        stdout.contains("Parakeet:"),
        "missing Parakeet heading:\n{stdout}"
    );
    assert!(
        stdout.contains("parakeet-ultra-Q8_0.gguf"),
        "missing parakeet-ultra-Q8_0.gguf model:\n{stdout}"
    );
}

#[test]
fn new_v142_cli_flags_are_accepted() {
    let tmp = tempfile::tempdir().unwrap();
    let cfg_path = tmp.path().join("config.toml");
    fs::write(&cfg_path, "[hotkey]\nenabled = false\n").unwrap();

    let out = Command::new(voxtype_bin())
        .args([
            "--config",
            cfg_path.to_str().unwrap(),
            "--strip-model-punctuation",
            "--gpu-required",
            "--no-wait-for-device",
            "status",
        ])
        .env("XDG_RUNTIME_DIR", tmp.path())
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        !stderr.contains("unexpected argument"),
        "v1.4.2 CLI flags should parse cleanly, got stderr: {stderr}"
    );
}
