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
//! will not surprise the user. Backends that opt into partial typing emit
//! append-only `Partial` deltas, and may revise the still-provisional tail
//! with `RevisePartial` (see [`StreamingSession::revise_partial`]).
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
//! The LLM post-process command does not run on typed segments: it needs
//! a completed transcript, and running it per segment would rewrite text
//! already at the cursor. With `[output] streaming_commit = "on_stop"`, the
//! daemon gives the session no output chain: the session holds the whole
//! raw transcript through the `_silent` methods, and the daemon delivers it
//! once through the batch result path, post-processing included.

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
    /// Total Unicode scalar values typed at the cursor. Counts what was
    /// actually sent to `output_with_fallback`, not what the
    /// post-processor returned (since the post-processor is allowed to
    /// reformat), and leaves out text a clipboard driver took instead. For
    /// accurate rewinding we count *typed* output.
    typed_chars: usize,
    /// The partial not yet finalized: typed as it arrives in a typing
    /// session, only held in one that types nothing.
    partial: String,
    /// The first chars of `partial`, through the last part that went to the
    /// clipboard instead of the cursor. The cursor may not show them, so no
    /// BackSpace may reach them.
    partial_off_cursor_chars: usize,
    history_context: Option<crate::history::recorder::DeliveryContext>,
    history_raw_finalized: String,
    history_raw_partial: String,
    output_error: Option<String>,
    last_delivery: Option<Delivered>,
    /// Text committed silently after earlier text was typed: what a backend
    /// sent once a stop disowned the typing surface. It is always the end
    /// of `finalized_text` and `partial`, so delivering it appends to what
    /// is on screen. Empty in sessions that never type (file output).
    held: String,
    /// How many bytes at the end of `partial` are also in `held`.
    held_partial_len: usize,
    /// Set when a silent revision removed characters that were typed.
    /// Nothing deletes text on screen after a stop, so the held text is not
    /// typed then: it would follow the stale characters.
    held_revises_typed: bool,
    /// Whether partials go through [`type_processed_delta`](Self::type_processed_delta).
    processes_partials: bool,
    /// Raw engine text so far, for sessions that process partials.
    processed_source: String,
    /// Processed text currently at the cursor, for sessions that process partials.
    processed_typed: String,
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
            partial_off_cursor_chars: 0,
            history_context: None,
            history_raw_finalized: String::new(),
            history_raw_partial: String::new(),
            output_error: None,
            last_delivery: None,
            held: String::new(),
            held_partial_len: 0,
            held_revises_typed: false,
            processes_partials: false,
            processed_source: String::new(),
            processed_typed: String::new(),
            type_delay_ms,
        }
    }

    /// A session for an engine whose partials are never revised
    /// ([`StreamingTranscriber::partials_are_final`](crate::transcribe::StreamingTranscriber::partials_are_final)).
    /// Its partials and final tail go through [`type_processed_delta`](Self::type_processed_delta),
    /// so `[text]` processing applies to everything typed (#581).
    pub fn processing_partials(type_delay_ms: u32) -> Self {
        Self {
            processes_partials: true,
            ..Self::new(type_delay_ms)
        }
    }

    /// Whether this session's partials and final tail should go through
    /// [`type_processed_delta`](Self::type_processed_delta).
    pub fn processes_partials(&self) -> bool {
        self.processes_partials
    }

    /// Whether this session has raw source accumulated for partial processing.
    pub fn has_processed_source(&self) -> bool {
        self.processes_partials && !self.processed_source.is_empty()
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

    /// Record a delivery and say whether its text is at the cursor.
    fn note_delivery(
        &mut self,
        result: Result<Delivered, OutputError>,
    ) -> Result<bool, OutputError> {
        match result {
            Ok(mut delivery) => {
                delivery.fell_back |= self
                    .last_delivery
                    .as_ref()
                    .is_some_and(|last| last.fell_back);
                let at_cursor = delivery.at_cursor();
                self.last_delivery = Some(delivery);
                Ok(at_cursor)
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
        debug_assert!(self.held.is_empty(), "typed output after text was held");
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
        if self.note_delivery(result)? {
            self.typed_chars += new_partial.chars().count();
        } else {
            self.partial_off_cursor_chars =
                self.partial.chars().count() + new_partial.chars().count();
        }
        self.partial.push_str(&new_partial);
        Ok(())
    }

    /// Append a delta to the session's transcript, run `[text]` processing
    /// over the transcript, and bring the cursor up to date with the result.
    ///
    /// For engines whose partials are final, such as Parakeet's unified
    /// streaming model. Each delta can't be processed on its own: a spoken
    /// phrase can arrive split across chunks ("question" then " mark"), and
    /// the processor trims and tidies punctuation as if its input were a
    /// whole utterance. So the session keeps the raw transcript, processes
    /// the part that [`TextProcessor::stable_prefix_len`] says can't change
    /// any more (all of it at `end_of_stream`), and types the difference
    /// from what is already at the cursor. What's typed by the end equals
    /// processing the whole transcript at once, as batch mode does.
    ///
    /// The hold-back keeps typed text append-only in practice. When later
    /// text does change what processing makes of earlier text, the changed
    /// tail is backspaced and retyped.
    #[allow(clippy::too_many_arguments)]
    pub async fn type_processed_delta(
        &mut self,
        chain: &[Box<dyn TextOutput>],
        delta: &str,
        text_processing: (&TextProcessor, Option<&Vocabulary>),
        end_of_stream: bool,
        pre_output_command: Option<&str>,
        post_output_command: Option<&str>,
    ) -> Result<(), OutputError> {
        self.type_processed_delta_with_options(
            chain,
            delta,
            text_processing,
            end_of_stream,
            pre_output_command,
            post_output_command,
            false,
            std::time::Duration::from_millis(0),
        )
        .await
    }

    /// Like [`Self::type_processed_delta`], with explicit modifier-release
    /// options for flushing held-back text after a stop disowned the chain.
    #[allow(clippy::too_many_arguments)]
    pub async fn type_processed_delta_with_options(
        &mut self,
        chain: &[Box<dyn TextOutput>],
        delta: &str,
        text_processing: (&TextProcessor, Option<&Vocabulary>),
        end_of_stream: bool,
        pre_output_command: Option<&str>,
        post_output_command: Option<&str>,
        wait_for_modifier_release: bool,
        modifier_release_timeout: std::time::Duration,
    ) -> Result<(), OutputError> {
        let (text_processor, vocabulary) = text_processing;
        if self.history_context.is_some() && !delta.is_empty() {
            self.history_raw_finalized.push_str(delta);
        }
        self.processed_source.push_str(delta);
        let ready = if end_of_stream {
            self.processed_source.len()
        } else {
            text_processor.stable_prefix_len(&self.processed_source)
        };
        let wanted =
            text_processor.process_with_vocabulary(&self.processed_source[..ready], vocabulary);
        let (backspace, mut append) = cursor_edit(&self.processed_typed, &wanted);

        if backspace > 0 {
            if emit_backspaces(backspace, self.type_delay_ms).await == backspace {
                let keep = self.processed_typed.chars().count() - backspace;
                self.processed_typed = self.processed_typed.chars().take(keep).collect();
                self.typed_chars = self.typed_chars.saturating_sub(backspace);
            } else {
                // The cursor still shows the old text. Keep it, and type
                // only what goes beyond it, rather than lose the rest.
                tracing::warn!(
                    "Streaming text processing: no backspace-capable backend; \
                     keeping {} stale chars at the cursor",
                    backspace
                );
                append = wanted
                    .chars()
                    .skip(self.processed_typed.chars().count())
                    .collect();
            }
        }

        if !append.is_empty() {
            let history_context = self.history_context.clone();
            let opts = OutputOptions {
                history_context: history_context.as_ref(),
                pre_output_command,
                post_output_command,
                wait_for_modifier_release,
                modifier_release_timeout,
            };
            let result = deliver_with_fallback(chain, &append, opts).await;
            if self.note_delivery(result)? {
                self.typed_chars += append.chars().count();
            }
            self.processed_typed.push_str(&append);
        }
        self.finalized_text.clone_from(&self.processed_typed);
        if end_of_stream {
            self.held.clear();
            self.held_partial_len = 0;
        }
        Ok(())
    }

    /// Revise the provisional tail without finalizing it: backspace
    /// `backspace` scalars of the current partial, then type `text`.
    ///
    /// The backspace count is capped at the partial, so a revision can never
    /// erase finalized text. Unlike a final replacement, a failed revision is
    /// an error: the backend's next revision is relative to the text it
    /// believes is at the cursor, so continuing would edit the wrong
    /// characters. If the BackSpaces ran but typing failed, bookkeeping
    /// reflects the deletion.
    pub async fn revise_partial(
        &mut self,
        chain: &[Box<dyn TextOutput>],
        backspace: usize,
        text: &str,
        pre_output_command: Option<&str>,
        post_output_command: Option<&str>,
    ) -> Result<(), OutputError> {
        debug_assert!(self.held.is_empty(), "typed output after text was held");
        let count = backspace.min(self.partial.chars().count());
        if count > 0 {
            let emitted = emit_backspaces_for_chain(chain, count, self.type_delay_ms).await?;
            if emitted == 0 {
                return Err(OutputError::AllMethodsFailed);
            }
            self.revise_history_raw(emitted);
            self.truncate_partial(emitted);
            self.typed_chars = self.typed_chars.saturating_sub(emitted);
        }

        if text.is_empty() {
            return Ok(());
        }
        if self.history_context.is_some() {
            self.history_raw_partial.push_str(text);
        }
        let history_context = self.history_context.clone();
        let opts = OutputOptions {
            history_context: history_context.as_ref(),
            pre_output_command,
            post_output_command,
            wait_for_modifier_release: false,
            modifier_release_timeout: std::time::Duration::from_millis(0),
        };
        let result = deliver_with_fallback(chain, text, opts).await;
        if !self.note_delivery(result)? {
            return Err(provisional_text_not_at_cursor());
        }

        self.typed_chars += text.chars().count();
        self.partial.push_str(text);
        Ok(())
    }

    /// Counterpart to `revise_partial` for a session that types nothing
    /// (file output, or after a stop took the typing surface away): the same
    /// edit applied to the accumulated partial string, then `text` is held
    /// like any partial delta. A revision that reaches into text typed
    /// before the stop marks the held end as not typeable, as a silent
    /// replacement does.
    pub fn revise_partial_silent(&mut self, backspace: usize, text: &str) {
        let count = backspace.min(self.partial.chars().count());
        self.revise_history_raw(count);
        self.trim_partial_silent(count);
        self.observe_partial_delta(text);
    }

    fn truncate_partial(&mut self, chars: usize) {
        let retained = self.partial.chars().count().saturating_sub(chars);
        self.partial = self.partial.chars().take(retained).collect();
        self.partial_off_cursor_chars = self.partial_off_cursor_chars.min(retained);
    }

    /// Clear the partial buffer (e.g., when a Final supersedes it).
    pub fn clear_partial(&mut self) {
        self.partial.clear();
        self.partial_off_cursor_chars = 0;
    }

    /// Counterpart to `type_partial_delta` for a session that types nothing
    /// (file output, or after a stop took the typing surface away):
    /// accumulate the delta into the partial buffer without typing anything.
    /// Such a session has no cursor to type into, but the delta still has to
    /// be held until the next commit: partials are deltas, not a cumulative
    /// transcript (see `type_partial_delta`), so dropping this would silently
    /// lose whatever text was only ever seen as an unfinalized partial.
    pub fn observe_partial_delta(&mut self, new_partial: &str) {
        if self.history_context.is_some() {
            self.history_raw_partial.push_str(new_partial);
        }
        if self.processes_partials {
            self.processed_source.push_str(new_partial);
        }
        self.partial.push_str(new_partial);
        if self.typed_chars > 0 {
            self.held.push_str(new_partial);
            self.held_partial_len += new_partial.len();
        }
    }

    /// Whether the cursor ends with the whole partial buffer. A partial a
    /// clipboard driver took stays in the transcript but is not at the
    /// cursor.
    pub fn partial_at_cursor(&self) -> bool {
        self.partial_off_cursor_chars == 0
    }

    /// Current partial buffer.
    pub fn partial(&self) -> &str {
        &self.partial
    }

    /// Everything heard so far: the finalized text and the open partial,
    /// without the word-boundary space the first delta carries. What the
    /// streaming preview file shows.
    pub fn live_text(&self) -> String {
        format!("{}{}", self.finalized_text, self.partial)
            .trim_start()
            .to_string()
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
        debug_assert!(self.held.is_empty(), "typed output after text was held");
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
                    if self.partial_at_cursor()
                        && emit_backspaces_for_chain(chain, provisional_chars, self.type_delay_ms)
                            .await?
                            == provisional_chars
                    {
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
                        self.typed_chars = self.typed_chars.saturating_sub(provisional_chars);
                        self.clear_partial();
                        let result = deliver_with_fallback(chain, &processed, opts).await;
                        if self.note_delivery(result)? {
                            self.typed_chars =
                                self.typed_chars.saturating_add(processed.chars().count());
                        }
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
        // output. Users who rely on post_process should set
        // `[output] streaming_commit = "on_stop"` or disable streaming.
        let history_context = self.history_context.clone();
        let opts = OutputOptions {
            history_context: history_context.as_ref(),
            pre_output_command,
            post_output_command,
            wait_for_modifier_release: false,
            modifier_release_timeout: std::time::Duration::from_millis(0),
        };
        let result = deliver_with_fallback(chain, text, opts).await;
        if self.note_delivery(result)? {
            self.typed_chars += text.chars().count();
        }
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
            self.clear_partial();
            self.held_partial_len = 0;
        }
    }

    /// Counterpart to `commit_segment` for a session that types nothing
    /// (file output, or after a stop took the typing surface away): same
    /// finalized_text bookkeeping, but skips `output_with_fallback` entirely,
    /// since there is no cursor or focused window to type into. An empty
    /// `text` still commits the held partial: Soniox sends an empty Final
    /// when the tokens it finalizes are the partial it already sent.
    pub fn commit_segment_silent(&mut self, text: &str) {
        self.finalize_history_raw(text);
        if self.processes_partials {
            self.processed_source.push_str(text);
        }
        self.finalized_text.push_str(&self.partial);
        self.finalized_text.push_str(text);
        self.held_partial_len = 0;
        self.hold(text);
        self.clear_partial();
    }

    /// Hold `text`, just committed silently, for [`Self::deliver_held`]
    /// when earlier text was typed.
    fn hold(&mut self, text: &str) {
        if self.typed_chars > 0 {
            self.held.push_str(text);
        }
    }

    /// Text committed silently after earlier text was typed, which is
    /// what a backend sent once a stop disowned the typing surface.
    #[cfg(test)]
    pub(crate) fn held_text(&self) -> &str {
        &self.held
    }

    /// Type the held text after what is on screen, processed like a final,
    /// and count it as typed. Call once, at stream end, after
    /// [`Self::finalize_pending_partial`]. The text is typed after the
    /// stop, so the modifier keys of a stop binding are waited out the way
    /// batch output waits them out. When a revision after the stop reached
    /// into typed text, nothing is typed: deleting text after a stop could
    /// delete it in another window, and typing after the stale characters
    /// would garble the line.
    pub async fn deliver_held(
        &mut self,
        chain: &[Box<dyn TextOutput>],
        text_processing: Option<(&TextProcessor, Option<&Vocabulary>)>,
        pre_output_command: Option<&str>,
        post_output_command: Option<&str>,
        wait_for_modifier_release: bool,
        modifier_release_timeout: std::time::Duration,
    ) -> Result<(), OutputError> {
        let held = std::mem::take(&mut self.held);
        self.held_partial_len = 0;
        if std::mem::take(&mut self.held_revises_typed) {
            // The transcript holds the revision; the screen does not. Say so,
            // so history does not record the end as delivered.
            let reason = "the backend revised text already typed after the stop; \
                          the text that followed was not typed";
            tracing::info!("Streaming: {reason}");
            if self.output_error.is_none() {
                self.output_error = Some(reason.to_string());
            }
            return Ok(());
        }
        let processed = match text_processing {
            Some((tp, vocabulary)) => tp.process_with_vocabulary(&held, vocabulary),
            None => held.clone(),
        };
        debug_assert!(
            self.finalized_text.ends_with(held.as_str()),
            "held text is the end of the transcript"
        );
        let start = self.finalized_text.len().saturating_sub(held.len());
        self.finalized_text.truncate(start);
        self.finalized_text.push_str(&processed);
        if processed.trim().is_empty() {
            return Ok(());
        }
        let history_context = self.history_context.clone();
        let opts = OutputOptions {
            history_context: history_context.as_ref(),
            pre_output_command,
            post_output_command,
            wait_for_modifier_release,
            modifier_release_timeout,
        };
        let result = deliver_with_fallback(chain, &processed, opts).await;
        self.note_delivery(result)?;
        self.typed_chars += processed.chars().count();
        Ok(())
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
        let at_cursor_chars = self.partial.chars().count() - self.partial_off_cursor_chars;
        let n = backspace
            .min(self.partial.chars().count())
            .min(self.typed_chars);
        if self.partial_off_cursor_chars > 0 && backspace > at_cursor_chars {
            // The corrected tail reaches text the cursor may not show:
            // correct the transcript and only append at the cursor.
            self.truncate_partial(backspace);
        } else if n > 0 {
            let emitted = emit_backspaces_for_chain(chain, n, self.type_delay_ms).await?;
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

    /// Counterpart to `replace_and_commit` for a session that types nothing
    /// (file output, or after a stop took the typing surface away): no real
    /// cursor to send backspace keystrokes to, but `backspace` still means
    /// the same thing; trim that many trailing chars off the accumulated
    /// `partial` (a plain string edit, not a keystroke) before folding the
    /// (now-truncated) partial tail plus `text` into `finalized_text`.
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
        self.trim_partial_silent(backspace);
        // Like `commit_segment_silent`, an empty `text` still commits what
        // is left of the partial.
        self.finalized_text.push_str(&self.partial);
        self.finalized_text.push_str(text);
        self.held_partial_len = 0;
        self.hold(text);
        self.clear_partial();
    }

    /// Remove `backspace` scalars from the end of the partial as a string
    /// edit, for a session that types nothing at the moment. A revision
    /// removes the newest characters first: the held ones, then typed ones,
    /// which stay on screen, so the held end is no longer typeable.
    fn trim_partial_silent(&mut self, backspace: usize) {
        if backspace == 0 {
            return;
        }
        let before = self.partial.len();
        self.truncate_partial(backspace);
        let removed = before - self.partial.len();
        let from_held = removed.min(self.held_partial_len);
        self.held.truncate(self.held.len() - from_held);
        self.held_partial_len -= from_held;
        if self.typed_chars > 0 && removed > from_held {
            self.held_revises_typed = true;
        }
    }

    /// Best-effort rewind: emit `typed_chars` BackSpace key events via
    /// wtype, falling back to dotool then ydotool. Returns `Ok(())`
    /// even if no backspace backend is available, since the user has
    /// already cancelled and we should not propagate further errors.
    ///
    /// Resets the session's typed-chars counter to zero on success.
    /// The session can be re-used after rewind, though the daemon
    /// typically discards it.
    pub async fn rewind(&mut self, chain: &[Box<dyn TextOutput>]) -> Result<(), OutputError> {
        let count = self.typed_chars;
        if count == 0 {
            return Ok(());
        }

        if emit_backspaces_for_chain(chain, count, self.type_delay_ms).await? > 0 {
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

/// A revised tail that landed on the clipboard is not at the cursor, so the
/// backend's next revision would edit the wrong characters. It is refused like
/// any other failed delivery.
fn provisional_text_not_at_cursor() -> OutputError {
    OutputError::InjectionFailed(
        "provisional text went to the clipboard instead of the cursor".to_string(),
    )
}

/// How to turn `typed` into `wanted` at the cursor: the number of chars to
/// backspace off the end of `typed`, then the text to type. Counts are
/// Unicode scalars, like `typed_chars`.
fn cursor_edit(typed: &str, wanted: &str) -> (usize, String) {
    let common = typed
        .chars()
        .zip(wanted.chars())
        .take_while(|(a, b)| a == b)
        .count();
    let backspace = typed.chars().count() - common;
    (backspace, wanted.chars().skip(common).collect())
}

/// Backspace `count` chars using the first available method.
/// Returns the actual number of backspaces emitted. `type_delay_ms`
/// paces the key events so the compositor doesn't coalesce them (see
/// [`StreamingSession::type_delay_ms`]).
async fn emit_backspaces_for_chain(
    chain: &[Box<dyn TextOutput>],
    count: usize,
    type_delay_ms: u32,
) -> Result<usize, OutputError> {
    for output in chain {
        if let Some(result) = output.backspace(count).await {
            return result;
        }
    }
    Ok(emit_backspaces(count, type_delay_ms).await)
}
// Unit tests exercise bookkeeping with an in-memory output, never the real
// focused application. Treat backspaces as successful in that test surface,
// unless a test asks for them to fail.
#[cfg(test)]
async fn emit_backspaces(count: usize, _type_delay_ms: u32) -> usize {
    if tests::FAIL_BACKSPACES.with(std::cell::Cell::get) {
        return 0;
    }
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

    #[test]
    fn live_text_is_the_finalized_text_and_the_open_partial() {
        let mut session = StreamingSession::new(0);
        assert_eq!(session.live_text(), "");
        session.observe_partial_delta(" Open blue");
        assert_eq!(session.live_text(), "Open blue");
        session.observe_partial_delta(" button.");
        assert_eq!(session.live_text(), "Open blue button.");
        session.commit_segment_silent("");
        session.observe_partial_delta(" Then");
        assert_eq!(session.live_text(), "Open blue button. Then");
    }
    use async_trait::async_trait;
    use std::sync::Mutex;

    thread_local! {
        pub(super) static BACKSPACES: std::cell::RefCell<Vec<usize>> = const { std::cell::RefCell::new(Vec::new()) };
        pub(super) static FAIL_BACKSPACES: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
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

    /// After a stop takes the output away, the session holds what was never
    /// typed: a final's tail after a typed partial, partials it only
    /// observed, minus what a revision removed. `deliver_held` types exactly
    /// that after the typed text, and a session that never typed holds
    /// nothing.
    #[tokio::test]
    async fn held_text_is_what_was_never_typed() {
        let rec = std::sync::Arc::new(RecordingOutput::new());
        let chain = chain_with(rec.clone());
        let mut session = StreamingSession::new(0);
        session
            .commit_segment(&chain, "Hello.", None, None, None)
            .await
            .unwrap();
        session
            .type_partial_delta(&chain, " How ar".into(), None, None)
            .await
            .unwrap();
        // The output is gone from here on.
        session.commit_segment_silent("e you?");
        session.observe_partial_delta(" Fine thanks");
        session.replace_and_commit_silent(7, ", ok.");
        session.observe_partial_delta(" Bye");
        session.finalize_pending_partial();
        assert_eq!(session.held_text(), "e you? Fine, ok. Bye");
        assert_eq!(
            session.finalized_text(),
            "Hello. How are you? Fine, ok. Bye"
        );

        session
            .deliver_held(&chain, None, None, None, false, std::time::Duration::ZERO)
            .await
            .unwrap();
        assert_eq!(rec.typed().concat(), "Hello. How are you? Fine, ok. Bye");
        assert_eq!(
            session.typed_chars(),
            session.finalized_text().chars().count()
        );
        assert_eq!(session.held_text(), "");

        let mut silent_only = StreamingSession::new(0);
        silent_only.commit_segment_silent("file output");
        assert_eq!(silent_only.held_text(), "");
    }

    /// A revision after the stop that reaches into typed text: nothing after
    /// a stop deletes text on screen, so the replacement is not typed after
    /// the stale characters. Soniox's default `type_partials` finalizes
    /// " hello wor" as "Hello world." this way. A revision of held text
    /// alone still types.
    #[tokio::test]
    async fn a_held_revision_of_typed_text_types_nothing() {
        let rec = std::sync::Arc::new(RecordingOutput::new());
        let chain = chain_with(rec.clone());
        let mut session = StreamingSession::new(0);
        session
            .type_partial_delta(&chain, " hello wor".into(), None, None)
            .await
            .unwrap();
        let _ = StreamingSession::take_test_backspaces();
        // The output is gone from here on.
        session.replace_and_commit_silent(9, "Hello world.");
        session.finalize_pending_partial();

        session
            .deliver_held(&chain, None, None, None, false, std::time::Duration::ZERO)
            .await
            .unwrap();
        assert!(StreamingSession::take_test_backspaces().is_empty());
        assert_eq!(rec.typed(), vec![" hello wor"]);
        assert!(
            session.output_error().is_some(),
            "history must not record the untyped end as delivered"
        );

        let rec = std::sync::Arc::new(RecordingOutput::new());
        let chain = chain_with(rec.clone());
        let mut session = StreamingSession::new(0);
        session
            .commit_segment(&chain, "Hello.", None, None, None)
            .await
            .unwrap();
        session.observe_partial_delta(" wor");
        session.replace_and_commit_silent(3, "world.");
        session
            .deliver_held(&chain, None, None, None, false, std::time::Duration::ZERO)
            .await
            .unwrap();
        assert_eq!(rec.typed().concat(), "Hello. world.");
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

    /// Copies text the way wl-copy does: nothing lands at the cursor.
    struct ClipboardOutput;

    #[async_trait]
    impl TextOutput for ClipboardOutput {
        async fn output(&self, _text: &str) -> Result<(), OutputError> {
            Ok(())
        }
        async fn is_available(&self) -> bool {
            true
        }
        fn name(&self) -> &'static str {
            "clipboard (wl-copy)"
        }
    }

    #[tokio::test]
    async fn text_that_fell_back_to_the_clipboard_is_never_backspaced() {
        BACKSPACES.with(|counts| counts.borrow_mut().clear());
        let chain: Vec<Box<dyn TextOutput>> = vec![Box::new(ClipboardOutput)];
        let mut session = StreamingSession::new(0);

        session
            .commit_segment(&chain, "done ", None, None, None)
            .await
            .unwrap();
        session
            .type_partial_delta(&chain, "hello".into(), None, None)
            .await
            .unwrap();
        assert!(session
            .revise_partial(&chain, 0, " world", None, None)
            .await
            .is_err());
        session.rewind(&chain).await.unwrap();

        assert_eq!(
            (session.typed_chars(), session.partial_at_cursor()),
            (0, false)
        );
        BACKSPACES.with(|counts| assert!(counts.borrow().is_empty()));
    }

    /// Parakeet and Whisper partials are deltas. One a clipboard driver took
    /// instead of the cursor is still part of the transcript, in order, but
    /// cleanup and a final correction leave it alone: no BackSpace can reach
    /// it.
    #[tokio::test]
    async fn a_partial_that_fell_back_to_the_clipboard_stays_in_the_transcript() {
        BACKSPACES.with(|counts| counts.borrow_mut().clear());
        let rec = std::sync::Arc::new(RecordingOutput::new());
        let typing = chain_with(rec.clone());
        let clipboard: Vec<Box<dyn TextOutput>> = vec![Box::new(ClipboardOutput)];
        let tp = TextProcessor::new(&crate::config::TextConfig {
            replacements: [("teh".to_string(), "the".to_string())].into(),
            ..Default::default()
        });
        let mut session = StreamingSession::new(0);

        session
            .type_partial_delta(&typing, "fix ".into(), None, None)
            .await
            .unwrap();
        session
            .type_partial_delta(&clipboard, "teh ".into(), None, None)
            .await
            .unwrap();
        session
            .type_partial_delta(&typing, "bug".into(), None, None)
            .await
            .unwrap();
        session
            .commit_segment(&typing, " now", Some((&tp, None)), None, None)
            .await
            .unwrap();
        session
            .type_partial_delta(&clipboard, "then ship".into(), None, None)
            .await
            .unwrap();
        session
            .replace_and_commit(&typing, 4, "test", None, None, None)
            .await
            .unwrap();

        assert_eq!(session.finalized_text(), "fix teh bug nowthen test");
        assert_eq!(rec.typed(), vec!["fix ", "bug", " now", "test"]);
        assert_eq!(session.typed_chars(), 15);
        BACKSPACES.with(|counts| assert!(counts.borrow().is_empty()));
    }

    /// Soniox corrects the tail of its partials in the final. A correction
    /// of text typed at the cursor after an earlier partial went to the
    /// clipboard still BackSpaces that text, and only that text.
    #[tokio::test]
    async fn a_correction_after_a_clipboard_fallback_still_backspaces_typed_text() {
        BACKSPACES.with(|counts| counts.borrow_mut().clear());
        let rec = std::sync::Arc::new(RecordingOutput::new());
        let typing = chain_with(rec.clone());
        let clipboard: Vec<Box<dyn TextOutput>> = vec![Box::new(ClipboardOutput)];
        let mut session = StreamingSession::new(0);

        session
            .type_partial_delta(&clipboard, "pick ".into(), None, None)
            .await
            .unwrap();
        session
            .type_partial_delta(&typing, "blue".into(), None, None)
            .await
            .unwrap();
        session
            .replace_and_commit(&typing, 4, "red", None, None, None)
            .await
            .unwrap();

        assert_eq!(session.finalized_text(), "pick red");
        assert_eq!(rec.typed(), vec!["blue", "red"]);
        assert_eq!(session.typed_chars(), 3);
        BACKSPACES.with(|counts| assert_eq!(*counts.borrow(), vec![4]));
    }

    #[test]
    fn a_buffered_partial_folds_into_the_final() {
        let mut session = StreamingSession::new(0);
        session.observe_partial_delta("first");
        session.commit_segment_silent(" second");
        session.finalize_pending_partial();
        assert_eq!(session.finalized_text(), "first second");

        let mut session = StreamingSession::new(0);
        session.observe_partial_delta("first");
        session.observe_partial_delta(" second");
        session.finalize_pending_partial();
        assert_eq!(session.finalized_text(), "first second");
    }

    /// A partial revision after a stop took the typing surface away edits
    /// the held text. ElevenLabs refines its last phrase this way while the
    /// stop's commit drains, and the refined phrase is typed once at the end.
    #[tokio::test]
    async fn a_silent_partial_revision_edits_the_held_text() {
        let rec = std::sync::Arc::new(RecordingOutput::new());
        let chain = chain_with(rec.clone());
        let mut session = StreamingSession::new(0);
        session
            .commit_segment(&chain, "Hello.", None, None, None)
            .await
            .unwrap();
        // The output is gone from here on.
        session.observe_partial_delta(" wurld");
        session.revise_partial_silent(4, "orld");
        assert_eq!(session.partial(), " world");
        session.commit_segment_silent(".");
        session.finalize_pending_partial();
        assert_eq!(session.held_text(), " world.");
        session
            .deliver_held(&chain, None, None, None, false, std::time::Duration::ZERO)
            .await
            .unwrap();
        assert_eq!(rec.typed().concat(), "Hello. world.");
        assert!(session.output_error().is_none());
    }

    /// A silent revision that reaches into text typed before the stop is not
    /// typed after it: no BackSpace runs after a stop, and appending would
    /// garble the line. History is told the end was not delivered.
    #[tokio::test]
    async fn a_silent_revision_of_typed_text_types_nothing_more() {
        BACKSPACES.with(|counts| counts.borrow_mut().clear());
        let rec = std::sync::Arc::new(RecordingOutput::new());
        let chain = chain_with(rec.clone());
        let mut session = StreamingSession::new(0);
        session
            .type_partial_delta(&chain, "please open".into(), None, None)
            .await
            .unwrap();
        session.revise_partial_silent(3, "pen the");
        session.commit_segment_silent(" browser");
        session.finalize_pending_partial();
        session
            .deliver_held(&chain, None, None, None, false, std::time::Duration::ZERO)
            .await
            .unwrap();
        assert_eq!(rec.typed(), vec!["please open"]);
        assert!(session.output_error().is_some());
        BACKSPACES.with(|counts| assert!(counts.borrow().is_empty()));
    }

    /// Soniox sends an empty Final when the finalized tokens equal the
    /// partial it already sent. The empty Final confirms that partial; it
    /// must not drop it, as the typing path's `commit_segment` already knows.
    #[test]
    fn empty_silent_final_commits_the_held_partial() {
        let mut session = StreamingSession::new(0);
        session.commit_segment_silent("Hello.");
        session.observe_partial_delta(" How are you?");
        session.commit_segment_silent("");
        assert_eq!(session.finalized_text(), "Hello. How are you?");
        assert_eq!(session.partial(), "");
    }

    /// A revision with no new text still confirms the trimmed partial.
    #[test]
    fn empty_silent_replace_commits_the_trimmed_partial() {
        let mut session = StreamingSession::new(0);
        session.observe_partial_delta("Hello world,");
        session.replace_and_commit_silent(1, "");
        assert_eq!(session.finalized_text(), "Hello world");
        assert_eq!(session.partial(), "");
    }

    /// After a stop, a partial confirmed by an empty Final is held text
    /// like any other, and is typed.
    #[tokio::test]
    async fn a_held_partial_confirmed_by_an_empty_final_is_typed() {
        let rec = std::sync::Arc::new(RecordingOutput::new());
        let chain = chain_with(rec.clone());
        let mut session = StreamingSession::new(0);
        session
            .type_partial_delta(&chain, "How ar".into(), None, None)
            .await
            .unwrap();
        // The output is gone from here on.
        session.observe_partial_delta("e you?");
        session.commit_segment_silent("");
        assert_eq!(session.held_text(), "e you?");
        session
            .deliver_held(&chain, None, None, None, false, std::time::Duration::ZERO)
            .await
            .unwrap();
        assert_eq!(rec.typed().concat(), "How are you?");
    }

    #[tokio::test]
    async fn rewind_with_zero_chars_is_ok() {
        let mut session = StreamingSession::new(0);
        // Should succeed without spawning anything.
        session.rewind(&[]).await.unwrap();
        assert_eq!(session.typed_chars(), 0);
    }

    #[tokio::test]
    async fn partial_revision_changes_only_the_provisional_tail() {
        let rec = std::sync::Arc::new(RecordingOutput::new());
        let chain = chain_with(rec.clone());
        let mut session = StreamingSession::new(0);
        session
            .commit_segment(&chain, "done ", None, None, None)
            .await
            .unwrap();
        session
            .type_partial_delta(&chain, "hello wurld".into(), None, None)
            .await
            .unwrap();

        session
            .revise_partial(&chain, 4, "orld", None, None)
            .await
            .unwrap();

        assert_eq!(StreamingSession::take_test_backspaces(), vec![4]);
        assert_eq!(session.partial(), "hello world");
        assert_eq!(session.finalized_text(), "done ");
        assert_eq!(session.typed_chars(), 16);
        assert_eq!(rec.typed(), vec!["done ", "hello wurld", "orld"]);
    }

    #[tokio::test]
    async fn empty_final_commits_a_revised_partial_without_retyping_it() {
        let rec = std::sync::Arc::new(RecordingOutput::new());
        let chain = chain_with(rec.clone());
        let mut session = StreamingSession::new(0);
        session
            .type_partial_delta(&chain, "This is difficult.".into(), None, None)
            .await
            .unwrap();
        session
            .revise_partial(&chain, 1, " because", None, None)
            .await
            .unwrap();
        session
            .commit_segment(&chain, "", None, None, None)
            .await
            .unwrap();

        assert_eq!(session.partial(), "");
        assert_eq!(session.finalized_text(), "This is difficult because");
        assert_eq!(session.typed_chars(), 25);
        assert_eq!(rec.typed(), vec!["This is difficult.", " because"]);
    }

    #[tokio::test]
    async fn partial_revision_cannot_backspace_finalized_text() {
        let rec = std::sync::Arc::new(RecordingOutput::new());
        let chain = chain_with(rec);
        let mut session = StreamingSession::new(0);
        session
            .commit_segment(&chain, "done ", None, None, None)
            .await
            .unwrap();
        session
            .type_partial_delta(&chain, "hello".into(), None, None)
            .await
            .unwrap();

        session
            .revise_partial(&chain, 99, "hullo", None, None)
            .await
            .unwrap();

        assert_eq!(StreamingSession::take_test_backspaces(), vec![5]);
        assert_eq!(session.partial(), "hullo");
        assert_eq!(session.finalized_text(), "done ");
        assert_eq!(session.typed_chars(), 10);
    }

    #[tokio::test]
    async fn partial_revision_without_backspace_fails_and_keeps_state() {
        let rec = std::sync::Arc::new(RecordingOutput::new());
        let chain = chain_with(rec.clone());
        let mut session = StreamingSession::new(0);
        session
            .type_partial_delta(&chain, "hello wurld".into(), None, None)
            .await
            .unwrap();

        FAIL_BACKSPACES.with(|fail| fail.set(true));
        let result = session.revise_partial(&chain, 4, "orld", None, None).await;
        FAIL_BACKSPACES.with(|fail| fail.set(false));

        assert!(matches!(result, Err(OutputError::AllMethodsFailed)));
        assert_eq!(session.partial(), "hello wurld");
        assert_eq!(session.typed_chars(), 11);
        assert_eq!(rec.typed(), vec!["hello wurld"]);
    }

    #[tokio::test]
    async fn failed_revision_output_accounts_for_the_deleted_tail() {
        let rec = std::sync::Arc::new(RecordingOutput::new());
        let chain = chain_with(rec);
        let mut session = StreamingSession::new(0);
        session
            .type_partial_delta(&chain, "hello wurld".into(), None, None)
            .await
            .unwrap();

        assert!(session
            .revise_partial(&[], 4, "orld", None, None)
            .await
            .is_err());

        assert_eq!(session.partial(), "hello w");
        assert_eq!(session.typed_chars(), 7);
    }

    #[test]
    fn silent_partial_revision_edits_the_accumulated_tail() {
        let mut session = StreamingSession::new(0);
        session.commit_segment_silent("done ");
        session.observe_partial_delta("hello wurld");
        session.revise_partial_silent(99, "hello world");
        session.finalize_pending_partial();
        assert_eq!(session.finalized_text(), "done hello world");
    }

    /// #581: Parakeet's partials are final, so they go through `[text]`
    /// processing as well, even when a phrase arrives split across chunks.
    /// A tail held back because it might continue is typed at end of stream.
    #[tokio::test]
    async fn processed_partials_type_what_batch_processing_would() {
        let config = crate::config::TextConfig {
            spoken_punctuation: true,
            ..Default::default()
        };
        let tp = TextProcessor::new(&config);
        let rec = std::sync::Arc::new(RecordingOutput::new());
        let chain = chain_with(rec.clone());
        let mut session = StreamingSession::processing_partials(0);
        assert!(session.processes_partials());

        for delta in ["Hello", " com", "ma how", " are you question"] {
            session
                .type_processed_delta(&chain, delta, (&tp, None), false, None, None)
                .await
                .unwrap();
        }
        assert_eq!(rec.typed().concat(), "Hello, how are you");

        session
            .type_processed_delta(&chain, "", (&tp, None), true, None, None)
            .await
            .unwrap();
        let expected = "Hello, how are you question";
        assert_eq!(rec.typed().concat(), expected);
        assert_eq!(session.finalized_text(), expected);
        assert_eq!(session.typed_chars(), expected.chars().count());
    }

    #[test]
    fn cursor_edit_backspaces_only_the_changed_tail() {
        assert_eq!(
            cursor_edit("Hello", "Hello, world"),
            (0, ", world".to_string())
        );
        assert_eq!(
            cursor_edit("I use fox", "I use voxtype"),
            (3, "voxtype".to_string())
        );
        assert_eq!(cursor_edit("café x", "café"), (2, String::new()));
        assert_eq!(cursor_edit("", ""), (0, String::new()));
    }

    #[test]
    fn plain_sessions_do_not_process_partials() {
        assert!(!StreamingSession::new(0).processes_partials());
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
