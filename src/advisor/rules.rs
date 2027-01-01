//! Pure configuration-advisor rule engine (#1013, #1014).
//!
//! Evaluates [`AdvisorInput`] without performing any I/O, downloads, or audio
//! capture. Reuses [`crate::first_run::recommend_for`],
//! [`crate::language_selection::LanguageMenu`], and
//! [`crate::model_selection`] so the advisor never diverges from the rest of
//! voxtype's selection logic.

use serde_json::json;
use sha2::{Digest, Sha256};

use crate::config::{
    cohere_model_supports_auto_language, CloudUploadFormat, Config, EngineLocation, OutputDriver,
    OutputMode, RemoteAudioFormat, TranscriptionEngine, VadBackend, WhisperMode,
};
use crate::first_run;
use crate::language_selection::LanguageMenu;
use crate::model_selection::is_gguf;
use crate::setup::model::{gguf_decoder, GgufDecoder};

use super::{
    is_whisper_local, output_mode_is_type, AdvisorInput, Category, Confidence, EvidenceItem,
    PrereqStatus, Prerequisite, SettingChange, Suggestion, SuggestionStatus,
};

/// Compute a stable hex fingerprint over a suggestion's evidence items so a
/// dismissed suggestion resurfaces if and only if the underlying evidence
/// changes.
pub fn evidence_fingerprint(evidence: &[EvidenceItem]) -> String {
    let mut hasher = Sha256::new();
    for item in evidence {
        hasher.update(item.source.as_bytes());
        hasher.update(b":");
        hasher.update(if item.measured { b"1" } else { b"0" });
        hasher.update(b":");
        hasher.update(item.detail.as_bytes());
        hasher.update(b"\n");
    }
    let digest = hasher.finalize();
    format!("{:x}", digest)[..16].to_string()
}

/// Evaluate all advisor rules against `input`, detecting optional
/// model/helper prerequisites from the host environment.
pub fn evaluate(input: &AdvisorInput) -> Vec<Suggestion> {
    let prereqs = PrereqStatus::detect(&input.config);
    evaluate_with_prereqs(input, &prereqs)
}

/// Pure rule evaluation with explicit [`PrereqStatus`] (zero I/O).
pub fn evaluate_with_prereqs(input: &AdvisorInput, prereqs: &PrereqStatus) -> Vec<Suggestion> {
    let mut out = Vec::new();
    evaluate_legacy_artifacts(input, &mut out);
    evaluate_output_driver(input, &mut out);
    evaluate_output_tuning(input, &mut out);
    evaluate_model_and_language(input, &mut out);
    evaluate_text_cleanup(input, prereqs, &mut out);
    let streaming_blocked = evaluate_streaming_residency(input, &mut out);
    evaluate_acceleration(input, streaming_blocked, &mut out);
    evaluate_vad_and_cloud_upload(input, prereqs, &mut out);
    evaluate_isolation_and_residency(input, &mut out);
    out
}

fn is_retired_onnx_engine(engine: TranscriptionEngine) -> bool {
    matches!(
        engine,
        TranscriptionEngine::Moonshine
            | TranscriptionEngine::SenseVoice
            | TranscriptionEngine::Paraformer
            | TranscriptionEngine::Dolphin
            | TranscriptionEngine::Omnilingual
    )
}

fn is_english_code(code: &str) -> bool {
    code.split(['-', '_'])
        .next()
        .is_some_and(|base| base.eq_ignore_ascii_case("en"))
}

fn active_typing_driver(input: &AdvisorInput) -> Option<&'static str> {
    if let Some(order) = &input.config.output.driver_order {
        for &driver in order {
            if !driver.types_text() {
                continue;
            }
            let name = match driver {
                OutputDriver::Wtype => "wtype",
                OutputDriver::Eitype => "eitype",
                #[cfg(feature = "portal")]
                OutputDriver::Portal => "portal",
                OutputDriver::Dotool => "dotool",
                OutputDriver::Xdotool => "xdotool",
                OutputDriver::Kwtype => "kwtype",
                OutputDriver::KwinType => "kwin-type",
                OutputDriver::Ydotool => "ydotool",
                OutputDriver::Fcitx5 => "fcitx5",
                OutputDriver::WlImeType => "wl-ime-type",
                OutputDriver::Uinput
                | OutputDriver::Clipboard
                | OutputDriver::Xclip
                | OutputDriver::Hyprland => continue,
            };
            if input.detected.has_available_driver(name) {
                return Some(name);
            }
        }
        return None;
    }

    let default_chain: &[&str] = if input.detected.is_wayland() {
        &["wtype", "eitype", "dotool", "ydotool"]
    } else if input.detected.is_x11() {
        &["dotool", "ydotool", "xdotool"]
    } else {
        &["wtype", "dotool", "ydotool"]
    };
    default_chain
        .iter()
        .copied()
        .find(|d| input.detected.has_available_driver(d))
}

fn available_clipboard_helper(input: &AdvisorInput) -> Option<&'static str> {
    if input.detected.is_wayland() {
        input
            .detected
            .has_available_driver("wl-copy")
            .then_some("wl-copy")
    } else if input.detected.is_x11() {
        if input.detected.has_available_driver("xclip") {
            Some("xclip")
        } else if input.detected.has_available_driver("xsel") {
            Some("xsel")
        } else {
            None
        }
    } else {
        None
    }
}

fn active_local_on_demand(config: &Config) -> Option<(&'static str, bool)> {
    if config.engine.info().location != EngineLocation::Local {
        return None;
    }
    match config.engine {
        TranscriptionEngine::Whisper if is_whisper_local(config) => Some((
            "whisper.on_demand_loading",
            config.whisper.on_demand_loading,
        )),
        TranscriptionEngine::Parakeet => Some((
            "parakeet.on_demand_loading",
            config
                .parakeet
                .as_ref()
                .is_some_and(|p| p.on_demand_loading),
        )),
        TranscriptionEngine::Cohere => Some((
            "cohere.on_demand_loading",
            config.cohere.as_ref().is_some_and(|c| c.on_demand_loading),
        )),
        TranscriptionEngine::Gguf => Some((
            "gguf.on_demand_loading",
            config.gguf.as_ref().is_some_and(|g| g.on_demand_loading),
        )),
        TranscriptionEngine::TinyAsr => Some((
            "tinyasr.on_demand_loading",
            config.tinyasr.as_ref().is_some_and(|t| t.on_demand_loading),
        )),
        TranscriptionEngine::OpenVino => Some((
            "openvino.on_demand_loading",
            config
                .openvino
                .as_ref()
                .is_some_and(|o| o.on_demand_loading),
        )),
        _ => None,
    }
}

fn is_plain_ctc_local_model(config: &Config) -> bool {
    if config.engine.info().location != EngineLocation::Local {
        return false;
    }
    if config.engine == TranscriptionEngine::Whisper && !is_whisper_local(config) {
        return false;
    }
    if is_retired_onnx_engine(config.engine) {
        return false;
    }
    let model = config.model_name();
    let basename = std::path::Path::new(model)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(model);
    // SenseVoice emits ITN/punctuation natively.
    if basename.to_ascii_lowercase().contains("sensevoice") {
        return false;
    }
    if gguf_decoder(model) == Some(GgufDecoder::Ctc) {
        return true;
    }
    config.needs_punctuation_casing()
}

// ---------------------------------------------------------------------------
// 0. Legacy 1.x multi-binary / shim / systemd artifact cleanup (R2)
// ---------------------------------------------------------------------------

fn evaluate_legacy_artifacts(input: &AdvisorInput, out: &mut Vec<Suggestion>) {
    if input.legacy_artifacts.is_empty() {
        return;
    }
    let evidence: Vec<EvidenceItem> = input
        .legacy_artifacts
        .iter()
        .take(8)
        .map(|a| EvidenceItem {
            source: "legacy_cleanup".into(),
            detail: a.detail.clone(),
            measured: true,
        })
        .collect();
    let fp = evidence_fingerprint(&evidence);
    let user_fixable = input
        .legacy_artifacts
        .iter()
        .any(|a| a.writable_by_user && a.safe_auto_fix);
    let mut remediations = Vec::new();
    if user_fixable {
        remediations.push("voxtype setup migrate --cleanup-binaries".to_string());
    }
    for a in &input.legacy_artifacts {
        if !(a.writable_by_user && a.safe_auto_fix)
            && !remediations.contains(&a.remediation_command)
        {
            remediations.push(a.remediation_command.clone());
        }
    }
    let cmd_summary = remediations.join(" ; ");
    out.push(Suggestion {
        id: "binary.legacy-1x-artifacts".into(),
        category: Category::Acceleration,
        title: format!(
            "Clean up {} leftover 1.x binary/service artifact(s)",
            input.legacy_artifacts.len()
        ),
        summary: "Voxtype 2.0 runs as a single unified binary. Leftover 1.x variants, shims, or systemd overrides can launch the wrong binary or fail startup.".into(),
        evidence,
        evidence_fingerprint: fp,
        benefit: "Ensures systemd and PATH invoke the unified 2.0 binary cleanly without legacy worker or wrapper errors.".into(),
        downside: "Removes only stale 1.x binaries/overrides (companion OSD and audio-bridge binaries are preserved).".into(),
        confidence: Confidence::High,
        is_estimate: false,
        prerequisites: vec![Prerequisite {
            kind: "cleanup".into(),
            description: "Run guided 1.x artifact cleanup".into(),
            met: false,
            download_bytes: None,
            license: None,
            command: Some(cmd_summary.clone()),
        }],
        download_bytes: 0,
        license: None,
        restart_required: true,
        applicable: false,
        unavailable_reason: Some(format!("Run: {cmd_summary}")),
        changes: Vec::new(),
        status: SuggestionStatus::Open,
    });
}

// ---------------------------------------------------------------------------
// 1. Output driver rules (#1013)
// ---------------------------------------------------------------------------

