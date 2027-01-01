//! Trimming, duplicating and splitting ended meetings:
//! `voxtype meeting trim`, `voxtype meeting duplicate` and `voxtype meeting split`.
//!
//! All three refuse active, paused or interrupted meetings so they never race
//! with a recording daemon or touch unfinished recordings.
//!
//! Audio slicing stages every track (`mic`, `loopback`, `mixed`) to temporary
//! files in the destination folder and renames them atomically once every track
//! succeeds. Splitting writes and indexes Part 2 completely before trimming
//! Part 1 in place, so an error or crash mid-split never loses Part 2's data.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use chrono::Duration;
use serde::Serialize;

use crate::meeting::assistant::asks::ASKS_FILE;
use crate::meeting::assistant::summarize::SUMMARY_FILE;
use crate::meeting::data::{
    MeetingId, MeetingMetadata, MeetingStatus, Transcript, TranscriptGap, TranscriptSegment,
};
use crate::meeting::import::{self, Ffmpeg};
use crate::meeting::manifest;
use crate::meeting::playback;
use crate::meeting::retained_audio::{self, AudioFormat, LOOPBACK, MIC, MIXED, SAMPLE_RATE};
use crate::meeting::retitle::{self, RetitleError};
use crate::meeting::speaker_names::live as speaker_events;
use crate::meeting::storage::{MeetingStorage, StorageError};
use crate::meeting::waveform;

/// Errors from trimming, duplicating or splitting a meeting.
#[derive(Debug, thiserror::Error)]
pub enum TrimError {
    #[error("Specify at least one trim bound: --start, --start-line, --end, or --end-line.")]
    NoRange,

    #[error("Invalid time '{0}': use seconds (95 or 95.5), mm:ss (1:35) or hh:mm:ss")]
    BadTime(String),

    #[error("Meeting {id} is still active ({status}). Stop it first: voxtype meeting stop")]
    MeetingActive { id: String, status: String },

    #[error(
        "Meeting {id} did not finish cleanly (status: interrupted). \
         Finish it first: voxtype meeting recover --finish {}",
        short_id(.id)
    )]
    MeetingInterrupted { id: String },

    #[error(
        "Segment {segment_id} is deleted. Restore it first with \
         `voxtype meeting delete-line {meeting_id} {segment_id} --restore` or pick another line."
    )]
    DeletedSegment { meeting_id: String, segment_id: u32 },

    #[error("Invalid trim range: {0}")]
    InvalidRange(String),

    #[error("Invalid split point: {0}")]
    InvalidSplit(String),

    #[error(
        "Trimming or splitting Opus meeting audio needs ffmpeg (with libopus) and ffprobe. \
         Install ffmpeg (sudo pacman -S ffmpeg, sudo apt install ffmpeg, sudo dnf install ffmpeg-free)."
    )]
    MissingFfmpeg,

    #[error("Audio slicing failed for {track}: {message}")]
    AudioSlice { track: String, message: String },

    #[error(transparent)]
    Title(#[from] RetitleError),

    #[error(transparent)]
    Storage(#[from] StorageError),

    #[error(transparent)]
    Io(#[from] std::io::Error),
}

fn short_id(id: &str) -> &str {
    &id[..8.min(id.len())]
}

/// Format milliseconds as `MM:SS` or `HH:MM:SS` (with tenths when sub-second).
pub fn format_time_ms(ms: u64) -> String {
    let total_secs = ms / 1000;
    let rem_ms = ms % 1000;
    let hours = total_secs / 3600;
    let mins = (total_secs % 3600) / 60;
    let secs = total_secs % 60;
    let base = if hours > 0 {
        format!("{hours:02}:{mins:02}:{secs:02}")
    } else {
        format!("{mins:02}:{secs:02}")
    };
    if rem_ms == 0 {
        base
    } else {
        let frac = format!("{rem_ms:03}");
        format!("{base}.{}", frac.trim_end_matches('0'))
    }
}

/// Parse `SS`, `SS.fff`, `MM:SS`, or `HH:MM:SS` into milliseconds.
pub fn parse_time(text: &str) -> Result<u64, TrimError> {
    let trimmed = text.trim();
    if trimmed.is_empty() || trimmed.starts_with('-') || trimmed.starts_with('+') {
        return Err(TrimError::BadTime(text.to_string()));
    }
    playback::parse_time(trimmed).map_err(|_| TrimError::BadTime(text.to_string()))
}

/// Start bound for [`trim_meeting`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TrimStart {
    #[default]
    Beginning,
    Time(u64),
    Segment(u32),
}

/// End bound for [`trim_meeting`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TrimEnd {
    #[default]
    End,
    Time(u64),
    Segment(u32),
}

/// What [`trim_meeting`] asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrimRequest {
    pub meeting_id: MeetingId,
    pub start: TrimStart,
    pub end: TrimEnd,
}

/// Result of [`trim_meeting`].
#[derive(Debug, Clone, Serialize)]
pub struct TrimOutcome {
    pub meeting_id: String,
    pub title: String,
    pub cut_start_ms: u64,
    pub cut_end_ms: u64,
    pub original_duration_ms: u64,
    pub duration_ms: u64,
    pub segments_before: usize,
    pub segments_after: usize,
    pub segments_dropped: usize,
    pub audio_trimmed: bool,
    pub waveform_rebuilt: bool,
    pub summary_stale: bool,
    pub summary_regenerated: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub summary_error: Option<String>,
}

/// What [`duplicate_meeting`] asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DuplicateRequest {
    pub meeting_id: MeetingId,
    pub title: Option<String>,
}

/// Result of [`duplicate_meeting`].
#[derive(Debug, Clone, Serialize)]
pub struct DuplicateOutcome {
    pub source_meeting_id: String,
    pub meeting_id: String,
    pub title: String,
    pub folder: PathBuf,
    pub segments: usize,
    pub audio_retained: bool,
}

/// Where [`split_meeting`] cuts the meeting into two parts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SplitPoint {
    /// Cut at this timestamp in milliseconds; Part 1 keeps `[0, ms)`, Part 2 starts at `ms`.
    Time(u64),
    /// Cut immediately before this segment so it becomes the first line of Part 2.
    Segment(u32),
}

/// What [`split_meeting`] asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SplitRequest {
    pub meeting_id: MeetingId,
    pub at: SplitPoint,
    pub title_part2: Option<String>,
}

/// One half of a split meeting.
#[derive(Debug, Clone, Serialize)]
pub struct SplitPartOutcome {
    pub meeting_id: String,
    pub title: String,
    pub folder: PathBuf,
    pub duration_ms: u64,
    pub segments: usize,
    pub audio_trimmed: bool,
    pub waveform_rebuilt: bool,
}

/// Result of [`split_meeting`].
#[derive(Debug, Clone, Serialize)]
pub struct SplitOutcome {
    pub split_ms: u64,
    pub original_duration_ms: u64,
    pub part1: SplitPartOutcome,
    pub part2: SplitPartOutcome,
    pub part1_summary_stale: bool,
    pub summaries_regenerated: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub summary_error: Option<String>,
}

/// Verify a meeting has ended and is not currently recording.
pub fn ensure_ended(
    metadata: &MeetingMetadata,
    running: Option<&MeetingId>,
) -> Result<(), TrimError> {
    if running == Some(&metadata.id) {
        return Err(TrimError::MeetingActive {
            id: metadata.id.to_string(),
            status: "recording".to_string(),
        });
    }
    match metadata.status {
        MeetingStatus::Active | MeetingStatus::Paused => Err(TrimError::MeetingActive {
            id: metadata.id.to_string(),
            status: crate::meeting::storage::status_to_string(metadata.status).to_string(),
        }),
        MeetingStatus::Interrupted => Err(TrimError::MeetingInterrupted {
            id: metadata.id.to_string(),
        }),
        MeetingStatus::Completed | MeetingStatus::Cancelled => Ok(()),
    }
}

/// Load a meeting's full transcript (including deleted tombstones), or an empty
/// transcript if `transcript.json` does not exist yet.
fn load_transcript_or_empty(
    storage: &MeetingStorage,
    meeting_id: &MeetingId,
) -> Result<Transcript, TrimError> {
    match storage.load_transcript_all(meeting_id) {
        Ok(t) => Ok(t),
        Err(StorageError::Io(e)) if e.kind() == std::io::ErrorKind::NotFound => {
            Ok(Transcript::new())
        }
        Err(e) => Err(e.into()),
    }
}

