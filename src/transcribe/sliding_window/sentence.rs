//! Sentence mode: type each sentence once, when it is finished.
//!
//! With `[streaming] sentence_mode = true` the engine never transcribes a
//! sentence that is still being spoken. It watches the level of the audio,
//! cuts a piece at a pause, transcribes that piece once, and emits it as a
//! [`StreamingEvent::Final`] that nothing ever revises. Between pauses it only
//! measures loudness, so a dictation costs about one pass over its audio
//! instead of one pass per interval.
//!
//! ## Where a piece ends
//!
//! At a normal pause (`sentence_pause_secs`); at a shorter one once the piece is
//! long (`sentence_short_pause_secs` after `sentence_short_pause_after_secs`); or
//! at the quietest moment of its last seconds when it reaches
//! `sentence_max_secs`. Quiet audio before the first word is dropped, so
//! silence is neither stored nor transcribed.
//!
//! ## What the model gets
//!
//! Each piece is a short clip, which costs Whisper accuracy in two ways that
//! are cheap to undo. The clip gets `sentence_padding_secs` of digital silence
//! on both sides, because Whisper can lose most of a clip that starts or ends
//! at full level. And it gets the last `sentence_context_words` words of the
//! engine's own output as [`RequestHints::context`]. Context can also derail a
//! decode, so a result that is far too short for its speech, or that repeats
//! the context, is decoded once more without it.
//!
//! ## Sentence marks
//!
//! A pause is not always the end of a sentence, but Whisper ends most clips
//! with a full stop. Typed text is never taken back, so the engine keeps a
//! closing full stop to itself until the next piece shows whether the sentence
//! went on ("... the results" / "of the test"), or until it has been quiet for
//! `sentence_period_hold_secs`. See [`Joiner`].

use super::{SharedMeasurements, StreamingEvent, Transcriber};
use crate::error::TranscribeError;
use crate::transcribe::{IdleEvent, RequestHints};
use std::collections::VecDeque;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{mpsc, oneshot};
use tokio::time::{interval, MissedTickBehavior};

/// Length of the frames whose level is measured.
const FRAME_SECS: f32 = 0.02;

/// A frame is quiet below this fraction of the piece's speech level (about
/// -12 dB). Same rule as `pause_commit`.
const QUIET_RATIO: f32 = 0.25;

/// Percentile of a piece's frame levels taken as its speech level.
const SPEECH_PERCENTILE: f32 = 0.9;

/// Percentile of the frame levels taken as the background level.
const FLOOR_PERCENTILE: f32 = 0.1;

/// Share of a pause that must be quiet, so a click does not hide it.
const QUIET_SHARE: f32 = 0.9;

/// Consecutive frames above the background that count as speech (60 ms).
const ONSET_FRAMES: usize = 3;

/// Audio kept before the first word.
const LEAD_SECS: f32 = 0.5;

/// The loudest background assumed before a pause has shown the real one. A
/// recording may start in the middle of a sentence, and speech that is louder
/// than this times `noise_ratio` must not be taken for the background.
const START_BACKGROUND_RMS: f32 = 0.02;

/// A forced cut lands in the last seconds of the piece...
const FORCED_CUT_SEARCH_SECS: f32 = 3.0;

/// ...but not at its very end, where a word is being spoken.
const FORCED_CUT_SKIP_SECS: f32 = 0.3;

/// A result with fewer words per second of speech than this, for at least
/// `SHORT_RESULT_MIN_SPEECH_SECS` of speech, lost words. Speech runs at 2 to 4.
const SHORT_RESULT_WORDS_PER_SEC: f32 = 1.3;
const SHORT_RESULT_MIN_SPEECH_SECS: f32 = 2.0;

/// Words from the end of the context at the start of a result, or a whole
/// result found in the context, that count as the model repeating it.
const ECHO_PREFIX_WORDS: usize = 5;
const ECHO_WHOLE_WORDS: usize = 4;

/// A stock phrase Whisper invents on noise ("Thank you.") is dropped only when
/// the piece holds less speech than this; people do say "Okay."
const STOCK_PHRASE_MAX_SPEECH_SECS: f32 = 0.3;

/// Settings of sentence mode, resolved from `[streaming]`.
#[derive(Debug, Clone, PartialEq)]
pub struct SentenceConfig {
    pub sample_rate: u32,
    /// How often the audio is checked for a pause.
    pub check_secs: f32,
    /// A pause this long ends the piece.
    pub pause_secs: f32,
    /// A pause this long ends a piece of at least `short_pause_after_secs`.
    pub short_pause_secs: f32,
    pub short_pause_after_secs: f32,
    /// A piece never grows past this.
    pub max_secs: f32,
    /// Digital silence added before and after each piece.
    pub padding_secs: f32,
    /// Words of earlier output given to the model. 0 gives none.
    pub context_words: usize,
    /// Frames below this level are never speech.
    pub min_speech_rms: f32,
    /// Speech must be this many times louder than the background.
    pub noise_ratio: f32,
    pub marks: MarkConfig,
    /// End the dictation after this long without a finished sentence.
    pub idle_stop_secs: Option<f32>,
    /// Announce the stop this long before it.
    pub idle_warning_secs: f32,
    /// The engine is Whisper, which invents stock phrases on noise. From any
    /// other engine a short "Thank you." was said.
    pub drop_stock_phrases: bool,
}

/// When a full stop at a cut belongs in the text. See [`Joiner`].
#[derive(Debug, Clone, PartialEq)]
pub struct MarkConfig {
    /// Silence after which a held full stop is typed. 0 never holds one.
    pub hold_secs: f32,
    /// A piece starting with one of these goes on with the sentence before it.
    pub continuation_words: Vec<String>,
    /// So does a piece starting with one of these, after a gap shorter than
    /// `conjunction_gap_secs`.
    pub conjunctions: Vec<String>,
    pub conjunction_gap_secs: f32,
    /// The configured language is English. The word lists are English, so they
    /// apply only then, or when the engine reports that it heard English.
    pub english: bool,
}