fn evaluate_output_driver(input: &AdvisorInput, out: &mut Vec<Suggestion>) {
    // Respect explicit non-typing modes (clipboard, paste, file).
    if !output_mode_is_type(&input.config) {
        return;
    }

    let configured_order: Option<Vec<String>> = input
        .config
        .output
        .driver_order
        .as_ref()
        .map(|list| list.iter().map(|d| d.to_string()).collect());

    // KDE Plasma on Wayland: KWin does not implement the wlr virtual-keyboard
    // protocol wtype uses, so kwin-type, kwtype, or portal gives a concrete
    // compatibility benefit.
    if input.detected.is_kde_wayland() {
        let kde_drivers = ["kwin-type", "kwtype", "portal"];
        let already_kde_first = configured_order
            .as_ref()
            .and_then(|o| o.first())
            .is_some_and(|first| kde_drivers.iter().any(|d| d.eq_ignore_ascii_case(first)));
        if already_kde_first {
            return;
        }

        let preferred_available = kde_drivers
            .iter()
            .copied()
            .find(|d| input.detected.has_available_driver(d));

        let mut evidence = vec![
            EvidenceItem {
                source: "detected_session".into(),
                detail: format!(
                    "Running {} on {}",
                    input.detected.display_server,
                    input.detected.desktop.as_deref().unwrap_or("KDE")
                ),
                measured: true,
            },
            EvidenceItem {
                source: "config".into(),
                detail: match &configured_order {
                    Some(order) => format!("output.driver_order = [{}]", order.join(", ")),
                    None => "output.driver_order uses the default fallback chain (wtype first)"
                        .to_string(),
                },
                measured: true,
            },
        ];

        if let Some(driver) = preferred_available {
            evidence.push(EvidenceItem {
                source: "detected_driver".into(),
                detail: format!("'{driver}' is installed and available on this session"),
                measured: true,
            });
            let mut new_order = vec![driver.to_string()];
            for fallback in ["dotool", "ydotool", "clipboard"] {
                if fallback != driver {
                    new_order.push(fallback.to_string());
                }
            }
            let fp = evidence_fingerprint(&evidence);
            out.push(Suggestion {
                id: "output.kde-wayland-driver".into(),
                category: Category::Output,
                title: format!("Use '{driver}' as the primary output driver on KDE Plasma Wayland"),
                summary: format!(
                    "KDE KWin does not support wtype's virtual-keyboard protocol. '{driver}' is \
                     already available here and types directly on KDE Wayland."
                ),
                evidence,
                evidence_fingerprint: fp,
                benefit: format!(
                    "Reliable direct typing on KDE Plasma Wayland using '{driver}' without \
                     falling back to clipboard or uinput."
                ),
                downside: "Sets an explicit output.driver_order in config.toml (restart required)."
                    .into(),
                confidence: Confidence::High,
                is_estimate: false,
                prerequisites: vec![Prerequisite {
                    kind: "dependency".into(),
                    description: format!("'{driver}' available on this KDE session"),
                    met: true,
                    download_bytes: None,
                    license: None,
                    command: None,
                }],
                download_bytes: 0,
                license: None,
                restart_required: true,
                applicable: true,
                unavailable_reason: None,
                changes: vec![SettingChange {
                    key: "output.driver_order".into(),
                    from: match &configured_order {
                        Some(o) => json!(o),
                        None => json!(null),
                    },
                    to: json!(new_order),
                    raw_value: new_order.join(","),
                }],
                status: SuggestionStatus::Open,
            });
        } else {
            evidence.push(EvidenceItem {
                source: "detected_driver".into(),
                detail: "None of kwin-type, kwtype, or portal is currently available".into(),
                measured: true,
            });
            let fp = evidence_fingerprint(&evidence);
            out.push(Suggestion {
                id: "output.kde-wayland-driver".into(),
                category: Category::Output,
                title: "Install a KDE Wayland typing driver (kwin-type, kwtype, or portal)".into(),
                summary: "KDE KWin does not support wtype's virtual-keyboard protocol, and no \
                          KDE-native typing driver is available yet."
                    .into(),
                evidence,
                evidence_fingerprint: fp,
                benefit: "Direct Unicode typing on KDE Plasma Wayland instead of clipboard \
                          fallback."
                    .into(),
                downside: "Requires installing a KDE typing helper or enabling the RemoteDesktop \
                           portal."
                    .into(),
                confidence: Confidence::High,
                is_estimate: true,
                prerequisites: vec![Prerequisite {
                    kind: "dependency".into(),
                    description: "Install kwtype/kwin-type or enable the XDG RemoteDesktop portal"
                        .into(),
                    met: false,
                    download_bytes: None,
                    license: None,
                    command: None,
                }],
                download_bytes: 0,
                license: None,
                restart_required: true,
                applicable: false,
                unavailable_reason: Some(
                    "No KDE Wayland driver (kwin-type, kwtype, portal) is available on this host."
                        .into(),
                ),
                changes: Vec::new(),
                status: SuggestionStatus::Open,
            });
        }
        return;
    }

    // Non-KDE Wayland: wtype is a first-class supported choice.
    // Only suggest changing if the user pinned an unavailable driver (e.g.
    // ydotool without ydotoold) while wtype is available, or if no typing
    // driver at all is available.
    if input.detected.is_wayland() {
        if let Some(order) = &input.config.output.driver_order {
            let first = order.first().copied();
            if first == Some(OutputDriver::Ydotool)
                && !input.detected.has_available_driver("ydotool")
                && input.detected.has_available_driver("wtype")
            {
                let evidence = vec![
                    EvidenceItem {
                        source: "config".into(),
                        detail: "output.driver_order puts ydotool first".into(),
                        measured: true,
                    },
                    EvidenceItem {
                        source: "detected_driver".into(),
                        detail: "ydotool is not available (ydotoold not running), while wtype is \
                                 available on this Wayland session"
                            .into(),
                        measured: true,
                    },
                ];
                let new_order = vec![
                    "wtype".to_string(),
                    "dotool".to_string(),
                    "ydotool".to_string(),
                    "clipboard".to_string(),
                ];
                let fp = evidence_fingerprint(&evidence);
                out.push(Suggestion {
                    id: "output.wayland-wtype".into(),
                    category: Category::Output,
                    title: "Prefer wtype ahead of unavailable ydotool on Wayland".into(),
                    summary: "output.driver_order prioritizes ydotool, which is not currently \
                              available, while Wayland-native wtype is ready."
                        .into(),
                    evidence,
                    evidence_fingerprint: fp,
                    benefit: "Native Wayland Unicode typing with no background daemon required."
                        .into(),
                    downside: "Updates output.driver_order in config.toml (restart required)."
                        .into(),
                    confidence: Confidence::High,
                    is_estimate: false,
                    prerequisites: vec![Prerequisite {
                        kind: "dependency".into(),
                        description: "wtype installed and available".into(),
                        met: true,
                        download_bytes: None,
                        license: None,
                        command: None,
                    }],
                    download_bytes: 0,
                    license: None,
                    restart_required: true,
                    applicable: true,
                    unavailable_reason: None,
                    changes: vec![SettingChange {
                        key: "output.driver_order".into(),
                        from: json!(order.iter().map(|d| d.to_string()).collect::<Vec<_>>()),
                        to: json!(new_order),
                        raw_value: new_order.join(","),
                    }],
                    status: SuggestionStatus::Open,
                });
            }
        } else {
            let typing_drivers = ["wtype", "dotool", "ydotool", "eitype", "portal"];
            let any_typing = typing_drivers
                .iter()
                .any(|d| input.detected.has_available_driver(d));
            if !any_typing {
                let evidence = vec![
                    EvidenceItem {
                        source: "detected_session".into(),
                        detail: "Running Wayland with output.mode = \"type\"".into(),
                        measured: true,
                    },
                    EvidenceItem {
                        source: "detected_driver".into(),
                        detail:
                            "No Wayland typing driver (wtype, dotool, ydotool, eitype, portal) \
                                 is currently available"
                                .into(),
                        measured: true,
                    },
                ];
                let fp = evidence_fingerprint(&evidence);
                out.push(Suggestion {
                    id: "output.wayland-driver-missing".into(),
                    category: Category::Output,
                    title: "Install a Wayland typing driver (wtype recommended)".into(),
                    summary: "No typing driver was detected on this Wayland session; dictation \
                              cannot type into windows until one is installed."
                        .into(),
                    evidence,
                    evidence_fingerprint: fp,
                    benefit: "Enables direct text typing on Wayland (wtype has native Unicode \
                              support and needs no daemon)."
                        .into(),
                    downside: "Requires installing a system package.".into(),
                    confidence: Confidence::High,
                    is_estimate: true,
                    prerequisites: vec![Prerequisite {
                        kind: "dependency".into(),
                        description: "Install wtype (or dotool/ydotool)".into(),
                        met: false,
                        download_bytes: None,
                        license: None,
                        command: None,
                    }],
                    download_bytes: 0,
                    license: None,
                    restart_required: false,
                    applicable: false,
                    unavailable_reason: Some(
                        "Cannot install system packages automatically; install wtype and re-run \
                         `voxtype advise`."
                            .into(),
                    ),
                    changes: Vec::new(),
                    status: SuggestionStatus::Open,
                });
            }
        }
    }
}

// ---------------------------------------------------------------------------
// 1b. Output latency & paste-mode tuning rules
// ---------------------------------------------------------------------------

