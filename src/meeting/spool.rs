//! Meeting audio not transcribed yet, kept where a restarted daemon finds it.
//!
//! The daemon buffers up to a chunk of each track before handing it to the
//! meeting worker, and the worker holds up to two pairs it has not finished.
//! A crash loses all of that, up to a minute and a half of the meeting. So
//! the audio is mirrored to `$XDG_RUNTIME_DIR/voxtype/meeting-spool/`
//! (`mic.f32`, `loopback.f32`, readable by the user only): new audio is
//! appended as it arrives, and a pair is dropped from the front once the
//! worker has transcribed and checkpointed it. A meeting carried on after a
//! crash transcribes what is left first. The runtime directory is a tmpfs,
//! so this never reaches the disk and does not survive a reboot; stopping
//! the meeting deletes it.
//!
//! Each file starts with a little-endian u64: how many samples of the
//! track have been dropped from its front since the meeting began. The
//! rest is little-endian f32 samples. The checkpoint counts the samples the
//! meeting has consumed ([`super::live::LiveCheckpoint`]), so a crash
//! between the checkpoint and the trim never transcribes a pair twice.

use super::MeetingId;
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

/// The spool's directory under the runtime directory.
pub const SPOOL_DIR: &str = "meeting-spool";
const MIC_FILE: &str = "mic.f32";
const LOOPBACK_FILE: &str = "loopback.f32";
/// Names the meeting the audio belongs to.
const MEETING_FILE: &str = "meeting";
const HEADER_BYTES: usize = 8;

pub fn default_dir() -> PathBuf {
    crate::config::Config::runtime_dir().join(SPOOL_DIR)
}

/// The spooled audio of a meeting, as a restarted daemon reads it.
#[derive(Debug, Clone, PartialEq)]
pub struct Spooled {
    pub mic: Vec<f32>,
    pub loopback: Vec<f32>,
    /// Samples of each track dropped from the spool's front so far: the
    /// first spooled sample is sample `mic_base` of the meeting's mic audio
    pub mic_base: u64,
    pub loopback_base: u64,
    /// Unix milliseconds of the last write: about when the daemon died
    pub written_at_ms: u64,
}

/// One track's spool file.
struct Track {
    path: PathBuf,
    file: File,
    /// Samples dropped from the front so far
    base: u64,
}

impl Track {
    /// Replace the file with `base` and `samples`, staged and renamed in so
    /// a crash leaves the old or the new contents, never neither.
    fn replace(path: &Path, base: u64, samples: &[f32]) -> std::io::Result<Self> {
        let staged = path.with_extension("f32.tmp");
        let mut file = open_private(&staged, true)?;
        let mut bytes = base.to_le_bytes().to_vec();
        bytes.extend(samples_bytes(samples));
        file.write_all(&bytes)?;
        std::fs::rename(&staged, path)?;
        Ok(Self {
            path: path.to_path_buf(),
            file: open_private(path, false)?,
            base,
        })
    }

    fn append(&mut self, samples: &[f32]) -> std::io::Result<()> {
        if samples.is_empty() {
            return Ok(());
        }
        self.file.write_all(&samples_bytes(samples))
    }

    fn drop_front(&mut self, samples: usize) -> std::io::Result<()> {
        if samples == 0 {
            return Ok(());
        }
        let (_, mut held) = read_track(&self.path).unwrap_or_default();
        held.drain(..samples.min(held.len()));
        *self = Self::replace(&self.path, self.base + samples as u64, &held)?;
        Ok(())
    }
}

/// The running meeting's spool.
pub struct Spool {
    dir: PathBuf,
    mic: Track,
    loopback: Track,
    /// Writing failed once; the meeting carries on without a spool.
    broken: bool,
}

fn open_private(path: &Path, truncate: bool) -> std::io::Result<File> {
    let mut options = OpenOptions::new();
    options.create(true).append(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let file = options.open(path)?;
    if truncate {
        file.set_len(0)?;
    }
    Ok(file)
}

fn samples_bytes(samples: &[f32]) -> Vec<u8> {
    samples.iter().flat_map(|s| s.to_le_bytes()).collect()
}

/// A track file's base and samples.
fn read_track(path: &Path) -> Option<(u64, Vec<f32>)> {
    let raw = std::fs::read(path).ok()?;
    let (header, rest) = raw.split_at_checked(HEADER_BYTES)?;
    let base = u64::from_le_bytes(header.try_into().ok()?);
    let samples = rest
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| f32::from_le_bytes(*b))
        .collect();
    Some((base, samples))
}

impl Spool {
    /// Start an empty spool for `meeting_id` in `dir`, replacing any other.
    pub fn create(dir: &Path, meeting_id: &MeetingId) -> std::io::Result<Self> {
        Self::create_at(dir, meeting_id, 0, 0)
    }

