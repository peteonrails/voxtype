//! Dictation-style timing for a Parakeet GGUF on either runtime:
//! construct (load), `prepare()`, then transcribe the same clip N times.
//!
//!     native_bench <native|legacy> <model.gguf> <clip.wav> [reps] [backend] [threads]
//!
//! NB_ENGINE=gguf runs the model as a `[gguf]` model instead (GigaAM,
//! Nemotron ASR, ...), with NB_ARCH its architecture (default: read from
//! the file) and NB_LANGUAGE its language (default "auto").
//!
//! Prints one JSON line: load and per-call times, and the transcript.
use std::time::Instant;
use voxtype::config::{
    Config, EngineRuntime, GgufConfig, GpuRelease, ParakeetConfig, TranscriptionEngine,
};

/// This process's open `/dev/dri` nodes and the VRAM their DRM fdinfo
/// reports (`drm-memory-vram`, KiB), summed.
fn gpu_footprint() -> (usize, u64) {
    let mut fds = 0;
    let mut vram_kib = 0;
    let Ok(entries) = std::fs::read_dir("/proc/self/fd") else {
        return (0, 0);
    };
    for e in entries.flatten() {
        let Ok(target) = std::fs::read_link(e.path()) else {
            continue;
        };
        if !target.to_string_lossy().starts_with("/dev/dri") {
            continue;
        }
        fds += 1;
        let info = std::fs::read_to_string(format!(
            "/proc/self/fdinfo/{}",
            e.file_name().to_string_lossy()
        ))
        .unwrap_or_default();
        for line in info.lines() {
            if let Some(v) = line.strip_prefix("drm-memory-vram:") {
                vram_kib += v
                    .split_whitespace()
                    .next()
                    .and_then(|n| n.parse::<u64>().ok())
                    .unwrap_or(0);
            }
        }
    }
    (fds, vram_kib)
}

