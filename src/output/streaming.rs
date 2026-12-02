//! Streaming output session
//!
//! Helper that drives incremental output for streaming transcription
//! sessions. The default policy is **commit-only typing**: only `Final`
//! segments from a [`StreamingTranscriber`](crate::transcribe::StreamingTranscriber)
//! are typed to the keyboard. Partial events update an in-memory status
//! string for debug/Waybar but never touch the user's cursor.
//!
//! ## Why commit-only
//!
//! Cloud streaming providers vary widely in how they emit partials:
//!
//! - **Stable-token providers** (Gemini Live with VAD-finalized turns,
//!   ElevenLabs Scribe v2) produce partials that almost never get rewritten.
//!   Typing partials directly would feel snappy.
//! - **Revision-style providers** (whisper.cpp `stream` example, OpenAI
//!   Realtime in low-latency mode) routinely *replace* earlier tokens as
//!   more context arrives. Typing partials directly would produce
//!   distracting churn — letters appearing then being backspaced and
//!   replaced mid-word.
//!
//! We default to typing only finalized segments so the user never sees
//! wrong text. Revision-style providers will appear less responsive but
//! will not surprise the user. A future option could enable partial
//! typing for users on stable-token backends.
//!
//! ## Cancel-rewind
//!
//! When the user cancels a streaming session, finalized text already
//! typed must be removed. The session tracks `typed_chars` (counted in
//! Unicode scalar values, not bytes) and emits `typed_chars` BackSpace
//! key events on rewind. This is best-effort: on backends without a
//! reliable BackSpace primitive (clipboard) it is a no-op.
//!
//! ## Post-process hook
//!
//! Each finalized segment is run through the configured post-process
//! command if any, with `VOXTYPE_CONTEXT` set to the
//! finalized-text-so-far (everything committed *before* this segment).
//! This mirrors the eager-mode pattern in
//! [`crate::output::post_process::PostProcessor::process_with_context`].
//! Running per-segment preserves the latency win of streaming; running
//! once at end-of-session would defeat it. Skipping the hook entirely
//! would silently break users who rely on it for spelling/punctuation
//! cleanup.

use crate::error::OutputError;
use crate::output::{deliver_with_fallback, Delivered, OutputOptions, TextOutput};
use crate::text::vocabulary::Vocabulary;
use crate::text::TextProcessor;
#[cfg(not(test))]
use std::process::Stdio;
#[cfg(not(test))]
use tokio::process::Command;

/// A streaming output session: types finalized segments incrementally,
/// tracks typed-character count, and supports cancel-rewind.
///
/// One session corresponds to one streaming utterance (one hotkey
/// press). The session does not own the output chain — the daemon
/// passes it in by reference for each `commit_segment` call so the
/// existing fallback chain and configuration are reused unchanged.
pub struct StreamingSession {
    /// Concatenated finalized segments committed so far.
    finalized_text: String,
    /// Total Unicode scalar values typed to the output. Counts what was
    /// actually sent to `output_with_fallback`, not what the
    /// post-processor returned (since the post-processor is allowed to
    /// reformat). For accurate rewinding we count *typed* output.
    typed_chars: usize,
    /// Most recent partial text (for status only; never typed).
    partial: String,
    history_context: Option<crate::history::recorder::DeliveryContext>,
    history_raw_finalized: String,
    history_raw_partial: String,
    output_error: Option<String>,
    last_delivery: Option<Delivered>,
    /// Inter-key delay (ms) applied to backspace bursts, mirroring the
    /// type path's `type_delay_ms`. Without it, revision backspaces fire
    /// with dotool's default `keydelay` 2ms / `keyhold` 8ms — under one
    /// display frame — so KWin coalesces them and drops events. That
    /// corrupts self-corrections two ways: a dropped backspace leaves a
    /// stray character, and the un-spaced last backspace lets the
    /// following retype's leading character (often a space) coalesce too.
    type_delay_ms: u32,
}

impl StreamingSession {
    /// Create a new empty session. `type_delay_ms` is the configured
    /// inter-key delay; it is applied to backspace bursts so they match
    /// the type path's compositor-safe pacing.
    pub fn new(type_delay_ms: u32) -> Self {
        Self {
            finalized_text: String::new(),
            typed_chars: 0,
            partial: String::new(),
            history_context: None,
            history_raw_finalized: String::new(),
            history_raw_partial: String::new(),
            output_error: None,
            last_delivery: None,
            type_delay_ms,
        }
    }

    pub fn with_history_context(
        mut self,
        context: Option<crate::history::recorder::DeliveryContext>,
    ) -> Self {
        self.history_context = context;
        self
    }

    /// Engine wording before cleanup, including an unfinished or undelivered
    /// tail. Not accumulated when this session is not collecting history.
    pub fn history_raw_text(&self) -> String {
        format!("{}{}", self.history_raw_finalized, self.history_raw_partial)
    }

    pub fn output_error(&self) -> Option<&str> {
        self.output_error.as_deref()
    }

    pub fn last_delivery(&self) -> Option<&Delivered> {
        self.last_delivery.as_ref()
    }

    fn note_delivery(&mut self, result: Result<Delivered, OutputError>) -> Result<(), OutputError> {
        match result {
            Ok(mut delivery) => {
                delivery.fell_back |= self
                    .last_delivery
                    .as_ref()
                    .is_some_and(|last| last.fell_back);
                self.last_delivery = Some(delivery);
                Ok(())
            }
            Err(error) => {
                if self.output_error.is_none() {
                    self.output_error = Some(error.to_string());
                }
                Err(error)
            }
        }
    }

    fn finalize_history_raw(&mut self, text: &str) {
        if self.history_context.is_some() {
            self.history_raw_finalized
                .push_str(&self.history_raw_partial);
            self.history_raw_partial.clear();
            self.history_raw_finalized.push_str(text);
        }
    }

