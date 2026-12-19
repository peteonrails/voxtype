//! Meeting audio not transcribed yet, kept where a restarted daemon finds it.
//!
//! The daemon buffers up to a chunk of each track before transcribing it.
//! A crash loses that buffer, up to `chunk_duration_secs` of the meeting.
//! So the buffers are mirrored to `$XDG_RUNTIME_DIR/voxtype/meeting-spool/`
//! as raw little-endian f32 (`mic.f32`, `loopback.f32`), readable by the
//! user only: new audio is appended as it arrives, and each file is
//! rewritten to what is left once a chunk has been transcribed and
//! checkpointed. A meeting carried on after a crash transcribes it first.
//! The runtime directory is a tmpfs, so this never reaches the disk and
//! does not survive a reboot; stopping the meeting deletes it.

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

pub fn default_dir() -> PathBuf {
    crate::config::Config::runtime_dir().join(SPOOL_DIR)
}

/// The spooled audio of a meeting, as a restarted daemon reads it.
#[derive(Debug, Clone, PartialEq)]
pub struct Spooled {
    pub mic: Vec<f32>,
    pub loopback: Vec<f32>,
    /// Unix milliseconds of the last write: about when the daemon died
    pub written_at_ms: u64,
}

/// The running meeting's spool.
pub struct Spool {
    dir: PathBuf,
    mic: File,
    loopback: File,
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

fn bytes(samples: &[f32]) -> Vec<u8> {
    samples.iter().flat_map(|s| s.to_le_bytes()).collect()
}

impl Spool {
    /// Start an empty spool for `meeting_id` in `dir`, replacing any other.
    pub fn create(dir: &Path, meeting_id: &MeetingId) -> std::io::Result<Self> {
        std::fs::create_dir_all(dir)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
        }
        let mic = open_private(&dir.join(MIC_FILE), true)?;
        let loopback = open_private(&dir.join(LOOPBACK_FILE), true)?;
        std::fs::write(dir.join(MEETING_FILE), meeting_id.to_string())?;
        Ok(Self {
            dir: dir.to_path_buf(),
            mic,
            loopback,
            broken: false,
        })
    }

    /// Add audio that just arrived.
    pub fn append(&mut self, mic: &[f32], loopback: &[f32]) {
        if self.broken || (mic.is_empty() && loopback.is_empty()) {
            return;
        }
        let result = self
            .mic
            .write_all(&bytes(mic))
            .and_then(|()| self.loopback.write_all(&bytes(loopback)));
        self.fail_on(result);
    }

    /// Replace the spool with what is still waiting, once a chunk has been
    /// transcribed and checkpointed. Each file is staged and renamed in, so
    /// a crash mid-way leaves the old or the new contents, never neither.
    pub fn rewrite(&mut self, mic: &[f32], loopback: &[f32]) {
        if self.broken {
            return;
        }
        let result = (|| {
            for (name, samples) in [(MIC_FILE, mic), (LOOPBACK_FILE, loopback)] {
                let staged = self.dir.join(format!(".{name}.tmp"));
                let mut file = open_private(&staged, true)?;
                file.write_all(&bytes(samples))?;
                std::fs::rename(&staged, self.dir.join(name))?;
            }
            self.mic = open_private(&self.dir.join(MIC_FILE), false)?;
            self.loopback = open_private(&self.dir.join(LOOPBACK_FILE), false)?;
            Ok(())
        })();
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
    let samples = |name: &str| -> Option<Vec<f32>> {
        let raw = std::fs::read(dir.join(name)).ok()?;
        Some(
            raw.as_chunks::<4>()
                .0
                .iter()
                .map(|b| f32::from_le_bytes(*b))
                .collect(),
        )
    };
    let written_at_ms = [MIC_FILE, LOOPBACK_FILE]
        .iter()
        .filter_map(|f| std::fs::metadata(dir.join(f)).ok()?.modified().ok())
        .max()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    Some(Spooled {
        mic: samples(MIC_FILE).unwrap_or_default(),
        loopback: samples(LOOPBACK_FILE).unwrap_or_default(),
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

        spool.rewrite(&[0.3], &[0.7]);
        spool.append(&[0.4], &[0.8]);
        let read_back = read(&dir, &id).unwrap();
        assert_eq!(read_back.mic, vec![0.3, 0.4]);
        assert_eq!(read_back.loopback, vec![0.7, 0.8]);

        spool.remove();
        assert!(!dir.exists());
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