/// Find a visible (non-deleted) segment by ID, returning its chronological
/// index in `transcript.segments` and a reference to it.
fn find_visible_segment<'a>(
    meeting_id: &MeetingId,
    transcript: &'a Transcript,
    segment_id: u32,
) -> Result<(usize, &'a TranscriptSegment), TrimError> {
    if let Some((idx, seg)) = transcript
        .segments
        .iter()
        .enumerate()
        .find(|(_, s)| s.id == segment_id)
    {
        if seg.deleted {
            return Err(TrimError::DeletedSegment {
                meeting_id: meeting_id.to_string(),
                segment_id,
            });
        }
        return Ok((idx, seg));
    }
    let visible = transcript.segments.iter().filter(|s| !s.deleted);
    Err(StorageError::UnknownSegment {
        segment: segment_id,
        first: visible.clone().map(|s| s.id).min(),
        last: visible.map(|s| s.id).max(),
    }
    .into())
}

/// Duration of the longest retained audio track in `dir`, in milliseconds.
/// Returns `Ok(None)` when the meeting has no retained audio.
pub fn measure_audio_ms(dir: &Path) -> Result<Option<u64>, TrimError> {
    let files = retained_audio::retained_files(dir);
    if files.is_empty() {
        return Ok(None);
    }
    let mut ff: Option<Ffmpeg> = None;
    let mut max_ms = 0u64;
    for (stem, file) in &files {
        let path = retained_audio::playable(dir, stem, file);
        let dur_ms = if file.ends_with(".wav") {
            let reader = hound::WavReader::open(&path).map_err(|e| TrimError::AudioSlice {
                track: file.clone(),
                message: e.to_string(),
            })?;
            let rate = reader.spec().sample_rate.max(1) as u64;
            reader.len() as u64 * 1000 / rate
        } else {
            let tools = match ff.as_ref() {
                Some(tools) => tools,
                None => {
                    let detected = Ffmpeg::detect().map_err(|_| TrimError::MissingFfmpeg)?;
                    ff.insert(detected)
                }
            };
            import::probe(tools, &path)
                .map_err(|e| TrimError::AudioSlice {
                    track: file.clone(),
                    message: e.to_string(),
                })?
                .duration_ms
        };
        max_ms = max_ms.max(dur_ms);
    }
    Ok(Some(max_ms))
}

/// Total known timeline length of a meeting, combining audio, transcript and
/// metadata duration so trimming works consistently whether or not audio was kept.
fn known_duration_ms(
    metadata: &MeetingMetadata,
    transcript: &Transcript,
    audio_ms: Option<u64>,
) -> u64 {
    let meta_ms = metadata
        .duration_secs
        .map(|s| s.saturating_mul(1000))
        .unwrap_or(0);
    let wall_ms = metadata
        .ended_at
        .map(|end| (end - metadata.started_at).num_milliseconds().max(0) as u64)
        .unwrap_or(0);
    audio_ms
        .unwrap_or(0)
        .max(transcript.audio_ms)
        .max(transcript.duration_ms())
        .max(meta_ms)
        .max(wall_ms)
}

/// Filter and rebase a transcript to `[cut_start_ms, cut_end_ms]`.
struct SliceBounds {
    cut_start_ms: u64,
    cut_end_ms: u64,
    start_idx: Option<usize>,
    end_idx_inclusive: Option<usize>,
    end_idx_exclusive: Option<usize>,
    exclusive_end_time: bool,
    has_audio: bool,
}

fn slice_transcript(transcript: &Transcript, bounds: &SliceBounds) -> Transcript {
    let mut segments = Vec::new();
    for (idx, seg) in transcript.segments.iter().enumerate() {
        let after_start = match bounds.start_idx {
            Some(si) => idx >= si,
            None => seg.start_ms >= bounds.cut_start_ms,
        };
        let before_end = if let Some(ei) = bounds.end_idx_inclusive {
            idx <= ei
        } else if let Some(ee) = bounds.end_idx_exclusive {
            idx < ee
        } else if bounds.exclusive_end_time {
            seg.start_ms < bounds.cut_end_ms
        } else {
            seg.start_ms <= bounds.cut_end_ms
        };
        if !(after_start && before_end) {
            continue;
        }
        let mut kept = seg.clone();
        kept.start_ms = kept.start_ms.saturating_sub(bounds.cut_start_ms);
        let clamped_end = kept.end_ms.min(bounds.cut_end_ms);
        kept.end_ms = clamped_end
            .saturating_sub(bounds.cut_start_ms)
            .max(kept.start_ms);
        segments.push(kept);
    }

    let gaps: Vec<TranscriptGap> = transcript
        .gaps
        .iter()
        .filter(|g| g.at_ms > bounds.cut_start_ms && g.at_ms < bounds.cut_end_ms)
        .map(|g| TranscriptGap {
            at_ms: g.at_ms - bounds.cut_start_ms,
            missing_ms: g.missing_ms,
        })
        .collect();

    let chunk_ids: HashSet<u32> = segments
        .iter()
        .filter(|s| !s.deleted)
        .map(|s| s.chunk_id)
        .collect();
    let new_duration_ms = bounds.cut_end_ms.saturating_sub(bounds.cut_start_ms);
    let audio_ms = if bounds.has_audio {
        new_duration_ms
    } else if transcript.audio_ms > 0 {
        transcript
            .audio_ms
            .min(bounds.cut_end_ms)
            .saturating_sub(bounds.cut_start_ms)
    } else {
        0
    };

    Transcript {
        segments,
        total_chunks: chunk_ids.len() as u32,
        audio_ms,
        gaps,
    }
}

fn visible_segment_count(transcript: &Transcript) -> usize {
    transcript.segments.iter().filter(|s| !s.deleted).count()
}

/// Read bucket counts currently cached in `waveform.json`, always including
/// [`waveform::DEFAULT_BUCKETS`].
fn cached_waveform_buckets(dir: &Path) -> Vec<usize> {
    let mut buckets = vec![waveform::DEFAULT_BUCKETS];
    if let Ok(bytes) = std::fs::read(dir.join(waveform::CACHE_FILE)) {
        if let Ok(json) = serde_json::from_slice::<serde_json::Value>(&bytes) {
            if let Some(map) = json.get("waveforms").and_then(|v| v.as_object()) {
                for key in map.keys() {
                    if let Ok(n) = key.parse::<usize>() {
                        if (1..=waveform::MAX_BUCKETS).contains(&n) && !buckets.contains(&n) {
                            buckets.push(n);
                        }
                    }
                }
            }
        }
    }
    buckets
}

/// Rebuild `waveform.json` in `dir` for each bucket count. Returns true when at
/// least one waveform was successfully computed and cached.
fn rebuild_waveform(dir: &Path, buckets: &[usize]) -> bool {
    let _ = std::fs::remove_file(dir.join(waveform::CACHE_FILE));
    let Some(ffmpeg) = waveform::find_ffmpeg() else {
        return false;
    };
    let mut rebuilt = false;
    for &count in buckets {
        match waveform::load_or_compute(dir, Some(&ffmpeg), count) {
            Ok(_) => rebuilt = true,
            Err(e) => {
                tracing::warn!("Could not rebuild waveform ({count} buckets): {e}");
                break;
            }
        }
    }
    rebuilt
}

/// Slice a WAV file in-process using `hound`, writing 16-bit mono PCM.
fn slice_wav(
    src: &Path,
    dst: &Path,
    start_ms: u64,
    end_ms: Option<u64>,
    track: &str,
) -> Result<(), TrimError> {
    let err = |e: hound::Error| TrimError::AudioSlice {
        track: track.to_string(),
        message: e.to_string(),
    };
    let reader = hound::WavReader::open(src).map_err(err)?;
    let spec = reader.spec();
    let rate = spec.sample_rate.max(1) as u64;
    let channels = spec.channels.max(1) as usize;
    let samples: Vec<i16> = reader
        .into_samples::<i16>()
        .collect::<Result<Vec<_>, _>>()
        .map_err(err)?;

    let start_frame = (start_ms * rate / 1000) as usize;
    let total_frames = samples.len() / channels;
    let end_frame = match end_ms {
        Some(end) => ((end * rate / 1000) as usize).min(total_frames),
        None => total_frames,
    };
    let start_idx = start_frame.min(end_frame) * channels;
    let end_idx = end_frame * channels;

    let mut writer = hound::WavWriter::create(dst, spec).map_err(err)?;
    for &sample in &samples[start_idx..end_idx] {
        writer.write_sample(sample).map_err(err)?;
    }
    writer.finalize().map_err(err)?;
    Ok(())
}