/// `general.architecture` of a GGUF file, read from its header.
fn voxasr_arch(path: &str) -> anyhow::Result<String> {
    use std::io::Read;
    let mut f = std::fs::File::open(path)?;
    let mut head = vec![0u8; 1 << 16];
    let n = f.read(&mut head)?;
    let head = &head[..n];
    let key = b"general.architecture";
    let at = head
        .windows(key.len())
        .position(|w| w == key)
        .ok_or_else(|| anyhow::anyhow!("{path}: no general.architecture"))?;
    // key, then type (u32, 8 = string), then length (u64) and the bytes.
    let p = at + key.len() + 4;
    let len = u64::from_le_bytes(head[p..p + 8].try_into()?) as usize;
    Ok(String::from_utf8_lossy(&head[p + 8..p + 8 + len]).into_owned())
}

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 4 {
        anyhow::bail!(
            "usage: native_bench <native|legacy> <model.gguf> <clip.wav> [reps] [backend] [threads]"
        );
    }
    let runtime = EngineRuntime::parse(&args[1]).ok_or_else(|| anyhow::anyhow!("bad runtime"))?;
    let reps: usize = args.get(4).map(|r| r.parse()).transpose()?.unwrap_or(7);
    let backend = args.get(5).cloned().unwrap_or_else(|| "auto".into());
    let threads: Option<usize> = args.get(6).map(|t| t.parse()).transpose()?;

    let reader = hound::WavReader::open(&args[3])?;
    let spec = reader.spec();
    anyhow::ensure!(
        spec.sample_rate == 16_000 && spec.channels == 1,
        "need 16 kHz mono"
    );
    let samples: Vec<f32> = match spec.sample_format {
        hound::SampleFormat::Int => {
            let max = (1i64 << (spec.bits_per_sample - 1)) as f32;
            reader
                .into_samples::<i32>()
                .map(|s| s.map(|v| v as f32 / max))
                .collect::<Result<_, _>>()?
        }
        hound::SampleFormat::Float => reader.into_samples::<f32>().collect::<Result<_, _>>()?,
    };

    let mut config = Config {
        engine: TranscriptionEngine::Parakeet,
        parakeet: Some(ParakeetConfig {
            model: args[2].clone(),
            gguf_backend: backend.clone(),
            runtime: Some(runtime),
            threads,
            ..Default::default()
        }),
        ..Default::default()
    };

    if std::env::var("NB_ENGINE").as_deref() == Ok("gguf") {
        let architecture = match std::env::var("NB_ARCH") {
            Ok(a) => a,
            Err(_) => voxasr_arch(&args[2])?,
        };
        config.engine = TranscriptionEngine::Gguf;
        config.parakeet = None;
        config.gguf = Some(GgufConfig {
            model: args[2].clone(),
            architecture,
            language: std::env::var("NB_LANGUAGE").unwrap_or_else(|_| "auto".into()),
            gguf_backend: backend.clone(),
            threads,
            runtime: Some(runtime),
            ..Default::default()
        });
    }

    let release = std::env::var("NB_GPU_RELEASE").ok();
    if let Some(r) = &release {
        config.inference.gpu_release = Some(match r.as_str() {
            "idle" => GpuRelease::Idle,
            "after_each" => GpuRelease::AfterEach,
            _ => GpuRelease::Never,
        });
    }
    if let Some(s) = std::env::var("NB_IDLE_SECS")
        .ok()
        .and_then(|s| s.parse().ok())
    {
        config.inference.gpu_idle_secs = s;
    }
    let before = gpu_footprint();

    let t = Instant::now();
    let transcriber = voxtype::transcribe::create_transcriber(&config)?;
    let load_ms = t.elapsed().as_secs_f64() * 1e3;
    let t = Instant::now();
    transcriber.prepare();
    let prepare_ms = t.elapsed().as_secs_f64() * 1e3;

    let mut calls = Vec::with_capacity(reps);
    let mut text = String::new();
    for _ in 0..reps.max(1) {
        let t = Instant::now();
        text = transcriber.transcribe(&samples)?;
        calls.push(t.elapsed().as_secs_f64() * 1e3);
    }
    let first = calls[0];
    let mut steady = calls[1.min(calls.len() - 1)..].to_vec();
    steady.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let median = steady[steady.len() / 2];
    // NB_TIMED=1: the meeting lines too, as (text, start, end).
    let timed: Option<Vec<(String, f32, f32)>> = match std::env::var("NB_TIMED").as_deref() {
        Ok("1") => Some(
            transcriber
                .transcribe_timed(&samples)?
                .into_iter()
                .map(|l| (l.text, l.start_secs, l.end_secs))
                .collect(),
        ),
        _ => None,
    };
    let meta = transcriber.runtime_metadata();
    let after_calls = gpu_footprint();
    let mut after_idle = None;
    let mut after_reload = None;
    if release.is_some() {
        let wait = config.inference.gpu_idle_secs + 2;
        std::thread::sleep(std::time::Duration::from_secs(wait));
        after_idle = Some(gpu_footprint());
        // The next recording: prepare() reloads, then transcribe.
        let t = Instant::now();
        transcriber.prepare();
        let reload_ms = t.elapsed().as_secs_f64() * 1e3;
        let same = transcriber.transcribe(&samples)? == text;
        after_reload = Some((gpu_footprint(), reload_ms, same));
    }
    println!(
        "{}",
        serde_json::json!({
            "runtime": args[1], "model": args[2], "clip": args[3],
            "audio_s": samples.len() as f64 / 16000.0,
            "load_ms": load_ms, "prepare_ms": prepare_ms,
            "first_ms": first, "steady_median_ms": median, "calls_ms": calls,
            "backend": meta.backend, "text": text, "timed": timed,
            "gpu_before": before, "gpu_after_calls": after_calls,
            "gpu_after_idle": after_idle, "gpu_after_reload": after_reload,
        })
    );
    Ok(())
}