fn evaluate_output_tuning(input: &AdvisorInput, out: &mut Vec<Suggestion>) {
    let output = &input.config.output;

    // 1. output.high-type-delay
    if output.mode == OutputMode::Type
        && (output.type_delay_ms > 10 || output.pre_type_delay_ms > 200)
    {
        let high_type = output.type_delay_ms > 10;
        let high_pre = output.pre_type_delay_ms > 200;
        let paragraph_penalty_secs = (250.0 * f64::from(output.type_delay_ms)) / 1000.0;

        let mut evidence = Vec::new();
        let mut changes = Vec::new();
        if high_type {
            evidence.push(EvidenceItem {
                source: "config".into(),
                detail: format!(
                    "output.type_delay_ms = {} ms (typing a 250-char paragraph adds {:.1}s)",
                    output.type_delay_ms, paragraph_penalty_secs
                ),
                measured: true,
            });
            changes.push(SettingChange {
                key: "output.type_delay_ms".into(),
                from: json!(output.type_delay_ms),
                to: json!(0),
                raw_value: "0".into(),
            });
        }
        if high_pre {
            evidence.push(EvidenceItem {
                source: "config".into(),
                detail: format!(
                    "output.pre_type_delay_ms = {} ms before the first keystroke",
                    output.pre_type_delay_ms
                ),
                measured: true,
            });
            changes.push(SettingChange {
                key: "output.pre_type_delay_ms".into(),
                from: json!(output.pre_type_delay_ms),
                to: json!(0),
                raw_value: "0".into(),
            });
        }

        let summary = match (high_type, high_pre) {
            (true, true) => format!(
                "output.type_delay_ms = {} ms adds {:.1}s per 250-character paragraph and \
                 output.pre_type_delay_ms = {} ms waits before every dictation.",
                output.type_delay_ms, paragraph_penalty_secs, output.pre_type_delay_ms
            ),
            (true, false) => format!(
                "output.type_delay_ms = {} ms adds {:.1}s of pure inter-key delay to a \
                 250-character paragraph.",
                output.type_delay_ms, paragraph_penalty_secs
            ),
            (false, true) => format!(
                "output.pre_type_delay_ms = {} ms pauses before typing starts on every dictation.",
                output.pre_type_delay_ms
            ),
            (false, false) => unreachable!(),
        };
        let benefit = match (high_type, high_pre) {
            (true, true) => format!(
                "Eliminates {:.1}s of per-paragraph typing delay and {} ms of pre-type pause.",
                paragraph_penalty_secs, output.pre_type_delay_ms
            ),
            (true, false) => format!(
                "Eliminates {:.1}s of inter-key latency on a 250-character paragraph.",
                paragraph_penalty_secs
            ),
            (false, true) => format!(
                "Removes {} ms of startup delay before every typed dictation.",
                output.pre_type_delay_ms
            ),
            (false, false) => unreachable!(),
        };

        let fp = evidence_fingerprint(&evidence);
        out.push(Suggestion {
            id: "output.high-type-delay".into(),
            category: Category::Output,
            title: "Remove high typing delay for faster text delivery".into(),
            summary,
            evidence,
            evidence_fingerprint: fp,
            benefit,
            downside: "Some slow Electron/XWayland windows may drop characters or the first \
                       letter if they rely on a delay; set a small value (e.g. 2–5 ms) if \
                       characters ever go missing."
                .into(),
            confidence: Confidence::High,
            is_estimate: false,
            prerequisites: Vec::new(),
            download_bytes: 0,
            license: None,
            restart_required: true,
            applicable: true,
            unavailable_reason: None,
            changes,
            status: SuggestionStatus::Open,
        });
    }

    // 2. output.paste-mode-speed
    if output.mode == OutputMode::Type {
        if let Some(helper) = available_clipboard_helper(input) {
            let active_driver = active_typing_driver(input);
            let slow_driver = matches!(active_driver, Some("ydotool" | "dotool"));
            if output.type_delay_ms > 0 || slow_driver {
                let mut evidence = vec![EvidenceItem {
                    source: "config".into(),
                    detail: "output.mode = \"type\"".into(),
                    measured: true,
                }];
                if output.type_delay_ms > 0 {
                    evidence.push(EvidenceItem {
                        source: "config".into(),
                        detail: format!(
                            "output.type_delay_ms = {} ms slows down long dictations",
                            output.type_delay_ms
                        ),
                        measured: true,
                    });
                }
                if let Some(driver) = active_driver.filter(|d| matches!(*d, "ydotool" | "dotool")) {
                    evidence.push(EvidenceItem {
                        source: "detected_driver".into(),
                        detail: format!(
                            "Active typing driver is '{driver}' (character-by-character uinput \
                             typing with non-ASCII/layout caveats)"
                        ),
                        measured: true,
                    });
                }
                evidence.push(EvidenceItem {
                    source: "detected_driver".into(),
                    detail: format!("Clipboard helper '{helper}' is available on this session"),
                    measured: true,
                });

                let mut changes = vec![SettingChange {
                    key: "output.mode".into(),
                    from: json!("type"),
                    to: json!("paste"),
                    raw_value: "paste".into(),
                }];
                if !output.restore_clipboard {
                    changes.push(SettingChange {
                        key: "output.restore_clipboard".into(),
                        from: json!(false),
                        to: json!(true),
                        raw_value: "true".into(),
                    });
                }

                let fp = evidence_fingerprint(&evidence);
                out.push(Suggestion {
                    id: "output.paste-mode-speed".into(),
                    category: Category::Output,
                    title: "Switch to paste mode for instant multi-paragraph delivery".into(),
                    summary: format!(
                        "Clipboard helper '{helper}' is available. Switching to paste mode with \
                         clipboard restoration avoids slow character-by-character typing and \
                         preserves full Unicode."
                    ),
                    evidence,
                    evidence_fingerprint: fp,
                    benefit: "Instant multi-paragraph text delivery and full Unicode/CJK support \
                              without keystroke-rate limits."
                        .into(),
                    downside: "Briefly writes dictation to the system clipboard, so clipboard \
                               history managers may record transient entries even with \
                               restore_clipboard = true."
                        .into(),
                    confidence: Confidence::Medium,
                    is_estimate: true,
                    prerequisites: vec![Prerequisite {
                        kind: "dependency".into(),
                        description: format!("Clipboard helper '{helper}' available"),
                        met: true,
                        download_bytes: None,
                        license: None,
                        command: None,
                    }],
                    download_bytes: 0,
                    license: None,
                    restart_required: true,
                    applicable: true,
                    unavailable_reason: None,
                    changes,
                    status: SuggestionStatus::Open,
                });
            }
        }
    }

    // 3. output.restore-clipboard
    if output.mode == OutputMode::Paste && !output.restore_clipboard {
        let evidence = vec![EvidenceItem {
            source: "config".into(),
            detail: "output.mode = \"paste\" with output.restore_clipboard = false".into(),
            measured: true,
        }];
        let fp = evidence_fingerprint(&evidence);
        out.push(Suggestion {
            id: "output.restore-clipboard".into(),
            category: Category::Output,
            title: "Restore previous clipboard contents after paste mode".into(),
            summary: "Paste mode currently overwrites your clipboard with each dictated \
                      transcript because output.restore_clipboard is off."
                .into(),
            evidence,
            evidence_fingerprint: fp,
            benefit: "Saves and restores whatever you had copied before dictating once the paste \
                      completes."
                .into(),
            downside: "Waits briefly (output.restore_clipboard_delay_ms, default 200 ms) after \
                       pasting before restoring; clipboard history managers may still log the \
                       transient text."
                .into(),
            confidence: Confidence::High,
            is_estimate: false,
            prerequisites: Vec::new(),
            download_bytes: 0,
            license: None,
            restart_required: true,
            applicable: true,
            unavailable_reason: None,
            changes: vec![SettingChange {
                key: "output.restore_clipboard".into(),
                from: json!(false),
                to: json!(true),
                raw_value: "true".into(),
            }],
            status: SuggestionStatus::Open,
        });
    }
}

// ---------------------------------------------------------------------------
// 2. Model & language rules (#1013)
// ---------------------------------------------------------------------------