/// Slice an Ogg Opus track with `ffmpeg`, re-encoding with the same 16 kHz mono
/// libopus parameters used by [`retained_audio::AudioRetainer`].
fn slice_opus(
    ffmpeg: &Path,
    src: &Path,
    dst: &Path,
    start_ms: u64,
    end_ms: Option<u64>,
    track: &str,
) -> Result<(), TrimError> {
    let mut cmd = Command::new(ffmpeg);
    cmd.args(["-hide_banner", "-loglevel", "error", "-nostdin", "-y"]);
    if start_ms > 0 {
        cmd.arg("-ss")
            .arg(format!("{:.3}", start_ms as f64 / 1000.0));
    }
    cmd.arg("-i").arg(src);
    if let Some(end) = end_ms {
        let dur_ms = end.saturating_sub(start_ms);
        cmd.arg("-t").arg(format!("{:.3}", dur_ms as f64 / 1000.0));
    }
    cmd.args(["-ar", &SAMPLE_RATE.to_string(), "-ac", "1"])
        .args(retained_audio::encoder_args(AudioFormat::Opus))
        .arg(dst)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());

    let output = cmd.output()?;
    if !output.status.success() {
        return Err(TrimError::AudioSlice {
            track: track.to_string(),
            message: String::from_utf8_lossy(&output.stderr).trim().to_string(),
        });
    }
    Ok(())
}

/// Clean up leftover multi-part audio files and `.joined/` cache once a
/// meeting's tracks have been consolidated by trimming.
fn remove_audio_parts_and_joined(dir: &Path) {
    for stem in [MIC, LOOPBACK, MIXED] {
        for (part, file) in retained_audio::track_parts(dir, stem) {
            if part > 1 {
                let _ = std::fs::remove_file(dir.join(file));
            }
        }
    }
    let _ = std::fs::remove_file(dir.join(retained_audio::PARTS_FILE));
    let _ = std::fs::remove_dir_all(dir.join(retained_audio::JOINED_DIR));
}

/// Slice every retained audio track from `src_dir` into `dst_dir` over
/// `[start_ms, end_ms]`. Stages all files to temporary paths in `dst_dir` first
/// and renames atomically only after every track succeeds.
///
/// Returns `(audio_trimmed, waveform_rebuilt)`.
fn slice_audio_tracks(
    src_dir: &Path,
    dst_dir: &Path,
    start_ms: u64,
    end_ms: Option<u64>,
) -> Result<(bool, bool), TrimError> {
    let files = retained_audio::retained_files(src_dir);
    if files.is_empty() {
        if src_dir == dst_dir {
            let _ = std::fs::remove_file(dst_dir.join(waveform::CACHE_FILE));
        }
        return Ok((false, false));
    }

    let needs_opus = files.iter().any(|(_, f)| !f.ends_with(".wav"));
    let ffmpeg = if needs_opus {
        match retained_audio::Encoder::detect() {
            retained_audio::Encoder::Ffmpeg(path) => Some(path),
            retained_audio::Encoder::Wav => return Err(TrimError::MissingFfmpeg),
        }
    } else {
        None
    };

    let buckets = cached_waveform_buckets(src_dir);
    let pid = std::process::id();
    let mut staged: Vec<(PathBuf, PathBuf)> = Vec::with_capacity(files.len());

    let stage_result: Result<(), TrimError> = (|| {
        for (stem, file) in &files {
            let src_path = retained_audio::playable(src_dir, stem, file);
            let tmp_path = dst_dir.join(format!(".{file}.{pid}.trim.tmp"));
            let final_path = dst_dir.join(file);
            staged.push((tmp_path.clone(), final_path));
            if file.ends_with(".wav") {
                slice_wav(&src_path, &tmp_path, start_ms, end_ms, file)?;
            } else {
                let ff = ffmpeg.as_deref().ok_or(TrimError::MissingFfmpeg)?;
                slice_opus(ff, &src_path, &tmp_path, start_ms, end_ms, file)?;
            }
        }
        Ok(())
    })();

    if let Err(err) = stage_result {
        for (tmp, _) in &staged {
            let _ = std::fs::remove_file(tmp);
        }
        return Err(err);
    }

    for (tmp, final_path) in staged {
        std::fs::rename(&tmp, &final_path)?;
    }
    if src_dir == dst_dir {
        remove_audio_parts_and_joined(dst_dir);
    }

    let waveform_rebuilt = rebuild_waveform(dst_dir, &buckets);
    Ok((true, waveform_rebuilt))
}

/// Trim an ended meeting from its start, its end, or both.
///
/// Validates all bounds before mutating audio, transcript or database state.
/// When the start is trimmed (`cut_start_ms > 0`), remaining segment timestamps
/// and gaps are rebased to start at 0, and `started_at` advances by `cut_start_ms`.
/// Existing edits, speaker labels, notes and annotations on retained lines are
/// preserved. If a summary exists, it is marked stale (the CLI handles
/// `--regenerate-summary` afterwards).
pub fn trim_meeting(
    storage: &MeetingStorage,
    request: &TrimRequest,
    running: Option<&MeetingId>,
) -> Result<TrimOutcome, TrimError> {
    if request.start == TrimStart::Beginning && request.end == TrimEnd::End {
        return Err(TrimError::NoRange);
    }

    let mut metadata = storage
        .get_meeting(&request.meeting_id)?
        .ok_or_else(|| StorageError::NotFound(request.meeting_id.to_string()))?;
    ensure_ended(&metadata, running)?;

    let dir = metadata
        .storage_path
        .clone()
        .ok_or(StorageError::PathNotConfigured)?;
    let transcript = load_transcript_or_empty(storage, &request.meeting_id)?;
    let audio_ms = measure_audio_ms(&dir)?;
    let total_ms = known_duration_ms(&metadata, &transcript, audio_ms);
    if total_ms == 0 {
        return Err(TrimError::InvalidRange(
            "this meeting has zero duration and cannot be trimmed".to_string(),
        ));
    }

    let (cut_start_ms, start_idx) = match request.start {
        TrimStart::Beginning => (0, None),
        TrimStart::Time(ms) => {
            if ms >= total_ms {
                return Err(TrimError::InvalidRange(format!(
                    "start time ({}) must be before the end of the meeting ({})",
                    format_time_ms(ms),
                    format_time_ms(total_ms)
                )));
            }
            (ms, None)
        }
        TrimStart::Segment(seg_id) => {
            let (idx, seg) = find_visible_segment(&request.meeting_id, &transcript, seg_id)?;
            (seg.start_ms, Some(idx))
        }
    };

    let (cut_end_ms, end_idx_inclusive, explicit_end_time) = match request.end {
        TrimEnd::End => (total_ms, None, false),
        TrimEnd::Time(ms) => {
            if ms > total_ms {
                return Err(TrimError::InvalidRange(format!(
                    "end time ({}) is past the end of the meeting ({})",
                    format_time_ms(ms),
                    format_time_ms(total_ms)
                )));
            }
            (ms, None, true)
        }
        TrimEnd::Segment(seg_id) => {
            let (idx, seg) = find_visible_segment(&request.meeting_id, &transcript, seg_id)?;
            let end_ms = seg
                .end_ms
                .max(seg.start_ms + 1)
                .min(total_ms.max(seg.end_ms));
            (end_ms, Some(idx), false)
        }
    };

    if let (Some(si), Some(ei)) = (start_idx, end_idx_inclusive) {
        if si > ei {
            return Err(TrimError::InvalidRange(
                "--start-line comes after --end-line in the transcript".to_string(),
            ));
        }
    }
    if cut_start_ms >= cut_end_ms {
        return Err(TrimError::InvalidRange(format!(
            "start ({}) must be before end ({})",
            format_time_ms(cut_start_ms),
            format_time_ms(cut_end_ms)
        )));
    }

    let segments_before = visible_segment_count(&transcript);
    let has_audio = audio_ms.is_some();

    // Slice retained audio first (staged and atomically renamed). If ffmpeg or
    // I/O fails, no transcript or database state has been modified yet.
    let audio_end = match request.end {
        TrimEnd::End => None,
        _ => Some(cut_end_ms),
    };
    let (audio_trimmed, waveform_rebuilt) =
        slice_audio_tracks(&dir, &dir, cut_start_ms, audio_end)?;

    let new_transcript = slice_transcript(
        &transcript,
        &SliceBounds {
            cut_start_ms,
            cut_end_ms,
            start_idx,
            end_idx_inclusive,
            end_idx_exclusive: None,
            exclusive_end_time: explicit_end_time,
            has_audio,
        },
    );
    let keep_ids: HashSet<u32> = new_transcript.segments.iter().map(|s| s.id).collect();
    let segments_after = visible_segment_count(&new_transcript);

    let orig_started_at = metadata.started_at;
    let new_duration_ms = cut_end_ms.saturating_sub(cut_start_ms);
    metadata.started_at = orig_started_at + Duration::milliseconds(cut_start_ms as i64);
    metadata.ended_at = Some(orig_started_at + Duration::milliseconds(cut_end_ms as i64));
    metadata.duration_secs = Some(new_duration_ms / 1000);
    metadata.chunk_count = new_transcript.total_chunks;
    metadata.audio_retained = has_audio;

    storage.prune_segment_edits(&request.meeting_id, &keep_ids)?;
    storage.update_meeting(&metadata)?;
    storage.save_transcript(&request.meeting_id, &new_transcript)?;
    let summary_stale = storage.mark_summary_stale(&request.meeting_id)?;

    Ok(TrimOutcome {
        meeting_id: request.meeting_id.to_string(),
        title: metadata.display_title(),
        cut_start_ms,
        cut_end_ms,
        original_duration_ms: total_ms,
        duration_ms: new_duration_ms,
        segments_before,
        segments_after,
        segments_dropped: segments_before.saturating_sub(segments_after),
        audio_trimmed,
        waveform_rebuilt,
        summary_stale,
        summary_regenerated: false,
        summary_error: None,
    })
}

