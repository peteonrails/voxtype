//! Clipboard-based text output
//!
//! Uses wl-copy to copy text to the Wayland clipboard.
//! This is the most reliable fallback as it works on all Wayland compositors.
//!
//! Under an X11 session this method is unavailable; the chain falls through
//! to `XclipOutput` (xclip/xsel) instead.
//!
//! Requires: wl-clipboard package installed

use super::session::{detect, DisplaySession};
use super::TextOutput;
use crate::error::OutputError;
use std::ffi::OsStr;
use std::process::Stdio;
use std::sync::OnceLock;
use tokio::io::AsyncWriteExt;
use tokio::process::Command;

/// MIME type passed to wl-copy for transcribed text. Without it wl-copy
/// guesses the type from the content, which costs ~10 ms per copy and
/// misfiles some text: a transcript starting with "From " is offered only as
/// `application/mbox`, so text fields refuse to paste it (#738). With a text
/// type, wl-copy also offers the `text/plain`, `UTF8_STRING`, `STRING` and
/// `TEXT` aliases that XWayland and older clients ask for.
pub(crate) const WL_COPY_TEXT_MIME: &str = "text/plain;charset=utf-8";

/// Cached result of probing `wl-copy --help` for `--sensitive` support.
static WL_COPY_SUPPORTS_SENSITIVE: OnceLock<bool> = OnceLock::new();

/// Whether `wl-copy --help` output advertises the `--sensitive` flag
/// (added in wl-clipboard 2.3 to hint clipboard history managers not to
/// persist transient entries, #749).
fn help_supports_sensitive(help_text: &str) -> bool {
    help_text
        .split_whitespace()
        .any(|token| token.trim_end_matches(',') == "--sensitive")
}

/// Probe a `wl-copy` binary via `--help` to see if it supports `--sensitive`.
fn probe_wl_copy_sensitive(program: impl AsRef<OsStr>) -> bool {
    std::process::Command::new(program)
        .arg("--help")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .map(|output| {
            let stdout = String::from_utf8_lossy(&output.stdout);
            let stderr = String::from_utf8_lossy(&output.stderr);
            help_supports_sensitive(&stdout) || help_supports_sensitive(&stderr)
        })
        .unwrap_or(false)
}

/// Whether `wl-copy` on `PATH` supports `--sensitive`, cached for the process.
pub(crate) fn wl_copy_supports_sensitive() -> bool {
    *WL_COPY_SUPPORTS_SENSITIVE.get_or_init(|| {
        let supported = probe_wl_copy_sensitive("wl-copy");
        if supported {
            tracing::debug!("wl-copy supports --sensitive flag");
        } else {
            tracing::debug!("wl-copy does not support --sensitive flag");
        }
        supported
    })
}

/// Arguments passed to `wl-copy` when copying a transcription.
pub(crate) fn wl_copy_text_args(sensitive: bool) -> Vec<&'static str> {
    let mut args = vec!["--type", WL_COPY_TEXT_MIME];
    if sensitive {
        args.push("--sensitive");
    }
    args
}

/// Copy transcription text to the Wayland clipboard via `wl-copy`, passing
/// `--sensitive` when supported so clipboard history managers skip it (#749).
pub(crate) async fn copy_text_wl_copy(text: &str) -> Result<(), OutputError> {
    let args = wl_copy_text_args(wl_copy_supports_sensitive());

    // Spawn wl-copy with stdin pipe
    let mut child = Command::new("wl-copy")
        .args(&args)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                OutputError::WlCopyNotFound
            } else {
                OutputError::InjectionFailed(e.to_string())
            }
        })?;

    // Write text to stdin
    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all(text.as_bytes())
            .await
            .map_err(|e| OutputError::InjectionFailed(e.to_string()))?;

        // Close stdin to signal EOF
        drop(stdin);
    }

    // Wait for completion
    let status = child
        .wait()
        .await
        .map_err(|e| OutputError::InjectionFailed(e.to_string()))?;

    if !status.success() {
        return Err(OutputError::InjectionFailed(
            "wl-copy exited with error".to_string(),
        ));
    }

    Ok(())
}

/// Clipboard-based text output
pub struct ClipboardOutput {
    /// Text to append after transcription
    append_text: Option<String>,
}

impl ClipboardOutput {
    /// Create a new clipboard output
    pub fn new(append_text: Option<String>) -> Self {
        Self { append_text }
    }
}

#[async_trait::async_trait]
impl TextOutput for ClipboardOutput {
    async fn output(&self, text: &str) -> Result<(), OutputError> {
        if text.is_empty() {
            return Ok(());
        }

        // Prepare text with optional append
        let text = if let Some(ref append) = self.append_text {
            std::borrow::Cow::Owned(format!("{}{}", text, append))
        } else {
            std::borrow::Cow::Borrowed(text)
        };

        copy_text_wl_copy(&text).await?;

        tracing::info!("Text copied to clipboard ({} chars)", text.len());
        Ok(())
    }

    async fn is_available(&self) -> bool {
        // wl-copy is a no-op without a Wayland compositor (the issue from
        // GitHub #346). Under X11, defer to xclip/xsel via XclipOutput.
        if detect() != DisplaySession::Wayland {
            tracing::debug!("clipboard (wl-copy) skipped: not a Wayland session");
            return false;
        }

        super::on_path("wl-copy")
    }