/// One piece of speech, cut from the recording.
#[derive(Debug)]
struct Piece {
    audio: Vec<f32>,
    /// Quiet time from the last word before this piece to its first word.
    gap_secs: f32,
    /// Quiet time before the piece's audio begins.
    quiet_before_secs: f32,
    /// Time its level is that of speech.
    speech_secs: f32,
    /// Its background level.
    background: f32,
}

impl Piece {
    fn secs(&self, rate: f32) -> f32 {
        self.audio.len() as f32 / rate
    }
}

/// Cuts incoming audio into [`Piece`]s.
struct Segmenter {
    config: SentenceConfig,
    frame_len: usize,
    buffer: Vec<f32>,
    /// Level of each whole frame of `buffer`.
    levels: Vec<f32>,
    /// `buffer` holds speech.
    open: bool,
    /// Quiet time between the last word and the start of `buffer`.
    quiet_secs: f32,
    /// The background level before `buffer`.
    background: f32,
}

impl Segmenter {
    fn new(config: SentenceConfig) -> Self {
        Self {
            frame_len: ((FRAME_SECS * config.sample_rate as f32) as usize).max(1),
            config,
            buffer: Vec::new(),
            levels: Vec::new(),
            open: false,
            quiet_secs: 0.0,
            background: START_BACKGROUND_RMS,
        }
    }

    fn rate(&self) -> f32 {
        self.config.sample_rate as f32
    }

    fn frames(&self, secs: f32) -> usize {
        // Whole frames only; the margin is for 0.3 / 0.02 = 14.99...
        (secs / FRAME_SECS + 0.01) as usize
    }

    fn feed(&mut self, samples: &[f32]) {
        self.buffer.extend_from_slice(samples);
        while (self.levels.len() + 1) * self.frame_len <= self.buffer.len() {
            let start = self.levels.len() * self.frame_len;
            let level = super::rms(&self.buffer[start..start + self.frame_len]);
            self.levels.push(level);
        }
    }

    /// The next finished piece, if the audio fed so far completes one.
    fn next_piece(&mut self) -> Option<Piece> {
        if !self.open {
            let bar = self.speech_bar();
            let Some(onset) = onset(&self.levels, bar) else {
                // Steady sound may still turn out to be speech, once something
                // quieter follows it. It is kept as long as a piece may be.
                let unsure = onset(&self.levels, self.config.min_speech_rms).is_some();
                let keep = self.frames(if unsure {
                    self.config.max_secs
                } else {
                    LEAD_SECS
                });
                let extra = self.levels.len().saturating_sub(keep);
                if extra > 0 {
                    self.background = percentile(&self.levels, FLOOR_PERCENTILE);
                    self.drop_lead(extra);
                }
                return None;
            };
            self.drop_lead(onset.saturating_sub(self.frames(LEAD_SECS)));
            self.open = true;
        }
        let secs = self.buffer.len() as f32 / self.rate();
        let long = secs >= self.config.short_pause_after_secs && self.config.short_pause_secs > 0.0;
        if self.ends_in_pause(self.config.pause_secs)
            || (long && self.ends_in_pause(self.config.short_pause_secs))
        {
            return Some(self.cut(self.buffer.len()));
        }
        if secs >= self.config.max_secs {
            let len = self.buffer.len();
            let back = |secs: f32| len.saturating_sub((secs * self.rate()) as usize);
            let end = crate::eager::quietest_cut(
                &self.buffer,
                back(FORCED_CUT_SEARCH_SECS),
                back(FORCED_CUT_SKIP_SECS),
            );
            let piece = self.cut(end);
            // The sentence goes on: what is left counts as speech at any level
            // above the floor, so its first words are not trimmed as noise.
            self.open = onset(&self.levels, self.config.min_speech_rms).is_some();
            return Some(piece);
        }
        None
    }

    /// The speech left when the recording ends.
    fn last_piece(&mut self) -> Option<Piece> {
        self.next_piece()
            .or_else(|| self.open.then(|| self.cut(self.buffer.len())))
    }

    /// How long it has been quiet since the last word; `None` during speech.
    fn silence_secs(&self) -> Option<f32> {
        (!self.open).then(|| self.quiet_secs + self.buffer.len() as f32 / self.rate())
    }

    /// `piece` held no words, so its time was quiet after all.
    fn was_noise(&mut self, piece: &Piece) {
        self.quiet_secs = piece.quiet_before_secs + piece.secs(self.rate());
        self.background = piece.background;
        self.open = false;
    }

    /// The level of speech: `noise_ratio` times the background. It only decides
    /// when to start listening, so it leans towards yes: a noise costs one
    /// decode, a missed word is lost. The buffer alone can not tell: when it
    /// starts with speech, its quietest level is that of the speech.
    fn speech_bar(&self) -> f32 {
        let background = percentile(&self.levels, FLOOR_PERCENTILE).min(self.background);
        (background * self.config.noise_ratio).max(self.config.min_speech_rms)
    }

    fn drop_lead(&mut self, frames: usize) {
        self.levels.drain(..frames);
        self.buffer.drain(..frames * self.frame_len);
        self.quiet_secs += (frames * self.frame_len) as f32 / self.rate();
    }

    fn cut(&mut self, end: usize) -> Piece {
        let rest = self.buffer.split_off(end);
        let audio = std::mem::take(&mut self.buffer);
        self.levels.truncate(end / self.frame_len);
        let levels = std::mem::take(&mut self.levels);
        let bar = quiet_bar(&levels, self.config.min_speech_rms);
        let loud = |level: &f32| *level >= bar;
        let first = levels.iter().position(loud).unwrap_or(levels.len());
        let last = levels.iter().rposition(loud).map_or(0, |at| at + 1);
        let quiet_before_secs = self.quiet_secs;
        self.quiet_secs = levels.len().saturating_sub(last) as f32 * FRAME_SECS;
        if last < levels.len() {
            self.background = percentile(&levels[last..], FLOOR_PERCENTILE);
        }
        self.open = false;
        self.feed(&rest);
        Piece {
            audio,
            gap_secs: quiet_before_secs + first as f32 * FRAME_SECS,
            quiet_before_secs,
            speech_secs: levels.iter().filter(|level| loud(level)).count() as f32 * FRAME_SECS,
            background: percentile(&levels, FLOOR_PERCENTILE),
        }
    }