fn evaluate_model_and_language(input: &AdvisorInput, out: &mut Vec<Suggestion>) {
    // Cloud engines manage their own models remotely.
    if input.config.engine.info().location == EngineLocation::Cloud {
        return;
    }

    let engine = input.config.engine;
    let engine_name = engine.name();
    let model = input.config.model_name();
    let lang = input
        .config
        .active_language()
        .or_else(|| input.config.text.declared_language());

    let rec = first_run::recommend_for(input.hardware, lang);
    let rec_gguf_meta = crate::setup::model::find_gguf_model(&rec.model);
    let rec_license = rec_gguf_meta.map(|m| m.license.to_string());
    let rec_download_bytes = if input.recommended_model_installed {
        0
    } else {
        rec.download_bytes
    };

    // 2a. Legacy ONNX engine, non-GGUF Parakeet/Cohere checkpoint, deprecated
    // Whisper quantization, or unsupported OpenVINO build in 2.0.
    let is_retired_onnx_engine = matches!(
        engine,
        TranscriptionEngine::Moonshine
            | TranscriptionEngine::SenseVoice
            | TranscriptionEngine::Paraformer
            | TranscriptionEngine::Dolphin
            | TranscriptionEngine::Omnilingual
    );
    let is_legacy_onnx_checkpoint = matches!(
        engine,
        TranscriptionEngine::Parakeet | TranscriptionEngine::Cohere
    ) && !is_gguf(model);
    let is_deprecated_whisper = engine == TranscriptionEngine::Whisper
        && (input.deprecated_whisper_quant
            || crate::transcribe::native::strip_deprecated_whisper_quant_name(model).is_some());
    let is_unavailable_openvino =
        engine == TranscriptionEngine::OpenVino && !cfg!(feature = "openvino-whisper");

    if is_retired_onnx_engine
        || is_legacy_onnx_checkpoint
        || is_deprecated_whisper
        || is_unavailable_openvino
    {
        let (target_engine, target_model) = if is_deprecated_whisper {
            (
                "whisper".to_string(),
                crate::model_upgrade::closest_supported_whisper_model(model).to_string(),
            )
        } else if let Some((te, tm)) =
            crate::model_upgrade::deterministic_migration_target(engine_name, model)
        {
            if te == rec.engine
                && tm == crate::model_upgrade::ULTRA_MODEL
                && rec.model.starts_with("parakeet-ultra-")
                && input.recommended_model_installed
            {
                (rec.engine.clone(), rec.model.clone())
            } else {
                (te.to_string(), tm.to_string())
            }
        } else {
            (rec.engine.clone(), rec.model.clone())
        };
        let target_gguf_meta = crate::setup::model::find_gguf_model(&target_model);
        let target_license = target_gguf_meta
            .map(|m| m.license.to_string())
            .or_else(|| rec_license.clone());
        let target_download_bytes = if target_model == rec.model {
            rec_download_bytes
        } else if target_engine == "whisper" {
            crate::setup::model::whisper_model_size_mb(&target_model)
                .map_or(0, |mb| u64::from(mb) * 1_000_000)
        } else {
            target_gguf_meta.map(|m| m.size).unwrap_or(0)
        };
        let target_ready = target_model == rec.model && input.recommended_model_installed;

        let legacy_kind = if is_deprecated_whisper {
            "deprecated Whisper quantization"
        } else if is_unavailable_openvino {
            "unavailable OpenVINO configuration"
        } else {
            "legacy ONNX format"
        };
        let evidence = vec![
            EvidenceItem {
                source: "config".into(),
                detail: format!("Configured {engine_name} / '{model}' uses {legacy_kind}"),
                measured: true,
            },
            EvidenceItem {
                source: "runtime_capabilities".into(),
                detail: "Voxtype 2.0 removed ONNX Runtime and legacy 1.x Whisper quantizations in favor of native GGUF and standard Whisper F16/Q8_0 models".into(),
                measured: true,
            },
        ];
        let fp = evidence_fingerprint(&evidence);
        let download_cmd = crate::model_catalog::download_command(&target_engine, &target_model);
        let prereq = Prerequisite {
            kind: "model_download".into(),
            description: if target_ready {
                format!("Target model '{}' is already installed", target_model)
            } else {
                format!(
                    "Download '{}' (~{} MB) or run `voxtype setup migrate`",
                    target_model,
                    target_download_bytes / 1_000_000
                )
            },
            met: target_ready,
            download_bytes: Some(target_download_bytes),
            license: target_license.clone(),
            command: (!target_ready).then_some(download_cmd),
        };
        let target_model_key = format!("{target_engine}.model");
        out.push(Suggestion {
            id: "model.onnx-to-gguf".into(),
            category: Category::Model,
            title: format!("Migrate from 1.x {engine_name} to {target_engine} / {target_model}"),
            summary: format!(
                "Your config selects '{model}' on '{engine_name}' ({legacy_kind}), which was \
                 removed in Voxtype 2.0. Closest 2.0 replacement: {target_engine} / {target_model}."
            ),
            evidence,
            evidence_fingerprint: fp,
            benefit: "Uses Voxtype 2.0's native GGUF/Whisper runtime with Vulkan GPU acceleration and zero ONNX Runtime dependencies.".into(),
            downside: if target_ready {
                "Switches active engine/model in config.toml (restart required).".into()
            } else {
                format!(
                    "Requires downloading ~{} MB before applying (restart required).",
                    target_download_bytes / 1_000_000
                )
            },
            confidence: Confidence::High,
            is_estimate: true,
            prerequisites: vec![prereq],
            download_bytes: target_download_bytes,
            license: target_license,
            restart_required: true,
            applicable: target_ready,
            unavailable_reason: (!target_ready).then(|| {
                format!(
                    "Target model '{}' is not downloaded yet; run `voxtype setup migrate` first.",
                    target_model
                )
            }),
            changes: vec![
                SettingChange {
                    key: "engine".into(),
                    from: json!(engine_name),
                    to: json!(target_engine),
                    raw_value: target_engine,
                },
                SettingChange {
                    key: target_model_key,
                    from: json!(model),
                    to: json!(target_model),
                    raw_value: target_model,
                },
            ],
            status: SuggestionStatus::Open,
        });
        return;
    }

    // 2b. Language mismatch: English-only model while configured language is non-English.
    let menu = LanguageMenu::for_config(&input.config);
    let base_lang = lang.map(|code| {
        code.split(['-', '_'])
            .next()
            .unwrap_or(code)
            .to_ascii_lowercase()
    });
    let non_english_requested = base_lang
        .as_deref()
        .is_some_and(|l| l != "en" && l != "auto");
    let model_is_english_only = (is_whisper_local(&input.config)
        && crate::setup::model::whisper_model_english_only(model) == Some(true))
        || (engine == TranscriptionEngine::Parakeet && menu.current == "en");

    if non_english_requested && model_is_english_only {
        let req_lang = lang.unwrap_or("non-en");
        let evidence = vec![
            EvidenceItem {
                source: "config".into(),
                detail: format!(
                    "Language '{req_lang}' is configured, but '{model}' is English-only"
                ),
                measured: true,
            },
            EvidenceItem {
                source: "language_selection".into(),
                detail: menu.explanation.clone(),
                measured: true,
            },
        ];
        let fp = evidence_fingerprint(&evidence);
        let download_cmd = crate::model_catalog::download_command(&rec.engine, &rec.model);
        let target_model_key = format!("{}.model", rec.engine);
        out.push(Suggestion {
            id: "model.language-mismatch".into(),
            category: Category::Model,
            title: format!(
                "Switch to multilingual {} / {} for language '{}'",
                rec.engine, rec.model, req_lang
            ),
            summary: format!(
                "Configured model '{model}' only transcribes English, which conflicts with \
                 language '{req_lang}'."
            ),
            evidence,
            evidence_fingerprint: fp,
            benefit: format!(
                "Accurate transcription for '{req_lang}' using {} ({}).",
                rec.model, rec.reason
            ),
            downside: if input.recommended_model_installed {
                "Switches active model in config.toml (restart required).".into()
            } else {
                format!(
                    "Requires downloading ~{} MB first (restart required).",
                    rec_download_bytes / 1_000_000
                )
            },
            confidence: Confidence::High,
            is_estimate: true,
            prerequisites: vec![Prerequisite {
                kind: "model_download".into(),
                description: if input.recommended_model_installed {
                    format!("Model '{}' is already installed", rec.model)
                } else {
                    format!(
                        "Download '{}' (~{} MB)",
                        rec.model,
                        rec_download_bytes / 1_000_000
                    )
                },
                met: input.recommended_model_installed,
                download_bytes: Some(rec_download_bytes),
                license: rec_license.clone(),
                command: (!input.recommended_model_installed).then_some(download_cmd),
            }],
            download_bytes: rec_download_bytes,
            license: rec_license,
            restart_required: true,
            applicable: input.recommended_model_installed,
            unavailable_reason: (!input.recommended_model_installed).then(|| {
                format!(
                    "Model '{}' is not downloaded yet; download it before applying.",
                    rec.model
                )
            }),
            changes: vec![
                SettingChange {
                    key: "engine".into(),
                    from: json!(engine_name),
                    to: json!(rec.engine),
                    raw_value: rec.engine.clone(),
                },
                SettingChange {
                    key: target_model_key,
                    from: json!(model),
                    to: json!(rec.model),
                    raw_value: rec.model.clone(),
                },
            ],
            status: SuggestionStatus::Open,
        });
        return;
    }

    // 2c. Upgraded old-default Whisper model (base/base.en/tiny/tiny.en) when
    // Parakeet Ultra GGUF is supported on this machine, OR heavy large-v3 on
    // CPU-only hardware without a GPU.
    let is_old_small_whisper =
        is_whisper_local(&input.config) && matches!(model, "tiny" | "tiny.en" | "base" | "base.en");
    let is_heavy_whisper_on_cpu = is_whisper_local(&input.config)
        && !input.hardware.whisper_gpu
        && matches!(model, "large-v3" | "large-v3-turbo");

    if (is_old_small_whisper && rec.engine == "parakeet") || is_heavy_whisper_on_cpu {
        let mut evidence = vec![EvidenceItem {
            source: "config".into(),
            detail: format!("Active local setup is {engine_name} / '{model}'"),
            measured: true,
        }];
        if is_heavy_whisper_on_cpu {
            evidence.push(EvidenceItem {
                source: "detected_hardware".into(),
                detail: "No usable GPU detected; large Whisper models run slowly on CPU".into(),
                measured: true,
            });
        } else {
            evidence.push(EvidenceItem {
                source: "model_selection".into(),
                detail: format!(
                    "This build supports {} / {} for your configured language",
                    rec.engine, rec.model
                ),
                measured: true,
            });
        }
        let fp = evidence_fingerprint(&evidence);
        let download_cmd = crate::model_catalog::download_command(&rec.engine, &rec.model);
        let target_model_key = format!("{}.model", rec.engine);
        out.push(Suggestion {
            id: "model.upgrade-recommended".into(),
            category: Category::Model,
            title: format!("Switch to {} / {}", rec.engine, rec.model),
            summary: if is_heavy_whisper_on_cpu {
                format!(
                    "'{model}' is heavy on CPU-only hardware. {} / {} is better suited to this \
                     machine.",
                    rec.engine, rec.model
                )
            } else {
                format!(
                    "You are on the older Whisper '{model}' default. {} / {} delivers much \
                     higher accuracy and speed on Voxtype 2.0.",
                    rec.engine, rec.model
                )
            },
            evidence,
            evidence_fingerprint: fp,
            benefit: format!("Estimated improvement: {}", rec.reason),
            downside: if input.recommended_model_installed {
                "Changes active engine/model in config.toml (restart required).".into()
            } else {
                format!(
                    "Requires downloading ~{} MB (restart required).",
                    rec_download_bytes / 1_000_000
                )
            },
            confidence: Confidence::Medium,
            is_estimate: true,
            prerequisites: vec![Prerequisite {
                kind: "model_download".into(),
                description: if input.recommended_model_installed {
                    format!("Model '{}' is already installed", rec.model)
                } else {
                    format!(
                        "Download '{}' (~{} MB)",
                        rec.model,
                        rec_download_bytes / 1_000_000
                    )
                },
                met: input.recommended_model_installed,
                download_bytes: Some(rec_download_bytes),
                license: rec_license.clone(),
                command: (!input.recommended_model_installed).then_some(download_cmd),
            }],
            download_bytes: rec_download_bytes,
            license: rec_license,
            restart_required: true,
            applicable: input.recommended_model_installed,
            unavailable_reason: (!input.recommended_model_installed).then(|| {
                format!(
                    "Model '{}' is not downloaded yet; download it before applying.",
                    rec.model
                )
            }),
            changes: vec![
                SettingChange {
                    key: "engine".into(),
                    from: json!(engine_name),
                    to: json!(rec.engine),
                    raw_value: rec.engine.clone(),
                },
                SettingChange {
                    key: target_model_key,
                    from: json!(model),
                    to: json!(rec.model),
                    raw_value: rec.model.clone(),
                },
            ],
            status: SuggestionStatus::Open,
        });
    } else if !input.configured_model_installed {
        // Configured model itself is missing on disk.
        let download_cmd = crate::model_catalog::download_command(engine_name, model);
        let size_bytes = crate::setup::model::find_gguf_model(model)
            .map(|m| m.size)
            .or_else(|| {
                crate::setup::model::whisper_model_size_mb(model)
                    .map(|mb| u64::from(mb) * 1_000_000)
            })
            .unwrap_or(0);
        let license = crate::setup::model::find_gguf_model(model).map(|m| m.license.to_string());
        let evidence = vec![EvidenceItem {
            source: "models_dir".into(),
            detail: format!("Configured model '{model}' for '{engine_name}' is not installed"),
            measured: true,
        }];
        let fp = evidence_fingerprint(&evidence);
        out.push(Suggestion {
            id: "model.missing-configured".into(),
            category: Category::Model,
            title: format!("Download configured model '{model}'"),
            summary: format!(
                "Your config selects '{model}' on '{engine_name}', but the model file is not on \
                 disk."
            ),
            evidence,
            evidence_fingerprint: fp,
            benefit: "Allows local transcription to start without failing on missing weights."
                .into(),
            downside: format!(
                "Downloads ~{} MB to the local models directory.",
                size_bytes / 1_000_000
            ),
            confidence: Confidence::High,
            is_estimate: false,
            prerequisites: vec![Prerequisite {
                kind: "model_download".into(),
                description: format!("Download '{model}'"),
                met: false,
                download_bytes: Some(size_bytes),
                license: license.clone(),
                command: Some(download_cmd),
            }],
            download_bytes: size_bytes,
            license,
            restart_required: true,
            applicable: false,
            unavailable_reason: Some(
                "Downloads require explicit user action; run the prerequisite command first."
                    .into(),
            ),
            changes: Vec::new(),
            status: SuggestionStatus::Open,
        });
    }
}

