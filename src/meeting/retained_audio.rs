//! Retained meeting audio: `mic`, `loopback` and `mixed` tracks written into
//! the meeting folder as the meeting records.
//!
//! Each track is encoded to Ogg Opus by an `ffmpeg` process reading raw PCM
//! on stdin, so audio reaches the disk chunk by chunk rather than at stop.
//! Ogg is a stream of self-checking pages, which is what makes this crash
//! safe: if the daemon dies, ffmpeg sees its stdin close and finishes the
//! file properly; if ffmpeg itself dies, every page already written still
//! decodes. Without ffmpeg (or without its libopus encoder) the tracks are
//! WAV instead, with the header rewritten after every chunk so the file on
//! disk is always complete.
//!
//! The mic track holds the samples the transcript was made from, which are
//! the echo-cancelled ones when GTCRN runs. The raw mic carries the far
//! side again through the speakers, so a mix of it with the loopback track
//! plays every remote voice twice, a few milliseconds apart.
//!
//! Every chunk pair is padded to the longer track, so the three files stay
//! the same length and line up with the transcript's timestamps. Audio from
//! a paused meeting is not kept, matching the transcript.
//!
//! Writing happens on a thread of its own: a stalled encoder must not hold
//! up the meeting daemon. If that thread falls behind, the chunks it misses
//! become silence rather than a shift in the timeline.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver, SyncSender, TrySendError};
use std::sync::OnceLock;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// Sample rate of every retained track (meeting audio is 16 kHz mono).
pub const SAMPLE_RATE: u32 = 16_000;

/// Opus bitrate. Speech at 16 kHz is near transparent here, and it keeps an
/// hour of one track to about 11 MB.
pub const OPUS_BITRATE_KBPS: u32 = 24;

/// The microphone track's file stem.
pub const MIC: &str = "mic";
/// The loopback (far side) track's file stem.
pub const LOOPBACK: &str = "loopback";
/// The mic and loopback tracks summed, for playback.
pub const MIXED: &str = "mixed";

/// How long `finish` waits for the encoders to close their files.
const FINISH_TIMEOUT: Duration = Duration::from_secs(20);

/// Chunks the writer thread may hold before new ones become silence.
const QUEUE_CHUNKS: usize = 8;

/// The container retained audio is written in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AudioFormat {
    Opus,
    Wav,
}

impl AudioFormat {
    /// The file extension, without the dot.
    pub fn extension(self) -> &'static str {
        match self {
            AudioFormat::Opus => "opus",
            AudioFormat::Wav => "wav",
        }
    }
}

/// The file name of a track in the given format, e.g. `mic.opus`.
pub fn track_file(stem: &str, format: AudioFormat) -> String {
    format!("{}.{}", stem, format.extension())
}

/// The file name of part `part` of a track: part 1 is the track file itself
/// (`mic.opus`), later parts follow a restart (`mic.part2.opus`).
pub fn part_file(stem: &str, format: AudioFormat, part: u32) -> String {
    if part <= 1 {
        track_file(stem, format)
    } else {
        format!("{}.part{}.{}", stem, part, format.extension())
    }
}

/// Where each part after the first starts on the meeting's timeline, kept
/// beside the audio: a part can be shorter than the time it covers (the
/// encoder's last page is lost in a crash), so the parts are laid out by
/// these offsets rather than back to back.
pub const PARTS_FILE: &str = "audio-parts.json";

/// One part of the retained audio.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct AudioPart {
    /// 1 for the first part
    pub part: u32,
    /// Where it starts on the meeting's timeline
    pub start_ms: u64,
}

/// The parts recorded in `dir`, part 1 at 0 included, in order.
pub fn audio_parts(dir: &Path) -> Vec<AudioPart> {
    let mut parts: Vec<AudioPart> = std::fs::read(dir.join(PARTS_FILE))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default();
    parts.retain(|p| p.part > 1);
    parts.insert(
        0,
        AudioPart {
            part: 1,
            start_ms: 0,
        },
    );
    parts.sort_by_key(|p| p.part);
    parts.dedup_by_key(|p| p.part);
    parts
}

/// Record that part `part` starts at `start_ms`.
pub fn record_part(dir: &Path, part: AudioPart) -> std::io::Result<()> {
    let mut parts: Vec<AudioPart> = audio_parts(dir)
        .into_iter()
        .filter(|p| p.part > 1 && p.part != part.part)
        .collect();
    parts.push(part);
    parts.sort_by_key(|p| p.part);
    let staged = dir.join(format!(".{}.{}", PARTS_FILE, std::process::id()));
    std::fs::write(&staged, serde_json::to_vec_pretty(&parts)?)?;
    std::fs::rename(&staged, dir.join(PARTS_FILE))
}

/// The next part number for a meeting folder: one past the highest part on
/// disk or recorded.
pub fn next_part(dir: &Path) -> u32 {
    let recorded = audio_parts(dir).iter().map(|p| p.part).max().unwrap_or(1);
    let on_disk = [MIC, LOOPBACK, MIXED]
        .iter()
        .flat_map(|stem| track_parts(dir, stem))
        .map(|(part, _)| part)
        .max()
        .unwrap_or(1);
    recorded.max(on_disk) + 1
}