    /// Start an empty spool whose first samples are sample `mic_base` and
    /// `loopback_base` of the meeting's tracks, as a resumed meeting's is.
    pub fn create_at(
        dir: &Path,
        meeting_id: &MeetingId,
        mic_base: u64,
        loopback_base: u64,
    ) -> std::io::Result<Self> {
        std::fs::create_dir_all(dir)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
        }
        std::fs::write(dir.join(MEETING_FILE), meeting_id.to_string())?;
        Ok(Self {
            dir: dir.to_path_buf(),
            mic: Track::replace(&dir.join(MIC_FILE), mic_base, &[])?,
            loopback: Track::replace(&dir.join(LOOPBACK_FILE), loopback_base, &[])?,
            broken: false,
        })
    }

    /// Add audio that just arrived.
    pub fn append(&mut self, mic: &[f32], loopback: &[f32]) {
        if self.broken {
            return;
        }
        let result = self
            .mic
            .append(mic)
            .and_then(|()| self.loopback.append(loopback));
        self.fail_on(result);
    }

    /// Replace what is spooled with `mic` and `loopback`, keeping the bases.
    pub fn rewrite(&mut self, mic: &[f32], loopback: &[f32]) {
        if self.broken {
            return;
        }
        let result = Track::replace(&self.mic.path, self.mic.base, mic).and_then(|track| {
            self.mic = track;
            self.loopback = Track::replace(&self.loopback.path, self.loopback.base, loopback)?;
            Ok(())
        });
        self.fail_on(result);
    }

    /// The worker finished a pair of `mic` and `loopback` samples, the
    /// oldest in the spool: drop it.
    pub fn drop_front(&mut self, mic: usize, loopback: usize) {
        if self.broken {
            return;
        }
        let result = self
            .mic
            .drop_front(mic)
            .and_then(|()| self.loopback.drop_front(loopback));
        self.fail_on(result);
    }

    fn fail_on(&mut self, result: std::io::Result<()>) {
        if let Err(e) = result {
            tracing::warn!(
                "Cannot spool meeting audio in {} ({}); a crash would lose up to a chunk",
                self.dir.display(),
                e
            );
            self.broken = true;
        }
    }

    /// The meeting ended normally: nothing to carry over.
    pub fn remove(self) {
        discard(&self.dir);
    }
}

/// The audio spooled for `meeting_id` in `dir`, if the spool is that
/// meeting's.
pub fn read(dir: &Path, meeting_id: &MeetingId) -> Option<Spooled> {
    let owner = std::fs::read_to_string(dir.join(MEETING_FILE)).ok()?;
    if owner.trim() != meeting_id.to_string() {
        return None;
    }
    let (mic_base, mic) = read_track(&dir.join(MIC_FILE)).unwrap_or_default();
    let (loopback_base, loopback) = read_track(&dir.join(LOOPBACK_FILE)).unwrap_or_default();
    let written_at_ms = [MIC_FILE, LOOPBACK_FILE]
        .iter()
        .filter_map(|f| std::fs::metadata(dir.join(f)).ok()?.modified().ok())
        .max()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    Some(Spooled {
        mic,
        loopback,
        mic_base,
        loopback_base,
        written_at_ms,
    })
}

/// Delete the spool.
pub fn discard(dir: &Path) {
    let _ = std::fs::remove_dir_all(dir);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn appended_audio_reads_back_and_a_rewrite_keeps_only_the_rest() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join(SPOOL_DIR);
        let id = MeetingId::new();
        let mut spool = Spool::create(&dir, &id).unwrap();
        spool.append(&[0.1, 0.2], &[0.5]);
        spool.append(&[0.3], &[0.6, 0.7]);
        let read_back = read(&dir, &id).unwrap();
        assert_eq!(read_back.mic, vec![0.1, 0.2, 0.3]);
        assert_eq!(read_back.loopback, vec![0.5, 0.6, 0.7]);
        assert!(read_back.written_at_ms > 0);

        spool.drop_front(2, 1);
        spool.append(&[0.4], &[0.8]);
        let read_back = read(&dir, &id).unwrap();
        assert_eq!(read_back.mic, vec![0.3, 0.4]);
        assert_eq!(read_back.loopback, vec![0.6, 0.7, 0.8]);
        assert_eq!((read_back.mic_base, read_back.loopback_base), (2, 1));

        // A rewrite replaces the samples and keeps the bases.
        spool.rewrite(&[0.9], &[]);
        let read_back = read(&dir, &id).unwrap();
        assert_eq!((read_back.mic, read_back.loopback), (vec![0.9], vec![]));
        assert_eq!((read_back.mic_base, read_back.loopback_base), (2, 1));

        spool.remove();
        assert!(!dir.exists());
    }

    #[test]
    fn a_resumed_meetings_spool_starts_at_its_base() {
        let tmp = tempfile::tempdir().unwrap();
        let id = MeetingId::new();
        let mut spool = Spool::create_at(tmp.path(), &id, 160_000, 80_000).unwrap();
        spool.append(&[0.5], &[]);
        let read_back = read(tmp.path(), &id).unwrap();
        assert_eq!(
            (read_back.mic_base, read_back.loopback_base),
            (160_000, 80_000)
        );
        assert_eq!(read_back.mic, vec![0.5]);
    }

    #[test]
    fn another_meetings_spool_is_not_read() {
        let tmp = tempfile::tempdir().unwrap();
        let mut spool = Spool::create(tmp.path(), &MeetingId::new()).unwrap();
        spool.append(&[0.1], &[]);
        assert!(read(tmp.path(), &MeetingId::new()).is_none());
    }

    #[cfg(unix)]
    #[test]
    fn only_the_user_can_read_it() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join(SPOOL_DIR);
        let mut spool = Spool::create(&dir, &MeetingId::new()).unwrap();
        spool.rewrite(&[0.1], &[0.2]);
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&dir), 0o700);
        assert_eq!(mode(&dir.join(MIC_FILE)), 0o600);
        assert_eq!(mode(&dir.join(LOOPBACK_FILE)), 0o600);
    }
}