    fn name(&self) -> &'static str {
        "clipboard (wl-copy)"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_new() {
        let output = ClipboardOutput::new(None);
        assert!(output.append_text.is_none());

        let output = ClipboardOutput::new(Some(" ".to_string()));
        assert_eq!(output.append_text, Some(" ".to_string()));
    }

    #[test]
    fn test_help_supports_sensitive() {
        let modern = "\
Options:
\t-t, --type mime/type\tOverride the inferred MIME type for the content.
\t    --sensitive\t\tHint that the content is sensitive.
\t-h, --help\t\tDisplay this message.
";
        assert!(help_supports_sensitive(modern));
        assert!(help_supports_sensitive("-s, --sensitive, hint"));

        let legacy = "\
Options:
\t-t, --type mime/type\tOverride the inferred MIME type for the content.
\t-h, --help\t\tDisplay this message.
";
        assert!(!help_supports_sensitive(legacy));
        assert!(!help_supports_sensitive(""));
        assert!(!help_supports_sensitive("    --sensitive-mode  other flag"));
    }

    #[test]
    fn test_wl_copy_text_args() {
        assert_eq!(
            wl_copy_text_args(true),
            vec!["--type", WL_COPY_TEXT_MIME, "--sensitive"]
        );
        assert_eq!(wl_copy_text_args(false), vec!["--type", WL_COPY_TEXT_MIME]);
    }

    #[test]
    fn test_probe_wl_copy_sensitive_with_fake_binaries() {
        let dir = tempfile::tempdir().unwrap();
        let sh = which::which("sh").unwrap();
        let sh = sh.display();

        let modern = dir.path().join("wl-copy-modern");
        crate::test_support::write_script(
            &modern,
            &format!(
                "#!{sh}\nprintf '\\t    --sensitive\\t\\tHint that the content is sensitive.\\n'\n"
            ),
        );
        assert!(probe_wl_copy_sensitive(&modern));

        let legacy = dir.path().join("wl-copy-legacy");
        crate::test_support::write_script(
            &legacy,
            &format!("#!{sh}\nprintf '\\t-t, --type mime/type\\n'\n"),
        );
        assert!(!probe_wl_copy_sensitive(&legacy));

        assert!(!probe_wl_copy_sensitive(dir.path().join("missing-wl-copy")));
    }

    fn install_fake_wl_copy(root: &std::path::Path, advertise_sensitive: bool) {
        let bin = root.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        for name in ["sh", "cat", "printf"] {
            if let Ok(path) = which::which(name) {
                let _ = std::os::unix::fs::symlink(path, bin.join(name));
            }
        }
        let sh = which::which("sh").unwrap();
        let sh = sh.display();
        let help_line = if advertise_sensitive {
            r"\t    --sensitive\t\tHint that the content is sensitive.\n"
        } else {
            r"\t-t, --type mime/type\n"
        };
        crate::test_support::write_script(
            &bin.join("wl-copy"),
            &format!(
                "#!{sh}\n\
                 if [ \"$1\" = --help ]; then\n\
                   echo help >> \"$HOME/helps\"\n\
                   printf '{help_line}'\n\
                   exit 0\n\
                 fi\n\
                 echo \"$*\" >> \"$HOME/args\"\n\
                 cat > \"$HOME/last\"\n"
            ),
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn clipboard_output_passes_sensitive_and_caches_probe() {
        const TEST: &str =
            "output::clipboard::tests::clipboard_output_passes_sensitive_and_caches_probe";
        let scratch = tempfile::tempdir().unwrap();
        if !crate::test_support::own_process(TEST, |child| {
            install_fake_wl_copy(scratch.path(), true);
            child
                .env("HOME", scratch.path())
                .env("PATH", scratch.path().join("bin"));
        }) {
            return;
        }
        let home = std::path::PathBuf::from(std::env::var_os("HOME").unwrap());
        let output = ClipboardOutput::new(None);
        output.output("first").await.unwrap();
        output.output("second").await.unwrap();

        let helps = std::fs::read_to_string(home.join("helps")).unwrap();
        assert_eq!(helps.lines().count(), 1, "probe should be cached");
        let args = std::fs::read_to_string(home.join("args")).unwrap();
        assert_eq!(
            args.lines().collect::<Vec<_>>(),
            vec![
                "--type text/plain;charset=utf-8 --sensitive",
                "--type text/plain;charset=utf-8 --sensitive",
            ]
        );
        assert_eq!(
            std::fs::read_to_string(home.join("last")).unwrap(),
            "second"
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn clipboard_output_omits_sensitive_when_unsupported() {
        const TEST: &str =
            "output::clipboard::tests::clipboard_output_omits_sensitive_when_unsupported";
        let scratch = tempfile::tempdir().unwrap();
        if !crate::test_support::own_process(TEST, |child| {
            install_fake_wl_copy(scratch.path(), false);
            child
                .env("HOME", scratch.path())
                .env("PATH", scratch.path().join("bin"));
        }) {
            return;
        }
        let home = std::path::PathBuf::from(std::env::var_os("HOME").unwrap());
        let output = ClipboardOutput::new(None);
        output.output("hello").await.unwrap();

        let args = std::fs::read_to_string(home.join("args")).unwrap();
        assert_eq!(
            args.lines().collect::<Vec<_>>(),
            vec!["--type text/plain;charset=utf-8"]
        );
        assert_eq!(std::fs::read_to_string(home.join("last")).unwrap(), "hello");
    }
}