    /// The buffer ends in a pause of `secs` after some speech.
    fn ends_in_pause(&self, secs: f32) -> bool {
        let pause = self.frames(secs);
        if pause == 0 || self.levels.len() <= pause {
            return false;
        }
        let (speech, tail) = self.levels.split_at(self.levels.len() - pause);
        if percentile(speech, SPEECH_PERCENTILE) < self.config.min_speech_rms {
            return false;
        }
        let bar = quiet_bar(speech, self.config.min_speech_rms);
        let quiet = tail.iter().filter(|level| **level < bar).count();
        quiet as f32 >= tail.len() as f32 * QUIET_SHARE
    }
}

/// The level below which a frame of a piece with these `levels` is quiet.
fn quiet_bar(levels: &[f32], min_speech_rms: f32) -> f32 {
    (percentile(levels, SPEECH_PERCENTILE) * QUIET_RATIO).max(min_speech_rms)
}

fn percentile(levels: &[f32], share: f32) -> f32 {
    if levels.is_empty() {
        return 0.0;
    }
    let mut sorted = levels.to_vec();
    sorted.sort_by(f32::total_cmp);
    sorted[((sorted.len() - 1) as f32 * share) as usize]
}

/// The first frame of the first 60 ms that are all louder than `bar`.
fn onset(levels: &[f32], bar: f32) -> Option<usize> {
    levels
        .windows(ONSET_FRAMES)
        .position(|run| run.iter().all(|level| *level > bar))
}

/// Joins pieces into running text that only ever grows.
///
/// - A full stop that ends a piece is held. The next piece either goes on with
///   the sentence, and the stop is dropped, or starts a new one, and the stop
///   is typed before it. [`Self::flush`] types it on its own.
/// - A trailing "..." is dropped: Whisper writes it where the clip breaks off,
///   not where the speaker trailed off.
/// - "?" and "!" are typed at once. They depend on how the piece was said.
#[derive(Debug, Default)]
struct Joiner {
    /// A full stop waits to be typed.
    held: bool,
    /// Something was typed.
    started: bool,
    /// The text so far ends a sentence.
    capitalize: bool,
}

impl Joiner {
    /// The text to type for `piece`, or `None` when it holds no words.
    fn add(
        &mut self,
        piece: &str,
        gap_secs: f32,
        marks: &MarkConfig,
        english: bool,
    ) -> Option<String> {
        let mut body = piece.trim().trim_start_matches(['…', ',', ';', ' ']);
        if let Some(rest) = body.strip_prefix("...") {
            body = rest.trim_start_matches(['.', ' ']);
        }
        let mut held = false;
        if body.ends_with("..") || body.ends_with('…') {
            body = body.trim_end_matches(['.', '…', ' ']);
        } else if marks.hold_secs > 0.0 && body.ends_with('.') {
            body = body.trim_end_matches(['.', ' ']);
            held = true;
        }
        if !body.contains(char::is_alphanumeric) {
            return None;
        }

        let mut text = body.to_string();
        let first = first_word(body);
        let is = |words: &[String]| words.iter().any(|word| word.eq_ignore_ascii_case(&first));
        let goes_on = english
            && (is(&marks.continuation_words)
                || (is(&marks.conjunctions) && gap_secs < marks.conjunction_gap_secs));
        if self.capitalize || (self.held && !goes_on) {
            super::pause_commit::capitalize_first_letter(&mut text);
        } else if self.started && goes_on {
            lowercase_first_letter(&mut text);
        }
        let before = match (self.started, self.held && !goes_on) {
            (false, _) => "",
            (true, false) => " ",
            (true, true) => ". ",
        };
        text.insert_str(0, before);

        self.held = held;
        self.started = true;
        self.capitalize = !held && body.ends_with(['.', '?', '!']);
        Some(text)
    }

    /// Type the held full stop: the sentence is over.
    fn flush(&mut self) -> Option<String> {
        std::mem::take(&mut self.held).then(|| {
            self.capitalize = true;
            ".".to_string()
        })
    }
}

fn first_word(text: &str) -> String {
    text.trim_start_matches(|c: char| !c.is_alphanumeric())
        .chars()
        .take_while(|c| c.is_alphanumeric() || matches!(c, '\'' | '’'))
        .collect()
}

fn lowercase_first_letter(text: &mut String) {
    if let Some((at, letter)) = text.char_indices().find(|(_, c)| c.is_alphanumeric()) {
        let lower: String = letter.to_lowercase().collect();
        text.replace_range(at..at + letter.len_utf8(), &lower);
    }
}

/// Lowercase words without punctuation, for comparing texts.
fn plain_words(text: &str) -> Vec<String> {
    text.split_whitespace()
        .map(|word| {
            word.chars()
                .filter(|c| c.is_alphanumeric())
                .flat_map(char::to_lowercase)
                .collect::<String>()
        })
        .filter(|word| !word.is_empty())
        .collect()
}

/// Whether `text` repeats `context` instead of the audio.
fn echoes(text: &str, context: &str) -> bool {
    let (text, context) = (plain_words(text), plain_words(context));
    if text.len() >= ECHO_WHOLE_WORDS && context.windows(text.len()).any(|run| run == text) {
        return true;
    }
    (ECHO_PREFIX_WORDS..=text.len().min(context.len()))
        .any(|len| text[..len] == context[context.len() - len..])
}