/// Copy `summary.md` from `src_dir` to `dst_dir`, replacing the `# <title>`
/// heading line when it matches the standard voxtype format.
fn copy_summary_markdown(src_dir: &Path, dst_dir: &Path, new_title: &str) -> std::io::Result<()> {
    let src = src_dir.join(SUMMARY_FILE);
    if !src.is_file() {
        return Ok(());
    }
    let text = std::fs::read_to_string(&src)?;
    let out = if let Some((_, rest)) = text.split_once("\n\n") {
        if text.starts_with("# ") {
            format!("# {new_title}\n\n{rest}")
        } else {
            text
        }
    } else {
        text
    };
    std::fs::write(dst_dir.join(SUMMARY_FILE), out)
}

/// Duplicate an ended meeting into a fresh, independent meeting with a new ID.
///
/// Copies transcript, speaker labels, manual edits, deletions, annotations,
/// notes, retained audio, waveform, summary, metadata and search index entries.
pub fn duplicate_meeting(
    storage: &MeetingStorage,
    request: &DuplicateRequest,
    running: Option<&MeetingId>,
) -> Result<DuplicateOutcome, TrimError> {
    let source = storage
        .get_meeting(&request.meeting_id)?
        .ok_or_else(|| StorageError::NotFound(request.meeting_id.to_string()))?;
    ensure_ended(&source, running)?;

    let new_title = match request.title.as_deref() {
        Some(t) => retitle::clean_title(t)?,
        None => format!("{} (Copy)", source.display_title()),
    };

    let src_dir = source
        .storage_path
        .clone()
        .ok_or(StorageError::PathNotConfigured)?;
    let transcript = load_transcript_or_empty(storage, &request.meeting_id)?;
    let context = storage.get_context(&request.meeting_id)?;
    let notes = storage.load_notes(&request.meeting_id)?.notes;
    let summary = storage.get_summary(&request.meeting_id)?;
    let audio_files = retained_audio::retained_files_all(&src_dir);
    let has_audio = source.audio_retained || !audio_files.is_empty();

    let mut copy_meta = MeetingMetadata {
        id: MeetingId::new(),
        title: Some(new_title.clone()),
        started_at: source.started_at,
        ended_at: source.ended_at,
        duration_secs: source.duration_secs,
        status: source.status,
        chunk_count: source.chunk_count,
        storage_path: None,
        audio_retained: has_audio,
        model: source.model.clone(),
        url: source.url.clone(),
        summary: None,
        synced_at: None,
    };
    let copy_id = copy_meta.id;
    let copy_dir = storage.create_meeting(&copy_meta)?;
    copy_meta.storage_path = Some(copy_dir.clone());

    let populate: Result<usize, TrimError> = (|| {
        storage.update_meeting(&copy_meta)?;
        storage.set_context(&copy_id, &context)?;
        storage.copy_edits_to(&request.meeting_id, &copy_id, None)?;

        // Copy retained audio tracks and multi-part metadata.
        for (_, file) in &audio_files {
            std::fs::copy(src_dir.join(file), copy_dir.join(file))?;
        }
        for optional in [
            retained_audio::PARTS_FILE,
            ASKS_FILE,
            speaker_events::SAVED_FILE,
            speaker_events::JOURNAL_FILE,
        ] {
            let src_file = src_dir.join(optional);
            if src_file.is_file() {
                std::fs::copy(&src_file, copy_dir.join(optional))?;
            }
        }
        for (_, version_file) in manifest::transcript_versions(&src_dir) {
            std::fs::copy(src_dir.join(&version_file), copy_dir.join(&version_file))?;
        }

        if has_audio {
            let buckets = cached_waveform_buckets(&src_dir);
            if !rebuild_waveform(&copy_dir, &buckets) {
                let src_wave = src_dir.join(waveform::CACHE_FILE);
                if src_wave.is_file() {
                    let _ = std::fs::copy(src_wave, copy_dir.join(waveform::CACHE_FILE));
                }
            }
        }

        if !notes.is_empty() {
            storage.set_notes(&copy_id, &notes)?;
        }

        // Write transcript, transcript.md, stats, FTS5 index and manifest.
        storage.save_transcript(&copy_id, &transcript)?;

        if let Some(ref s) = summary {
            storage.save_summary(&copy_id, s)?;
            copy_summary_markdown(&src_dir, &copy_dir, &new_title)?;
        }

        storage.refresh_manifest(&copy_id);
        Ok(visible_segment_count(&transcript))
    })();

    match populate {
        Ok(segments) => Ok(DuplicateOutcome {
            source_meeting_id: request.meeting_id.to_string(),
            meeting_id: copy_id.to_string(),
            title: new_title,
            folder: copy_dir,
            segments,
            audio_retained: has_audio,
        }),
        Err(err) => {
            let _ = storage.delete_meeting(&copy_id);
            Err(err)
        }
    }
}