    fn revise_history_raw(&mut self, backspace: usize) {
        let remaining = self
            .history_raw_partial
            .chars()
            .count()
            .saturating_sub(backspace);
        self.history_raw_partial = self.history_raw_partial.chars().take(remaining).collect();
    }

    /// Update the in-memory partial text. Returns the new partial for
    /// callers that want to mirror it into status files / Waybar.
    pub fn observe_partial(&mut self, text: String) -> &str {
        if self.history_context.is_some() {
            self.history_raw_partial = text.clone();
        }
        self.partial = text;
        &self.partial
    }

    /// Type an incremental partial delta at the cursor.
    ///
    /// `parakeet-rs::ParakeetUnified::transcribe_chunk` returns *only the
    /// newly-decoded text from that chunk's inference* — not a running
    /// cumulative transcript. So each `Partial` event carries just the
    /// new tail, and the right operation is to append it directly. No
    /// LCP reconciliation needed because the partials are deltas by
    /// construction; concatenating them in order rebuilds the
    /// transcript.
    ///
    /// `self.partial` accumulates the typed-but-not-yet-finalized tail
    /// of the current segment so `commit_segment` can know what's
    /// already at the cursor. `typed_chars` is bumped by the actual
    /// scalar count for cancel-rewind accounting.
    pub async fn type_partial_delta(
        &mut self,
        chain: &[Box<dyn TextOutput>],
        new_partial: String,
        pre_output_command: Option<&str>,
        post_output_command: Option<&str>,
    ) -> Result<(), OutputError> {
        if new_partial.is_empty() {
            return Ok(());
        }
        if self.history_context.is_some() {
            self.history_raw_partial.push_str(&new_partial);
        }

        let history_context = self.history_context.clone();
        let opts = OutputOptions {
            history_context: history_context.as_ref(),
            pre_output_command,
            post_output_command,
            // Streaming output runs while the hotkey is held — modifiers
            // will be down throughout. The modifier-release guard
            // applies to one-shot (non-streaming) output only.
            wait_for_modifier_release: false,
            modifier_release_timeout: std::time::Duration::from_millis(0),
        };
        let result = deliver_with_fallback(chain, &new_partial, opts).await;
        self.note_delivery(result)?;

        self.typed_chars += new_partial.chars().count();
        self.partial.push_str(&new_partial);
        Ok(())
    }

    /// Clear the partial buffer (e.g., when a Final supersedes it).
    pub fn clear_partial(&mut self) {
        self.partial.clear();
    }

    /// File-output counterpart to `type_partial_delta`: accumulate the
    /// delta into the partial buffer without typing anything. File-mode
    /// sessions have no cursor to type into, but the delta still has to
    /// be held until the next commit — partials are deltas, not a
    /// cumulative transcript (see `type_partial_delta`), so dropping
    /// this would silently lose whatever text was only ever seen as an
    /// unfinalized partial.
    pub fn observe_partial_delta(&mut self, new_partial: &str) {
        if self.history_context.is_some() {
            self.history_raw_partial.push_str(new_partial);
        }
        self.partial.push_str(new_partial);
    }

    /// Current partial buffer.
    pub fn partial(&self) -> &str {
        &self.partial
    }

    /// All finalized text committed so far.
    pub fn finalized_text(&self) -> &str {
        &self.finalized_text
    }

    /// Number of Unicode scalar values typed to the output. Used by the
    /// daemon to populate `State::Streaming.typed_chars`.
    pub fn typed_chars(&self) -> usize {
        self.typed_chars
    }

    /// Drain the existing capture-only backspace backend in private daemon
    /// contract tests. This accessor is absent from product builds.
    #[cfg(test)]
    pub(crate) fn take_test_backspaces() -> Vec<usize> {
        tests::BACKSPACES.with(|calls| std::mem::take(&mut *calls.borrow_mut()))
    }