/// Whether `text` is only a sound description such as "[BLANK_AUDIO]" or
/// "(coughs)".
fn is_sound_description(text: &str) -> bool {
    let text = text.trim().trim_end_matches('.');
    [('[', ']'), ('(', ')')].into_iter().any(|(open, close)| {
        text.strip_prefix(open)
            .and_then(|rest| rest.strip_suffix(close))
            .is_some_and(|inner| !inner.contains([open, close]))
    })
}

/// One running session. `Err(None)` means the daemon stopped listening.
struct Engine {
    base: Arc<dyn Transcriber>,
    config: SentenceConfig,
    measurements: (SharedMeasurements, u64),
    events: mpsc::Sender<StreamingEvent>,
    segmenter: Segmenter,
    joiner: Joiner,
    /// The last words the model produced.
    context: VecDeque<String>,
    segment_id: u64,
    idle_secs: f32,
    idle_warned: bool,
    idle_stopped: bool,
}

type Step<T = ()> = Result<T, Option<TranscribeError>>;

impl Engine {
    fn send(&self, event: StreamingEvent) -> Step {
        self.events.blocking_send(event).map_err(|_| None)
    }

    fn type_text(&mut self, text: String) -> Step {
        let segment_id = self.segment_id;
        self.segment_id += 1;
        self.send(StreamingEvent::Final { text, segment_id })
    }

    /// Take `samples` in and do whatever they complete.
    fn hear(&mut self, samples: &[f32]) -> Step {
        self.segmenter.feed(samples);
        self.idle_secs += samples.len() as f32 / self.config.sample_rate as f32;
        if let Some(piece) = self.segmenter.next_piece() {
            if let Some(text) = self.finish(piece)? {
                self.type_text(text)?;
                self.sentence_done()?;
            }
        }
        let quiet = self.segmenter.silence_secs();
        if quiet.is_some_and(|secs| secs >= self.config.marks.hold_secs) {
            if let Some(mark) = self.joiner.flush() {
                self.type_text(mark)?;
            }
        }
        self.check_idle()
    }

    /// The recording ended: type what is left, with its full stop.
    fn end(&mut self) -> Step {
        let mut text = String::new();
        while let Some(piece) = self.segmenter.last_piece() {
            text.push_str(&self.finish(piece)?.unwrap_or_default());
        }
        text.push_str(&self.joiner.flush().unwrap_or_default());
        if text.is_empty() {
            return Ok(());
        }
        self.type_text(text)
    }

    /// Transcribe `piece` and join it to the text before it.
    fn finish(&mut self, piece: Piece) -> Step<Option<String>> {
        let text = self.transcribe(&piece)?;
        let stock = self.config.drop_stock_phrases
            && piece.speech_secs < STOCK_PHRASE_MAX_SPEECH_SECS
            && super::is_hallucination(&text);
        let english = self
            .base
            .last_detected_language()
            .map_or(self.config.marks.english, |code| {
                crate::transcribe::is_english(&code)
            });
        let joined = if stock || is_sound_description(&text) {
            None
        } else {
            self.joiner
                .add(&text, piece.gap_secs, &self.config.marks, english)
        };
        if joined.is_none() {
            self.segmenter.was_noise(&piece);
            return Ok(None);
        }
        self.context
            .extend(text.split_whitespace().map(str::to_owned));
        let old = self.context.len().saturating_sub(self.config.context_words);
        self.context.drain(..old);
        Ok(joined)
    }

    fn transcribe(&self, piece: &Piece) -> Step<String> {
        let padding = (self.config.padding_secs * self.config.sample_rate as f32) as usize;
        let mut audio = vec![0.0; padding];
        audio.extend_from_slice(&piece.audio);
        audio.resize(audio.len() + padding, 0.0);

        // Without its closing mark, so the model may go on with the sentence.
        let context = Vec::from_iter(self.context.iter().map(String::as_str)).join(" ");
        let context = context.trim_end_matches([' ', '.', '…']);
        let text = self.decode(&audio, context)?;
        if context.is_empty() {
            return Ok(text);
        }
        let words = text.split_whitespace().count();
        let echo = echoes(&text, context);
        let short = piece.speech_secs >= SHORT_RESULT_MIN_SPEECH_SECS
            && (words as f32) < piece.speech_secs * SHORT_RESULT_WORDS_PER_SEC;
        if !echo && !short {
            return Ok(text);
        }
        tracing::debug!(
            echo,
            short,
            "Sentence mode: transcribing {:.1}s again without context",
            piece.secs(self.config.sample_rate as f32)
        );
        let again = self.decode(&audio, "")?;
        if echo || again.split_whitespace().count() > words {
            return Ok(again);
        }
        Ok(text)
    }

    fn decode(&self, audio: &[f32], context: &str) -> Step<String> {
        let result = if context.is_empty() {
            self.base.transcribe(audio)
        } else {
            let hints = RequestHints {
                context: Some(context.to_string()),
                ..Default::default()
            };
            self.base.transcribe_with_hints(audio, &hints)
        };
        let (measurements, generation) = &self.measurements;
        super::record_decode(measurements, *generation, self.base.as_ref());
        Ok(result?.trim().to_string())
    }

    fn sentence_done(&mut self) -> Step {
        self.idle_secs = 0.0;
        if std::mem::take(&mut self.idle_warned) {
            self.send(StreamingEvent::Idle(IdleEvent::Resumed))?;
        }
        Ok(())
    }

    /// Announce and then request the stop of a dictation that finishes no
    /// sentence. A sentence being spoken at the deadline is finished first.
    fn check_idle(&mut self) -> Step {
        let Some(limit) = self.config.idle_stop_secs else {
            return Ok(());
        };
        if self.idle_stopped {
            return Ok(());
        }
        if self.idle_secs >= limit {
            if !self.segmenter.open {
                self.idle_stopped = true;
                return self.send(StreamingEvent::Idle(IdleEvent::Stop));
            }
        } else if !self.idle_warned && self.idle_secs >= limit - self.config.idle_warning_secs {
            self.idle_warned = true;
            let left = Duration::from_secs_f32(limit - self.idle_secs);
            return self.send(StreamingEvent::Idle(IdleEvent::Warning { left }));
        }
        Ok(())
    }
}

