//! End-to-end CLI tests for `voxtype meeting trim`, `duplicate`, and `split`
//! against scratch XDG directories.

use std::path::PathBuf;
use std::process::{Command, Output};

use chrono::{Duration, Utc};
use voxtype::meeting::assistant::summarize::SUMMARY_FILE;
use voxtype::meeting::data::{
    ActionItem, AudioSource, Chapter, MeetingMetadata, MeetingStatus, MeetingSummary, Transcript,
    TranscriptSegment,
};
use voxtype::meeting::retained_audio::{self, AudioRetainer, Encoder, SAMPLE_RATE};
use voxtype::meeting::{MeetingId, MeetingStorage, StorageConfig};

struct Scratch {
    dir: tempfile::TempDir,
}

impl Scratch {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        for sub in [
            "config/voxtype",
            "data/voxtype",
            "state/voxtype",
            "runtime/voxtype",
            "bin",
        ] {
            std::fs::create_dir_all(dir.path().join(sub)).unwrap();
        }
        Self { dir }
    }

    fn path(&self, sub: &str) -> PathBuf {
        self.dir.path().join(sub)
    }

    fn storage(&self) -> MeetingStorage {
        MeetingStorage::open(StorageConfig {
            storage_path: self.path("data/voxtype/meetings"),
            retain_audio: true,
            max_meetings: 0,
            my_name: None,
        })
        .unwrap()
    }

    fn voxtype(&self, args: &[&str]) -> Output {
        self.voxtype_with_path(args, None)
    }

    fn voxtype_with_path(&self, args: &[&str], extra_bin: Option<&std::path::Path>) -> Output {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_voxtype"));
        cmd.env_remove("DISPLAY")
            .env_remove("WAYLAND_DISPLAY")
            .env("XDG_CONFIG_HOME", self.path("config"))
            .env("XDG_DATA_HOME", self.path("data"))
            .env("XDG_STATE_HOME", self.path("state"))
            .env("XDG_RUNTIME_DIR", self.path("runtime"))
            .args(args);
        if let Some(bin) = extra_bin {
            let base = std::env::var("PATH").unwrap_or_default();
            cmd.env("PATH", format!("{}:{base}", bin.display()));
        }
        cmd.output().unwrap()
    }

    /// Seed a completed 20-second meeting with 4 segments, edits, labels,
    /// notes, optional summary, and optional retained audio.
    fn seed_meeting(
        &self,
        title: &str,
        with_summary: bool,
        with_audio: Option<Encoder>,
    ) -> (String, PathBuf) {
        let storage = self.storage();
        let started_at = chrono::DateTime::parse_from_rfc3339("2026-11-12T10:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let mut meta = MeetingMetadata::new(Some(title.to_string()));
        meta.started_at = started_at;
        meta.ended_at = Some(started_at + Duration::seconds(20));
        meta.duration_secs = Some(20);
        meta.status = MeetingStatus::Completed;
        meta.audio_retained = with_audio.is_some();
        let folder = storage.create_meeting(&meta).unwrap();
        meta.storage_path = Some(folder.clone());
        storage.update_meeting(&meta).unwrap();

        let mut transcript = Transcript::new();
        for (id, start_ms, end_ms, source, speaker, text, chunk_id) in [
            (
                0,
                1_000,
                4_000,
                AudioSource::Microphone,
                "You",
                "Opening kickoff apple.",
                0,
            ),
            (
                1,
                5_000,
                9_000,
                AudioSource::Loopback,
                "Remote 1",
                "Core roadmap banana.",
                0,
            ),
            (
                2,
                10_000,
                14_000,
                AudioSource::Microphone,
                "You",
                "Second topic cherry.",
                1,
            ),
            (
                3,
                15_000,
                19_000,
                AudioSource::Loopback,
                "Remote 2",
                "Forgotten tail durian.",
                2,
            ),
        ] {
            let mut seg = TranscriptSegment::new(id, start_ms, end_ms, text.into(), chunk_id);
            seg.source = source;
            seg.speaker_id = Some(speaker.into());
            transcript.add_segment(seg);
        }
        transcript.total_chunks = 3;
        transcript.audio_ms = 20_000;
        storage.save_transcript(&meta.id, &transcript).unwrap();
        storage
            .set_speaker_label(&meta.id, "Remote 1", "Dana")
            .unwrap();
        storage
            .edit_segment_text(&meta.id, 1, "Core roadmap banana revised.", true)
            .unwrap();
        storage
            .annotate_segment(&meta.id, 2, "Follow up", true, true)
            .unwrap();
        storage.set_notes(&meta.id, "Important notes.\n").unwrap();

        if with_summary {
            let summary = MeetingSummary {
                summary: "Original summary mentioning durian tail.".into(),
                key_points: vec!["Apple and durian".into()],
                action_items: vec![ActionItem {
                    description: "Review roadmap".into(),
                    assignee: Some("Dana".into()),
                    due_date: Some("Friday".into()),
                    completed: false,
                    due_on: None,
                    source_ms: Some(5_000),
                }],
                decisions: vec!["Ship v2".into()],
                chapters: vec![Chapter {
                    start_ms: 5_000,
                    title: "Roadmap".into(),
                }],
                generated_at: Utc::now(),
                model: Some("claude".into()),
                stale: false,
            };
            storage.save_summary(&meta.id, &summary).unwrap();
            std::fs::write(
                folder.join(SUMMARY_FILE),
                format!(
                    "# {title}\n\n_2026-11-12 10:00 · summarized by Claude on 2026-11-12 10:30_\n\n{}",
                    voxtype::meeting::summary::summary_to_markdown(&summary)
                ),
            )
            .unwrap();
        }

        if let Some(encoder) = with_audio {
            let mut retainer = AudioRetainer::start(&folder, encoder).unwrap();
            let samples = |amp: f32| -> Vec<f32> {
                (0..(5 * SAMPLE_RATE as usize))
                    .map(|i| {
                        let t = i as f32 / SAMPLE_RATE as f32;
                        amp * (2.0 * std::f32::consts::PI * 440.0 * t).sin()
                    })
                    .collect()
            };
            for i in 0..4u32 {
                retainer.push(
                    samples(if i % 2 == 0 { 0.4 } else { 0.1 }),
                    samples(if i % 2 == 1 { 0.4 } else { 0.1 }),
                );
            }
            assert!(retainer.finish());
        }

        (meta.id.to_string(), folder)
    }
}