    /// Type a finalized segment to the output, optionally running it
    /// through the daemon's [`TextProcessor`] (replacements, spoken
    /// punctuation) first — a segment becoming final is the one point in
    /// a streaming session where text stops being provisional, so this is
    /// where the batch pipeline's processing applies (#669). Partials are
    /// never processed: they get revised by backend-supplied backspace
    /// counts that reference the raw text, and transforming them would
    /// desynchronize that accounting.
    ///
    /// An append error leaves state unchanged. If a provisional tail was
    /// deleted before replacement output failed, bookkeeping reflects that
    /// deletion so cancel-rewind cannot erase earlier finalized text.
    ///
    /// The `pre_output_command` and `post_output_command` hooks fire
    /// *once per segment*, just like end-of-utterance batch output. This
    /// is intentional: hooks like compositor submap toggles need to
    /// wrap each typing burst, and streaming segments are short bursts.
    pub async fn commit_segment(
        &mut self,
        chain: &[Box<dyn TextOutput>],
        text: &str,
        text_processing: Option<(&TextProcessor, Option<&Vocabulary>)>,
        pre_output_command: Option<&str>,
        post_output_command: Option<&str>,
    ) -> Result<(), OutputError> {
        self.finalize_history_raw(text);
        // A backend can finalize text that was already typed as a provisional
        // partial without adding a new tail (Soniox does this commonly). Only
        // now, at Final, may the cleanup pipeline rewrite it. If correction is
        // needed, replace the provisional tail; otherwise retain
        // the existing append-only fast path.
        let mut text_processing = text_processing;
        if let Some((tp, vocabulary)) = text_processing {
            if !self.partial.is_empty() {
                let raw = format!("{}{}", self.partial, text);
                let processed = tp.process_with_vocabulary(&raw, vocabulary);
                if processed != raw {
                    let provisional_chars = self.partial.chars().count();
                    let emitted = emit_backspaces(provisional_chars, self.type_delay_ms).await;
                    if emitted == provisional_chars {
                        let history_context = self.history_context.clone();
                        let opts = OutputOptions {
                            history_context: history_context.as_ref(),
                            pre_output_command,
                            post_output_command,
                            wait_for_modifier_release: false,
                            modifier_release_timeout: std::time::Duration::from_millis(0),
                        };
                        // Deletion is already visible even if output fails.
                        // Account for it before attempting the replacement.
                        self.typed_chars = self.typed_chars.saturating_sub(emitted);
                        self.clear_partial();
                        let result = deliver_with_fallback(chain, &processed, opts).await;
                        self.note_delivery(result)?;
                        self.typed_chars =
                            self.typed_chars.saturating_add(processed.chars().count());
                        self.finalized_text.push_str(&processed);
                        return Ok(());
                    }
                    text_processing = None;
                    tracing::warn!(
                        "Streaming cleanup could not replace provisional text; \
                         leaving the finalized segment unchanged"
                    );
                }
            }
        }

        // An empty Final still commits a provisional tail. It types nothing,
        // but the raw partial must move into finalized bookkeeping.
        if text.is_empty() && !self.partial.is_empty() {
            self.finalized_text.push_str(&self.partial);
            self.clear_partial();
            return Ok(());
        }

        let processed;
        let text = match text_processing {
            Some((tp, vocabulary)) => {
                processed = tp.process_with_vocabulary(text, vocabulary);
                processed.as_str()
            }
            None => text,
        };
        if text.is_empty() {
            self.clear_partial();
            return Ok(());
        }

        // Like `transcribe_chunk`, `ParakeetUnified::flush` returns only
        // the newly-emitted tail buffered when the stream closed — it is
        // a delta, not a cumulative transcript. So type it directly,
        // same as a partial.
        //
        // The LLM post_process hook (unlike TextProcessor above) is
        // intentionally bypassed during streaming. Per-segment cleanup
        // would run only against the final tail (not the cumulative
        // transcript visible at the cursor) and produce inconsistent
        // output. Users who rely on post_process should disable
        // streaming for now.
        let history_context = self.history_context.clone();
        let opts = OutputOptions {
            history_context: history_context.as_ref(),
            pre_output_command,
            post_output_command,
            wait_for_modifier_release: false,
            modifier_release_timeout: std::time::Duration::from_millis(0),
        };
        let result = deliver_with_fallback(chain, text, opts).await;
        self.note_delivery(result)?;

        self.typed_chars += text.chars().count();
        // Treat the partial-stream-so-far plus this final tail as the
        // committed text for cancel-rewind context.
        let finalized_tail = format!("{}{}", self.partial, text);
        self.finalized_text.push_str(&finalized_tail);
        self.clear_partial();
        Ok(())
    }

    /// Fold any still-pending `partial` into `finalized_text` without a
    /// trailing Final segment. For file-output sessions, `commit_segment_silent`
    /// only runs when the engine happens to emit a `Final` event — but the
    /// sliding-window engine can legitimately confirm an entire utterance as
    /// a single `Partial` mid-session (e.g. a short phrase transcribed
    /// identically on back-to-back ticks) and then have nothing left for
    /// `final_flush` to send as `Final` at end-of-stream. Without this, that
    /// text sits in `partial` forever and the session ends with an empty
    /// `finalized_text`, silently discarding a correct transcription. Call
    /// this once, at stream end, before reading `finalized_text()`.
    pub fn finalize_pending_partial(&mut self) {
        self.finalize_history_raw("");
        if !self.partial.is_empty() {
            self.finalized_text.push_str(&self.partial);
            self.partial.clear();
        }
    }

    /// File-output counterpart to `commit_segment`: same finalized_text
    /// bookkeeping, but skips `output_with_fallback` entirely — there's
    /// no cursor/focused window to type into when the session's target
    /// is a file.
    pub fn commit_segment_silent(&mut self, text: &str) {
        self.finalize_history_raw(text);
        if text.is_empty() {
            self.clear_partial();
            return;
        }
        let finalized_tail = format!("{}{}", self.partial, text);
        self.finalized_text.push_str(&finalized_tail);
        self.clear_partial();
    }

    /// Backspace `backspace` chars then commit `text`. Used by streaming
    /// backends that revise the previously-typed partial tail when
    /// finalizing (e.g. Soniox punctuation flips).
    ///
    /// The partial buffer is truncated by `backspace` scalars, then
    /// `text` is appended to both cursor and finalized_text. Net effect:
    /// the cursor ends up with the truncated partial + new text, matching
    /// what the daemon's commit_segment would do for a plain Final.
    ///
    /// Like `commit_segment`, the committed `text` runs through the
    /// [`TextProcessor`] when one is given — it is becoming final here —
    /// while `backspace` stays untouched: it counts raw chars of the
    /// previously-typed partial, which was never processed.
    pub async fn replace_and_commit(
        &mut self,
        chain: &[Box<dyn TextOutput>],
        backspace: usize,
        text: &str,
        text_processing: Option<(&TextProcessor, Option<&Vocabulary>)>,
        pre_output_command: Option<&str>,
        post_output_command: Option<&str>,
    ) -> Result<(), OutputError> {
        // Revisions may remove only provisional text, never a prior Final.
        self.revise_history_raw(backspace);
        let n = backspace
            .min(self.partial.chars().count())
            .min(self.typed_chars);
        if n > 0 {
            let emitted = emit_backspaces(n, self.type_delay_ms).await;
            if emitted == 0 {
                // No backspace-capable backend ran. The cursor still
                // shows the old partial — DO NOT touch our bookkeeping,
                // or `typed_chars` will drift from reality and the next
                // cancel-rewind will leave stray characters behind. Accept
                // the visual artifact and let the user see + correct.
                tracing::warn!(
                    "Streaming replace: no backspace-capable backend available; \
                     skipping backspace and accepting cursor artifact"
                );
            } else {
                // Truncate the partial buffer by the count actually emitted
                // (which equals `n` when emit_backspaces returns non-zero,
                // per its all-or-nothing contract).
                let new_partial_len = self.partial.chars().count().saturating_sub(emitted);
                self.partial = self.partial.chars().take(new_partial_len).collect();
                self.typed_chars = self.typed_chars.saturating_sub(emitted);
            }
        }

        self.commit_segment(
            chain,
            text,
            text_processing,
            pre_output_command,
            post_output_command,
        )
        .await
    }