// ---------------------------------------------------------------------------
// 2b. Text cleanup & model-native style rules
// ---------------------------------------------------------------------------

fn evaluate_text_cleanup(input: &AdvisorInput, prereqs: &PrereqStatus, out: &mut Vec<Suggestion>) {
    let config = &input.config;

    // 9. text.cohere-clean-verbatim
    if config.engine == TranscriptionEngine::Cohere {
        if let Some(cohere) = &config.cohere {
            let model = &cohere.model;
            let is_cohere_v2 = cohere_model_supports_auto_language(model);
            let is_verbatim = cohere.transcript_mode.eq_ignore_ascii_case("verbatim");
            let wants_clean = config.text.filter_filler_words
                || config.text_language().is_some_and(is_english_code)
                || is_english_code(&cohere.language);
            if is_cohere_v2 && is_verbatim && wants_clean {
                let mut evidence = vec![EvidenceItem {
                    source: "config".into(),
                    detail: format!(
                        "cohere.model = '{model}' (Cohere Transcribe 2.0) with \
                         cohere.transcript_mode = \"verbatim\""
                    ),
                    measured: true,
                }];
                if config.text.filter_filler_words {
                    evidence.push(EvidenceItem {
                        source: "config".into(),
                        detail: "text.filter_filler_words = true (filler removal is enabled)"
                            .into(),
                        measured: true,
                    });
                } else {
                    evidence.push(EvidenceItem {
                        source: "config".into(),
                        detail: format!(
                            "Dictation language is English (cohere.language = \"{}\")",
                            cohere.language
                        ),
                        measured: true,
                    });
                }
                let fp = evidence_fingerprint(&evidence);
                out.push(Suggestion {
                    id: "text.cohere-clean-verbatim".into(),
                    category: Category::Model,
                    title: "Enable Cohere 2.0 native 'clean' transcript mode".into(),
                    summary: format!(
                        "'{model}' supports Cohere Transcribe 2.0's native clean mode, which \
                         drops filler words and repetitions directly inside the model."
                    ),
                    evidence,
                    evidence_fingerprint: fp,
                    benefit: "Higher-fidelity filler and disfluency cleanup directly from the \
                              speech model instead of relying only on post-hoc word filtering."
                        .into(),
                    downside: "Removes spoken fillers and repetitions rather than keeping exact \
                               verbatim transcripts."
                        .into(),
                    confidence: Confidence::Medium,
                    is_estimate: true,
                    prerequisites: Vec::new(),
                    download_bytes: 0,
                    license: None,
                    restart_required: true,
                    applicable: true,
                    unavailable_reason: None,
                    changes: vec![SettingChange {
                        key: "cohere.transcript_mode".into(),
                        from: json!(cohere.transcript_mode),
                        to: json!("clean"),
                        raw_value: "clean".into(),
                    }],
                    status: SuggestionStatus::Open,
                });
            }
        }
    }

    // 10. text.ctc-punctuation-casing
    if is_plain_ctc_local_model(config) && !config.text.punctuation_casing {
        let model = config.model_name();
        let evidence = vec![
            EvidenceItem {
                source: "config".into(),
                detail: format!(
                    "Active local model '{model}' uses a plain CTC decoder (emits unpunctuated, \
                     uncased text)"
                ),
                measured: true,
            },
            EvidenceItem {
                source: "config".into(),
                detail: "text.punctuation_casing = false".into(),
                measured: true,
            },
        ];
        let fp = evidence_fingerprint(&evidence);
        const PUNCT_BYTES: u64 = 290_000_000;
        let download_bytes = if prereqs.punctuation_model_installed {
            0
        } else {
            PUNCT_BYTES
        };
        let prereq = Prerequisite {
            kind: "model_download".into(),
            description: if prereqs.punctuation_model_installed {
                "XLM-R punctuation/casing GGUF model is installed".into()
            } else {
                "Download XLM-R punctuation/casing GGUF model (~290 MB)".into()
            },
            met: prereqs.punctuation_model_installed,
            download_bytes: Some(download_bytes),
            license: None,
            command: (!prereqs.punctuation_model_installed)
                .then(|| "voxtype setup punctuation".into()),
        };
        out.push(Suggestion {
            id: "text.ctc-punctuation-casing".into(),
            category: Category::Model,
            title: "Enable learned punctuation and casing for plain CTC model".into(),
            summary: format!(
                "'{model}' emits raw CTC text without punctuation or capitalization, and \
                 text.punctuation_casing is currently off."
            ),
            evidence,
            evidence_fingerprint: fp,
            benefit: "Restores sentence boundaries, punctuation, and true-casing on CTC \
                      transcripts locally."
                .into(),
            downside: if prereqs.punctuation_model_installed {
                "Loads the ~290 MB punctuation model and adds a short post-processing pass.".into()
            } else {
                "Requires downloading the ~290 MB punctuation/casing GGUF model first and adds a \
                 short post-processing pass."
                    .into()
            },
            confidence: Confidence::High,
            is_estimate: true,
            prerequisites: vec![prereq],
            download_bytes,
            license: None,
            restart_required: true,
            applicable: prereqs.punctuation_model_installed,
            unavailable_reason: (!prereqs.punctuation_model_installed).then(|| {
                "Punctuation/casing GGUF model is not installed; run `voxtype setup punctuation` \
                 first."
                    .into()
            }),
            changes: vec![SettingChange {
                key: "text.punctuation_casing".into(),
                from: json!(false),
                to: json!(true),
                raw_value: "true".into(),
            }],
            status: SuggestionStatus::Open,
        });
    }

    // 11. text.english-lard-cleanup
    if !is_retired_onnx_engine(config.engine)
        && !config.text.lard_disfluency
        && config.text_language().is_some_and(is_english_code)
    {
        let lang = config.text_language().unwrap_or("en");
        let evidence = vec![
            EvidenceItem {
                source: "config".into(),
                detail: format!("Dictation language resolves to English ('{lang}')"),
                measured: true,
            },
            EvidenceItem {
                source: "config".into(),
                detail: "text.lard_disfluency = false".into(),
                measured: true,
            },
        ];
        let fp = evidence_fingerprint(&evidence);
        const LARD_BYTES: u64 = 65_560;
        let download_bytes = if prereqs.lard_model_installed {
            0
        } else {
            LARD_BYTES
        };
        let prereq = Prerequisite {
            kind: "model_download".into(),
            description: if prereqs.lard_model_installed {
                "LARD disfluency model (lard-disfluency-v1.vxdf) is installed".into()
            } else {
                "Download the English LARD disfluency model (~64 KB, CC BY-SA 4.0)".into()
            },
            met: prereqs.lard_model_installed,
            download_bytes: Some(download_bytes),
            license: Some("CC-BY-SA-4.0".into()),
            command: (!prereqs.lard_model_installed).then(|| "voxtype setup lard".into()),
        };
        out.push(Suggestion {
            id: "text.english-lard-cleanup".into(),
            category: Category::Model,
            title: "Enable English LARD disfluency cleanup".into(),
            summary: "You are dictating in English with text.lard_disfluency off. Enabling LARD \
                      cleans up spoken restarts, self-corrections, and repetitions locally."
                .into(),
            evidence,
            evidence_fingerprint: fp,
            benefit: "Removes English spoken disfluencies and false starts locally with a tiny \
                      (~64 KB) fast tagger."
                .into(),
            downside: "Separately licensed (CC BY-SA 4.0) English-only model; may occasionally \
                       trim intentional repetitions."
                .into(),
            confidence: Confidence::Medium,
            is_estimate: true,
            prerequisites: vec![prereq],
            download_bytes,
            license: Some("CC-BY-SA-4.0".into()),
            restart_required: true,
            applicable: prereqs.lard_model_installed,
            unavailable_reason: (!prereqs.lard_model_installed).then(|| {
                "LARD disfluency model is not installed; run `voxtype setup lard` first.".into()
            }),
            changes: vec![SettingChange {
                key: "text.lard_disfluency".into(),
                from: json!(false),
                to: json!(true),
                raw_value: "true".into(),
            }],
            status: SuggestionStatus::Open,
        });
    }
}