fn stdout(output: &Output) -> String {
    assert!(
        output.status.success(),
        "voxtype failed (status {:?}):\nstdout: {}\nstderr: {}",
        output.status.code(),
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout.clone()).unwrap()
}

#[test]
fn cli_trim_crops_transcript_audio_waveform_search_and_marks_summary_stale() {
    let s = Scratch::new();
    let encoder = Encoder::detect();
    let (id, folder) = s.seed_meeting("Release Sync", true, Some(encoder));

    let out = stdout(&s.voxtype(&[
        "meeting",
        "trim",
        &id[..8],
        "--start",
        "5.0",
        "--end-line",
        "2",
        "--json",
    ]));
    let v: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(v["meeting_id"], id);
    assert_eq!(v["cut_start_ms"], 5_000);
    assert_eq!(v["cut_end_ms"], 14_000);
    assert_eq!(v["duration_ms"], 9_000);
    assert_eq!(v["segments_before"], 4);
    assert_eq!(v["segments_after"], 2);
    assert_eq!(v["segments_dropped"], 2);
    assert_eq!(v["audio_trimmed"], true);
    assert_eq!(v["summary_stale"], true);

    // `show --json` shows rebased segments, preserved edits/annotations, stale summary.
    let show: serde_json::Value =
        serde_json::from_str(&stdout(&s.voxtype(&["meeting", "show", &id, "--json"]))).unwrap();
    assert_eq!(show["metadata"]["duration_secs"], 9);
    assert_eq!(show["metadata"]["summary"]["stale"], true);
    let segs = show["transcript"]["segments"].as_array().unwrap();
    assert_eq!(segs.len(), 2);
    assert_eq!(segs[0]["id"], 1);
    assert_eq!(segs[0]["start_ms"], 0);
    assert_eq!(segs[0]["text"], "Core roadmap banana revised.");
    assert_eq!(segs[0]["speaker_label"], "Dana");
    assert_eq!(segs[1]["id"], 2);
    assert_eq!(segs[1]["start_ms"], 5_000);
    assert_eq!(segs[1]["annotation"]["text"], "Follow up");

    // `actions --json` surfaces summary_stale: true.
    let actions: serde_json::Value =
        serde_json::from_str(&stdout(&s.voxtype(&["meeting", "actions", &id, "--json"]))).unwrap();
    assert_eq!(actions["summary_stale"], true);

    // `summarize` warns that the saved summary is out of date.
    let sum = s.voxtype(&["meeting", "summarize", &id]);
    assert!(sum.status.success());
    let sum_err = String::from_utf8_lossy(&sum.stderr);
    assert!(sum_err.contains("out of date"), "{sum_err}");

    // Search drops trimmed segments ("apple", "durian") and rebases kept ones ("cherry" at 5s).
    let dropped_hits: serde_json::Value = serde_json::from_str(&stdout(
        &s.voxtype(&["meeting", "search", "durian", "--json"]),
    ))
    .unwrap();
    // Note: "durian" still appears in the stale summary, NOT as a transcript segment!
    assert!(
        dropped_hits["results"]
            .as_array()
            .unwrap()
            .iter()
            .all(|h| h["kind"] != "segment"),
        "{dropped_hits}"
    );
    let kept_hits: serde_json::Value = serde_json::from_str(&stdout(
        &s.voxtype(&["meeting", "search", "cherry", "--json"]),
    ))
    .unwrap();
    let arr = kept_hits["results"].as_array().unwrap();
    assert_eq!(arr.len(), 1);
    assert_eq!(arr[0]["start_ms"], 5_000);

    // Waveform matches the new ~9s duration when ffmpeg is installed.
    if voxtype::meeting::waveform::find_ffmpeg().is_some() {
        let wave: serde_json::Value =
            serde_json::from_str(&stdout(&s.voxtype(&["meeting", "waveform", &id, "--json"])))
                .unwrap();
        let dur = wave["duration_ms"].as_u64().unwrap();
        assert!((dur as i64 - 9_000).abs() < 250, "waveform duration {dur}");
        assert!(folder.join("waveform.json").is_file());
    }
}