    /// File-output counterpart to `replace_and_commit`: no real cursor to
    /// send backspace keystrokes to, but `backspace` still means the same
    /// thing — trim that many trailing chars off the accumulated
    /// `partial` (a plain string edit, not a keystroke) before folding
    /// the (now-truncated) partial tail plus `text` into `finalized_text`.
    ///
    /// Originally shipped ignoring `backspace` entirely under the
    /// assumption that "no cursor" meant "nothing to revise" — wrong:
    /// `backspace` describes how much of the already-accumulated string
    /// is stale, independent of whether removing it is a keystroke or a
    /// string truncation. Found live: revision mode's file-output
    /// corrections landed as literal concatenations ("Open blue button.
    /// bubbles." instead of "Open blue bubbles.") because the wrong
    /// tail was never actually removed.
    pub fn replace_and_commit_silent(&mut self, backspace: usize, text: &str) {
        self.revise_history_raw(backspace);
        self.finalize_history_raw(text);
        if backspace > 0 {
            let new_partial_len = self.partial.chars().count().saturating_sub(backspace);
            self.partial = self.partial.chars().take(new_partial_len).collect();
        }
        if !text.is_empty() {
            let finalized_tail = format!("{}{}", self.partial, text);
            self.finalized_text.push_str(&finalized_tail);
        }
        self.clear_partial();
    }

    /// Best-effort rewind: emit `typed_chars` BackSpace key events via
    /// wtype, falling back to dotool then ydotool. Returns `Ok(())`
    /// even if no backspace backend is available, since the user has
    /// already cancelled and we should not propagate further errors.
    ///
    /// Resets the session's typed-chars counter to zero on success.
    /// The session can be re-used after rewind, though the daemon
    /// typically discards it.
    pub async fn rewind(&mut self) -> Result<(), OutputError> {
        let count = self.typed_chars;
        if count == 0 {
            return Ok(());
        }

        if emit_backspaces(count, self.type_delay_ms).await > 0 {
            self.typed_chars = 0;
            return Ok(());
        }

        tracing::warn!(
            "Streaming cancel: could not rewind {} typed chars (no backspace-capable backend)",
            count
        );
        // Keep typed_chars set so a subsequent retry could work; report
        // a soft error to the daemon.
        Err(OutputError::AllMethodsFailed)
    }
}

/// Backspace `count` chars using the first available method.
/// Returns the actual number of backspaces emitted. `type_delay_ms`
/// paces the key events so the compositor doesn't coalesce them (see
/// [`StreamingSession::type_delay_ms`]).
// Unit tests exercise bookkeeping with an in-memory output, never the real
// focused application. Treat backspaces as successful in that test surface.
#[cfg(test)]
async fn emit_backspaces(count: usize, _type_delay_ms: u32) -> usize {
    tests::BACKSPACES.with(|counts| counts.borrow_mut().push(count));
    count
}

#[cfg(not(test))]
async fn emit_backspaces(count: usize, type_delay_ms: u32) -> usize {
    if count == 0 {
        return 0;
    }
    if try_wtype_backspaces(count, type_delay_ms).await {
        return count;
    }
    if try_dotool_backspaces(count, type_delay_ms).await {
        return count;
    }
    if try_ydotool_backspaces(count, type_delay_ms).await {
        return count;
    }
    0
}

#[cfg(not(test))]
async fn try_wtype_backspaces(count: usize, type_delay_ms: u32) -> bool {
    // wtype invocation: `wtype -k BackSpace` repeated, sent as a single
    // subprocess. See `build_wtype_backspace_args` for the `-d` pacing.
    let mut cmd = Command::new("wtype");
    cmd.args(build_wtype_backspace_args(count, type_delay_ms));
    cmd.stdout(Stdio::null()).stderr(Stdio::null());
    matches!(cmd.status().await, Ok(s) if s.success())
}

/// Build the wtype argument list for `count` backspaces.
///
/// wtype's `-d` sets the sleep after each key of every following text or
/// `-k` option, so one `-d` before the `-k` list spaces every BackSpace,
/// the last one included, exactly like the type path's `-d`.
fn build_wtype_backspace_args(count: usize, type_delay_ms: u32) -> Vec<String> {
    let mut args = Vec::with_capacity(count * 2 + 2);
    if type_delay_ms > 0 {
        args.push("-d".to_string());
        args.push(type_delay_ms.to_string());
    }
    for _ in 0..count {
        args.push("-k".to_string());
        args.push("BackSpace".to_string());
    }
    args
}