// ---------------------------------------------------------------------------
// 2c. Streaming vs on-demand loading conflict (#4)
// ---------------------------------------------------------------------------

fn evaluate_streaming_residency(input: &AdvisorInput, out: &mut Vec<Suggestion>) -> bool {
    let config = &input.config;
    let blocked_engine = if config.engine == TranscriptionEngine::Parakeet
        && config
            .parakeet
            .as_ref()
            .is_some_and(|p| p.streaming.is_enabled() && p.on_demand_loading)
    {
        Some("parakeet")
    } else if config.engine == TranscriptionEngine::Cohere
        && config
            .cohere
            .as_ref()
            .is_some_and(|c| c.streaming && c.on_demand_loading)
    {
        Some("cohere")
    } else if is_whisper_local(config)
        && config.whisper.streaming
        && config.whisper.on_demand_loading
    {
        Some("whisper")
    } else {
        None
    };

    let Some(engine) = blocked_engine else {
        return false;
    };

    let key = format!("{engine}.on_demand_loading");
    let evidence = vec![
        EvidenceItem {
            source: "config".into(),
            detail: format!("{engine}.streaming = true with {key} = true"),
            measured: true,
        },
        EvidenceItem {
            source: "runtime_capabilities".into(),
            detail: format!(
                "on_demand_loading = true prevents preloading the {engine} model, which silently \
                 disables live streaming and falls back to batch transcription"
            ),
            measured: true,
        },
    ];
    let fp = evidence_fingerprint(&evidence);
    out.push(Suggestion {
        id: "streaming.blocked-by-on-demand".into(),
        category: Category::Isolation,
        title: format!("Disable {key} to unblock {engine} live streaming"),
        summary: format!(
            "{engine}.streaming is enabled, but {key} = true silently disables streaming and \
             forces batch mode on every dictation."
        ),
        evidence,
        evidence_fingerprint: fp,
        benefit: format!(
            "Restores live {engine} streaming so words appear as you speak instead of waiting \
             until recording stops."
        ),
        downside: "Keeps the model weights loaded in RAM/VRAM while idle instead of unloading \
                   between dictations."
            .into(),
        confidence: Confidence::High,
        is_estimate: false,
        prerequisites: Vec::new(),
        download_bytes: 0,
        license: None,
        restart_required: true,
        applicable: true,
        unavailable_reason: None,
        changes: vec![SettingChange {
            key,
            from: json!(true),
            to: json!(false),
            raw_value: "false".into(),
        }],
        status: SuggestionStatus::Open,
    });
    true
}

// ---------------------------------------------------------------------------
// 3. Acceleration & memory pressure rules (#1013)
// ---------------------------------------------------------------------------