#[test]
fn cli_trim_refuses_active_meetings_and_invalid_ranges() {
    let s = Scratch::new();
    let (id, _) = s.seed_meeting("Active Call", false, None);

    // Mark as live recording in runtime state.
    std::fs::write(
        s.path("runtime/voxtype/meeting_state"),
        format!("recording\n{id}\n"),
    )
    .unwrap();
    let live_err = s.voxtype(&["meeting", "trim", &id, "--end", "10"]);
    assert!(!live_err.status.success());
    assert!(
        String::from_utf8_lossy(&live_err.stderr).contains("still active"),
        "{}",
        String::from_utf8_lossy(&live_err.stderr)
    );
    std::fs::remove_file(s.path("runtime/voxtype/meeting_state")).unwrap();

    // Mark as interrupted in storage.
    let storage = s.storage();
    let mid = MeetingId::parse(&id).unwrap();
    let mut m = storage.get_meeting(&mid).unwrap().unwrap();
    m.status = MeetingStatus::Interrupted;
    storage.update_meeting(&m).unwrap();
    let int_err = s.voxtype(&["meeting", "trim", &id, "--end", "10"]);
    assert!(!int_err.status.success());
    assert!(
        String::from_utf8_lossy(&int_err.stderr).contains("interrupted"),
        "{}",
        String::from_utf8_lossy(&int_err.stderr)
    );

    // Restore completed status and verify invalid ranges fail cleanly.
    m.status = MeetingStatus::Completed;
    storage.update_meeting(&m).unwrap();
    assert!(!s
        .voxtype(&["meeting", "trim", &id, "--start", "15", "--end", "5"])
        .status
        .success());
    assert!(!s
        .voxtype(&["meeting", "trim", &id, "--end", "99:00"])
        .status
        .success());
    assert!(!s
        .voxtype(&["meeting", "trim", &id, "--end-line", "99"])
        .status
        .success());
}