#[cfg(not(test))]
async fn try_dotool_backspaces(count: usize, type_delay_ms: u32) -> bool {
    // Prefer `dotoolc` whenever dotoold is actually accepting input.
    // Spawning raw `dotool` creates a *new* uinput keyboard per call;
    // KDE Plasma can drop events on the typing keyboard while these
    // ephemeral keyboards rapidly appear and disappear. Routing through
    // dotoolc reuses dotoold's persistent keyboard.
    use tokio::io::AsyncWriteExt;
    let (binary, env_pipe) = match crate::output::dotool::DotoolOutput::live_daemon_pipe_path() {
        Some(p) => ("dotoolc", Some(p)),
        None => ("dotool", None),
    };
    let mut cmd = Command::new(binary);
    cmd.stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if let Some(p) = env_pipe {
        cmd.env("DOTOOL_PIPE", p);
    }
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(_) => return false,
    };
    if let Some(mut stdin) = child.stdin.take() {
        let buf = build_dotool_backspace_commands(count, type_delay_ms);
        if stdin.write_all(buf.as_bytes()).await.is_err() {
            return false;
        }
        drop(stdin);
    }
    matches!(child.wait().await, Ok(s) if s.success())
}

/// Build the dotool command stream for `count` backspaces.
///
/// `key` events obey dotool's `keydelay`/`keyhold` (NOT `typedelay`/
/// `typehold`, which only apply to `type`). The defaults (2ms delay, 8ms
/// hold) are below one display frame, so without pacing KWin coalesces the
/// backspaces and drops some — leaving a stray character after a
/// self-correction. Match the type path's `type_delay_ms`.
///
/// Settings sent through `dotoolc` persist in the shared `dotoold`, so a
/// paced burst restores dotool's defaults afterwards; the user's other
/// `key` commands, and a later `type_delay_ms = 0`, keep the stock timing.
fn build_dotool_backspace_commands(count: usize, type_delay_ms: u32) -> String {
    let mut buf = String::with_capacity(count * "key backspace\n".len() + 64);
    if type_delay_ms > 0 {
        buf.push_str(&format!("keydelay {}\n", type_delay_ms));
        buf.push_str(&format!("keyhold {}\n", type_delay_ms));
    }
    for _ in 0..count {
        buf.push_str("key backspace\n");
    }
    if type_delay_ms > 0 {
        buf.push_str(&format!(
            "keydelay {DOTOOL_DEFAULT_KEY_DELAY_MS}\nkeyhold {DOTOOL_DEFAULT_KEY_HOLD_MS}\n"
        ));
    }
    buf
}

/// dotool's documented `keydelay`/`keyhold` defaults (`man dotool`).
const DOTOOL_DEFAULT_KEY_DELAY_MS: u32 = 2;
const DOTOOL_DEFAULT_KEY_HOLD_MS: u32 = 8;

#[cfg(not(test))]
async fn try_ydotool_backspaces(count: usize, type_delay_ms: u32) -> bool {
    // ydotool key 14:1 14:0 sends BackSpace press+release. Linux key
    // codes: BackSpace = 14.
    let mut cmd = Command::new("ydotool");
    cmd.args(build_ydotool_backspace_args(count, type_delay_ms));
    cmd.stdout(Stdio::null()).stderr(Stdio::null());
    matches!(cmd.status().await, Ok(s) if s.success())
}

/// ydotool's own `key` delay between events when `-d` is not given.
const YDOTOOL_DEFAULT_KEY_DELAY_MS: u32 = 12;

/// Build the ydotool argument list for `count` backspaces. A configured
/// delay only ever slows ydotool down: below its 12ms default, `-d` would
/// fire backspaces faster than an unconfigured install does.
fn build_ydotool_backspace_args(count: usize, type_delay_ms: u32) -> Vec<String> {
    let mut args = Vec::with_capacity(count * 2 + 3);
    args.push("key".to_string());
    if type_delay_ms > YDOTOOL_DEFAULT_KEY_DELAY_MS {
        args.push("-d".to_string());
        args.push(type_delay_ms.to_string());
    }
    for _ in 0..count {
        args.push("14:1".to_string());
        args.push("14:0".to_string());
    }
    args
}

#[cfg(test)]
mod tests {
    use super::*;
    use async_trait::async_trait;
    use std::sync::Mutex;

    thread_local! {
        pub(super) static BACKSPACES: std::cell::RefCell<Vec<usize>> = const { std::cell::RefCell::new(Vec::new()) };
    }

    /// In-memory output that records every typed string. Used to
    /// verify session bookkeeping without spawning subprocesses.
    struct RecordingOutput {
        log: Mutex<Vec<String>>,
    }

    impl RecordingOutput {
        fn new() -> Self {
            Self {
                log: Mutex::new(Vec::new()),
            }
        }

        fn typed(&self) -> Vec<String> {
            self.log.lock().unwrap().clone()
        }
    }