/// Every part of one track in `dir`, as (part, file name) in part order.
pub fn track_parts(dir: &Path, stem: &str) -> Vec<(u32, String)> {
    let mut parts = Vec::new();
    for format in [AudioFormat::Opus, AudioFormat::Wav] {
        let first = track_file(stem, format);
        if dir.join(&first).is_file() {
            parts.push((1, first));
        }
    }
    let prefix = format!("{stem}.part");
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        let Some(rest) = name.strip_prefix(&prefix) else {
            continue;
        };
        let Some((number, ext)) = rest.split_once('.') else {
            continue;
        };
        if !matches!(ext, "opus" | "wav") {
            continue;
        }
        if let Ok(part) = number.parse::<u32>() {
            if part > 1 {
                parts.push((part, name));
            }
        }
    }
    parts.sort();
    parts
}

/// Every retained file in `dir`, later parts included, as (track stem, file
/// name), for listing the folder.
pub fn retained_files_all(dir: &Path) -> Vec<(&'static str, String)> {
    [MIC, LOOPBACK, MIXED]
        .into_iter()
        .flat_map(|stem| {
            track_parts(dir, stem)
                .into_iter()
                .map(move |(_, file)| (stem, file))
        })
        .collect()
}

/// Folder for tracks joined from their parts, hidden in the meeting folder.
pub const JOINED_DIR: &str = ".joined";

/// The file to read a track from whole: `first` (the track's part 1, as
/// [`retained_files`] names it) when the track has a single part, otherwise
/// its parts joined on the meeting's timeline into `.joined/`. The join is
/// cached until a part changes. When joining fails, the first part is
/// returned with a warning, which plays the meeting up to the restart.
pub fn playable(dir: &Path, stem: &str, first: &str) -> PathBuf {
    let parts = track_parts(dir, stem);
    if parts.len() <= 1 {
        return dir.join(first);
    }
    match join_parts(dir, stem, &parts) {
        Ok(path) => path,
        Err(e) => {
            tracing::warn!(
                "Could not join the {} parts of the {} track: {}; using the first part",
                parts.len(),
                stem,
                e
            );
            dir.join(first)
        }
    }
}

fn join_parts(dir: &Path, stem: &str, parts: &[(u32, String)]) -> std::io::Result<PathBuf> {
    let format = if parts[0].1.ends_with(".wav") {
        AudioFormat::Wav
    } else {
        AudioFormat::Opus
    };
    let out_dir = dir.join(JOINED_DIR);
    std::fs::create_dir_all(&out_dir)?;
    let out = out_dir.join(track_file(stem, format));
    let newest_part = parts
        .iter()
        .filter_map(|(_, f)| std::fs::metadata(dir.join(f)).ok()?.modified().ok())
        .max();
    let joined_at = std::fs::metadata(&out).ok().and_then(|m| m.modified().ok());
    if let (Some(newest), Some(joined)) = (newest_part, joined_at) {
        if joined >= newest {
            return Ok(out);
        }
    }

    let offsets = audio_parts(dir);
    let start_of = |part: u32| offsets.iter().find(|p| p.part == part).map(|p| p.start_ms);
    // How long each part but the last plays: up to where the next starts.
    let spans: Vec<Option<u64>> = parts
        .iter()
        .enumerate()
        .map(|(i, (part, _))| {
            let next = parts.get(i + 1)?;
            Some(start_of(next.0)?.saturating_sub(start_of(*part)?))
        })
        .collect();

    let staged = out_dir.join(format!(
        ".{}.{}",
        track_file(stem, format),
        std::process::id()
    ));
    match format {
        AudioFormat::Wav => join_wav(dir, parts, &spans, &staged)?,
        AudioFormat::Opus => join_with_ffmpeg(dir, parts, &spans, &staged)?,
    }
    std::fs::rename(&staged, &out)?;
    Ok(out)
}

fn ms_to_samples(ms: u64) -> usize {
    (ms * SAMPLE_RATE as u64 / 1000) as usize
}

fn join_wav(
    dir: &Path,
    parts: &[(u32, String)],
    spans: &[Option<u64>],
    out: &Path,
) -> std::io::Result<()> {
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: SAMPLE_RATE,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let err = |e: hound::Error| std::io::Error::other(e.to_string());
    let mut writer = hound::WavWriter::create(out, spec).map_err(err)?;
    for ((_, file), span) in parts.iter().zip(spans) {
        let reader = hound::WavReader::open(dir.join(file)).map_err(err)?;
        let samples: Vec<i16> = reader
            .into_samples::<i16>()
            .filter_map(|s| s.ok())
            .collect();
        let len = span.map(ms_to_samples).unwrap_or(samples.len());
        for i in 0..len {
            writer
                .write_sample(samples.get(i).copied().unwrap_or(0))
                .map_err(err)?;
        }
    }
    writer.finalize().map_err(err)
}