#[test]
fn cli_trim_with_regenerate_summary_rewrites_fresh_summary() {
    let s = Scratch::new();
    let (id, _) = s.seed_meeting("Summary Trim", true, None);

    // Fake claude binary streaming the stream-json envelope and logging stdin.
    let fake_bin = s.path("bin");
    let claude = fake_bin.join("claude");
    let prompt_log = s.path("claude-prompt.txt");
    let reply_file = s.path("claude-reply.jsonl");
    let summary_payload = serde_json::json!({
        "overview": "Fresh trimmed summary.",
        "key_points": ["Only kept lines"],
        "decisions": [],
        "action_items": [],
        "chapters": []
    })
    .to_string();
    let stream_reply = format!(
        "{}\n{}\n",
        r#"{"type":"system","subtype":"init"}"#,
        serde_json::json!({
            "type": "result",
            "subtype": "success",
            "is_error": false,
            "result": summary_payload,
        })
    );
    std::fs::write(&reply_file, stream_reply).unwrap();
    let script = format!("#!/bin/sh\ncat > {:?}\ncat {:?}\n", prompt_log, reply_file);
    std::fs::write(&claude, script).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&claude, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    std::fs::write(
        s.path("config/voxtype/config.toml"),
        "[meeting.assistant]\nagent = \"claude\"\n",
    )
    .unwrap();
    let allow = s.voxtype_with_path(
        &["meeting", "assistant", "allow", "claude"],
        Some(&fake_bin),
    );
    assert!(
        allow.status.success(),
        "{}",
        String::from_utf8_lossy(&allow.stderr)
    );

    let out = stdout(&s.voxtype_with_path(
        &[
            "meeting",
            "trim",
            &id,
            "--end-line",
            "1",
            "--regenerate-summary",
            "--json",
        ],
        Some(&fake_bin),
    ));
    let v: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(v["summary_regenerated"], true);
    assert_eq!(v["summary_stale"], false);

    // Verify the assistant saw the kept text ("banana") and NOT the trimmed tail ("durian").
    let prompt = std::fs::read_to_string(&prompt_log).unwrap();
    assert!(prompt.contains("banana"), "{prompt}");
    assert!(!prompt.contains("durian"), "{prompt}");

    let show: serde_json::Value =
        serde_json::from_str(&stdout(&s.voxtype(&["meeting", "show", &id, "--json"]))).unwrap();
    assert_eq!(
        show["metadata"]["summary"]["summary"],
        "Fresh trimmed summary."
    );
    assert!(show["metadata"]["summary"].get("stale").is_none());
}