fn evaluate_acceleration(input: &AdvisorInput, streaming_blocked: bool, out: &mut Vec<Suggestion>) {
    if input.config.engine.info().location == EngineLocation::Cloud {
        return;
    }

    // 3a. Observed runtime CPU fallback when GPU is capable.
    if input.verified_acceleration.state == "cpu-fallback" {
        let mut evidence = vec![EvidenceItem {
            source: "verified_accel".into(),
            detail: format!(
                "Running daemon fell back to CPU ({})",
                input.verified_acceleration.explanation
            ),
            measured: true,
        }];
        for line in input.verified_acceleration.evidence.iter().take(2) {
            evidence.push(EvidenceItem {
                source: "verified_accel".into(),
                detail: line.clone(),
                measured: true,
            });
        }
        let fp = evidence_fingerprint(&evidence);
        out.push(Suggestion {
            id: "accel.cpu-fallback".into(),
            category: Category::Acceleration,
            title: "Investigate GPU fallback to CPU".into(),
            summary: "The running daemon attempted GPU acceleration but fell back to CPU.".into(),
            evidence,
            evidence_fingerprint: fp,
            benefit: "Restoring GPU execution typically speeds up local transcription \
                      substantially (estimate; varies by model and GPU)."
                .into(),
            downside: "May require installing GPU drivers/Vulkan loader or clearing a GPU \
                       quarantine."
                .into(),
            confidence: Confidence::High,
            is_estimate: true,
            prerequisites: vec![Prerequisite {
                kind: "hardware".into(),
                description: input
                    .detected
                    .vulkan_blocker
                    .clone()
                    .unwrap_or_else(|| "Working Vulkan/GPU runtime for the running daemon".into()),
                met: input.detected.vulkan_runtime_available,
                download_bytes: None,
                license: None,
                command: Some("voxtype info accel".into()),
            }],
            download_bytes: 0,
            license: None,
            restart_required: true,
            applicable: false,
            unavailable_reason: Some(
                "Inspect `voxtype info accel` and `voxtype doctor` to fix the underlying GPU \
                 runtime issue."
                    .into(),
            ),
            changes: Vec::new(),
            status: SuggestionStatus::Open,
        });
    }

    // 3b. Unused Vulkan GPU: GPU + Vulkan runtime detected, but config pins CPU.
    if input.detected.has_any_gpu() {
        let gguf_setting = super::provenance::active_gguf_backend_setting(&input.config);
        let pinned_cpu_gguf = gguf_setting
            .as_ref()
            .is_some_and(|(_, val)| val.eq_ignore_ascii_case("cpu"));
        let pinned_cpu_inference = input
            .config
            .inference
            .device
            .as_deref()
            .is_some_and(|d| d.eq_ignore_ascii_case("cpu"));

        if (pinned_cpu_gguf || pinned_cpu_inference) && input.detected.vulkan_runtime_available {
            let (key, current_val) =
                if let Some((k, v)) = gguf_setting.filter(|(_, v)| v.eq_ignore_ascii_case("cpu")) {
                    (k, v)
                } else {
                    ("inference.device", "cpu".to_string())
                };
            let evidence = vec![
                EvidenceItem {
                    source: "detected_hardware".into(),
                    detail: "GPU detected and Vulkan runtime is available".into(),
                    measured: true,
                },
                EvidenceItem {
                    source: "config".into(),
                    detail: format!("{key} = \"{current_val}\" forces CPU execution"),
                    measured: true,
                },
            ];
            let fp = evidence_fingerprint(&evidence);
            out.push(Suggestion {
                id: "accel.vulkan-unused".into(),
                category: Category::Acceleration,
                title: "Enable Vulkan GPU acceleration".into(),
                summary: format!(
                    "A Vulkan-capable GPU was detected, but `{key}` is currently set to \"cpu\"."
                ),
                evidence,
                evidence_fingerprint: fp,
                benefit: "Estimated faster transcription latency by offloading inference to your \
                          Vulkan GPU."
                    .into(),
                downside:
                    "Uses GPU VRAM and power while loaded. Dismiss this if you intentionally \
                           keep inference on CPU."
                        .into(),
                confidence: Confidence::High,
                is_estimate: true,
                prerequisites: vec![Prerequisite {
                    kind: "hardware".into(),
                    description: "Vulkan runtime available".into(),
                    met: true,
                    download_bytes: None,
                    license: None,
                    command: None,
                }],
                download_bytes: 0,
                license: None,
                restart_required: true,
                applicable: true,
                unavailable_reason: None,
                changes: vec![SettingChange {
                    key: key.into(),
                    from: json!(current_val),
                    to: json!("vulkan"),
                    raw_value: "vulkan".into(),
                }],
                status: SuggestionStatus::Open,
            });
        } else if !input.detected.vulkan_runtime_available
            && input.verified_acceleration.state != "gpu"
        {
            // GPU exists, Vulkan loader is missing.
            let blocker = input
                .detected
                .vulkan_blocker
                .clone()
                .unwrap_or_else(|| "Vulkan runtime library (libvulkan.so.1) not found".into());
            let evidence = vec![
                EvidenceItem {
                    source: "detected_hardware".into(),
                    detail: "GPU hardware detected on this host".into(),
                    measured: true,
                },
                EvidenceItem {
                    source: "detected_hardware".into(),
                    detail: blocker.clone(),
                    measured: true,
                },
            ];
            let fp = evidence_fingerprint(&evidence);
            out.push(Suggestion {
                id: "accel.vulkan-runtime-missing".into(),
                category: Category::Acceleration,
                title: "Install Vulkan runtime to enable GPU acceleration".into(),
                summary: format!("A GPU is present, but Vulkan cannot initialize: {blocker}"),
                evidence,
                evidence_fingerprint: fp,
                benefit:
                    "Estimated faster transcription once Vulkan GPU acceleration is available."
                        .into(),
                downside: "Requires installing the system Vulkan loader package.".into(),
                confidence: Confidence::Medium,
                is_estimate: true,
                prerequisites: vec![Prerequisite {
                    kind: "dependency".into(),
                    description: blocker,
                    met: false,
                    download_bytes: None,
                    license: None,
                    command: Some("voxtype doctor".into()),
                }],
                download_bytes: 0,
                license: None,
                restart_required: true,
                applicable: false,
                unavailable_reason: Some(
                    "System Vulkan loader must be installed before GPU acceleration can be used."
                        .into(),
                ),
                changes: Vec::new(),
                status: SuggestionStatus::Open,
            });
        }
    }

    // 3c. NPU path issues (Intel NPU requested via OpenVINO or Qualcomm Hexagon NPU with issues).
    if input.config.engine == TranscriptionEngine::OpenVino && !input.detected.intel_npu_detected {
        let evidence = vec![
            EvidenceItem {
                source: "config".into(),
                detail: "engine = \"openvino\" is configured".into(),
                measured: true,
            },
            EvidenceItem {
                source: "detected_hardware".into(),
                detail: "No Intel NPU device (/dev/accel/accel0) detected".into(),
                measured: true,
            },
        ];
        let fp = evidence_fingerprint(&evidence);
        out.push(Suggestion {
            id: "accel.npu-unavailable".into(),
            category: Category::Acceleration,
            title: "Intel NPU device not detected for OpenVINO engine".into(),
            summary: "engine = \"openvino\" is selected, but /dev/accel/accel0 is absent on this \
                      host."
                .into(),
            evidence,
            evidence_fingerprint: fp,
            benefit: "Avoids OpenVINO NPU initialization failure or unexpected CPU fallback."
                .into(),
            downside: "Requires Intel NPU kernel driver/hardware or switching to a standard local \
                       engine."
                .into(),
            confidence: Confidence::High,
            is_estimate: false,
            prerequisites: vec![Prerequisite {
                kind: "hardware".into(),
                description: "Intel NPU device node (/dev/accel/accel0)".into(),
                met: false,
                download_bytes: None,
                license: None,
                command: None,
            }],
            download_bytes: 0,
            license: None,
            restart_required: true,
            applicable: false,
            unavailable_reason: Some("No Intel NPU hardware/driver detected on this host.".into()),
            changes: Vec::new(),
            status: SuggestionStatus::Open,
        });
    } else if let Some(issue) = &input.detected.hexagon_npu_issue {
        let evidence = vec![EvidenceItem {
            source: "detected_hardware".into(),
            detail: format!("Qualcomm Hexagon NPU detected, but not usable: {issue}"),
            measured: true,
        }];
        let fp = evidence_fingerprint(&evidence);
        out.push(Suggestion {
            id: "accel.hexagon-npu-blocked".into(),
            category: Category::Acceleration,
            title: "Qualcomm Hexagon NPU detected but blocked".into(),
            summary: format!("Hexagon NPU hardware was found on this host: {issue}"),
            evidence,
            evidence_fingerprint: fp,
            benefit: "Fixing permissions/runtime may allow offloading transcription to the NPU."
                .into(),
            downside: "Requires system udev/driver configuration.".into(),
            confidence: Confidence::Medium,
            is_estimate: true,
            prerequisites: vec![Prerequisite {
                kind: "hardware".into(),
                description: issue.clone(),
                met: false,
                download_bytes: None,
                license: None,
                command: Some("voxtype setup npu --status".into()),
            }],
            download_bytes: 0,
            license: None,
            restart_required: true,
            applicable: false,
            unavailable_reason: Some(issue.clone()),
            changes: Vec::new(),
            status: SuggestionStatus::Open,
        });
    }

    // 3d. Memory pressure: low available RAM while keeping a local model resident.
    if let Some(avail_mb) = input.detected.available_memory_mb {
        let resident =
            !input.config.whisper.on_demand_loading && !input.config.whisper.gpu_isolation;
        if resident && avail_mb < 1_500 {
            let evidence = vec![
                EvidenceItem {
                    source: "detected_hardware".into(),
                    detail: format!("Available system memory is low ({avail_mb} MiB)"),
                    measured: true,
                },
                EvidenceItem {
                    source: "config".into(),
                    detail: "Model is kept resident (on_demand_loading = false, gpu_isolation = \
                             false)"
                        .into(),
                    measured: true,
                },
            ];
            let fp = evidence_fingerprint(&evidence);
            out.push(Suggestion {
                id: "accel.memory-pressure".into(),
                category: Category::Acceleration,
                title: "Enable on-demand loading to reduce memory pressure".into(),
                summary: format!(
                    "Only {avail_mb} MiB of RAM is currently available while keeping the model \
                     loaded in memory."
                ),
                evidence,
                evidence_fingerprint: fp,
                benefit: "Estimated lower idle memory footprint by loading weights only during \
                          transcription."
                    .into(),
                downside: "Adds cold-start model load time to each dictation (estimate).".into(),
                confidence: Confidence::Medium,
                is_estimate: true,
                prerequisites: Vec::new(),
                download_bytes: 0,
                license: None,
                restart_required: true,
                applicable: true,
                unavailable_reason: None,
                changes: vec![SettingChange {
                    key: "whisper.on_demand_loading".into(),
                    from: json!(false),
                    to: json!(true),
                    raw_value: "true".into(),
                }],
                status: SuggestionStatus::Open,
            });
        }
    }

    // 5. accel.on-demand-cold-start (mirror of accel.memory-pressure on high-RAM machines)
    if !streaming_blocked {
        if let Some((key, true)) = active_local_on_demand(&input.config) {
            let high_ram = input
                .detected
                .total_memory_mb
                .filter(|&total| total >= 16_384);
            let not_low_avail = input
                .detected
                .available_memory_mb
                .is_none_or(|avail| avail >= 1_500);
            if let (Some(total_mb), true) = (high_ram, not_low_avail) {
                let evidence = vec![
                    EvidenceItem {
                        source: "config".into(),
                        detail: format!(
                            "{key} = true reloads model weights from disk on every utterance"
                        ),
                        measured: true,
                    },
                    EvidenceItem {
                        source: "detected_hardware".into(),
                        detail: format!("System has {total_mb} MiB total RAM (>= 16 GiB)"),
                        measured: true,
                    },
                ];
                let fp = evidence_fingerprint(&evidence);
                out.push(Suggestion {
                    id: "accel.on-demand-cold-start".into(),
                    category: Category::Acceleration,
                    title: "Keep local model resident to eliminate cold-start reload latency"
                        .into(),
                    summary: format!(
                        "{key} is enabled on a machine with {total_mb} MiB of RAM, reloading the \
                         model from disk on every dictation."
                    ),
                    evidence,
                    evidence_fingerprint: fp,
                    benefit: "Keeps the model resident in memory and removes cold-start reload \
                              latency on every utterance."
                        .into(),
                    downside: "Keeps model weights allocated in RAM/VRAM while the daemon is idle."
                        .into(),
                    confidence: Confidence::Medium,
                    is_estimate: true,
                    prerequisites: Vec::new(),
                    download_bytes: 0,
                    license: None,
                    restart_required: true,
                    applicable: true,
                    unavailable_reason: None,
                    changes: vec![SettingChange {
                        key: key.into(),
                        from: json!(true),
                        to: json!(false),
                        raw_value: "false".into(),
                    }],
                    status: SuggestionStatus::Open,
                });
            }
        }
    }

    // 6. whisper.context-window
    if is_whisper_local(&input.config) && !input.config.whisper.context_window_optimization {
        let evidence = vec![EvidenceItem {
            source: "config".into(),
            detail: "whisper.context_window_optimization = false on local Whisper".into(),
            measured: true,
        }];
        let fp = evidence_fingerprint(&evidence);
        out.push(Suggestion {
            id: "whisper.context-window".into(),
            category: Category::Acceleration,
            title: "Enable Whisper short-clip context window optimization".into(),
            summary: "whisper.context_window_optimization is off, so short push-to-talk clips \
                      still encode a full 30-second context window."
                .into(),
            evidence,
            evidence_fingerprint: fp,
            benefit: "Speeds up short push-to-talk transcriptions (<22.5s) on both CPU and GPU by \
                      sizing the encoder context to the recording length."
                .into(),
            downside: "Rarely less stable on very short or clipped utterances; disable again if \
                       short phrases repeat or cut off."
                .into(),
            confidence: Confidence::Medium,
            is_estimate: true,
            prerequisites: Vec::new(),
            download_bytes: 0,
            license: None,
            restart_required: true,
            applicable: true,
            unavailable_reason: None,
            changes: vec![SettingChange {
                key: "whisper.context_window_optimization".into(),
                from: json!(false),
                to: json!(true),
                raw_value: "true".into(),
            }],
            status: SuggestionStatus::Open,
        });
    }
}

// ---------------------------------------------------------------------------
// 3b. VAD silence trimming & cloud/remote Opus upload rules (#7, #8)
// ---------------------------------------------------------------------------