/// Run a session until its audio ends, it is cancelled, or the engine fails.
/// Blocks; call it on a blocking thread of a tokio runtime.
pub(super) fn run(
    base: Arc<dyn Transcriber>,
    config: SentenceConfig,
    measurements: (SharedMeasurements, u64),
    mut samples_rx: mpsc::Receiver<Vec<f32>>,
    events: mpsc::Sender<StreamingEvent>,
    mut cancel_rx: oneshot::Receiver<()>,
) {
    enum Input {
        Audio(Vec<f32>),
        End,
        Starved,
        Cancelled,
    }

    let runtime = tokio::runtime::Handle::current();
    let check_len = ((config.check_secs * config.sample_rate as f32) as usize).max(1);
    let mut ticker = interval(Duration::from_secs_f32(config.check_secs.max(0.01)));
    ticker.set_missed_tick_behavior(MissedTickBehavior::Skip);
    let mut engine = Engine {
        base,
        segmenter: Segmenter::new(config.clone()),
        config,
        measurements,
        events: events.clone(),
        joiner: Joiner::default(),
        context: VecDeque::new(),
        segment_id: 0,
        idle_secs: 0.0,
        idle_warned: false,
        idle_stopped: false,
    };
    let mut pending: Vec<f32> = Vec::new();
    let mut fed = true;

    let step = loop {
        let input = runtime.block_on(async {
            tokio::select! {
                biased;
                _ = &mut cancel_rx => Input::Cancelled,
                chunk = samples_rx.recv() => chunk.map_or(Input::End, Input::Audio),
                _ = ticker.tick() => Input::Starved,
            }
        });
        let step = match input {
            Input::Cancelled => break Ok(()),
            Input::Audio(chunk) => {
                fed = true;
                pending.extend_from_slice(&chunk);
                let whole = pending.len() / check_len * check_len;
                let ready: Vec<f32> = pending.drain(..whole).collect();
                ready
                    .chunks(check_len)
                    .try_for_each(|samples| engine.hear(samples))
            }
            Input::End => {
                engine.segmenter.feed(&pending);
                break engine.end();
            }
            // The clock runs on audio, so that a slow decode does not count as
            // silence. A microphone that sends nothing must not stop it.
            Input::Starved if !std::mem::take(&mut fed) => {
                engine.idle_secs += engine.config.check_secs;
                engine.check_idle()
            }
            Input::Starved => Ok(()),
        };
        if step.is_err() {
            break step;
        }
    };
    if let Err(Some(error)) = step {
        let _ = events.blocking_send(StreamingEvent::Error(error));
    }
    let _ = events.blocking_send(StreamingEvent::Ended);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    const RATE: usize = 16_000;

    fn config() -> SentenceConfig {
        SentenceConfig {
            sample_rate: RATE as u32,
            check_secs: 0.1,
            pause_secs: 0.65,
            short_pause_secs: 0.3,
            short_pause_after_secs: 10.0,
            max_secs: 18.0,
            padding_secs: 0.3,
            context_words: 40,
            min_speech_rms: 0.005,
            noise_ratio: 2.0,
            marks: marks(),
            idle_stop_secs: None,
            idle_warning_secs: 10.0,
            drop_stock_phrases: true,
        }
    }

    fn marks() -> MarkConfig {
        MarkConfig {
            hold_secs: 1.1,
            continuation_words: vec!["to".into(), "of".into(), "which".into()],
            conjunctions: vec!["and".into(), "but".into(), "so".into()],
            conjunction_gap_secs: 0.6,
            english: true,
        }
    }

    fn samples(secs: f32) -> usize {
        (secs * RATE as f32) as usize
    }

    /// Speech-like sound: a square wave, so that each frame has its level.
    fn speech(secs: f32) -> Vec<f32> {
        sound(secs, 0.1)
    }

    fn sound(secs: f32, level: f32) -> Vec<f32> {
        (0..samples(secs))
            .map(|at| if at / 20 % 2 == 0 { level } else { -level })
            .collect()
    }

    fn quiet(secs: f32) -> Vec<f32> {
        sound(secs, 0.001)
    }

    /// The pieces cut from `audio` arriving in 100 ms steps.
    fn pieces(config: SentenceConfig, audio: &[f32]) -> Vec<Piece> {
        let mut segmenter = Segmenter::new(config);
        let mut pieces = Vec::new();
        for step in audio.chunks(samples(0.1)) {
            segmenter.feed(step);
            pieces.extend(segmenter.next_piece());
        }
        pieces.extend(segmenter.last_piece());
        pieces
    }

    fn lengths(pieces: &[Piece]) -> Vec<f32> {
        pieces.iter().map(|piece| piece.secs(RATE as f32)).collect()
    }

    fn assert_near(got: f32, want: f32) {
        assert!((got - want).abs() < 0.15, "{got} is not about {want}");
    }

    #[test]
    fn a_pause_ends_a_piece_and_a_short_one_does_not() {
        let audio = [
            speech(2.0),
            quiet(0.4),
            speech(1.0),
            quiet(0.8),
            speech(1.0),
        ]
        .concat();
        let pieces = pieces(config(), &audio);
        assert_eq!(pieces.len(), 2, "{:?}", lengths(&pieces));
        assert_near(pieces[0].secs(RATE as f32), 4.05);
        assert_near(pieces[1].gap_secs, 0.8);
        assert_near(pieces[1].speech_secs, 1.0);
    }

    #[test]
    fn a_long_piece_ends_at_a_short_pause() {
        let audio = [
            quiet(0.4),
            speech(4.6),
            quiet(0.4),
            speech(6.0),
            quiet(0.4),
            speech(1.0),
        ]
        .concat();
        let lengths = lengths(&pieces(config(), &audio));
        assert_eq!(lengths.len(), 2, "{lengths:?}");
        assert_near(lengths[0], 11.7);
    }

    #[test]
    fn a_piece_without_pauses_is_cut_at_its_quietest_moment_and_loses_nothing() {
        let audio = [quiet(0.4), speech(15.6), sound(0.12, 0.03), speech(5.0)].concat();
        let pieces = pieces(config(), &audio);
        assert_eq!(pieces.len(), 2, "{:?}", lengths(&pieces));
        assert_near(pieces[0].secs(RATE as f32), 16.06);
        let total: usize = pieces.iter().map(|piece| piece.audio.len()).sum();
        assert_eq!(total, audio.len());
    }

    #[test]
    fn quiet_speech_after_a_forced_cut_is_kept() {
        // Loud speech, the forced cut, then a mumbled end of the sentence.
        let audio = [quiet(0.4), speech(17.1), sound(1.0, 0.008), quiet(1.0)].concat();
        let pieces = pieces(config(), &audio);
        let total: usize = pieces.iter().map(|piece| piece.audio.len()).sum();
        assert!(total >= samples(18.5), "{:?}", lengths(&pieces));
    }

    #[test]
    fn silence_before_speech_is_dropped_but_for_a_lead() {
        let mut segmenter = Segmenter::new(config());
        for step in quiet(60.0).chunks(samples(0.1)) {
            segmenter.feed(step);
            assert!(segmenter.next_piece().is_none());
            assert!(segmenter.buffer.len() <= samples(0.6));
        }
        assert_near(segmenter.silence_secs().unwrap(), 60.0);
        segmenter.feed(&speech(1.0));
        let piece = segmenter.last_piece().unwrap();
        assert_near(piece.secs(RATE as f32), 1.5);
        assert_near(piece.gap_secs, 60.0);
    }

    #[test]
    fn a_recording_that_starts_in_the_middle_of_a_word_loses_nothing() {
        // Longer than any window that could hide a loss, ended by a pause or
        // by the end of the recording.
        for level in [0.05, 0.1, 0.3] {
            for tail in [0.0, 1.0] {
                let audio = [sound(8.0, level), quiet(tail)].concat();
                let pieces = pieces(config(), &audio);
                assert_eq!(pieces.len(), 1, "{level} {tail}");
                assert_eq!(pieces[0].gap_secs, 0.0, "{level} {tail}");
                assert_near(pieces[0].speech_secs, 8.0);
                let kept = &pieces[0].audio;
                assert_eq!(kept[..], audio[..kept.len()], "{level} {tail}");
            }
        }
    }

    #[test]
    fn steady_speech_opens_at_once_at_the_start_and_after_a_pause() {
        let mut segmenter = Segmenter::new(config());
        for _ in 0..2 {
            segmenter.feed(&speech(0.1));
            assert!(segmenter.next_piece().is_none());
            assert!(segmenter.open);
            segmenter.feed(&speech(5.0));
            // Exactly the pause that ends the piece: nothing quiet is left to
            // compare the next words with.
            segmenter.feed(&quiet(0.66));
            assert_near(segmenter.next_piece().unwrap().speech_secs, 5.1);
            assert!(segmenter.buffer.is_empty());
        }
        // The pause also showed that this is no background.
        segmenter.feed(&sound(0.1, 0.02));
        segmenter.next_piece();
        assert!(segmenter.open);
    }

    #[test]
    fn soft_steady_speech_is_kept_until_a_pause_shows_what_it_is() {
        let audio = [sound(8.0, 0.03), quiet(1.5)].concat();
        let pieces = pieces(config(), &audio);
        assert_eq!(pieces.len(), 1);
        assert_near(pieces[0].speech_secs, 8.0);
    }

    #[test]
    fn steady_noise_is_not_speech_but_speech_over_it_is() {
        let hum = sound(20.0, 0.02);
        assert!(pieces(config(), &hum).is_empty());
        let audio = [hum, speech(1.0), sound(1.0, 0.02)].concat();
        assert_eq!(pieces(config(), &audio).len(), 1);
    }

    #[test]
    fn a_loud_steady_noise_costs_one_decode() {
        let mut segmenter = Segmenter::new(config());
        let mut cut = 0;
        for step in sound(60.0, 0.05).chunks(samples(0.1)) {
            segmenter.feed(step);
            if let Some(piece) = segmenter.next_piece() {
                segmenter.was_noise(&piece);
                cut += 1;
            }
        }
        assert!(segmenter.last_piece().is_none());
        assert_eq!(cut, 1);
        // Speech over that noise is still heard.
        segmenter.feed(&sound(0.1, 0.2));
        segmenter.next_piece();
        assert!(segmenter.open);
    }

    /// Joins `(text, gap)` pieces as they come, without a flush between them.
    fn join(pieces: &[(&str, f32)], english: bool) -> String {
        let mut joiner = Joiner::default();
        let mut text = String::new();
        for (piece, gap) in pieces {
            text += &joiner
                .add(piece, *gap, &marks(), english)
                .unwrap_or_default();
        }
        text + &joiner.flush().unwrap_or_default()
    }

    #[test]
    fn a_full_stop_is_dropped_only_when_the_sentence_goes_on() {
        for (next, gap, want) in [
            ("Of the test.", 0.8, "The results of the test."),
            ("Then we left.", 0.8, "The results. Then we left."),
            ("then we left.", 0.8, "The results. Then we left."),
            ("And we left.", 0.4, "The results and we left."),
            ("And we left.", 0.8, "The results. And we left."),
            ("... to be sure.", 0.8, "The results to be sure."),
        ] {
            assert_eq!(join(&[("The results.", 0.0), (next, gap)], true), want);
        }
    }

    #[test]
    fn the_word_lists_apply_to_english_only() {
        assert_eq!(
            join(&[("Er kam.", 0.0), ("So war es.", 0.2)], false),
            "Er kam. So war es."
        );
    }

    #[test]
    fn other_marks_are_kept_and_ellipses_are_not() {
        assert_eq!(
            join(
                &[
                    ("Is it?", 0.0),
                    ("yes!", 0.8),
                    ("I think...", 0.8),
                    ("maybe", 0.8)
                ],
                true
            ),
            "Is it? Yes! I think maybe"
        );
        assert_eq!(
            join(&[("Version 2.0 is out.", 0.0)], true),
            "Version 2.0 is out."
        );
    }

    #[test]
    fn a_piece_without_words_changes_nothing() {
        assert_eq!(
            join(
                &[("One.", 0.0), ("...", 0.8), (" . ", 0.8), ("Two.", 0.8)],
                true
            ),
            "One. Two."
        );
    }

    #[test]
    fn a_typed_full_stop_is_not_typed_twice() {
        let mut joiner = Joiner::default();
        assert_eq!(
            joiner.add("One.", 0.0, &marks(), true).as_deref(),
            Some("One")
        );
        assert_eq!(joiner.flush().as_deref(), Some("."));
        assert_eq!(joiner.flush(), None);
        // Too late to go on: the sentence is over.
        assert_eq!(
            joiner.add("of two.", 2.0, &marks(), true).as_deref(),
            Some(" Of two")
        );
    }

    #[test]
    fn full_stops_come_at_once_when_not_held() {
        let marks = MarkConfig {
            hold_secs: 0.0,
            ..marks()
        };
        let mut joiner = Joiner::default();
        assert_eq!(
            joiner.add("One.", 0.0, &marks, true).as_deref(),
            Some("One.")
        );
        assert_eq!(
            joiner.add("two.", 0.8, &marks, true).as_deref(),
            Some(" Two.")
        );
        assert_eq!(joiner.flush(), None);
    }

    #[test]
    fn repeated_context_is_an_echo_and_shared_words_are_not() {
        let context = "and then we went to the big house on the hill";
        assert!(echoes("The big house on the hill. Yes.", context));
        assert!(echoes("We went to the big house.", context));
        assert!(!echoes("The hill was steep.", context));
        assert!(!echoes("The hill", context));
    }

    #[test]
    fn sound_descriptions_are_recognised() {
        for text in ["[BLANK_AUDIO]", "(coughs)", " [Music]. "] {
            assert!(is_sound_description(text), "{text}");
        }
        for text in ["(a) and (b)", "Press [Enter]", "Hello."] {
            assert!(!is_sound_description(text), "{text}");
        }
    }

    /// Answers each decode with the next line and records what it was asked.
    #[derive(Default)]
    struct Script {
        answers: Mutex<VecDeque<Result<&'static str, &'static str>>>,
        asked: Mutex<Vec<(f32, Option<String>)>>,
    }

    impl Script {
        fn new(answers: &[Result<&'static str, &'static str>]) -> Arc<Self> {
            Arc::new(Self {
                answers: Mutex::new(answers.iter().copied().collect()),
                ..Default::default()
            })
        }

        fn answer(
            &self,
            samples: &[f32],
            context: Option<String>,
        ) -> Result<String, TranscribeError> {
            let secs = samples.len() as f32 / RATE as f32;
            assert!(samples[..RATE / 4].iter().all(|sample| *sample == 0.0));
            assert!(samples[samples.len() - RATE / 4..]
                .iter()
                .all(|sample| *sample == 0.0));
            self.asked.lock().unwrap().push((secs, context));
            match self
                .answers
                .lock()
                .unwrap()
                .pop_front()
                .expect("one decode too many")
            {
                Ok(text) => Ok(text.to_string()),
                Err(error) => Err(TranscribeError::InferenceFailed(error.to_string())),
            }
        }

        fn contexts(&self) -> Vec<Option<String>> {
            self.asked
                .lock()
                .unwrap()
                .iter()
                .map(|(_, context)| context.clone())
                .collect()
        }
    }

    impl Transcriber for Script {
        fn transcribe(&self, samples: &[f32]) -> Result<String, TranscribeError> {
            self.answer(samples, None)
        }

        fn transcribe_with_hints(
            &self,
            samples: &[f32],
            hints: &RequestHints,
        ) -> Result<String, TranscribeError> {
            assert!(hints.is_only_context());
            self.answer(samples, hints.context.clone())
        }
    }

    /// Dictate `audio` at once and return the events, as text.
    async fn dictate(script: &Arc<Script>, config: SentenceConfig, audio: Vec<f32>) -> Vec<String> {
        let engine =
            super::super::SlidingWindowStreamingTranscriber::sentences(script.clone(), config);
        let (samples_tx, samples_rx) = mpsc::channel(1024);
        let mut handle =
            super::super::StreamingTranscriber::start_stream(&engine, samples_rx).unwrap();
        let feed = tokio::spawn(async move {
            for chunk in audio.chunks(700) {
                if samples_tx.send(chunk.to_vec()).await.is_err() {
                    break;
                }
            }
        });
        let mut events = Vec::new();
        while let Some(event) = handle.events.recv().await {
            match event {
                StreamingEvent::Final { text, segment_id } => {
                    events.push(text);
                    let texts = events
                        .iter()
                        .filter(|event| !event.starts_with('<'))
                        .count();
                    assert_eq!(segment_id, texts as u64 - 1);
                }
                StreamingEvent::Ended => events.push("<ended>".to_string()),
                other => events.push(format!("<{other:?}>")),
            }
        }
        feed.await.unwrap();
        events
    }

    #[tokio::test]
    async fn each_sentence_is_decoded_and_typed_once_with_the_text_before_it() {
        let script = Script::new(&[Ok("The results."), Ok("Of the test."), Ok("Next.")]);
        let audio = [
            speech(1.0),
            quiet(0.9),
            speech(1.0),
            quiet(2.0),
            speech(1.0),
        ]
        .concat();
        let events = dictate(&script, config(), audio).await;
        assert_eq!(
            events,
            ["The results", " of the test", ".", " Next.", "<ended>"]
        );
        assert_eq!(
            script.contexts(),
            [
                None,
                Some("The results".into()),
                Some("The results. Of the test".into())
            ]
        );
        // One second of speech, the pause after it, and the padding.
        assert_near(script.asked.lock().unwrap()[0].0, 2.25);
    }

    #[tokio::test]
    async fn context_is_capped_and_can_be_turned_off() {
        for (words, last) in [(2, Some("four five".to_string())), (0, None)] {
            let script = Script::new(&[Ok("one two three"), Ok("four five"), Ok("six")]);
            let audio = [
                speech(1.0),
                quiet(0.9),
                speech(1.0),
                quiet(0.9),
                speech(1.0),
            ]
            .concat();
            dictate(
                &script,
                SentenceConfig {
                    context_words: words,
                    ..config()
                },
                audio,
            )
            .await;
            assert_eq!(script.contexts()[2], last);
        }
    }

    #[tokio::test]
    async fn a_result_that_lost_words_or_echoes_the_context_is_decoded_without_it() {
        for (bad, good) in [
            ("Yes.", "Now a whole sentence with many words."),
            (
                "The first sentence of this test.",
                "Now a whole sentence with many words.",
            ),
        ] {
            let script = Script::new(&[Ok("The first sentence of this test."), Ok(bad), Ok(good)]);
            let audio = [speech(3.0), quiet(0.9), speech(3.0)].concat();
            let events = dictate(&script, config(), audio).await;
            assert_eq!(
                events.concat(),
                format!("The first sentence of this test. {good}<ended>")
            );
            assert_eq!(script.contexts()[2], None);
        }
    }

    #[tokio::test]
    async fn noise_types_nothing_and_does_not_break_the_sentence() {
        let script = Script::new(&[Ok("The results."), Ok("Thank you."), Ok("[BLANK_AUDIO]")]);
        let audio = [
            speech(1.0),
            quiet(0.7),
            speech(0.1),
            quiet(0.8),
            speech(0.5),
            quiet(0.8),
        ]
        .concat();
        // Quiet for longer than the hold in all, so the full stop is typed.
        let events = dictate(&script, config(), audio).await;
        assert_eq!(events, ["The results", ".", "<ended>"]);
    }

    /// TinyASR, Parakeet and the others do not invent phrases, and a second
    /// decode would only repeat the first.
    #[tokio::test]
    async fn other_engines_keep_short_replies_and_decode_each_piece_once() {
        let config = SentenceConfig {
            context_words: 0,
            drop_stock_phrases: false,
            ..config()
        };
        let script = Script::new(&[Ok("The results."), Ok("Thank you."), Ok("Yes.")]);
        let audio = [
            speech(1.0),
            quiet(0.7),
            speech(0.1),
            quiet(0.8),
            speech(3.0),
        ]
        .concat();
        let events = dictate(&script, config, audio).await;
        assert_eq!(events.concat(), "The results. Thank you. Yes.<ended>");
        assert_eq!(script.contexts(), [None, None, None]);
    }

    #[tokio::test]
    async fn an_engine_error_ends_the_session_without_the_held_full_stop() {
        let script = Script::new(&[Ok("The results."), Err("planned")]);
        let audio = [
            speech(1.0),
            quiet(0.9),
            speech(1.0),
            quiet(0.9),
            speech(1.0),
        ]
        .concat();
        let events = dictate(&script, config(), audio).await;
        assert_eq!(events.len(), 3, "{events:?}");
        assert_eq!(events[0], "The results");
        assert!(events[1].contains("planned"), "{events:?}");
        assert_eq!(events[2], "<ended>");
    }

    #[tokio::test]
    async fn an_idle_dictation_is_announced_and_stopped() {
        let config = SentenceConfig {
            idle_stop_secs: Some(20.0),
            ..config()
        };
        let script = Script::new(&[Ok("Hello."), Ok("Again.")]);
        let audio = [speech(1.0), quiet(12.0), speech(1.0), quiet(30.0)].concat();
        let events = dictate(&script, config, audio).await;
        let kinds: Vec<&str> = events
            .iter()
            .map(|event| match event.as_str() {
                event if event.contains("Warning") => "warning",
                event => event,
            })
            .collect();
        assert_eq!(
            kinds,
            [
                "Hello",
                ".",
                "warning",
                " Again",
                "<Idle(Resumed)>",
                ".",
                "warning",
                "<Idle(Stop)>",
                "<ended>"
            ]
        );
    }

    #[tokio::test]
    async fn a_microphone_that_sends_nothing_still_stops() {
        let config = SentenceConfig {
            check_secs: 0.02,
            idle_stop_secs: Some(0.2),
            idle_warning_secs: 0.1,
            ..config()
        };
        let engine =
            super::super::SlidingWindowStreamingTranscriber::sentences(Script::new(&[]), config);
        let (_samples_tx, samples_rx) = mpsc::channel(1);
        let mut handle =
            super::super::StreamingTranscriber::start_stream(&engine, samples_rx).unwrap();
        let mut events = Vec::new();
        for _ in 0..2 {
            let event = tokio::time::timeout(Duration::from_secs(10), handle.events.recv());
            events.push(event.await.unwrap().unwrap());
        }
        assert!(matches!(
            events[..],
            [
                StreamingEvent::Idle(IdleEvent::Warning { .. }),
                StreamingEvent::Idle(IdleEvent::Stop)
            ]
        ));
        handle.cancel.send(()).unwrap();
        assert!(matches!(
            handle.events.recv().await,
            Some(StreamingEvent::Ended)
        ));
    }
}