#[test]
fn cli_duplicate_and_split_create_independent_aligned_meetings() {
    let s = Scratch::new();
    let (id, orig_folder) = s.seed_meeting("All Hands", true, Some(Encoder::Wav));

    // 1. Duplicate with custom title.
    let dup_out = stdout(&s.voxtype(&[
        "meeting",
        "duplicate",
        &id,
        "--title",
        "All Hands (Backup)",
        "--json",
    ]));
    let dup: serde_json::Value = serde_json::from_str(&dup_out).unwrap();
    let copy_id = dup["meeting_id"].as_str().unwrap().to_string();
    assert_eq!(dup["title"], "All Hands (Backup)");
    assert_ne!(copy_id, id);
    assert_eq!(dup["segments"], 4);
    assert_eq!(dup["audio_retained"], true);

    // 2. Split the original at segment 2 ("Second topic cherry.").
    let split_out = stdout(&s.voxtype(&[
        "meeting",
        "split",
        &id,
        "--at-line",
        "2",
        "--title-part2",
        "All Hands - Q&A",
        "--json",
    ]));
    let split: serde_json::Value = serde_json::from_str(&split_out).unwrap();
    assert_eq!(split["split_ms"], 10_000);
    assert_eq!(split["part1"]["meeting_id"], id);
    assert_eq!(split["part1"]["segments"], 2);
    assert_eq!(split["part1"]["duration_ms"], 10_000);
    assert_eq!(split["part1_summary_stale"], true);
    let p2_id = split["part2"]["meeting_id"].as_str().unwrap().to_string();
    assert_eq!(split["part2"]["title"], "All Hands - Q&A");
    assert_eq!(split["part2"]["segments"], 2);
    assert_eq!(split["part2"]["duration_ms"], 10_000);

    // Part 2 starts with segment 2 rebased to 0ms, preserving annotation and notes.
    let p2_show: serde_json::Value =
        serde_json::from_str(&stdout(&s.voxtype(&["meeting", "show", &p2_id, "--json"]))).unwrap();
    assert_eq!(p2_show["transcript"]["segments"][0]["id"], 2);
    assert_eq!(p2_show["transcript"]["segments"][0]["start_ms"], 0);
    assert_eq!(
        p2_show["transcript"]["segments"][0]["annotation"]["text"],
        "Follow up"
    );
    assert_eq!(p2_show["notes"], "Important notes.\n");

    // Audio tracks exist and match 10s on both parts, while the backup still has 20s.
    let p2_folder = PathBuf::from(split["part2"]["folder"].as_str().unwrap());
    let copy_folder = PathBuf::from(dup["folder"].as_str().unwrap());
    assert_eq!(
        retained_audio::retained_files(&orig_folder).len(),
        3,
        "Part 1 keeps all tracks"
    );
    assert_eq!(
        retained_audio::retained_files(&p2_folder).len(),
        3,
        "Part 2 gets all tracks"
    );
    assert_eq!(
        voxtype::meeting::trim::measure_audio_ms(&orig_folder).unwrap(),
        Some(10_000)
    );
    assert_eq!(
        voxtype::meeting::trim::measure_audio_ms(&p2_folder).unwrap(),
        Some(10_000)
    );
    assert_eq!(
        voxtype::meeting::trim::measure_audio_ms(&copy_folder).unwrap(),
        Some(20_000)
    );

    // Backup copy still has all 4 segments intact.
    let copy_show: serde_json::Value = serde_json::from_str(&stdout(
        &s.voxtype(&["meeting", "show", &copy_id, "--json"]),
    ))
    .unwrap();
    assert_eq!(
        copy_show["transcript"]["segments"]
            .as_array()
            .unwrap()
            .len(),
        4
    );

    // `meeting list --json` now shows all 3 meetings.
    let list: serde_json::Value =
        serde_json::from_str(&stdout(&s.voxtype(&["meeting", "list", "--json"]))).unwrap();
    assert_eq!(list.as_array().unwrap().len(), 3);

    // Also exercise `meeting split --at <TIME>` on the backup copy.
    let split_time_out =
        stdout(&s.voxtype(&["meeting", "split", &copy_id, "--at", "00:10", "--json"]));
    let split_time: serde_json::Value = serde_json::from_str(&split_time_out).unwrap();
    assert_eq!(split_time["split_ms"], 10_000);
    assert_eq!(split_time["part1"]["segments"], 2);
    assert_eq!(split_time["part2"]["segments"], 2);
    assert_eq!(split_time["part2"]["title"], "All Hands (Backup) (Part 2)");
}