fn evaluate_vad_and_cloud_upload(
    input: &AdvisorInput,
    prereqs: &PrereqStatus,
    out: &mut Vec<Suggestion>,
) {
    let config = &input.config;

    // 7. vad.silence-trim
    if !config.vad.enabled {
        let explicit_whisper_vad = config.vad.backend == VadBackend::Whisper;
        let auto_on_whisper =
            config.engine == TranscriptionEngine::Whisper && config.vad.backend == VadBackend::Auto;

        let mut evidence = vec![EvidenceItem {
            source: "config".into(),
            detail:
                "vad.enabled = false (silent recordings and trailing silence are sent straight \
                     to transcription)"
                    .into(),
            measured: true,
        }];
        if explicit_whisper_vad {
            evidence.push(EvidenceItem {
                source: "config".into(),
                detail: "vad.backend = \"whisper\" (uses Silero VAD model)".into(),
                measured: true,
            });
        }

        let mut changes = vec![SettingChange {
            key: "vad.enabled".into(),
            from: json!(false),
            to: json!(true),
            raw_value: "true".into(),
        }];
        if auto_on_whisper {
            changes.push(SettingChange {
                key: "vad.backend".into(),
                from: json!("auto"),
                to: json!("energy"),
                raw_value: "energy".into(),
            });
        }

        let (prerequisites, applicable, unavailable_reason) = if explicit_whisper_vad {
            let prereq = Prerequisite {
                kind: "model_download".into(),
                description: if prereqs.vad_model_installed {
                    "Silero VAD model is installed".into()
                } else {
                    "Download the Silero VAD model (`voxtype setup vad`)".into()
                },
                met: prereqs.vad_model_installed,
                download_bytes: None,
                license: None,
                command: (!prereqs.vad_model_installed).then(|| "voxtype setup vad".into()),
            };
            (
                vec![prereq],
                prereqs.vad_model_installed,
                (!prereqs.vad_model_installed).then(|| {
                    "Silero VAD model is missing; run `voxtype setup vad` or switch vad.backend to \
                     \"energy\"."
                        .into()
                }),
            )
        } else {
            (Vec::new(), true, None)
        };

        let fp = evidence_fingerprint(&evidence);
        out.push(Suggestion {
            id: "vad.silence-trim".into(),
            category: Category::Acceleration,
            title: "Enable Voice Activity Detection (VAD) to skip silence".into(),
            summary: "Voice Activity Detection is disabled, so accidental silent key presses and \
                      trailing silence are sent straight to the transcriber."
                .into(),
            evidence,
            evidence_fingerprint: fp,
            benefit:
                "Skips accidental silent recordings (preventing ASR hallucinations) and trims \
                      trailing silence for faster inference."
                    .into(),
            downside: "Very quiet speech or a low-gain microphone can occasionally be rejected as \
                       silence; lower vad.threshold if quiet phrases are dropped."
                .into(),
            confidence: Confidence::Medium,
            is_estimate: true,
            prerequisites,
            download_bytes: 0,
            license: None,
            restart_required: true,
            applicable,
            unavailable_reason,
            changes,
            status: SuggestionStatus::Open,
        });
    }

    // 8. cloud.opus-upload
    let voxtype_cloud_wav = config.engine == TranscriptionEngine::VoxtypeCloud
        && config
            .voxtype_cloud
            .as_ref()
            .is_some_and(|vc| vc.upload_format == CloudUploadFormat::Wav);
    let whisper_remote_wav = config.engine == TranscriptionEngine::Whisper
        && config.whisper.effective_mode() == WhisperMode::Remote
        && config.whisper.remote_audio_format == RemoteAudioFormat::Wav;

    if voxtype_cloud_wav {
        let evidence = vec![
            EvidenceItem {
                source: "config".into(),
                detail: "voxtype-cloud.upload_format = \"wav\" uploads uncompressed 16 kHz PCM"
                    .into(),
                measured: true,
            },
            EvidenceItem {
                source: "detected_driver".into(),
                detail: if prereqs.ffmpeg_available {
                    "ffmpeg is available on PATH for Ogg Opus encoding".into()
                } else {
                    "ffmpeg is not currently on PATH (required for Voxtype Cloud Opus uploads)"
                        .into()
                },
                measured: true,
            },
        ];
        let fp = evidence_fingerprint(&evidence);
        out.push(Suggestion {
            id: "cloud.opus-upload".into(),
            category: Category::Acceleration,
            title: "Use Opus upload compression for Voxtype Cloud".into(),
            summary: "voxtype-cloud.upload_format is set to \"wav\", uploading uncompressed audio \
                      instead of Ogg Opus."
                .into(),
            evidence,
            evidence_fingerprint: fp,
            benefit: "Compresses uploads ~10x smaller with Ogg Opus, lowering upload latency and \
                      bandwidth."
                .into(),
            downside: "Adds a brief local ffmpeg encode step (~10–20 ms) before uploading.".into(),
            confidence: Confidence::High,
            is_estimate: true,
            prerequisites: vec![Prerequisite {
                kind: "dependency".into(),
                description: "ffmpeg installed on PATH for Ogg Opus encoding".into(),
                met: prereqs.ffmpeg_available,
                download_bytes: None,
                license: None,
                command: None,
            }],
            download_bytes: 0,
            license: None,
            restart_required: true,
            applicable: prereqs.ffmpeg_available,
            unavailable_reason: (!prereqs.ffmpeg_available).then(|| {
                "Install ffmpeg on PATH before switching voxtype-cloud.upload_format to \"opus\"."
                    .into()
            }),
            changes: vec![SettingChange {
                key: "voxtype-cloud.upload_format".into(),
                from: json!("wav"),
                to: json!("opus"),
                raw_value: "opus".into(),
            }],
            status: SuggestionStatus::Open,
        });
    } else if whisper_remote_wav {
        let evidence = vec![EvidenceItem {
            source: "config".into(),
            detail: "whisper.mode = \"remote\" with whisper.remote_audio_format = \"wav\" \
                     uploads uncompressed 16 kHz PCM"
                .into(),
            measured: true,
        }];
        let fp = evidence_fingerprint(&evidence);
        out.push(Suggestion {
            id: "cloud.opus-upload".into(),
            category: Category::Acceleration,
            title: "Use Opus upload compression for remote Whisper".into(),
            summary: "Remote Whisper uploads uncompressed WAV audio; switching to Ogg Opus cuts \
                      upload size roughly 10x using the built-in encoder."
                .into(),
            evidence,
            evidence_fingerprint: fp,
            benefit: "Compresses remote uploads ~10x smaller with Ogg Opus, reducing upload \
                      latency over slower networks."
                .into(),
            downside: "Requires the remote endpoint to decode Ogg Opus audio; switch back to \
                       \"wav\" if your server rejects Opus uploads."
                .into(),
            confidence: Confidence::Medium,
            is_estimate: true,
            prerequisites: Vec::new(),
            download_bytes: 0,
            license: None,
            restart_required: true,
            applicable: true,
            unavailable_reason: None,
            changes: vec![SettingChange {
                key: "whisper.remote_audio_format".into(),
                from: json!("wav"),
                to: json!("opus"),
                raw_value: "opus".into(),
            }],
            status: SuggestionStatus::Open,
        });
    }
}

// ---------------------------------------------------------------------------
// 4. Subprocess isolation vs resident residency rules (#1014)
// ---------------------------------------------------------------------------

fn evaluate_isolation_and_residency(input: &AdvisorInput, out: &mut Vec<Suggestion>) {
    if !is_whisper_local(&input.config) {
        return;
    }

    // Only emit isolation/residency advice when:
    // - the user has `gpu_isolation = true` (worth explaining cold-start vs VRAM reclamation), OR
    // - a local benchmark has been recorded for the active engine/model that shows a meaningful
    //   tradeoff.
    let bench =
        input.state.benchmark.as_ref().filter(|b| {
            b.engine == input.config.engine.name() && b.model == input.config.model_name()
        });

    if let Some(b) = bench {
        let overhead_ms = b.isolated_ms.saturating_sub(b.resident_ms);
        let rss_note = match (b.resident_rss_mb, b.isolated_idle_rss_mb) {
            (Some(res), Some(idle)) => format!(
                "Measured memory: ~{res} MiB resident vs ~{idle} MiB idle when isolated \
                 (reclaims ~{} MiB between utterances).",
                res.saturating_sub(idle)
            ),
            _ => "Subprocess isolation exits after each utterance to reclaim VRAM/RAM.".into(),
        };

        if input.config.whisper.gpu_isolation && overhead_ms >= 200 {
            let evidence = vec![
                EvidenceItem {
                    source: "local_benchmark".into(),
                    detail: format!(
                        "Measured latency: {} ms resident vs {} ms isolated (+{} ms cold-start \
                         overhead per utterance)",
                        b.resident_ms, b.isolated_ms, overhead_ms
                    ),
                    measured: true,
                },
                EvidenceItem {
                    source: "local_benchmark".into(),
                    detail: rss_note,
                    measured: true,
                },
            ];
            let fp = evidence_fingerprint(&evidence);
            out.push(Suggestion {
                id: "isolation.resident-vs-subprocess".into(),
                category: Category::Isolation,
                title: "Keep model resident to eliminate measured cold-start latency".into(),
                summary: format!(
                    "Subprocess isolation (`gpu_isolation = true`) reclaims memory after each \
                     utterance and isolates native crashes, but measured +{overhead_ms} ms of \
                     cold-start latency per dictation on this machine."
                ),
                evidence,
                evidence_fingerprint: fp,
                benefit: format!(
                    "Measured latency reduction from {} ms to {} ms per dictation by keeping \
                     weights resident.",
                    b.isolated_ms, b.resident_ms
                ),
                downside: "Keeps model weights resident in RAM/VRAM while idle instead of \
                           reclaiming memory after every utterance."
                    .into(),
                confidence: Confidence::High,
                is_estimate: false,
                prerequisites: Vec::new(),
                download_bytes: 0,
                license: None,
                restart_required: true,
                applicable: true,
                unavailable_reason: None,
                changes: vec![SettingChange {
                    key: "whisper.gpu_isolation".into(),
                    from: json!(true),
                    to: json!(false),
                    raw_value: "false".into(),
                }],
                status: SuggestionStatus::Open,
            });
        }
        return;
    }

    // Without a local benchmark, only surface guidance when `gpu_isolation = true`
    // and label everything clearly as an estimate (never claiming isolation
    // improves latency).
    if input.config.whisper.gpu_isolation {
        let evidence = vec![
            EvidenceItem {
                source: "config".into(),
                detail: "whisper.gpu_isolation = true spawns a fresh worker per utterance".into(),
                measured: true,
            },
            EvidenceItem {
                source: "estimate".into(),
                detail: "Unmeasured estimate: subprocess isolation improves memory reclamation \
                         and crash isolation, but adds cold-start model load latency on every \
                         dictation. Run `voxtype advise benchmark --consent` to measure on this \
                         machine."
                    .into(),
                measured: false,
            },
        ];
        let fp = evidence_fingerprint(&evidence);
        out.push(Suggestion {
            id: "isolation.resident-vs-subprocess".into(),
            category: Category::Isolation,
            title: "Subprocess isolation trades cold-start latency for memory reclamation".into(),
            summary: "gpu_isolation = true releases GPU/RAM memory after every utterance and \
                      isolates native driver crashes, at the cost of reloading the model each \
                      time (unmeasured estimate — run `voxtype advise benchmark --consent` to \
                      measure)."
                .into(),
            evidence,
            evidence_fingerprint: fp,
            benefit: "Estimated faster repeated dictations if you disable gpu_isolation and keep \
                      the model resident."
                .into(),
            downside: "Disabling gpu_isolation keeps VRAM/RAM allocated while idle and removes \
                       per-utterance process isolation."
                .into(),
            confidence: Confidence::Low,
            is_estimate: true,
            prerequisites: Vec::new(),
            download_bytes: 0,
            license: None,
            restart_required: true,
            applicable: true,
            unavailable_reason: None,
            changes: vec![SettingChange {
                key: "whisper.gpu_isolation".into(),
                from: json!(true),
                to: json!(false),
                raw_value: "false".into(),
            }],
            status: SuggestionStatus::Open,
        });
    }
}