    #[async_trait]
    impl TextOutput for RecordingOutput {
        async fn output(&self, text: &str) -> Result<(), OutputError> {
            self.log.lock().unwrap().push(text.to_string());
            Ok(())
        }
        async fn is_available(&self) -> bool {
            true
        }
        fn name(&self) -> &'static str {
            "recording-test"
        }
    }

    fn chain_with(out: std::sync::Arc<RecordingOutput>) -> Vec<Box<dyn TextOutput>> {
        struct Wrap(std::sync::Arc<RecordingOutput>);
        #[async_trait]
        impl TextOutput for Wrap {
            async fn output(&self, text: &str) -> Result<(), OutputError> {
                self.0.output(text).await
            }
            async fn is_available(&self) -> bool {
                self.0.is_available().await
            }
            fn name(&self) -> &'static str {
                self.0.name()
            }
        }
        vec![Box::new(Wrap(out))]
    }

    #[tokio::test]
    async fn commits_segment_and_tracks_typed_chars() {
        let rec = std::sync::Arc::new(RecordingOutput::new());
        let chain = chain_with(rec.clone());
        let mut session = StreamingSession::new(0);

        session
            .commit_segment(&chain, "hello", None, None, None)
            .await
            .unwrap();
        assert_eq!(rec.typed(), vec!["hello".to_string()]);
        assert_eq!(session.typed_chars(), 5);
        assert_eq!(session.finalized_text(), "hello");

        session
            .commit_segment(&chain, " world", None, None, None)
            .await
            .unwrap();
        assert_eq!(session.typed_chars(), 11);
        assert_eq!(session.finalized_text(), "hello world");
    }

    #[tokio::test]
    async fn default_cleanup_preserves_final_delta_separators() {
        let tp = TextProcessor::new(&crate::config::TextConfig::default());
        let rec = std::sync::Arc::new(RecordingOutput::new());
        let chain = chain_with(rec.clone());
        let mut session = StreamingSession::new(0);
        for delta in ["hello", " world"] {
            session
                .commit_segment(&chain, delta, Some((&tp, None)), None, None)
                .await
                .unwrap();
        }
        assert_eq!(rec.typed().concat(), "hello world");
        assert_eq!(session.finalized_text(), "hello world");
        assert_eq!(session.typed_chars(), 11);
    }

    #[tokio::test]
    async fn default_cleanup_preserves_separators_around_removed_fillers() {
        let tp = TextProcessor::new(&crate::config::TextConfig::default());
        for deltas in [
            vec!["hello", " um world"],
            vec!["hello um ", "world"],
            vec!["hello", "", " um ", " world"],
            vec!["hello  ", "world"],
        ] {
            let rec = std::sync::Arc::new(RecordingOutput::new());
            let chain = chain_with(rec.clone());
            let mut session = StreamingSession::new(0);
            for delta in &deltas {
                session
                    .commit_segment(&chain, delta, Some((&tp, None)), None, None)
                    .await
                    .unwrap();
            }
            let expected = if deltas[0] == "hello  " {
                "hello  world"
            } else {
                "hello world"
            };
            assert_eq!(session.finalized_text(), expected, "{deltas:?}");
            assert_eq!(rec.typed().concat(), expected);
            assert_eq!(session.typed_chars(), expected.chars().count());
        }
    }

    #[tokio::test]
    async fn default_cleanup_revisions_preserve_prior_final_and_split_vocabulary() {
        let vocabulary = Vocabulary::load(&crate::config::VocabularyConfig {
            terms: vec!["Voxtype".into()],
            terms_file: None,
        })
        .unwrap();
        let tp = TextProcessor::new(&crate::config::TextConfig::default());
        for (partial, backspace, tail, expected, deletions) in [
            (" wor", 0, "ld", "hello world", vec![]),
            (" wrong", 999, " world", "hello world", vec![6]),
            (" Vox ty", 2, "tipe", "hello Voxtype", vec![2, 5]),
            (" um", 0, "", "hello", vec![3]),
            (" world", 0, "", "hello world", vec![]),
        ] {
            BACKSPACES.with(|counts| counts.borrow_mut().clear());
            let rec = std::sync::Arc::new(RecordingOutput::new());
            let chain = chain_with(rec.clone());
            let mut session = StreamingSession::new(0);
            session
                .commit_segment(&chain, "hello", Some((&tp, None)), None, None)
                .await
                .unwrap();
            session
                .type_partial_delta(&chain, partial.into(), None, None)
                .await
                .unwrap();
            session
                .replace_and_commit(
                    &chain,
                    backspace,
                    tail,
                    Some((&tp, Some(&vocabulary))),
                    None,
                    None,
                )
                .await
                .unwrap();
            assert_eq!(session.finalized_text(), expected, "{partial:?}, {tail:?}");
            assert_eq!(session.typed_chars(), expected.chars().count());
            assert!(session.finalized_text().starts_with("hello"));
            assert_eq!(session.partial(), "");
            BACKSPACES.with(|counts| assert_eq!(*counts.borrow(), deletions));
        }
    }

    /// #669: a segment becoming final is where streaming text stops being
    /// provisional, so the daemon's replacements and spoken punctuation
    /// apply there — what reaches the cursor is the processed text, and
    /// typed_chars/finalized_text account for what was actually typed.
    #[tokio::test]
    async fn final_segments_apply_text_processing() {
        let config = crate::config::TextConfig {
            spoken_punctuation: true,
            replacements: [("vox type".to_string(), "voxtype".to_string())]
                .into_iter()
                .collect(),
            ..Default::default()
        };
        let tp = TextProcessor::new(&config);

        let rec = std::sync::Arc::new(RecordingOutput::new());
        let chain = chain_with(rec.clone());
        let mut session = StreamingSession::new(0);
        session
            .commit_segment(
                &chain,
                "I use vox type period",
                Some((&tp, None)),
                None,
                None,
            )
            .await
            .unwrap();
        assert_eq!(rec.typed(), vec!["I use voxtype.".to_string()]);
        assert_eq!(session.finalized_text(), "I use voxtype.");
        assert_eq!(session.typed_chars(), "I use voxtype.".chars().count());

        // Replace commits are finals too: the correction text is processed,
        // while the backspace count still refers to the raw partial tail.
        let mut session = StreamingSession::new(0);
        session
            .type_partial_delta(&chain, "raw tail".into(), None, None)
            .await
            .unwrap();
        session
            .replace_and_commit(&chain, 4, "vox type comma", Some((&tp, None)), None, None)
            .await
            .unwrap();
        assert_eq!(rec.typed().last().unwrap(), "raw voxtype,");
    }

    #[tokio::test]
    async fn profile_vocabulary_only_changes_final_streaming_text() {
        let vocabulary =
            crate::text::vocabulary::Vocabulary::load(&crate::config::VocabularyConfig {
                terms: vec!["Voxtype".into()],
                terms_file: None,
            })
            .unwrap();
        let config = crate::config::TextConfig {
            replacements: [("Voxtype".to_string(), "VOXTYPE".to_string())]
                .into_iter()
                .collect(),
            ..Default::default()
        };
        let tp = TextProcessor::new(&config);
        let rec = std::sync::Arc::new(RecordingOutput::new());
        let chain = chain_with(rec.clone());
        let mut session = StreamingSession::new(0);

        session
            .type_partial_delta(&chain, "draft ".into(), None, None)
            .await
            .unwrap();
        assert_eq!(rec.typed(), vec!["draft "]);

        // A separate final segment is corrected. The provisional call above
        // deliberately had no processor/vocabulary input and stayed raw.
        let mut session = StreamingSession::new(0);
        session
            .commit_segment(
                &chain,
                "Vox tipe",
                Some((&tp, Some(&vocabulary))),
                None,
                None,
            )
            .await
            .unwrap();
        assert_eq!(rec.typed(), vec!["draft ", "VOXTYPE"]);
        assert_eq!(session.finalized_text(), "VOXTYPE");
    }

    #[tokio::test]
    async fn finalized_partial_runs_lard_without_a_vocabulary() {
        let tp = TextProcessor::new_for_language(
            &crate::config::TextConfig {
                lard_disfluency: true,
                lard_model_path: Some(
                    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                        .join("assets/models/lard-disfluency-v1.vxdf"),
                ),
                filter_filler_words: false,
                ..Default::default()
            },
            Some("en"),
        );
        let rec = std::sync::Arc::new(RecordingOutput::new());
        let chain = chain_with(rec.clone());
        let mut session = StreamingSession::new(0);
        session
            .type_partial_delta(
                &chain,
                "I need a flight no I need a hotel".into(),
                None,
                None,
            )
            .await
            .unwrap();
        session
            .commit_segment(&chain, "", Some((&tp, None)), None, None)
            .await
            .unwrap();
        assert_eq!(session.finalized_text(), "I need a hotel");
        assert_eq!(rec.typed().last().unwrap(), "I need a hotel");
        assert_eq!(session.typed_chars(), "I need a hotel".chars().count());
    }

    #[tokio::test]
    async fn replacement_final_corrects_vocabulary_across_provisional_boundary() {
        let vocabulary = Vocabulary::load(&crate::config::VocabularyConfig {
            terms: vec!["Voxtype".into()],
            terms_file: None,
        })
        .unwrap();
        let tp = TextProcessor::new(&crate::config::TextConfig::default());
        let rec = std::sync::Arc::new(RecordingOutput::new());
        let chain = chain_with(rec.clone());
        let mut session = StreamingSession::new(0);
        session
            .commit_segment(&chain, "previous. ", None, None, None)
            .await
            .unwrap();
        session
            .type_partial_delta(&chain, "Vox typo".into(), None, None)
            .await
            .unwrap();
        session
            .replace_and_commit(
                &chain,
                4,
                "tipe",
                Some((&tp, Some(&vocabulary))),
                None,
                None,
            )
            .await
            .unwrap();
        assert_eq!(session.finalized_text(), "previous. Voxtype");
        assert_eq!(rec.typed().last().unwrap(), "Voxtype");
        assert_eq!(session.typed_chars(), "previous. Voxtype".chars().count());
    }

    #[tokio::test]
    async fn failed_retyping_accounts_for_deleted_provisional_text() {
        let vocabulary = Vocabulary::load(&crate::config::VocabularyConfig {
            terms: vec!["Voxtype".into()],
            terms_file: None,
        })
        .unwrap();
        let tp = TextProcessor::new(&crate::config::TextConfig::default());
        let rec = std::sync::Arc::new(RecordingOutput::new());
        let chain = chain_with(rec);
        let mut session = StreamingSession::new(0);
        session
            .commit_segment(&chain, "previous. ", None, None, None)
            .await
            .unwrap();
        session
            .type_partial_delta(&chain, "Vox tipe".into(), None, None)
            .await
            .unwrap();
        assert!(session
            .commit_segment(&[], "", Some((&tp, Some(&vocabulary))), None, None)
            .await
            .is_err());
        assert_eq!(session.typed_chars(), "previous. ".chars().count());
        assert_eq!(session.finalized_text(), "previous. ");
        assert_eq!(session.partial(), "");
    }

    #[tokio::test]
    async fn typed_chars_counts_unicode_scalars_not_bytes() {
        // Three CJK chars = 3 scalars but 9 UTF-8 bytes. Cancel rewind
        // must use scalars to send one BackSpace per visible char.
        let rec = std::sync::Arc::new(RecordingOutput::new());
        let chain = chain_with(rec.clone());
        let mut session = StreamingSession::new(0);
        session
            .commit_segment(&chain, "你好世", None, None, None)
            .await
            .unwrap();
        assert_eq!(session.typed_chars(), 3);
    }

    #[tokio::test]
    async fn empty_segment_is_noop() {
        let rec = std::sync::Arc::new(RecordingOutput::new());
        let chain = chain_with(rec.clone());
        let mut session = StreamingSession::new(0);
        session
            .commit_segment(&chain, "", None, None, None)
            .await
            .unwrap();
        assert!(rec.typed().is_empty());
        assert_eq!(session.typed_chars(), 0);
    }

    #[tokio::test]
    async fn partial_buffer_is_replaced_not_appended() {
        let mut session = StreamingSession::new(0);
        session.observe_partial("hel".into());
        assert_eq!(session.partial(), "hel");
        session.observe_partial("hell".into());
        assert_eq!(session.partial(), "hell");
        session.observe_partial("hello".into());
        assert_eq!(session.partial(), "hello");
        // Partial is *never* added to finalized text on its own.
        assert_eq!(session.finalized_text(), "");
        assert_eq!(session.typed_chars(), 0);
    }

    #[tokio::test]
    async fn finalize_clears_partial() {
        let rec = std::sync::Arc::new(RecordingOutput::new());
        let chain = chain_with(rec.clone());
        let mut session = StreamingSession::new(0);
        session.observe_partial("hel".into());
        session
            .commit_segment(&chain, "hello", None, None, None)
            .await
            .unwrap();
        assert_eq!(session.partial(), "");
    }

    #[test]
    fn finalize_pending_partial_folds_leftover_partial() {
        // Reproduces the empty-transcript bug: the sliding-window engine
        // can confirm an entire short utterance as a single Partial
        // mid-session (see `on_tick`'s growing-mode branch) and then have
        // nothing left for `final_flush` to send as a terminal Final. A
        // file-output session that only ever calls `commit_segment_silent`
        // on a Final event would strand that text in `partial` forever and
        // write an empty file despite a correct transcription.
        let mut session = StreamingSession::new(0);
        session.observe_partial_delta("turn on Sophie's room.");
        assert_eq!(session.finalized_text(), "");

        session.finalize_pending_partial();

        assert_eq!(session.finalized_text(), "turn on Sophie's room.");
        assert_eq!(session.partial(), "");
    }

    #[test]
    fn finalize_pending_partial_is_noop_when_already_final() {
        let mut session = StreamingSession::new(0);
        session.commit_segment_silent("hello");
        session.finalize_pending_partial();
        assert_eq!(session.finalized_text(), "hello");
    }

    #[tokio::test]
    async fn empty_final_commits_provisional_text_without_reprocessing_it() {
        let rec = std::sync::Arc::new(RecordingOutput::new());
        let chain = chain_with(rec.clone());
        let mut session = StreamingSession::new(0);
        session
            .type_partial_delta(&chain, "already typed".into(), None, None)
            .await
            .unwrap();

        session
            .commit_segment(&chain, "", None, None, None)
            .await
            .unwrap();

        assert_eq!(rec.typed(), vec!["already typed"]);
        assert_eq!(session.finalized_text(), "already typed");
        assert_eq!(session.partial(), "");
    }

    #[test]
    fn replace_and_commit_silent_trims_the_wrong_tail_before_appending() {
        // Reproduces a real bug found live: revision mode's file-output
        // corrections landed as literal concatenations instead of actual
        // corrections, because replace_and_commit_silent ignored its
        // `backspace` argument entirely. "Open blue button." (partial)
        // then a Replace{backspace: 8, text: " bubbles."} correcting
        // "button." (7 chars) + its leading space (1) must produce
        // "Open blue bubbles.", not "Open blue button. bubbles.".
        let mut session = StreamingSession::new(0);
        session.observe_partial_delta("Open blue button.");
        session.replace_and_commit_silent(8, " bubbles.");
        assert_eq!(session.finalized_text(), "Open blue bubbles.");
    }

    #[test]
    fn replace_and_commit_silent_zero_backspace_is_a_plain_append() {
        let mut session = StreamingSession::new(0);
        session.observe_partial_delta("hello");
        session.replace_and_commit_silent(0, " world");
        assert_eq!(session.finalized_text(), "hello world");
    }

    #[test]
    fn replace_and_commit_silent_backspace_capped_at_partial_length() {
        // A backspace count larger than what's actually pending in
        // `partial` should not panic or reach into already-finalized
        // text — same invariant `replace_and_commit` (the live-typing
        // counterpart) relies on: corrections only ever touch the
        // still-open partial tail, never truly-finalized content.
        let mut session = StreamingSession::new(0);
        session.commit_segment_silent("hello");
        session.observe_partial_delta(" wor");
        session.replace_and_commit_silent(999, "world");
        assert_eq!(session.finalized_text(), "helloworld");
    }

    #[tokio::test]
    async fn rewind_with_zero_chars_is_ok() {
        let mut session = StreamingSession::new(0);
        // Should succeed without spawning anything.
        session.rewind().await.unwrap();
        assert_eq!(session.typed_chars(), 0);
    }

    #[test]
    fn dotool_backspaces_set_keydelay_and_keyhold_not_typedelay() {
        // `key backspace` is paced by keydelay/keyhold; typedelay only
        // affects `type`. Setting the wrong knob would leave backspaces
        // at dotool's 2ms/8ms defaults and let KWin coalesce them.
        let cmds = build_dotool_backspace_commands(3, 17);
        assert_eq!(
            cmds,
            "keydelay 17\nkeyhold 17\nkey backspace\nkey backspace\nkey backspace\nkeydelay 2\nkeyhold 8\n"
        );
        assert!(!cmds.contains("typedelay"));
        assert!(!cmds.contains("typehold"));
    }

    #[test]
    fn dotool_backspaces_omit_pacing_when_delay_is_zero() {
        // type_delay_ms == 0 means the user opted out of delays (e.g. a
        // compositor without the coalescing bug); don't force any.
        let cmds = build_dotool_backspace_commands(2, 0);
        assert_eq!(cmds, "key backspace\nkey backspace\n");
    }

    #[test]
    fn wtype_backspaces_set_delay_once_before_keys() {
        let args = build_wtype_backspace_args(2, 17);
        assert_eq!(args, vec!["-d", "17", "-k", "BackSpace", "-k", "BackSpace"]);
    }

    #[test]
    fn wtype_backspaces_omit_delay_when_zero() {
        let args = build_wtype_backspace_args(2, 0);
        assert_eq!(args, vec!["-k", "BackSpace", "-k", "BackSpace"]);
    }

    #[test]
    fn ydotool_backspaces_never_pace_faster_than_ydotool_default() {
        // ydotool already spaces key events 12ms apart; a smaller
        // configured delay must not speed backspaces up.
        for delay in [0, 5, 12] {
            assert_eq!(
                build_ydotool_backspace_args(1, delay),
                vec!["key", "14:1", "14:0"]
            );
        }
        assert_eq!(
            build_ydotool_backspace_args(1, 19),
            vec!["key", "-d", "19", "14:1", "14:0"]
        );
    }
}