fn join_with_ffmpeg(
    dir: &Path,
    parts: &[(u32, String)],
    spans: &[Option<u64>],
    out: &Path,
) -> std::io::Result<()> {
    let Encoder::Ffmpeg(ffmpeg) = Encoder::detect() else {
        return Err(std::io::Error::other("ffmpeg is needed to join Opus parts"));
    };
    let mut cmd = Command::new(ffmpeg);
    cmd.args(["-hide_banner", "-loglevel", "error", "-nostdin", "-y"]);
    let mut filter = String::new();
    for (i, ((_, file), span)) in parts.iter().zip(spans).enumerate() {
        cmd.arg("-i").arg(dir.join(file));
        match span {
            // Silence past a short part, and nothing past where the next starts.
            Some(ms) => filter.push_str(&format!(
                "[{i}:a]apad,atrim=end={:.3},asetpts=N/SR/TB[a{i}];",
                *ms as f64 / 1000.0
            )),
            None => filter.push_str(&format!("[{i}:a]anull[a{i}];")),
        }
    }
    for i in 0..parts.len() {
        filter.push_str(&format!("[a{i}]"));
    }
    filter.push_str(&format!("concat=n={}:v=0:a=1[out]", parts.len()));
    cmd.args(["-filter_complex", &filter, "-map", "[out]"])
        .args(["-ar", &SAMPLE_RATE.to_string(), "-ac", "1"])
        .args(encoder_args(AudioFormat::Opus))
        .arg(out)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    let output = cmd.output()?;
    if !output.status.success() {
        return Err(std::io::Error::other(
            String::from_utf8_lossy(&output.stderr).trim().to_string(),
        ));
    }
    Ok(())
}

/// How retained audio is encoded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Encoder {
    /// Ogg Opus through this ffmpeg binary
    Ffmpeg(PathBuf),
    /// WAV, written in-process
    Wav,
}

impl Encoder {
    /// Opus through `ffmpeg` on PATH when it has libopus, otherwise WAV.
    /// Probed once per process.
    pub fn detect() -> Self {
        static DETECTED: OnceLock<Encoder> = OnceLock::new();
        DETECTED
            .get_or_init(|| match which::which("ffmpeg") {
                Ok(path) if ffmpeg_has_libopus(&path) => Encoder::Ffmpeg(path),
                Ok(path) => {
                    tracing::warn!(
                        "{} has no libopus encoder; keeping meeting audio as WAV \
                         (about 115 MB per hour per track instead of 11 MB)",
                        path.display()
                    );
                    Encoder::Wav
                }
                Err(_) => {
                    tracing::warn!(
                        "ffmpeg not found; keeping meeting audio as WAV (about 115 MB \
                         per hour per track instead of 11 MB). Install ffmpeg to keep \
                         it as Opus."
                    );
                    Encoder::Wav
                }
            })
            .clone()
    }

    /// The container this encoder writes.
    pub fn format(&self) -> AudioFormat {
        match self {
            Encoder::Ffmpeg(_) => AudioFormat::Opus,
            Encoder::Wav => AudioFormat::Wav,
        }
    }
}