/// Split an ended meeting into two separate meetings at `request.at`.
///
/// Crash-safety order: Part 2 is completely written (new meeting folder, audio
/// slice, rebuilt waveform, rebased transcript, edits, notes, FTS index and
/// manifest) BEFORE Part 1 (`request.meeting_id`) is mutated in place. If
/// anything fails while building Part 2, Part 2 is rolled back and Part 1
/// remains completely untouched.
pub fn split_meeting(
    storage: &MeetingStorage,
    request: &SplitRequest,
    running: Option<&MeetingId>,
) -> Result<SplitOutcome, TrimError> {
    let mut part1_meta = storage
        .get_meeting(&request.meeting_id)?
        .ok_or_else(|| StorageError::NotFound(request.meeting_id.to_string()))?;
    ensure_ended(&part1_meta, running)?;

    let part2_title = match request.title_part2.as_deref() {
        Some(t) => retitle::clean_title(t)?,
        None => format!("{} (Part 2)", part1_meta.display_title()),
    };

    let part1_dir = part1_meta
        .storage_path
        .clone()
        .ok_or(StorageError::PathNotConfigured)?;
    let transcript = load_transcript_or_empty(storage, &request.meeting_id)?;
    let audio_ms = measure_audio_ms(&part1_dir)?;
    let total_ms = known_duration_ms(&part1_meta, &transcript, audio_ms);
    if total_ms == 0 {
        return Err(TrimError::InvalidSplit(
            "this meeting has zero duration and cannot be split".to_string(),
        ));
    }

    let (split_ms, split_idx) = match request.at {
        SplitPoint::Time(ms) => {
            if ms == 0 || ms >= total_ms {
                return Err(TrimError::InvalidSplit(format!(
                    "split time ({}) must be strictly between 00:00 and the end of the meeting ({})",
                    format_time_ms(ms),
                    format_time_ms(total_ms)
                )));
            }
            (ms, None)
        }
        SplitPoint::Segment(seg_id) => {
            let (idx, seg) = find_visible_segment(&request.meeting_id, &transcript, seg_id)?;
            if transcript.segments[..idx].iter().all(|s| s.deleted) {
                return Err(TrimError::InvalidSplit(format!(
                    "segment {seg_id} is the first line of the meeting; \
                     use `voxtype meeting trim --start-line {seg_id}` to trim leading audio instead"
                )));
            }
            if seg.start_ms == 0 {
                return Err(TrimError::InvalidSplit(format!(
                    "segment {seg_id} starts at 00:00, which would leave Part 1 empty"
                )));
            }
            if seg.start_ms >= total_ms {
                return Err(TrimError::InvalidSplit(format!(
                    "segment {seg_id} starts at the end of the meeting ({})",
                    format_time_ms(total_ms)
                )));
            }
            (seg.start_ms, Some(idx))
        }
    };

    let has_audio = audio_ms.is_some();
    let orig_started_at = part1_meta.started_at;
    let context = storage.get_context(&request.meeting_id)?;
    let notes = storage.load_notes(&request.meeting_id)?.notes;

    // -------------------------------------------------------------------------
    // Phase 1: Build Part 2 completely while Part 1 is still untouched.
    // -------------------------------------------------------------------------
    let part2_transcript = slice_transcript(
        &transcript,
        &SliceBounds {
            cut_start_ms: split_ms,
            cut_end_ms: total_ms,
            start_idx: split_idx,
            end_idx_inclusive: None,
            end_idx_exclusive: None,
            exclusive_end_time: false,
            has_audio,
        },
    );
    let part2_keep_ids: HashSet<u32> = part2_transcript.segments.iter().map(|s| s.id).collect();
    let part2_duration_ms = total_ms.saturating_sub(split_ms);

    let mut part2_meta = MeetingMetadata {
        id: MeetingId::new(),
        title: Some(part2_title.clone()),
        started_at: orig_started_at + Duration::milliseconds(split_ms as i64),
        ended_at: Some(orig_started_at + Duration::milliseconds(total_ms as i64)),
        duration_secs: Some(part2_duration_ms / 1000),
        status: part1_meta.status,
        chunk_count: part2_transcript.total_chunks,
        storage_path: None,
        audio_retained: has_audio,
        model: part1_meta.model.clone(),
        url: part1_meta.url.clone(),
        summary: None,
        synced_at: None,
    };
    let part2_id = part2_meta.id;
    let part2_dir = storage.create_meeting(&part2_meta)?;
    part2_meta.storage_path = Some(part2_dir.clone());

    let part2_build: Result<(bool, bool), TrimError> = (|| {
        let (audio_trimmed, waveform_rebuilt) =
            slice_audio_tracks(&part1_dir, &part2_dir, split_ms, None)?;
        storage.update_meeting(&part2_meta)?;
        storage.set_context(&part2_id, &context)?;
        storage.copy_edits_to(&request.meeting_id, &part2_id, Some(&part2_keep_ids))?;
        if !notes.is_empty() {
            storage.set_notes(&part2_id, &notes)?;
        }
        storage.save_transcript(&part2_id, &part2_transcript)?;
        storage.refresh_manifest(&part2_id);
        Ok((audio_trimmed, waveform_rebuilt))
    })();

    let (part2_audio_trimmed, part2_waveform_rebuilt) = match part2_build {
        Ok(res) => res,
        Err(err) => {
            let _ = storage.delete_meeting(&part2_id);
            return Err(err);
        }
    };

    // -------------------------------------------------------------------------
    // Phase 2: Trim Part 1 in place to [0, split_ms]. Part 2 is already safe.
    // -------------------------------------------------------------------------
    let (part1_audio_trimmed, part1_waveform_rebuilt) =
        slice_audio_tracks(&part1_dir, &part1_dir, 0, Some(split_ms))?;

    let part1_transcript = slice_transcript(
        &transcript,
        &SliceBounds {
            cut_start_ms: 0,
            cut_end_ms: split_ms,
            start_idx: None,
            end_idx_inclusive: None,
            end_idx_exclusive: split_idx,
            exclusive_end_time: split_idx.is_none(),
            has_audio,
        },
    );
    let part1_keep_ids: HashSet<u32> = part1_transcript.segments.iter().map(|s| s.id).collect();

    part1_meta.ended_at = Some(orig_started_at + Duration::milliseconds(split_ms as i64));
    part1_meta.duration_secs = Some(split_ms / 1000);
    part1_meta.chunk_count = part1_transcript.total_chunks;
    part1_meta.audio_retained = has_audio;

    storage.prune_segment_edits(&request.meeting_id, &part1_keep_ids)?;
    storage.update_meeting(&part1_meta)?;
    storage.save_transcript(&request.meeting_id, &part1_transcript)?;
    let part1_summary_stale = storage.mark_summary_stale(&request.meeting_id)?;

    Ok(SplitOutcome {
        split_ms,
        original_duration_ms: total_ms,
        part1: SplitPartOutcome {
            meeting_id: request.meeting_id.to_string(),
            title: part1_meta.display_title(),
            folder: part1_dir,
            duration_ms: split_ms,
            segments: visible_segment_count(&part1_transcript),
            audio_trimmed: part1_audio_trimmed,
            waveform_rebuilt: part1_waveform_rebuilt,
        },
        part2: SplitPartOutcome {
            meeting_id: part2_id.to_string(),
            title: part2_title,
            folder: part2_dir,
            duration_ms: part2_duration_ms,
            segments: visible_segment_count(&part2_transcript),
            audio_trimmed: part2_audio_trimmed,
            waveform_rebuilt: part2_waveform_rebuilt,
        },
        part1_summary_stale,
        summaries_regenerated: false,
        summary_error: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::meeting::data::{ActionItem, AudioSource, Chapter, MeetingSummary};
    use crate::meeting::search::SearchQuery;
    use crate::meeting::storage::{StorageConfig, SUMMARY_STALE_NOTICE};
    use chrono::Utc;

    fn test_storage() -> (tempfile::TempDir, MeetingStorage) {
        let dir = tempfile::tempdir().unwrap();
        let storage = MeetingStorage::open(StorageConfig {
            storage_path: dir.path().to_path_buf(),
            retain_audio: true,
            max_meetings: 0,
            my_name: None,
        })
        .unwrap();
        (dir, storage)
    }

    fn tone(secs: f32, amplitude: f32, freq: f32) -> Vec<f32> {
        (0..(secs * SAMPLE_RATE as f32) as usize)
            .map(|i| {
                let t = i as f32 / SAMPLE_RATE as f32;
                amplitude * (2.0 * std::f32::consts::PI * freq * t).sin()
            })
            .collect()
    }

    /// Create a completed meeting with 4 segments spanning 0..20s (40s total duration).
    fn sample_meeting(
        storage: &MeetingStorage,
        title: &str,
        duration_secs: u64,
        with_audio: Option<retained_audio::Encoder>,
    ) -> (MeetingId, PathBuf) {
        let started_at = chrono::DateTime::parse_from_rfc3339("2026-11-12T10:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let mut meta = MeetingMetadata::new(Some(title.to_string()));
        meta.started_at = started_at;
        meta.ended_at = Some(started_at + Duration::seconds(duration_secs as i64));
        meta.duration_secs = Some(duration_secs);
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
                "Intro chatter alpha.",
                0,
            ),
            (
                1,
                5_000,
                9_000,
                AudioSource::Loopback,
                "Remote 1",
                "Roadmap decision beta.",
                0,
            ),
            (
                2,
                10_000,
                14_000,
                AudioSource::Microphone,
                "You",
                "Budget breakdown gamma.",
                1,
            ),
            (
                3,
                15_000,
                19_000,
                AudioSource::Loopback,
                "Remote 2",
                "Forgotten tail delta.",
                2,
            ),
        ] {
            let mut seg = TranscriptSegment::new(id, start_ms, end_ms, text.to_string(), chunk_id);
            seg.source = source;
            seg.speaker_id = Some(speaker.to_string());
            transcript.add_segment(seg);
        }
        transcript.total_chunks = 3;
        transcript.audio_ms = duration_secs * 1000;
        transcript.gaps.push(TranscriptGap {
            at_ms: 8_000,
            missing_ms: 2_000,
        });
        transcript.gaps.push(TranscriptGap {
            at_ms: 17_000,
            missing_ms: 3_000,
        });
        storage.save_transcript(&meta.id, &transcript).unwrap();
        storage
            .set_speaker_label(&meta.id, "Remote 1", "Dana")
            .unwrap();
        storage
            .edit_segment_text(&meta.id, 1, "Roadmap decision beta edited.", true)
            .unwrap();
        storage
            .annotate_segment(&meta.id, 2, "Check numbers", true, true)
            .unwrap();
        storage.reassign_segment(&meta.id, 2, "Dana", true).unwrap();
        storage
            .set_notes(&meta.id, "Shared meeting notes.\n")
            .unwrap();

        if let Some(encoder) = with_audio {
            let mut retainer = retained_audio::AudioRetainer::start(&folder, encoder).unwrap();
            // 4 chunks of 5s = 20s total audio with distinct amplitudes per 5s window.
            for chunk in 0..4u32 {
                let mic_amp = if chunk % 2 == 0 { 0.4 } else { 0.05 };
                let loop_amp = if chunk % 2 == 1 { 0.4 } else { 0.05 };
                retainer.push(tone(5.0, mic_amp, 440.0), tone(5.0, loop_amp, 660.0));
            }
            assert!(retainer.finish());
        }

        (meta.id, folder)
    }

    fn attach_summary(storage: &MeetingStorage, id: &MeetingId, folder: &Path, title: &str) {
        let summary = MeetingSummary {
            summary: "Full meeting overview.".into(),
            key_points: vec!["Point 1".into()],
            action_items: vec![ActionItem {
                description: "Ship Friday".into(),
                assignee: Some("Dana".into()),
                due_date: Some("Friday".into()),
                completed: false,
                due_on: None,
                source_ms: Some(5_000),
            }],
            decisions: vec!["Go ahead".into()],
            chapters: vec![Chapter {
                start_ms: 5_000,
                title: "Roadmap".into(),
            }],
            generated_at: Utc::now(),
            model: Some("claude".into()),
            stale: false,
        };
        storage.save_summary(id, &summary).unwrap();
        std::fs::write(
            folder.join(SUMMARY_FILE),
            format!(
                "# {title}\n\n_2026-11-12 10:00 · summarized by Claude on 2026-11-12 10:30_\n\n{}",
                crate::meeting::summary::summary_to_markdown(&summary)
            ),
        )
        .unwrap();
    }

    #[test]
    fn parse_time_handles_seconds_decimals_and_clock_formats() {
        assert_eq!(parse_time("0").unwrap(), 0);
        assert_eq!(parse_time("12").unwrap(), 12_000);
        assert_eq!(parse_time("12.5").unwrap(), 12_500);
        assert_eq!(parse_time("01:35").unwrap(), 95_000);
        assert_eq!(parse_time("1:02:03").unwrap(), 3_723_000);
        assert_eq!(parse_time("01:02:03.25").unwrap(), 3_723_250);
        for bad in [
            "", "-0", "-5", "+5", "1:60", "1:60:00", "abc", "nan", "inf", "1::2",
        ] {
            assert!(parse_time(bad).is_err(), "expected error for {bad:?}");
        }
    }

    #[test]
    fn rejects_active_paused_interrupted_and_live_meetings() {
        let (_dir, storage) = test_storage();
        let (id, _) = sample_meeting(&storage, "Live", 20, None);

        // Live running ID rejected even when DB says Completed.
        let err = trim_meeting(
            &storage,
            &TrimRequest {
                meeting_id: id,
                start: TrimStart::Beginning,
                end: TrimEnd::Time(10_000),
            },
            Some(&id),
        )
        .unwrap_err();
        assert!(matches!(err, TrimError::MeetingActive { .. }), "{err}");

        // Active / Paused / Interrupted rejected across trim, duplicate and split.
        for status in [
            MeetingStatus::Active,
            MeetingStatus::Paused,
            MeetingStatus::Interrupted,
        ] {
            let mut m = storage.get_meeting(&id).unwrap().unwrap();
            m.status = status;
            storage.update_meeting(&m).unwrap();
            assert!(trim_meeting(
                &storage,
                &TrimRequest {
                    meeting_id: id,
                    start: TrimStart::Beginning,
                    end: TrimEnd::Time(10_000),
                },
                None,
            )
            .is_err());
            assert!(duplicate_meeting(
                &storage,
                &DuplicateRequest {
                    meeting_id: id,
                    title: None,
                },
                None,
            )
            .is_err());
            assert!(split_meeting(
                &storage,
                &SplitRequest {
                    meeting_id: id,
                    at: SplitPoint::Time(10_000),
                    title_part2: None,
                },
                None,
            )
            .is_err());
        }
    }

    #[test]
    fn rejects_missing_inverted_and_out_of_bounds_trim_ranges() {
        let (_dir, storage) = test_storage();
        let (id, _) = sample_meeting(&storage, "Bounds", 20, None);

        // Neither start nor end.
        assert!(matches!(
            trim_meeting(
                &storage,
                &TrimRequest {
                    meeting_id: id,
                    start: TrimStart::Beginning,
                    end: TrimEnd::End,
                },
                None,
            ),
            Err(TrimError::NoRange)
        ));

        // Inverted time range.
        assert!(matches!(
            trim_meeting(
                &storage,
                &TrimRequest {
                    meeting_id: id,
                    start: TrimStart::Time(15_000),
                    end: TrimEnd::Time(10_000),
                },
                None,
            ),
            Err(TrimError::InvalidRange(_))
        ));

        // Equal start and end.
        assert!(matches!(
            trim_meeting(
                &storage,
                &TrimRequest {
                    meeting_id: id,
                    start: TrimStart::Time(10_000),
                    end: TrimEnd::Time(10_000),
                },
                None,
            ),
            Err(TrimError::InvalidRange(_))
        ));

        // End past meeting end.
        assert!(matches!(
            trim_meeting(
                &storage,
                &TrimRequest {
                    meeting_id: id,
                    start: TrimStart::Beginning,
                    end: TrimEnd::Time(25_000),
                },
                None,
            ),
            Err(TrimError::InvalidRange(_))
        ));

        // Inverted line range.
        assert!(matches!(
            trim_meeting(
                &storage,
                &TrimRequest {
                    meeting_id: id,
                    start: TrimStart::Segment(3),
                    end: TrimEnd::Segment(1),
                },
                None,
            ),
            Err(TrimError::InvalidRange(_))
        ));

        // Unknown segment ID.
        assert!(matches!(
            trim_meeting(
                &storage,
                &TrimRequest {
                    meeting_id: id,
                    start: TrimStart::Beginning,
                    end: TrimEnd::Segment(99),
                },
                None,
            ),
            Err(TrimError::Storage(StorageError::UnknownSegment { .. }))
        ));

        // Nothing mutated on rejected calls.
        assert_eq!(storage.load_transcript(&id).unwrap().segments.len(), 4);
    }

    #[test]
    fn trim_end_drops_tail_updates_search_and_marks_summary_stale() {
        let (_dir, storage) = test_storage();
        let (id, folder) = sample_meeting(&storage, "Standup", 60, None);
        attach_summary(&storage, &id, &folder, "Standup");

        let out = trim_meeting(
            &storage,
            &TrimRequest {
                meeting_id: id,
                start: TrimStart::Beginning,
                end: TrimEnd::Segment(2),
            },
            None,
        )
        .unwrap();

        assert_eq!(out.cut_start_ms, 0);
        assert_eq!(out.cut_end_ms, 14_000);
        assert_eq!(out.duration_ms, 14_000);
        assert_eq!(out.segments_before, 4);
        assert_eq!(out.segments_after, 3);
        assert_eq!(out.segments_dropped, 1);
        assert!(!out.audio_trimmed);
        assert!(out.summary_stale);

        let data = storage.load_meeting_data(&id).unwrap();
        assert_eq!(data.metadata.duration_secs, Some(14));
        assert_eq!(
            data.metadata.ended_at.unwrap(),
            data.metadata.started_at + Duration::seconds(14)
        );
        let ids: Vec<u32> = data.transcript.segments.iter().map(|s| s.id).collect();
        assert_eq!(ids, vec![0, 1, 2]);
        // Edits, labels and annotations on kept lines survive.
        assert_eq!(
            data.transcript.segments[1].text,
            "Roadmap decision beta edited."
        );
        assert_eq!(data.transcript.segments[1].speaker_display(), "Dana");
        assert_eq!(data.transcript.segments[2].speaker_display(), "Dana");
        assert_eq!(
            data.transcript.segments[2]
                .annotation
                .as_ref()
                .unwrap()
                .text,
            "Check numbers"
        );
        // Gap at 8s kept, gap at 17s dropped.
        assert_eq!(data.transcript.gaps.len(), 1);
        assert_eq!(data.transcript.gaps[0].at_ms, 8_000);

        // Search index no longer returns dropped tail text.
        let dropped_hits = storage
            .search(&SearchQuery {
                text: "delta".into(),
                limit: 10,
                ..Default::default()
            })
            .unwrap();
        assert!(dropped_hits.is_empty(), "{dropped_hits:?}");
        let kept_hits = storage
            .search(&SearchQuery {
                text: "gamma".into(),
                limit: 10,
                ..Default::default()
            })
            .unwrap();
        assert_eq!(kept_hits.len(), 1);

        // Summary marked stale in DB, metadata.json and summary.md.
        assert!(data.metadata.summary.as_ref().unwrap().stale);
        let summary_md = std::fs::read_to_string(folder.join(SUMMARY_FILE)).unwrap();
        assert!(summary_md.contains(SUMMARY_STALE_NOTICE), "{summary_md}");
        // transcript.md regenerated without dropped line.
        let transcript_md = std::fs::read_to_string(folder.join("transcript.md")).unwrap();
        assert!(!transcript_md.contains("delta"), "{transcript_md}");
        assert!(transcript_md.contains("gamma"), "{transcript_md}");
    }

    #[test]
    fn trim_start_and_both_ends_rebases_timestamps_gaps_and_started_at() {
        let (_dir, storage) = test_storage();
        let (id, _) = sample_meeting(&storage, "Crop", 20, None);
        let orig_started = storage.get_meeting(&id).unwrap().unwrap().started_at;

        let out = trim_meeting(
            &storage,
            &TrimRequest {
                meeting_id: id,
                start: TrimStart::Segment(1), // 5_000ms
                end: TrimEnd::Segment(2),     // 14_000ms
            },
            None,
        )
        .unwrap();

        assert_eq!((out.cut_start_ms, out.cut_end_ms), (5_000, 14_000));
        assert_eq!(out.duration_ms, 9_000);
        assert_eq!(out.segments_after, 2);

        let data = storage.load_meeting_data(&id).unwrap();
        assert_eq!(
            data.metadata.started_at,
            orig_started + Duration::seconds(5)
        );
        assert_eq!(
            data.metadata.ended_at.unwrap(),
            orig_started + Duration::seconds(14)
        );
        assert_eq!(data.metadata.duration_secs, Some(9));

        // Segment 1 rebased from 5000..9000 -> 0..4000; Segment 2 from 10000..14000 -> 5000..9000.
        assert_eq!(
            (
                data.transcript.segments[0].id,
                data.transcript.segments[0].start_ms,
                data.transcript.segments[0].end_ms
            ),
            (1, 0, 4_000)
        );
        assert_eq!(
            (
                data.transcript.segments[1].id,
                data.transcript.segments[1].start_ms,
                data.transcript.segments[1].end_ms
            ),
            (2, 5_000, 9_000)
        );
        // Gap at 8000ms rebased to 3000ms.
        assert_eq!(data.transcript.gaps.len(), 1);
        assert_eq!(data.transcript.gaps[0].at_ms, 3_000);

        // Search hit carries rebased start_ms.
        let hits = storage
            .search(&SearchQuery {
                text: "gamma".into(),
                limit: 10,
                ..Default::default()
            })
            .unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].start_ms, Some(5_000));
    }

    #[test]
    fn trim_wav_audio_slices_every_track_and_rebuilds_waveform() {
        let (_dir, storage) = test_storage();
        let (id, folder) =
            sample_meeting(&storage, "AudioWav", 20, Some(retained_audio::Encoder::Wav));

        let out = trim_meeting(
            &storage,
            &TrimRequest {
                meeting_id: id,
                start: TrimStart::Time(5_000),
                end: TrimEnd::Time(15_000),
            },
            None,
        )
        .unwrap();
        assert!(out.audio_trimmed);
        assert_eq!(measure_audio_ms(&folder).unwrap(), Some(10_000));
        for stem in [MIC, LOOPBACK, MIXED] {
            let r = hound::WavReader::open(folder.join(format!("{stem}.wav"))).unwrap();
            assert_eq!(r.len(), 10 * SAMPLE_RATE, "{stem}");
        }
        if waveform::find_ffmpeg().is_some() {
            assert!(out.waveform_rebuilt);
            assert!(folder.join(waveform::CACHE_FILE).is_file());
            let w = waveform::load_or_compute(&folder, None, waveform::DEFAULT_BUCKETS).unwrap();
            assert_eq!(w.duration_ms, 10_000);
        }
    }

    #[test]
    fn trim_opus_audio_slices_tracks_and_rebuilds_waveform_with_ffmpeg() {
        let encoder = retained_audio::Encoder::detect();
        if !matches!(encoder, retained_audio::Encoder::Ffmpeg(_)) {
            return;
        }
        let (_dir, storage) = test_storage();
        let (id, folder) = sample_meeting(&storage, "AudioOpus", 20, Some(encoder));
        // Pre-populate waveform at Quickshell's 160-bucket count so we verify it gets rebuilt.
        let ff = waveform::find_ffmpeg().unwrap();
        let before_wave = waveform::load_or_compute(&folder, Some(&ff), 160).unwrap();
        assert!((before_wave.duration_ms as i64 - 20_000).abs() < 250);

        let out = trim_meeting(
            &storage,
            &TrimRequest {
                meeting_id: id,
                start: TrimStart::Time(5_000),
                end: TrimEnd::Time(14_000),
            },
            None,
        )
        .unwrap();

        assert!(out.audio_trimmed);
        assert!(out.waveform_rebuilt);
        let dur = measure_audio_ms(&folder).unwrap().unwrap();
        assert!((dur as i64 - 9_000).abs() < 250, "got {dur}ms");
        // Both default and previously cached 160-bucket waveforms load from cache without ffmpeg.
        let after_160 = waveform::load_or_compute(&folder, None, 160).unwrap();
        assert!((after_160.duration_ms as i64 - 9_000).abs() < 250);
        let after_default =
            waveform::load_or_compute(&folder, None, waveform::DEFAULT_BUCKETS).unwrap();
        assert!((after_default.duration_ms as i64 - 9_000).abs() < 250);
    }

    #[test]
    fn duplicate_creates_independent_copy_with_all_edits_audio_and_summary() {
        let (_dir, storage) = test_storage();
        let (src_id, src_folder) =
            sample_meeting(&storage, "Planning", 20, Some(retained_audio::Encoder::Wav));
        attach_summary(&storage, &src_id, &src_folder, "Planning");

        let dup = duplicate_meeting(
            &storage,
            &DuplicateRequest {
                meeting_id: src_id,
                title: None,
            },
            None,
        )
        .unwrap();
        assert_eq!(dup.title, "Planning (Copy)");
        assert_ne!(dup.meeting_id, src_id.to_string());
        assert_eq!(dup.segments, 4);
        assert!(dup.audio_retained);

        let copy_id = MeetingId::parse(&dup.meeting_id).unwrap();
        let copy_data = storage.load_meeting_data(&copy_id).unwrap();
        assert_eq!(copy_data.metadata.title.as_deref(), Some("Planning (Copy)"));
        assert_eq!(copy_data.notes.as_deref(), Some("Shared meeting notes.\n"));
        assert_eq!(
            copy_data.transcript.segments[1].text,
            "Roadmap decision beta edited."
        );
        assert_eq!(copy_data.transcript.segments[1].speaker_display(), "Dana");
        assert_eq!(
            copy_data.transcript.segments[2]
                .annotation
                .as_ref()
                .unwrap()
                .text,
            "Check numbers"
        );
        assert!(copy_data.metadata.summary.is_some());
        assert!(!copy_data.metadata.summary.as_ref().unwrap().stale);
        assert!(dup.folder.join("mic.wav").is_file());
        assert!(dup.folder.join("loopback.wav").is_file());
        assert!(dup.folder.join("mixed.wav").is_file());
        let copy_summary_md = std::fs::read_to_string(dup.folder.join(SUMMARY_FILE)).unwrap();
        assert!(
            copy_summary_md.starts_with("# Planning (Copy)\n\n"),
            "{copy_summary_md}"
        );

        // Search finds both original and copy.
        let hits = storage
            .search(&SearchQuery {
                text: "gamma".into(),
                limit: 10,
                ..Default::default()
            })
            .unwrap();
        assert_eq!(hits.len(), 2);

        // Trimming the copy leaves the original completely untouched.
        trim_meeting(
            &storage,
            &TrimRequest {
                meeting_id: copy_id,
                start: TrimStart::Beginning,
                end: TrimEnd::Segment(1),
            },
            None,
        )
        .unwrap();
        assert_eq!(storage.load_transcript(&copy_id).unwrap().segments.len(), 2);
        assert_eq!(storage.load_transcript(&src_id).unwrap().segments.len(), 4);
        assert_eq!(measure_audio_ms(&src_folder).unwrap(), Some(20_000));
        assert_eq!(measure_audio_ms(&dup.folder).unwrap(), Some(9_000));
    }

    #[test]
    fn split_creates_two_aligned_meetings_with_audio_edits_and_search_index() {
        let (_dir, storage) = test_storage();
        let (src_id, src_folder) = sample_meeting(
            &storage,
            "Weekly Sync",
            20,
            Some(retained_audio::Encoder::Wav),
        );
        attach_summary(&storage, &src_id, &src_folder, "Weekly Sync");
        let orig_started = storage.get_meeting(&src_id).unwrap().unwrap().started_at;

        let out = split_meeting(
            &storage,
            &SplitRequest {
                meeting_id: src_id,
                at: SplitPoint::Segment(2), // 10_000ms
                title_part2: None,
            },
            None,
        )
        .unwrap();

        assert_eq!(out.split_ms, 10_000);
        assert_eq!(out.part1.meeting_id, src_id.to_string());
        assert_eq!(out.part1.duration_ms, 10_000);
        assert_eq!(out.part1.segments, 2);
        assert!(out.part1.audio_trimmed);
        assert_eq!(out.part2.title, "Weekly Sync (Part 2)");
        assert_eq!(out.part2.duration_ms, 10_000);
        assert_eq!(out.part2.segments, 2);
        assert!(out.part2.audio_trimmed);
        assert!(out.part1_summary_stale);

        let p2_id = MeetingId::parse(&out.part2.meeting_id).unwrap();
        let p1 = storage.load_meeting_data(&src_id).unwrap();
        let p2 = storage.load_meeting_data(&p2_id).unwrap();

        // Part 1 keeps segments 0, 1 with original timing and edits.
        assert_eq!(
            p1.transcript
                .segments
                .iter()
                .map(|s| s.id)
                .collect::<Vec<_>>(),
            vec![0, 1]
        );
        assert_eq!(p1.metadata.started_at, orig_started);
        assert_eq!(p1.metadata.duration_secs, Some(10));
        assert_eq!(
            p1.transcript.segments[1].text,
            "Roadmap decision beta edited."
        );
        assert_eq!(p1.transcript.segments[1].speaker_display(), "Dana");
        assert!(p1.metadata.summary.as_ref().unwrap().stale);
        assert_eq!(measure_audio_ms(&src_folder).unwrap(), Some(10_000));

        // Part 2 starts with segment 2 rebased to 0ms, preserving annotations & speaker move.
        assert_eq!(
            p2.transcript
                .segments
                .iter()
                .map(|s| s.id)
                .collect::<Vec<_>>(),
            vec![2, 3]
        );
        assert_eq!(p2.metadata.started_at, orig_started + Duration::seconds(10));
        assert_eq!(
            p2.metadata.ended_at.unwrap(),
            orig_started + Duration::seconds(20)
        );
        assert_eq!(p2.metadata.duration_secs, Some(10));
        assert_eq!(
            (
                p2.transcript.segments[0].start_ms,
                p2.transcript.segments[0].end_ms
            ),
            (0, 4_000)
        );
        assert_eq!(
            (
                p2.transcript.segments[1].start_ms,
                p2.transcript.segments[1].end_ms
            ),
            (5_000, 9_000)
        );
        assert_eq!(p2.transcript.segments[0].speaker_display(), "Dana");
        assert_eq!(
            p2.transcript.segments[0].annotation.as_ref().unwrap().text,
            "Check numbers"
        );
        assert_eq!(p2.notes.as_deref(), Some("Shared meeting notes.\n"));
        assert!(p2.metadata.summary.is_none());
        assert_eq!(measure_audio_ms(&out.part2.folder).unwrap(), Some(10_000));

        // Gaps partitioned & rebased cleanly.
        assert_eq!(p1.transcript.gaps.len(), 1);
        assert_eq!(p1.transcript.gaps[0].at_ms, 8_000);
        assert_eq!(p2.transcript.gaps.len(), 1);
        assert_eq!(p2.transcript.gaps[0].at_ms, 7_000);

        // Search index routes "alpha" to Part 1 and "gamma" to Part 2 at start_ms=0.
        let alpha = storage
            .search(&SearchQuery {
                text: "alpha".into(),
                limit: 10,
                ..Default::default()
            })
            .unwrap();
        assert_eq!(alpha.len(), 1);
        assert_eq!(alpha[0].meeting_id, src_id.to_string());

        let gamma = storage
            .search(&SearchQuery {
                text: "gamma".into(),
                limit: 10,
                ..Default::default()
            })
            .unwrap();
        assert_eq!(gamma.len(), 1);
        assert_eq!(gamma[0].meeting_id, p2_id.to_string());
        assert_eq!(gamma[0].start_ms, Some(0));
    }

    #[test]
    fn split_failure_during_part2_leaves_part1_untouched_and_cleans_up() {
        let (_dir, storage) = test_storage();
        let (src_id, src_folder) = sample_meeting(&storage, "AtomicSplit", 20, None);
        // Write a corrupt WAV file so Part 2 audio slicing fails mid-phase-1.
        std::fs::write(src_folder.join("mic.wav"), b"not a valid wav").unwrap();

        let err = split_meeting(
            &storage,
            &SplitRequest {
                meeting_id: src_id,
                at: SplitPoint::Time(10_000),
                title_part2: None,
            },
            None,
        )
        .unwrap_err();
        assert!(matches!(err, TrimError::AudioSlice { .. }), "{err}");

        // Original meeting untouched and no orphaned Part 2 in storage.
        let meetings = storage.list_meetings(None).unwrap();
        assert_eq!(meetings.len(), 1);
        assert_eq!(meetings[0].id, src_id);
        assert_eq!(storage.load_transcript(&src_id).unwrap().segments.len(), 4);
    }

    #[test]
    fn split_rejects_boundary_points() {
        let (_dir, storage) = test_storage();
        let (src_id, _) = sample_meeting(&storage, "Boundary", 20, None);

        assert!(matches!(
            split_meeting(
                &storage,
                &SplitRequest {
                    meeting_id: src_id,
                    at: SplitPoint::Time(0),
                    title_part2: None,
                },
                None,
            ),
            Err(TrimError::InvalidSplit(_))
        ));
        assert!(matches!(
            split_meeting(
                &storage,
                &SplitRequest {
                    meeting_id: src_id,
                    at: SplitPoint::Time(20_000),
                    title_part2: None,
                },
                None,
            ),
            Err(TrimError::InvalidSplit(_))
        ));
        assert!(matches!(
            split_meeting(
                &storage,
                &SplitRequest {
                    meeting_id: src_id,
                    at: SplitPoint::Segment(0),
                    title_part2: None,
                },
                None,
            ),
            Err(TrimError::InvalidSplit(_))
        ));
    }
}