fn ffmpeg_has_libopus(ffmpeg: &Path) -> bool {
    Command::new(ffmpeg)
        .args(["-hide_banner", "-encoders"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .map(|out| {
            String::from_utf8_lossy(&out.stdout)
                .split_whitespace()
                .any(|word| word == "libopus")
        })
        .unwrap_or(false)
}

/// Where one track's samples go.
enum Sink {
    Opus {
        child: Child,
        stdin: Option<ChildStdin>,
    },
    Wav(hound::WavWriter<std::io::BufWriter<std::fs::File>>),
    /// The encoder failed; the file keeps what it had.
    Failed,
}

/// One retained track and its file.
struct Track {
    file: String,
    sink: Sink,
}

impl Track {
    fn open(dir: &Path, stem: &str, encoder: &Encoder, part: u32) -> std::io::Result<Self> {
        let file = part_file(stem, encoder.format(), part);
        let path = dir.join(&file);
        let sink = match encoder {
            Encoder::Ffmpeg(ffmpeg) => {
                let mut child = ffmpeg_command(ffmpeg, &path).spawn()?;
                let stdin = child.stdin.take();
                Sink::Opus { child, stdin }
            }
            Encoder::Wav => {
                let spec = hound::WavSpec {
                    channels: 1,
                    sample_rate: SAMPLE_RATE,
                    bits_per_sample: 16,
                    sample_format: hound::SampleFormat::Int,
                };
                let mut writer = hound::WavWriter::create(&path, spec)
                    .map_err(|e| std::io::Error::other(e.to_string()))?;
                // A valid, empty file from the start.
                writer
                    .flush()
                    .map_err(|e| std::io::Error::other(e.to_string()))?;
                Sink::Wav(writer)
            }
        };
        Ok(Self { file, sink })
    }

    fn pid(&self) -> Option<u32> {
        match &self.sink {
            Sink::Opus { child, .. } => Some(child.id()),
            _ => None,
        }
    }

    fn write(&mut self, samples: &[f32]) {
        let result = match &mut self.sink {
            Sink::Opus {
                stdin: Some(stdin), ..
            } => {
                let mut bytes = Vec::with_capacity(samples.len() * 2);
                for &s in samples {
                    bytes.extend_from_slice(&to_i16(s).to_le_bytes());
                }
                stdin.write_all(&bytes).map_err(|e| e.to_string())
            }
            Sink::Wav(writer) => samples
                .iter()
                .try_for_each(|&s| writer.write_sample(to_i16(s)))
                // Rewrite the header so the file is complete as it stands.
                .and_then(|()| writer.flush())
                .map_err(|e| e.to_string()),
            _ => return,
        };
        if let Err(e) = result {
            tracing::error!(
                "Meeting audio for {} stopped: {}; the file keeps the audio up to here",
                self.file,
                e
            );
            self.close();
            self.sink = Sink::Failed;
        }
    }

    fn write_silence(&mut self, mut samples: usize) {
        let zeros = vec![0.0f32; SAMPLE_RATE as usize];
        while samples > 0 {
            let n = samples.min(zeros.len());
            self.write(&zeros[..n]);
            samples -= n;
        }
    }

    /// Close the file: let ffmpeg write its last pages and exit, or update
    /// the WAV header one final time.
    fn close(&mut self) {
        match std::mem::replace(&mut self.sink, Sink::Failed) {
            Sink::Opus { mut child, stdin } => {
                drop(stdin);
                let deadline = Instant::now() + FINISH_TIMEOUT;
                loop {
                    match child.try_wait() {
                        Ok(Some(status)) => {
                            if !status.success() {
                                let mut err = String::new();
                                if let Some(mut stderr) = child.stderr.take() {
                                    let _ = std::io::Read::read_to_string(&mut stderr, &mut err);
                                }
                                tracing::warn!(
                                    "ffmpeg for {} exited with {}: {}",
                                    self.file,
                                    status,
                                    err.trim()
                                );
                            }
                            break;
                        }
                        Ok(None) if Instant::now() < deadline => {
                            std::thread::sleep(Duration::from_millis(20));
                        }
                        Ok(None) => {
                            tracing::warn!("ffmpeg for {} did not finish; killing it", self.file);
                            let _ = child.kill();
                            let _ = child.wait();
                            break;
                        }
                        Err(e) => {
                            tracing::warn!("Could not wait for ffmpeg for {}: {}", self.file, e);
                            break;
                        }
                    }
                }
            }
            Sink::Wav(writer) => {
                if let Err(e) = writer.finalize() {
                    tracing::warn!("Failed to finalize {}: {}", self.file, e);
                }
            }
            Sink::Failed => {}
        }
    }
}

fn ffmpeg_command(ffmpeg: &Path, path: &Path) -> Command {
    let mut cmd = Command::new(ffmpeg);
    cmd.args(["-hide_banner", "-loglevel", "error", "-nostdin"])
        .args(["-f", "s16le", "-ar", &SAMPLE_RATE.to_string(), "-ac", "1"])
        .args(["-i", "pipe:0"])
        .args(encoder_args(AudioFormat::Opus))
        // Hand each Ogg page to the file as soon as it is complete, so a
        // crash loses at most the page in progress (about a second).
        .args(["-flush_packets", "1", "-y"])
        .arg(path)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    // Its own process group, so Ctrl+C on a daemon in a terminal does not
    // stop the encoder before the daemon hands it the last chunk.
    std::os::unix::process::CommandExt::process_group(&mut cmd, 0);
    cmd
}

/// ffmpeg output arguments that write a retained track in `format`:
/// 16 kHz mono Ogg Opus at [`OPUS_BITRATE_KBPS`], or 16-bit WAV. The
/// caller supplies the input, the sample rate and channel layout if it
/// needs converting, and the output path.
pub fn encoder_args(format: AudioFormat) -> Vec<String> {
    let args: Vec<String> = match format {
        AudioFormat::Opus => vec![
            "-c:a".into(),
            "libopus".into(),
            "-b:a".into(),
            format!("{OPUS_BITRATE_KBPS}k"),
            "-application".into(),
            "voip".into(),
            "-f".into(),
            "ogg".into(),
        ],
        AudioFormat::Wav => vec!["-c:a".into(), "pcm_s16le".into(), "-f".into(), "wav".into()],
    };
    args
}

fn to_i16(sample: f32) -> i16 {
    (sample.clamp(-1.0, 1.0) * i16::MAX as f32) as i16
}

/// Messages to the writer thread.
enum Msg {
    Audio { mic: Vec<f32>, loopback: Vec<f32> },
    Silence(usize),
}

/// The writer thread's tracks.
struct Writer {
    dir: PathBuf,
    encoder: Encoder,
    part: u32,
    mic: Track,
    /// Opened at the first loopback audio, so a mic-only meeting has no
    /// loopback file full of silence
    loopback: Option<Track>,
    mixed: Track,
    /// Samples written to each track so far
    written: usize,
}

impl Writer {
    fn audio(&mut self, mic: Vec<f32>, loopback: Vec<f32>) {
        let span = mic.len().max(loopback.len());
        if span == 0 {
            return;
        }
        if !loopback.is_empty() && self.loopback.is_none() {
            match Track::open(&self.dir, LOOPBACK, &self.encoder, self.part) {
                Ok(mut track) => {
                    track.write_silence(self.written);
                    self.loopback = Some(track);
                }
                Err(e) => tracing::error!("Failed to start the loopback audio track: {}", e),
            }
        }

        let mut mic = mic;
        mic.resize(span, 0.0);
        let mut mixed = mic.clone();
        if let Some(ref mut track) = self.loopback {
            let mut loopback = loopback;
            loopback.resize(span, 0.0);
            for (m, l) in mixed.iter_mut().zip(&loopback) {
                *m = (*m + l).clamp(-1.0, 1.0);
            }
            track.write(&loopback);
        }
        self.mic.write(&mic);
        self.mixed.write(&mixed);
        self.written += span;
    }

    fn silence(&mut self, samples: usize) {
        self.mic.write_silence(samples);
        if let Some(ref mut track) = self.loopback {
            track.write_silence(samples);
        }
        self.mixed.write_silence(samples);
        self.written += samples;
    }

    fn run(mut self, rx: Receiver<Msg>) {
        // Ends when the retainer finishes or is dropped, including when
        // the daemon unwinds without stopping the meeting.
        while let Ok(msg) = rx.recv() {
            match msg {
                Msg::Audio { mic, loopback } => self.audio(mic, loopback),
                Msg::Silence(samples) => self.silence(samples),
            }
        }
        self.mic.close();
        if let Some(ref mut track) = self.loopback {
            track.close();
        }
        self.mixed.close();
    }
}

/// Writes a meeting's audio tracks into its folder as chunks arrive.
pub struct AudioRetainer {
    tx: Option<SyncSender<Msg>>,
    thread: Option<JoinHandle<()>>,
    done: Option<Receiver<()>>,
    format: AudioFormat,
    /// Samples per track that could not be queued and are owed as silence
    owed_silence: usize,
    /// Encoder PIDs at start, for tests that kill one mid-stream
    #[cfg_attr(not(test), allow(dead_code))]
    pids: Vec<u32>,
}

impl AudioRetainer {
    /// Start the mic and mixed tracks in `dir`. When ffmpeg cannot be
    /// started, falls back to WAV.
    pub fn start(dir: &Path, encoder: Encoder) -> std::io::Result<Self> {
        Self::start_part(dir, encoder, 1)
    }

    /// Start writing part `part` of the tracks, as a meeting resumed after
    /// a restart does: its earlier parts stay as they are.
    pub fn start_part(dir: &Path, encoder: Encoder, part: u32) -> std::io::Result<Self> {
        let open = |encoder: &Encoder| -> std::io::Result<(Track, Track)> {
            Ok((
                Track::open(dir, MIC, encoder, part)?,
                Track::open(dir, MIXED, encoder, part)?,
            ))
        };
        let (encoder, (mic, mixed)) = match open(&encoder) {
            Ok(tracks) => (encoder, tracks),
            Err(e) if encoder != Encoder::Wav => {
                tracing::warn!(
                    "Could not start ffmpeg for meeting audio ({}); keeping it as WAV",
                    e
                );
                (Encoder::Wav, open(&Encoder::Wav)?)
            }
            Err(e) => return Err(e),
        };
        let format = encoder.format();
        let pids = [mic.pid(), mixed.pid()].into_iter().flatten().collect();

        let writer = Writer {
            dir: dir.to_path_buf(),
            encoder,
            part,
            mic,
            loopback: None,
            mixed,
            written: 0,
        };
        let (tx, rx) = mpsc::sync_channel(QUEUE_CHUNKS);
        let (done_tx, done) = mpsc::channel();
        let thread = std::thread::Builder::new()
            .name("meeting-audio".to_string())
            .spawn(move || {
                writer.run(rx);
                let _ = done_tx.send(());
            })?;
        tracing::info!(
            "Keeping meeting audio as {} in {}",
            format.extension(),
            dir.display()
        );
        Ok(Self {
            tx: Some(tx),
            thread: Some(thread),
            done: Some(done),
            format,
            owed_silence: 0,
            pids,
        })
    }

    /// The container the tracks are written in.
    pub fn format(&self) -> AudioFormat {
        self.format
    }

    /// Queue one chunk of each track covering the same stretch of time.
    /// Never blocks: if the writer is behind, the chunk is kept as silence
    /// once it catches up.
    pub fn push(&mut self, mic: Vec<f32>, loopback: Vec<f32>) {
        let Some(ref tx) = self.tx else {
            return;
        };
        if self.owed_silence > 0 {
            match tx.try_send(Msg::Silence(self.owed_silence)) {
                Ok(()) => self.owed_silence = 0,
                Err(TrySendError::Full(_)) => {
                    self.owed_silence += mic.len().max(loopback.len());
                    return;
                }
                Err(TrySendError::Disconnected(_)) => return,
            }
        }
        let span = mic.len().max(loopback.len());
        match tx.try_send(Msg::Audio { mic, loopback }) {
            Ok(()) => {}
            Err(TrySendError::Full(_)) => {
                tracing::warn!(
                    "Meeting audio writer is behind; keeping {:.1}s as silence",
                    span as f32 / SAMPLE_RATE as f32
                );
                self.owed_silence += span;
            }
            Err(TrySendError::Disconnected(_)) => {}
        }
    }

    /// Write what is queued and close the files. Waits up to
    /// [`FINISH_TIMEOUT`] for the encoders; returns whether they finished.
    pub fn finish(mut self) -> bool {
        if let Some(tx) = self.tx.take() {
            if self.owed_silence > 0 {
                let _ = tx.send(Msg::Silence(self.owed_silence));
            }
        }
        let finished = self.done.as_ref().is_some_and(|done| {
            done.recv_timeout(FINISH_TIMEOUT + Duration::from_secs(5))
                .is_ok()
        });
        if finished {
            if let Some(thread) = self.thread.take() {
                let _ = thread.join();
            }
            true
        } else {
            tracing::warn!("Meeting audio writer did not finish in time");
            false
        }
    }

    /// Hand over the writer's completion signal so a crash-recovery test can
    /// drop the daemon without calling `finish()` and still wait deterministically
    /// for all encoder tracks to close.
    #[cfg(test)]
    pub(super) fn take_done(&mut self) -> Option<Receiver<()>> {
        self.done.take()
    }

    #[cfg(test)]
    fn encoder_pids(&self) -> &[u32] {
        &self.pids
    }
}

/// The retained audio files in `dir`, as (track stem, file name) in
/// mic, loopback, mixed order.
pub fn retained_files(dir: &Path) -> Vec<(&'static str, String)> {
    let mut found = Vec::new();
    for stem in [MIC, LOOPBACK, MIXED] {
        for format in [AudioFormat::Opus, AudioFormat::Wav] {
            let file = track_file(stem, format);
            if dir.join(&file).is_file() {
                found.push((stem, file));
            }
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(secs: f32, amplitude: f32) -> Vec<f32> {
        (0..(secs * SAMPLE_RATE as f32) as usize)
            .map(|i| {
                let t = i as f32 / SAMPLE_RATE as f32;
                amplitude * (2.0 * std::f32::consts::PI * 440.0 * t).sin()
            })
            .collect()
    }

    fn ffmpeg() -> Option<Encoder> {
        match Encoder::detect() {
            Encoder::Ffmpeg(path) => Some(Encoder::Ffmpeg(path)),
            Encoder::Wav => {
                eprintln!("skipping: no ffmpeg with libopus");
                None
            }
        }
    }

    /// Decode a file with ffmpeg to 16 kHz mono samples.
    fn decode(path: &Path) -> Vec<i16> {
        let Encoder::Ffmpeg(ffmpeg) = Encoder::detect() else {
            panic!("decode needs ffmpeg");
        };
        let out = Command::new(ffmpeg)
            .args(["-hide_banner", "-loglevel", "error", "-nostdin", "-i"])
            .arg(path)
            .args(["-f", "s16le", "-ac", "1", "-ar", "16000", "pipe:1"])
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{} does not decode: {}",
            path.display(),
            String::from_utf8_lossy(&out.stderr)
        );
        out.stdout
            .as_chunks::<2>()
            .0
            .iter()
            .map(|b| i16::from_le_bytes(*b))
            .collect()
    }

    fn secs(samples: usize) -> f32 {
        samples as f32 / SAMPLE_RATE as f32
    }

    fn rms(samples: &[i16]) -> f32 {
        let sum: f64 = samples.iter().map(|&s| (s as f64 / 32768.0).powi(2)).sum();
        (sum / samples.len().max(1) as f64).sqrt() as f32
    }

    #[test]
    fn opus_tracks_decode_to_the_audio_written() {
        let Some(encoder) = ffmpeg() else { return };
        let dir = tempfile::TempDir::new().unwrap();
        let mut audio = AudioRetainer::start(dir.path(), encoder).unwrap();
        assert_eq!(audio.format(), AudioFormat::Opus);
        // Mic speaks in the first chunk, the far side in the second.
        audio.push(tone(3.0, 0.5), vec![0.0; 3 * 16000]);
        audio.push(vec![0.0; 3 * 16000], tone(3.0, 0.5));
        assert!(audio.finish());

        let mic = decode(&dir.path().join("mic.opus"));
        let loopback = decode(&dir.path().join("loopback.opus"));
        let mixed = decode(&dir.path().join("mixed.opus"));
        for track in [&mic, &loopback, &mixed] {
            assert!(
                (secs(track.len()) - 6.0).abs() < 0.1,
                "{}",
                secs(track.len())
            );
        }
        let (first, second) = (0..2 * 16000, 4 * 16000..5 * 16000);
        assert!(rms(&mic[first.clone()]) > 0.2 && rms(&mic[second.clone()]) < 0.02);
        assert!(rms(&loopback[first.clone()]) < 0.02 && rms(&loopback[second.clone()]) > 0.2);
        assert!(rms(&mixed[first]) > 0.2 && rms(&mixed[second]) > 0.2);
    }

    #[test]
    fn loopback_that_starts_late_is_padded_to_the_timeline() {
        let Some(encoder) = ffmpeg() else { return };
        let dir = tempfile::TempDir::new().unwrap();
        let mut audio = AudioRetainer::start(dir.path(), encoder).unwrap();
        audio.push(tone(2.0, 0.5), Vec::new());
        assert!(!dir.path().join("loopback.opus").exists());
        // A short loopback chunk is padded to the mic's length.
        audio.push(tone(2.0, 0.5), tone(1.0, 0.5));
        assert!(audio.finish());

        let loopback = decode(&dir.path().join("loopback.opus"));
        assert!((secs(loopback.len()) - 4.0).abs() < 0.1);
        assert!(
            rms(&loopback[..32000 - 1600]) < 0.02,
            "silence before it began"
        );
        assert!(rms(&loopback[32000 + 1600..48000 - 1600]) > 0.2);
        assert!(rms(&loopback[48000 + 1600..]) < 0.02, "padding after it");
    }

    #[test]
    fn mic_only_meetings_have_no_loopback_file() {
        let Some(encoder) = ffmpeg() else { return };
        let dir = tempfile::TempDir::new().unwrap();
        let mut audio = AudioRetainer::start(dir.path(), encoder).unwrap();
        audio.push(tone(1.0, 0.5), Vec::new());
        assert!(audio.finish());
        let files: Vec<String> = retained_files(dir.path())
            .into_iter()
            .map(|(_, f)| f)
            .collect();
        assert_eq!(files, ["mic.opus", "mixed.opus"]);
    }

    /// Seconds of audio in the complete Ogg pages of an Opus file: the last
    /// complete page's granule position (48 kHz samples) less the encoder's
    /// pre-skip. This is exactly what a decoder can recover from the bytes
    /// on disk, whatever the bitrate did.
    fn flushed_secs(path: &Path) -> f64 {
        let bytes = std::fs::read(path).unwrap_or_default();
        let (mut pos, mut pre_skip, mut granule) = (0, None, 0i64);
        while pos + 27 <= bytes.len() && &bytes[pos..pos + 4] == b"OggS" {
            let segments = bytes[pos + 26] as usize;
            let header = 27 + segments;
            if pos + header > bytes.len() {
                break;
            }
            let body: usize = bytes[pos + 27..pos + header]
                .iter()
                .map(|&b| b as usize)
                .sum();
            if pos + header + body > bytes.len() {
                break; // the page being written when it died
            }
            let page = &bytes[pos + header..pos + header + body];
            if pre_skip.is_none() && page.starts_with(b"OpusHead") {
                pre_skip = Some(u16::from_le_bytes([page[10], page[11]]) as i64);
            }
            let g = i64::from_le_bytes(bytes[pos + 6..pos + 14].try_into().unwrap());
            if g > 0 {
                granule = g;
            }
            pos += header + body;
        }
        (granule - pre_skip.unwrap_or(0)).max(0) as f64 / 48_000.0
    }

    /// The encoder dies mid-meeting: everything it had flushed still
    /// decodes, the other tracks are unaffected, and the meeting carries
    /// on without blocking.
    #[test]
    fn a_killed_encoder_leaves_the_audio_written_so_far() {
        let Some(encoder) = ffmpeg() else { return };
        let dir = tempfile::TempDir::new().unwrap();
        let mut audio = AudioRetainer::start(dir.path(), encoder).unwrap();
        for _ in 0..10 {
            audio.push(tone(1.0, 0.5), Vec::new());
        }
        // Kill ffmpeg unannounced once at least two seconds are on disk in
        // complete pages, however long encoding takes under load.
        let mic_path = dir.path().join("mic.opus");
        let deadline = Instant::now() + Duration::from_secs(30);
        while flushed_secs(&mic_path) < 2.0 {
            assert!(Instant::now() < deadline, "ffmpeg flushed nothing");
            std::thread::sleep(Duration::from_millis(20));
        }
        let mic_pid = audio.encoder_pids()[0];
        nix::sys::signal::kill(
            nix::unistd::Pid::from_raw(mic_pid as i32),
            nix::sys::signal::Signal::SIGKILL,
        )
        .unwrap();
        // More audio after the crash goes nowhere, without an error.
        audio.push(tone(1.0, 0.5), Vec::new());
        assert!(audio.finish());

        // The file is final now. What its complete pages hold is what must
        // decode, no more and no less (to within one 20 ms Opus frame).
        let flushed = flushed_secs(&mic_path);
        assert!(flushed >= 2.0, "{flushed}s flushed");
        let recovered = secs(decode(&mic_path).len()) as f64;
        assert!(
            (recovered - flushed).abs() <= 0.021,
            "{recovered}s decoded of {flushed}s flushed"
        );
        assert!(rms(&decode(&mic_path)[16000..32000]) > 0.2);
        // The other track was not affected.
        assert!((secs(decode(&dir.path().join("mixed.opus")).len()) - 11.0).abs() < 0.1);
    }

    /// The daemon dies mid-meeting without stopping: ffmpeg sees its input
    /// close and finishes the file on its own.
    #[test]
    fn a_vanished_daemon_leaves_complete_files() {
        let Some(Encoder::Ffmpeg(ffmpeg)) = ffmpeg() else {
            return;
        };
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("mic.opus");
        let mut child = ffmpeg_command(&ffmpeg, &path).spawn().unwrap();
        let mut stdin = child.stdin.take().unwrap();
        let bytes: Vec<u8> = tone(5.0, 0.5)
            .iter()
            .flat_map(|&s| to_i16(s).to_le_bytes())
            .collect();
        stdin.write_all(&bytes).unwrap();
        // What the kernel does to the pipe when the writer's process dies.
        drop(stdin);
        assert!(child.wait().unwrap().success());
        assert!((secs(decode(&path).len()) - 5.0).abs() < 0.1);
    }

    #[test]
    fn wav_tracks_are_valid_after_every_chunk() {
        let dir = tempfile::TempDir::new().unwrap();
        let mut audio = AudioRetainer::start(dir.path(), Encoder::Wav).unwrap();
        assert_eq!(audio.format(), AudioFormat::Wav);
        let read = |name: &str| -> Vec<i16> {
            hound::WavReader::open(dir.path().join(name))
                .unwrap()
                .into_samples::<i16>()
                .map(|s| s.unwrap())
                .collect()
        };
        audio.push(tone(1.0, 0.5), tone(1.0, 0.25));
        audio.push(tone(1.0, 0.5), tone(1.0, 0.25));
        // Read mid-meeting, as after a crash: complete up to the last chunk.
        let deadline = Instant::now() + Duration::from_secs(10);
        while read("mic.wav").len() < 32000 {
            assert!(Instant::now() < deadline, "writer never caught up");
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(read("mic.wav").len(), 32000);
        assert!(audio.finish());
        assert_eq!(read("loopback.wav").len(), 32000);
        let mixed = read("mixed.wav");
        assert_eq!(mixed.len(), 32000);
        // 0.5 + 0.25 of the same tone at its peak.
        let peak = mixed.iter().map(|s| s.unsigned_abs()).max().unwrap();
        assert!((peak as f32 / 32767.0 - 0.75).abs() < 0.01, "{peak}");
    }

    #[test]
    fn parts_are_found_in_order_and_the_next_one_numbered() {
        let dir = tempfile::tempdir().unwrap();
        for name in [
            "mic.opus",
            "mic.part3.opus",
            "mic.part2.opus",
            "mixed.opus",
            "mic.partx.opus",
        ] {
            std::fs::write(dir.path().join(name), b"x").unwrap();
        }
        assert_eq!(
            track_parts(dir.path(), MIC),
            vec![
                (1, "mic.opus".to_string()),
                (2, "mic.part2.opus".to_string()),
                (3, "mic.part3.opus".to_string())
            ]
        );
        assert_eq!(next_part(dir.path()), 4);
        // Only part 1 counts as the track for has-audio checks.
        assert_eq!(retained_files(dir.path()).len(), 2);
        assert_eq!(retained_files_all(dir.path()).len(), 4);
    }

    /// Parts are laid out by where they start, so a first part cut short by
    /// a crash leaves silence rather than pulling the rest of the meeting
    /// early, and one that runs long is trimmed.
    #[test]
    fn wav_parts_join_on_the_meeting_timeline() {
        let dir = tempfile::tempdir().unwrap();
        let write = |name: &str, secs: f32| {
            let mut w = hound::WavWriter::create(
                dir.path().join(name),
                hound::WavSpec {
                    channels: 1,
                    sample_rate: SAMPLE_RATE,
                    bits_per_sample: 16,
                    sample_format: hound::SampleFormat::Int,
                },
            )
            .unwrap();
            for _ in 0..(secs * SAMPLE_RATE as f32) as usize {
                w.write_sample(1000i16).unwrap();
            }
            w.finalize().unwrap();
        };
        write("mic.wav", 1.5);
        write("mic.part2.wav", 1.0);
        write("mic.part3.wav", 0.5);
        record_part(
            dir.path(),
            AudioPart {
                part: 2,
                start_ms: 2_000,
            },
        )
        .unwrap();
        record_part(
            dir.path(),
            AudioPart {
                part: 3,
                start_ms: 2_500,
            },
        )
        .unwrap();

        let joined = playable(dir.path(), MIC, "mic.wav");
        assert!(
            joined.starts_with(dir.path().join(JOINED_DIR)),
            "{joined:?}"
        );
        let samples: Vec<i16> = hound::WavReader::open(&joined)
            .unwrap()
            .into_samples::<i16>()
            .map(|s| s.unwrap())
            .collect();
        // 2 s for part 1 (1.5 s + 0.5 s silence), 0.5 s of part 2, all of part 3.
        assert_eq!(samples.len(), 3 * SAMPLE_RATE as usize);
        assert_eq!(samples[SAMPLE_RATE as usize], 1000);
        assert_eq!(
            samples[SAMPLE_RATE as usize * 7 / 4],
            0,
            "padding after part 1"
        );
        assert_eq!(samples[SAMPLE_RATE as usize * 9 / 4], 1000, "part 2");
        // Cached until a part changes.
        let again = playable(dir.path(), MIC, "mic.wav");
        assert_eq!(again, joined);
        // A single-part track is read as it is.
        assert_eq!(
            playable(dir.path(), MIXED, "mixed.wav"),
            dir.path().join("mixed.wav")
        );
    }

    #[test]
    fn opus_parts_join_with_ffmpeg() {
        let Some(encoder) = ffmpeg() else { return };
        let dir = tempfile::tempdir().unwrap();
        let first = AudioRetainer::start(dir.path(), encoder.clone()).unwrap();
        let mut first = first;
        first.push(tone(1.0, 0.3), Vec::new());
        assert!(first.finish());
        let mut second = AudioRetainer::start_part(dir.path(), encoder, 2).unwrap();
        second.push(tone(1.0, 0.3), Vec::new());
        assert!(second.finish());
        assert!(dir.path().join("mic.part2.opus").is_file());
        record_part(
            dir.path(),
            AudioPart {
                part: 2,
                start_ms: 1_500,
            },
        )
        .unwrap();

        let joined = playable(dir.path(), MIC, "mic.opus");
        assert!(joined.starts_with(dir.path().join(JOINED_DIR)));
        let secs = decode(&joined).len() as f32 / SAMPLE_RATE as f32;
        assert!((secs - 2.5).abs() < 0.1, "{secs} s");
    }

    #[test]
    fn missing_ffmpeg_falls_back_to_wav() {
        let dir = tempfile::TempDir::new().unwrap();
        let encoder = Encoder::Ffmpeg(PathBuf::from("/nonexistent/ffmpeg"));
        let mut audio = AudioRetainer::start(dir.path(), encoder).unwrap();
        assert_eq!(audio.format(), AudioFormat::Wav);
        audio.push(tone(0.5, 0.5), Vec::new());
        assert!(audio.finish());
        assert!(dir.path().join("mic.wav").is_file());
        assert!(!dir.path().join("mic.opus").exists());
    }
}
