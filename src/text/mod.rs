//! Text processing module
//!
//! Provides post-transcription text transformations including:
//! - Spoken punctuation conversion (e.g., "period" → ".")
//! - Custom word replacements
//! - Filler-word removal and stripping the model's own punctuation

pub mod diff;
pub mod disfluency;
pub mod electra_cleanup;
#[cfg(feature = "itn")]
pub mod itn;
pub mod learn;
pub mod punctuation;
pub mod restarts;
pub mod sentences;
pub mod vocabulary;

use crate::config::TextConfig;
use regex::Regex;
use std::collections::HashMap;
use std::path::Path;
use vocabulary::Vocabulary;

/// Resident disfluency cleaner loaded into [`TextProcessor`].
///
/// Automatically selected from the model file's magic bytes:
/// - `VXDFL001`: compact hashed linear LARD tagger (`lard-disfluency-v1.vxdf`, English-only).
/// - `DCL1` (`0x314c4344`): int8 ELECTRA keep/delete encoder (`cleanup.bin`, English-only).
/// - `DCL2` (`0x324c4344`): int8 multilingual keep/delete encoder (`cleanup.bin`, 14 languages).
#[derive(Debug)]
pub enum DisfluencyModel {
    Lard(disfluency::DisfluencyTagger),
    Electra(Box<electra_cleanup::ElectraCleaner>),
}

/// Errors returned while sniffing, validating, or loading a disfluency model.
#[derive(Debug, thiserror::Error)]
pub enum DisfluencyLoadError {
    #[error("{0}")]
    Io(#[from] std::io::Error),
    #[error("{0}")]
    Lard(#[from] disfluency::TaggerError),
    #[error("{0}")]
    Electra(#[from] electra_cleanup::ElectraError),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DisfluencyFormat {
    Lard,
    Electra(electra_cleanup::ElectraFormat),
}

fn sniff_disfluency_format(path: &Path) -> Result<DisfluencyFormat, DisfluencyLoadError> {
    use std::io::Read;
    let mut file = std::fs::File::open(path)?;
    let mut magic = [0u8; 8];
    let mut read = 0usize;
    while read < magic.len() {
        let n = file.read(&mut magic[read..])?;
        if n == 0 {
            break;
        }
        read += n;
    }
    if read >= 4 {
        if let Some(format) = electra_cleanup::ElectraFormat::from_magic(&magic[..4]) {
            return Ok(DisfluencyFormat::Electra(format));
        }
    }
    if read == 8 && &magic == b"VXDFL001" {
        Ok(DisfluencyFormat::Lard)
    } else if read < 8 {
        Err(disfluency::TaggerError::Truncated.into())
    } else {
        Err(disfluency::TaggerError::Format.into())
    }
}

/// Best-effort magic check returning `Some(ElectraFormat)` if `path` exists and
/// starts with `DCL1` or `DCL2`.
pub(crate) fn sniff_electra_format(path: &Path) -> Option<electra_cleanup::ElectraFormat> {
    match sniff_disfluency_format(path).ok()? {
        DisfluencyFormat::Electra(format) => Some(format),
        DisfluencyFormat::Lard => None,
    }
}

impl DisfluencyModel {
    /// Load a `VXDFL001` LARD model or an ELECTRA `DCL1`/`DCL2` cleanup model.
    pub fn from_file(path: &Path) -> Result<Self, DisfluencyLoadError> {
        match sniff_disfluency_format(path)? {
            DisfluencyFormat::Electra(_) => Ok(Self::Electra(Box::new(
                electra_cleanup::ElectraCleaner::from_file(path)?,
            ))),
            DisfluencyFormat::Lard => {
                let bytes = std::fs::read(path)?;
                Ok(Self::Lard(disfluency::DisfluencyTagger::from_bytes(
                    &bytes,
                )?))
            }
        }
    }

    /// Validate the model file on disk without loading large weight tensors
    /// into RAM (for `voxtype doctor`, `config schema`, and TUI checks).
    pub fn validate_file(path: &Path) -> Result<(), DisfluencyLoadError> {
        match sniff_disfluency_format(path)? {
            DisfluencyFormat::Electra(_) => {
                electra_cleanup::ElectraCleaner::validate_file(path)?;
                Ok(())
            }
            DisfluencyFormat::Lard => {
                let bytes = std::fs::read(path)?;
                disfluency::DisfluencyTagger::from_bytes(&bytes)?;
                Ok(())
            }
        }
    }

    /// True when the loaded cleanup model supports multiple languages (`DCL2`)
    /// and should not be gated on English-only detection.
    pub fn is_multilingual(&self) -> bool {
        match self {
            Self::Lard(_) => false,
            Self::Electra(cleaner) => cleaner.is_multilingual(),
        }
    }
}

/// How [`TextProcessor`] gates English-only stages (`DCL1` disfluency cleanup
/// and English ITN) based on the configured language.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LanguageGate {
    /// Configured language is explicitly English (`en`, `en-US`, ...).
    ExplicitEnglish,
    /// Configured language is explicitly non-English (`fr`, `de`, `ja`, ...).
    ExplicitNonEnglish,
    /// Language is `auto` or undeclared; English-only stages use the
    /// transcriber's detected language when available and fall back to
    /// [`is_english_text`].
    Auto,
}

impl LanguageGate {
    fn from_language(language: Option<&str>) -> Self {
        match language.map(str::trim).filter(|s| !s.is_empty()) {
            None => Self::Auto,
            Some(lang) if lang.eq_ignore_ascii_case("auto") => Self::Auto,
            Some(lang) if crate::setup::lard::is_english(Some(lang)) => Self::ExplicitEnglish,
            Some(_) => Self::ExplicitNonEnglish,
        }
    }
}

/// Lightweight function-word heuristic that decides whether `text` is English
/// when `language = "auto"` and the ASR backend does not report a detected
/// language.
///
/// Ported from `omarchy-dictation`'s `is_english`: each alphabetic word votes
/// `+1` if it is a common English function/number word, `-1` if it contains
/// non-ASCII letters or matches a common European non-English function word,
/// and `0` otherwise. Text counts as English only when `balance > 0`.
pub fn is_english_text(text: &str) -> bool {
    const YES: &[&str] = &[
        "the",
        "and",
        "is",
        "to",
        "of",
        "it",
        "that",
        "you",
        "we",
        "be",
        "are",
        "have",
        "for",
        "with",
        "this",
        "not",
        "at",
        "was",
        "will",
        "can",
        "they",
        "from",
        "what",
        "my",
        "your",
        "i",
        "uh",
        "so",
        "but",
        "if",
        "or",
        "by",
        "as",
        "he",
        "she",
        "his",
        "her",
        "our",
        "their",
        "has",
        "had",
        "do",
        "did",
        "does",
        "get",
        "got",
        "go",
        "let",
        "there",
        "here",
        "when",
        "where",
        "who",
        "why",
        "how",
        "which",
        "all",
        "just",
        "like",
        "then",
        "than",
        "out",
        "up",
        "about",
        "into",
        "over",
        "one",
        "two",
        "three",
        "four",
        "five",
        "seven",
        "eight",
        "nine",
        "ten",
        "eleven",
        "twelve",
        "thirteen",
        "fourteen",
        "fifteen",
        "sixteen",
        "seventeen",
        "eighteen",
        "nineteen",
        "twenty",
        "thirty",
        "forty",
        "fifty",
        "sixty",
        "seventy",
        "eighty",
        "ninety",
        "hundred",
        "thousand",
        "first",
        "third",
        "fourth",
        "fifth",
        "half",
        "dollars",
        "dollar",
        "gigabytes",
        "megabytes",
        "percent",
        "please",
        "thanks",
        "thank",
        "hello",
        "hey",
        "hi",
        "yes",
        "yeah",
        "okay",
        "good",
        "new",
        "open",
        "send",
        "call",
        "write",
        "make",
        "meet",
        "check",
        "use",
        "add",
        "need",
        "want",
        "would",
        "could",
        "should",
    ];
    const NO: &[&str] = &[
        "der", "das", "und", "ist", "nicht", "ich", "ein", "eine", "zu", "den", "mit", "auf",
        "wir", "sie", "le", "les", "des", "est", "et", "pas", "je", "vous", "nous", "une", "pour",
        "dans", "du", "que", "qui", "el", "los", "las", "es", "por", "para", "una", "con", "del",
        "se", "il", "che", "di", "non", "sono", "per", "della", "un", "os", "uma", "em", "com",
        "isso", "het", "een", "van", "dat", "niet", "ik", "op", "zijn", "voor", "w", "z", "na",
        "nie", "jest", "się", "la", "de", "en",
    ];

    let mut balance: i32 = 0;
    let mut word_start: Option<usize> = None;

    let score_word = |word: &str, balance: &mut i32| {
        if word.is_empty() {
            return;
        }
        let foreign = !word.is_ascii();
        if foreign {
            *balance -= 1;
            return;
        }
        let lower = word.to_ascii_lowercase();
        if YES.contains(&lower.as_str()) {
            *balance += 1;
        } else if NO.contains(&lower.as_str()) {
            *balance -= 1;
        }
    };

    for (idx, ch) in text.char_indices() {
        if ch.is_alphabetic() {
            if word_start.is_none() {
                word_start = Some(idx);
            }
        } else if let Some(start) = word_start.take() {
            score_word(&text[start..idx], &mut balance);
        }
    }
    if let Some(start) = word_start {
        score_word(&text[start..], &mut balance);
    }

    balance > 0
}

/// Text processor that applies transformations to transcribed text
pub struct TextProcessor {
    disfluency_tagger: Option<DisfluencyModel>,
    /// Language gate for English-only stages (`DCL1` cleanup and English ITN).
    language_gate: LanguageGate,
    /// Resident classifier used only for engines with plain CTC output.
    punctuation_caser: Option<punctuation::PunctuationCaser>,
    /// Whether spoken punctuation is enabled
    spoken_punctuation: bool,
    /// Marks that take no space before them, for the active language
    tight_punctuation: &'static [char],
    /// Custom word replacements: a word-bounded, case-insensitive regex for
    /// each key, and its replacement. Compiled once, since streaming runs
    /// the processor on every chunk.
    replacements: Vec<(Regex, String)>,
    /// Whether smart auto-submit is enabled
    smart_auto_submit: bool,
    /// Pre-compiled regex for submit trigger detection
    submit_re: Regex,
    /// Whether filler-word filtering is enabled
    filter_filler_words: bool,
    /// Whether restart/stutter collapsing is enabled
    collapse_restarts: bool,
    /// Whether premature sentence breaks are repaired
    repair_sentence_breaks: bool,
    /// Whether dictated quantities are converted to written form.
    /// Only read when the `itn` feature is compiled in.
    #[cfg_attr(not(feature = "itn"), allow(dead_code))]
    format_numbers: bool,
    /// Pre-compiled regex matching any configured filler word.
    /// `None` when the filter is disabled or the list is empty so the hot
    /// path can early-out without touching regex.
    filler_re: Option<Regex>,
    /// Pre-compiled regex matching duplicate spaces left behind after
    /// removing fillers. Compiled once even when the filter is off so
    /// rebuilding the processor stays cheap.
    filler_space_re: Regex,
    /// Pre-compiled regex matching " ," / " ." / " ;" / " ?" etc. left
    /// behind when a filler precedes attached punctuation.
    filler_punct_re: Regex,
    /// Pre-compiled regex matching duplicated punctuation like ", ," that
    /// can appear after removing back-to-back fillers around commas.
    filler_dup_punct_re: Regex,
    /// Pre-compiled regex matching a connector punctuation (",;:") that ends
    /// up directly before a sentence terminator (".!?") after filler removal,
    /// e.g. "hello world, uh." -> "hello world,." -> "hello world.".
    filler_connector_before_term_re: Regex,
    /// Whether to remove the model's own punctuation before anything else.
    strip_model_punctuation: bool,
    /// Pre-compiled regex matching sentence punctuation before whitespace or
    /// the end. Punctuation inside a token ("3.5", "10:30") is left alone.
    model_punctuation_re: Regex,
    /// Pre-compiled regex matching every spoken punctuation phrase together
    /// with the punctuation an engine may have added around it.
    spoken_re: Regex,
    /// Lowercase phrases that streamed text may still be growing into:
    /// replacement keys, spoken punctuation phrases and filler words, each
    /// only when its feature is on. See [`stable_prefix_len`](Self::stable_prefix_len).
    hold_keys: Vec<String>,
    /// The same phrases as one word-bounded alternation, `None` when there
    /// are none. Finds whole matches that a cut must not split.
    hold_key_re: Option<Regex>,
}

/// Default filler entries that are ordinary vocabulary in a given language.
///
/// Kept deliberately short: only words that are common enough to matter and
/// unambiguous enough to be sure about. `um` is the Portuguese masculine
/// indefinite article and the German preposition "around"/"at"; filtering it
/// silently mangles ordinary sentences in both.
fn filler_collisions(language: Option<&str>) -> &'static [&'static str] {
    match language.map(|l| l.split(['-', '_']).next().unwrap_or(l)) {
        Some("pt") => &["um"],
        Some("de") => &["um", "er", "eh"],
        _ => &[],
    }
}

/// Build a filler pattern that also matches a held pronunciation.
///
/// Engines transcribe a drawn-out filler with the last sound repeated -
/// "uhhhh", "ummm", "hmmm" - and an exact-word pattern misses every one of
/// them, which is the common case: a clipped "uh" barely registers in a
/// transcript, a held one is what litters it.
///
/// Only the final character is allowed to repeat, so "um" matches "ummm"
/// without "umbrella" or "summer" ever matching.
fn elongated_filler_pattern(word: &str) -> String {
    // "err" is an ordinary English verb, so "er" keeps matching exactly.
    if word.eq_ignore_ascii_case("er") {
        return regex::escape(word);
    }
    let mut chars = word.chars().collect::<Vec<_>>();
    match chars.pop() {
        Some(last) if last.is_alphabetic() => {
            let head: String = chars.into_iter().collect();
            format!(
                "{}{}+",
                regex::escape(&head),
                regex::escape(&last.to_string())
            )
        }
        _ => regex::escape(word),
    }
}

/// Whether this process has not logged `line` before, recording it.
fn first_lard_notice(line: &str) -> bool {
    static SEEN: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
    note_once(&mut SEEN.lock().unwrap_or_else(|e| e.into_inner()), line)
}

/// [`first_lard_notice`] against `seen`.
fn note_once(seen: &mut Vec<String>, line: &str) -> bool {
    if seen.iter().any(|known| known == line) {
        false
    } else {
        seen.push(line.to_string());
        true
    }
}

impl TextProcessor {
    /// Create a new text processor from configuration
    /// Build a processor for a language-agnostic context.
    ///
    /// Prefer [`new_for_language`](Self::new_for_language) where the active
    /// engine's language is known, so filler filtering can avoid words that
    /// are ordinary vocabulary rather than disfluencies.
    pub fn new(config: &TextConfig) -> Self {
        Self::new_for_language(config, None)
    }

    /// Build a processor that knows which language it is filtering.
    ///
    /// The default filler list is English disfluencies, and two of them are
    /// real words elsewhere: `um` is the masculine indefinite article in
    /// Portuguese and a common preposition in German. Filtering those turned
    /// "Faça um commit" into "Faça commit" with no way for the user to see
    /// why (#566).
    ///
    /// Only the built-in default is narrowed. A user who lists filler words
    /// explicitly gets exactly what they asked for.
    pub fn new_for_language(config: &TextConfig, language: Option<&str>) -> Self {
        Self::build(config, language, false, None)
    }

    /// Build a processor for finished output from the active transcription
    /// configuration. Punctuation restoration is activated only when both
    /// the user opted in and that exact engine configuration emits plain CTC
    /// output (for example SenseVoice with its own ITN disabled).
    ///
    /// `language` is the language of the text, which callers take from
    /// [`Config::text_language`](crate::config::Config::text_language): the
    /// engine's language, else a single-language model's, else the one the
    /// user declared.
    pub fn new_for_config(
        config: &TextConfig,
        language: Option<&str>,
        root: &crate::config::Config,
    ) -> Self {
        Self::build(
            config,
            language,
            root.needs_punctuation_casing(),
            Some(root),
        )
    }

    fn build(
        config: &TextConfig,
        language: Option<&str>,
        engine_needs_punctuation: bool,
        root: Option<&crate::config::Config>,
    ) -> Self {
        // Normalize replacement keys to lowercase for case-insensitive matching
        let replacements: HashMap<String, String> = config
            .replacements
            .iter()
            .map(|(k, v)| (k.to_lowercase(), v.clone()))
            .collect();

        // Use (?:^|\s) instead of \b so that hyphenated forms like "pre-submit"
        // do not trigger: a hyphen satisfies \b but not (?:^|\s).
        let submit_re = Regex::new(r"(?i)(?:^|\s)submit[.!?,;]*\s*$")
            .expect("BUG: submit regex is a compile-time constant and must be valid");

        // Build a single alternation of all filler words. Word boundaries
        // (\b) ensure "um" is removed without touching "umbrella" or "summer".
        let effective_fillers: Vec<String> =
            if config.filler_words == crate::config::text::default_filler_words() {
                let collisions = filler_collisions(language);
                config
                    .filler_words
                    .iter()
                    .filter(|w| !collisions.contains(&w.to_lowercase().as_str()))
                    .cloned()
                    .collect()
            } else {
                config.filler_words.clone()
            };

        let filler_re = if config.filter_filler_words && !effective_fillers.is_empty() {
            let alternation = effective_fillers
                .iter()
                .filter(|w| !w.trim().is_empty())
                .map(|w| elongated_filler_pattern(w.trim()))
                .collect::<Vec<_>>()
                .join("|");
            if alternation.is_empty() {
                None
            } else {
                let pattern = format!(r"(?i)\b(?:{})\b", alternation);
                Regex::new(&pattern).ok()
            }
        } else {
            None
        };

        let filler_space_re = Regex::new(r" {2,}")
            .expect("BUG: whitespace regex is a compile-time constant and must be valid");
        // Built from the language's tight set, not a fixed class: in French
        // a space before ? ! : ; is correct, so removing filler must not
        // close it up either.
        let tight = tight_punctuation(language);
        let filler_class: String = ",.;:!?".chars().filter(|c| tight.contains(c)).collect();
        let filler_punct_re = Regex::new(&format!(" +([{}])", filler_class))
            .expect("BUG: punctuation class is built from a known-safe char set");
        let filler_dup_punct_re = Regex::new(r"([,;:])(\s*[,;:])+").expect(
            "BUG: duplicate-punctuation regex is a compile-time constant and must be valid",
        );
        let filler_connector_before_term_re = Regex::new(r"[,;:]+(\s*)([.!?])").expect(
            "BUG: connector-before-terminator regex is a compile-time constant and must be valid",
        );
        let model_punctuation_re = Regex::new(r"[.,?!;:…]+(\s|$)")
            .expect("BUG: model punctuation regex is a compile-time constant and must be valid");
        let spoken_re = Regex::new(&spoken_punctuation_pattern())
            .expect("BUG: spoken punctuation regex is a compile-time constant and must be valid");

        // Fail open: a stage that cannot run leaves the text alone. The same
        // `Problem` drives `voxtype doctor` and the startup notification, so
        // this log line is no longer the only sign (#696).
        let disfluency_tagger = if config.lard_disfluency {
            match crate::setup::lard::load_tagger(config, language) {
                Ok(model) => Some(model),
                Err(problem) => {
                    // With the whole configuration at hand, say what in it
                    // makes the dictation not English.
                    let problem = root
                        .and_then(crate::setup::lard::problem)
                        .unwrap_or(problem);
                    let line = format!(
                        "LARD cleanup unavailable; preserving text. {}. Fix: {}",
                        problem.message(),
                        problem.fix()
                    );
                    // A processor is built per run and per setup, so the
                    // same reason would repeat; `voxtype doctor` keeps
                    // reporting it. A changed reason warns again.
                    if first_lard_notice(&line) {
                        tracing::warn!("{line}");
                    } else {
                        tracing::info!("{line}");
                    }
                    None
                }
            }
        } else {
            None
        };

        let mut hold_keys: Vec<String> = replacements.keys().cloned().collect();
        if config.spoken_punctuation {
            hold_keys.extend(
                PUNCTUATION_MAP
                    .iter()
                    .map(|(phrase, _, _)| phrase.to_string()),
            );
        }
        if filler_re.is_some() {
            hold_keys.extend(
                effective_fillers
                    .iter()
                    .map(|w| w.trim().to_lowercase())
                    .filter(|w| !w.is_empty()),
            );
        }
        hold_keys.sort_by_key(|k| std::cmp::Reverse(k.len()));
        hold_keys.dedup();
        let hold_key_re = if hold_keys.is_empty() {
            None
        } else {
            let alternation = hold_keys
                .iter()
                .map(|k| regex::escape(k))
                .collect::<Vec<_>>()
                .join("|");
            Regex::new(&format!(r"(?i)\b(?:{})\b", alternation)).ok()
        };

        let replacements = replacements
            .into_iter()
            .filter_map(|(from, to)| Some((phrase_regex(&from)?, to)))
            .collect();

        Self {
            disfluency_tagger,
            language_gate: LanguageGate::from_language(language),
            punctuation_caser: load_punctuation_caser(
                config.punctuation_casing,
                engine_needs_punctuation,
                language,
            ),
            spoken_punctuation: config.spoken_punctuation,
            tight_punctuation: tight_punctuation(language),
            replacements,
            smart_auto_submit: config.smart_auto_submit,
            submit_re,
            filter_filler_words: config.filter_filler_words,
            collapse_restarts: config.collapse_restarts,
            repair_sentence_breaks: config.repair_sentence_breaks,
            format_numbers: config.format_numbers,
            filler_re,
            filler_space_re,
            filler_punct_re,
            filler_dup_punct_re,
            filler_connector_before_term_re,
            strip_model_punctuation: config.strip_model_punctuation,
            model_punctuation_re,
            spoken_re,
            hold_keys,
            hold_key_re,
        }
    }

    /// Process text by applying all enabled transformations
    pub fn process(&self, text: &str) -> String {
        self.process_with_vocabulary(text, None)
    }

    /// Process text with the vocabulary of the recording.
    pub fn process_with_vocabulary(&self, text: &str, vocabulary: Option<&Vocabulary>) -> String {
        self.process_recording(text, vocabulary, true)
    }

    /// Process the text of one recording. `english` is false when this
    /// recording came from a model other than the configured one (a
    /// `--model` override) and that model's text is not known to be English:
    /// English-only disfluency cleanup (`LARD` / `DCL1`) is then skipped for
    /// it, whatever language this processor was built for. Multilingual
    /// `DCL2` cleanup models always run regardless of language.
    pub fn process_recording(
        &self,
        text: &str,
        vocabulary: Option<&Vocabulary>,
        english: bool,
    ) -> String {
        self.process_recording_with_detected_language(text, vocabulary, english, None)
    }

    /// Process the text of one recording, optionally incorporating the
    /// language code detected by the ASR backend for this utterance (when
    /// `language = "auto"`).
    pub fn process_recording_with_detected_language(
        &self,
        text: &str,
        vocabulary: Option<&Vocabulary>,
        english: bool,
        detected_language: Option<&str>,
    ) -> String {
        let mut result = text.to_string();

        // Drop the model's punctuation before anything adds its own, so the
        // only punctuation left is what spoken_punctuation and replacements
        // put there.
        if self.strip_model_punctuation {
            result = self
                .model_punctuation_re
                .replace_all(&result, "$1")
                .into_owned();
        }

        // Vocabulary is the first cleanup stage so every later stage sees the
        // canonical spelling. User replacements still run at the end and can
        // deliberately override a vocabulary result.
        if let Some(vocabulary) = vocabulary {
            result = vocabulary.correct(&result);
        }

        // Filter filler words first, on the raw transcription. Running before
        // word_replacements lets users override the default list (e.g. by
        // mapping "um" to itself) without needing to disable the filter.
        if self.filter_filler_words {
            result = self.apply_filler_filter(&result);
        }

        // Apply replacements first so phrases containing spoken punctuation words
        // (e.g. "slash pr" → "/pr") match before those words are converted to
        // punctuation characters.
        if !self.replacements.is_empty() {
            result = self.apply_replacements(&result);
        }

        if self.spoken_punctuation {
            result = self.apply_spoken_punctuation(&result);
        }

        let text_is_english = match self.language_gate {
            LanguageGate::ExplicitEnglish => english,
            LanguageGate::ExplicitNonEnglish => false,
            LanguageGate::Auto => {
                if !english {
                    false
                } else if let Some(lang) = detected_language
                    .map(str::trim)
                    .filter(|l| !l.is_empty() && !l.eq_ignore_ascii_case("auto"))
                {
                    crate::setup::lard::is_english(Some(lang))
                } else {
                    is_english_text(&result)
                }
            }
        };

        // Disfluency removal and restart collapsing both key on sentence
        // boundaries, so they have to run after spoken punctuation has turned
        // a dictated "period" into a real ".". Running them earlier would
        // make every boundary invisible for anyone using spoken_punctuation.
        // Filler removal has already gone, so a filler mid-stutter ("the uh
        // the point") cannot hide the repeat either, and the replacements
        // pass below still gets the last word.
        if let Some(model) = self
            .disfluency_tagger
            .as_ref()
            .filter(|m| m.is_multilingual() || text_is_english)
        {
            result = match model {
                DisfluencyModel::Lard(tagger) => remove_disfluencies(&result, &tagger.tag(&result)),
                DisfluencyModel::Electra(cleaner) => clean_with_electra(cleaner, &result),
            };
        }

        if self.collapse_restarts {
            result = restarts::collapse_restarts(&result);
        }

        // Plain CTC engines emit lowercase words without sentence marks. The
        // model is loaded only for those engines, so native punctuation from
        // Whisper, Parakeet TDT, Cohere, and remote APIs is never discarded.
        if let Some(model) = &self.punctuation_caser {
            match model.restore(&result) {
                Ok(restored) => result = restored,
                Err(error) => tracing::warn!(
                    "Punctuation/casing failed; keeping the engine transcript unchanged: {error}"
                ),
            }
        }

        // Boundary repair runs after disfluency removal, so a restart that
        // straddled the bad boundary is already gone, and before number
        // formatting, whose own sentence splitting wants real sentences.
        if self.repair_sentence_breaks {
            result = sentences::repair(&result);
        }

        // Number formatting is English-only and runs on text that is already
        // de-disfluent and punctuated, so its sentence-level quantity check
        // sees real sentences, and still ahead of the replacements pass below.
        #[cfg(feature = "itn")]
        if self.format_numbers && text_is_english {
            result = itn::apply(&result);
        }

        // Apply replacements again to catch patterns that only became matchable
        // after spoken punctuation conversion.
        if !self.replacements.is_empty() {
            result = self.apply_replacements(&result);
        }

        result
    }

    /// Length in bytes of the longest prefix of `text` that can be processed
    /// now and come out the same as it will once more text follows.
    ///
    /// Streaming engines deliver text a few words at a time, so a phrase can
    /// arrive split across chunks: "question" now and " mark" next, or even
    /// "com" then "ma". The tail that could still grow into a replacement
    /// key, a spoken punctuation phrase or a filler word is held back, with
    /// the whitespace before it, and so is any whole match the cut would
    /// split. Once the stream ends, process all of it.
    pub fn stable_prefix_len(&self, text: &str) -> usize {
        let Some(longest) = self.hold_keys.first().map(|k| k.len()) else {
            return text.len();
        };

        // The earliest word start whose remaining text is the beginning of
        // a key. A tail longer than the longest key can't be, so only look
        // that far back (4 bytes per char covers any UTF-8).
        let mut window = text.len().saturating_sub(longest * 4);
        while !text.is_char_boundary(window) {
            window += 1;
        }
        let mut cut = text.len();
        for (offset, c) in text[window..].char_indices() {
            let i = window + offset;
            let word_start =
                is_word_char(c) && !text[..i].chars().next_back().is_some_and(is_word_char);
            if !word_start {
                continue;
            }
            let tail = text[i..].to_lowercase();
            if self.hold_keys.iter().any(|k| k.starts_with(&tail)) {
                cut = i;
                break;
            }
        }

        // A whole match that starts before the cut and ends after it would
        // be processed in two halves. Move the cut to its start.
        if let Some(re) = &self.hold_key_re {
            while let Some(m) = re
                .find_iter(text)
                .find(|m| m.start() < cut && m.end() > cut)
            {
                cut = m.start();
            }
        }

        text[..cut].trim_end_matches(char::is_whitespace).len()
    }

    /// Check if text ends with the submit trigger word.
    ///
    /// Returns `(stripped_text, should_submit)`. Handles trailing punctuation (e.g.,
    /// "submit." from spoken punctuation) and is case-insensitive.
    ///
    /// `cli_override` allows the caller to force enable (`Some(true)`) or disable
    /// (`Some(false)`) detection, overriding the config value. `None` uses the config.
    pub fn detect_submit(&self, text: &str, cli_override: Option<bool>) -> (String, bool) {
        let enabled = cli_override.unwrap_or(self.smart_auto_submit);
        if !enabled {
            return (text.to_string(), false);
        }

        // Match "submit" preceded by start-of-string or whitespace (not hyphens),
        // optionally followed by punctuation. Leading whitespace in the match is
        // consumed by replace(); trim_end() cleans any remaining trailing space.
        if self.submit_re.is_match(text) {
            // After stripping "submit", also remove trailing connector punctuation
            // (commas, semicolons) that would otherwise dangle at end of text.
            // Sentence-ending punctuation (. ! ?) is preserved.
            let stripped = self
                .submit_re
                .replace(text, "")
                .trim_end_matches(|c: char| c.is_whitespace() || c == ',' || c == ';')
                .to_string();
            (stripped, true)
        } else {
            (text.to_string(), false)
        }
    }

    /// Apply spoken punctuation conversions
    fn apply_spoken_punctuation(&self, text: &str) -> String {
        clean_punctuation_spacing(
            &self.convert_spoken_punctuation(text),
            self.tight_punctuation,
        )
    }

    /// Remove filler words and clean up the punctuation/whitespace they leave
    /// behind. Examples:
    ///   "Well, um, I think"  -> "Well, I think"
    ///   "uh hello"           -> "hello"
    ///   "I think, uh."       -> "I think."
    ///   "um uh hello"        -> "hello"
    fn apply_filler_filter(&self, text: &str) -> String {
        let Some(re) = &self.filler_re else {
            return text.to_string();
        };

        // Fluent streaming deltas carry their own separators. With no filler
        // there is nothing to clean up, including whitespace or punctuation.
        if !re.is_match(text) {
            return text.to_string();
        }

        // Mark each filler, remembering whether Whisper capitalized it: a
        // capitalized filler usually started a sentence, and its capital
        // belongs to the word that now starts it.
        let marked = re.replace_all(text, |caps: &regex::Captures| {
            if caps[0].starts_with(char::is_uppercase) {
                FILLER_UPPER.to_string()
            } else {
                FILLER_LOWER.to_string()
            }
        });

        // Then splice out each run of fillers ("um", "uh, um,") by looking
        // at the punctuation on either side of it as a whole.
        let mut result = remove_filler_runs(&marked);

        // Collapse "<space><punct>" to "<punct>" so " , hello" -> ", hello".
        result = self.filler_punct_re.replace_all(&result, "$1").into_owned();

        // Collapse runs like ",," or ", ," that appear when fillers sit
        // between commas/semicolons/colons.
        result = self
            .filler_dup_punct_re
            .replace_all(&result, "$1")
            .into_owned();

        // A connector ("," ";" ":") sitting directly before a sentence
        // terminator (".!?") is dropped: "hello world, uh." starts as
        // "hello world,." and should become "hello world.".
        result = self
            .filler_connector_before_term_re
            .replace_all(&result, "$2")
            .into_owned();

        // Collapse multiple spaces left behind to a single space.
        result = self.filler_space_re.replace_all(&result, " ").into_owned();

        // Trim leading/trailing whitespace and dangling connector punctuation
        // produced when fillers appeared at the start/end of the utterance.
        let cleaned = result
            .trim()
            .trim_start_matches([',', ';', ':'])
            .trim_start()
            .trim_end_matches([',', ';', ':']);
        if cleaned.is_empty() {
            return String::new();
        }
        // Only discard separators created by removing a filler, not the
        // original segment boundary carried by a streaming backend.
        let leading = &text[..text.len() - text.trim_start().len()];
        let trailing = &text[text.trim_end().len()..];
        format!("{leading}{cleaned}{trailing}")
    }

    /// Apply custom word replacements (case-insensitive)
    fn apply_replacements(&self, text: &str) -> String {
        let mut result = text.to_string();

        for (re, replacement) in &self.replacements {
            result = re
                .replace_all(&result, regex::NoExpand(replacement.as_str()))
                .into_owned();
        }

        result
    }
}

/// A character that `\b` in a regex treats as part of a word.
fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// A case-insensitive regex matching `phrase` on word boundaries. `None` if it
/// can't compile; that phrase is then skipped, as it always has been.
fn phrase_regex(phrase: &str) -> Option<Regex> {
    Regex::new(&format!(r"(?i)\b{}\b", regex::escape(phrase))).ok()
}

fn load_punctuation_caser(
    enabled: bool,
    engine_needs_punctuation: bool,
    language: Option<&str>,
) -> Option<punctuation::PunctuationCaser> {
    if !enabled || !engine_needs_punctuation {
        return None;
    }
    if !punctuation::supports_language(language) {
        tracing::warn!(
            language = language.unwrap_or("unknown"),
            "Punctuation/casing is not available for this language; keeping engine output"
        );
        return None;
    }
    let model_dir = crate::config::Config::models_dir().join(punctuation::MODEL_DIR);
    match punctuation::PunctuationCaser::from_dir(&model_dir) {
        Ok(model) => Some(model),
        Err(error) => {
            tracing::warn!("Punctuation/casing disabled: {error}");
            None
        }
    }
}

/// Stand-ins for a removed filler or disfluent word while its surroundings
/// are cleaned up. Private-use code points, so they cannot collide with
/// transcribed text.
const FILLER_UPPER: char = '\u{E000}';
const FILLER_LOWER: char = '\u{E001}';

fn is_filler_mark(c: char) -> bool {
    c == FILLER_UPPER || c == FILLER_LOWER
}

fn is_connector(c: char) -> bool {
    matches!(c, ',' | ';' | ':')
}

fn is_terminator(c: char) -> bool {
    matches!(c, '.' | '!' | '?')
}

/// True when `left` ends a sentence, allowing a closing quote or bracket
/// after the terminator: `month.` or `"Done!"`.
fn ends_sentence(left: &str) -> bool {
    let trimmed = left.trim_end_matches(['"', '\'', ')', ']', '\u{201D}', '\u{2019}']);
    trimmed.ends_with(is_terminator)
}

/// The text of the current sentence before a filler run: everything after
/// the last sentence terminator in `left`.
fn sentence_before(left: &str) -> &str {
    match left.rfind(is_terminator) {
        Some(i) => &left[i + 1..],
        None => left,
    }
}

/// The text of the current sentence after a filler run, up to and
/// including its terminator.
fn sentence_after(right: &str) -> &str {
    match right.find(is_terminator) {
        Some(i) => &right[..i],
        None => right,
    }
}

/// Remove every run of filler marks from `marked`, fixing the punctuation
/// each run leaves behind.
///
/// A run is one or more fillers separated only by spaces and connectors
/// (`um`, `uh, um,`). What happens to the punctuation depends on both sides:
///
/// - Sentence start: connectors after the run go, and a capitalized filler
///   hands its capital to the next word (`month. Um, starting` becomes
///   `month. Starting`).
/// - Before a terminator: the connector before the run goes
///   (`world, uh.` becomes `world.`).
/// - Between two commas mid-sentence: Whisper bracketed the hesitation
///   with them, so both go (`is, um, more` becomes `is more`). They stay as
///   one when they did real work: after a lone introductory word
///   (`Well, um, I think`) or in a sentence that has other commas, which
///   is usually a list (`eggs, um, milk, and bread`).
/// - A single connector on one side stays (`hello um, world` keeps its
///   comma).
fn remove_filler_runs(marked: &str) -> String {
    let chars: Vec<char> = marked.chars().collect();
    let mut out = String::with_capacity(marked.len());
    let mut i = 0;

    while i < chars.len() {
        if !is_filler_mark(chars[i]) {
            out.push(chars[i]);
            i += 1;
            continue;
        }

        // Extend the run across further fillers joined by spaces/connectors.
        let capitalize = chars[i] == FILLER_UPPER;
        let mut end = i + 1;
        let mut scan = end;
        while scan < chars.len() {
            if is_filler_mark(chars[scan]) {
                end = scan + 1;
            } else if !(chars[scan].is_whitespace() || is_connector(chars[scan])) {
                break;
            }
            scan += 1;
        }

        // Punctuation on the right: connectors, then whitespace.
        let mut right_start = end;
        let mut right_connector = None;
        while right_start < chars.len()
            && (chars[right_start].is_whitespace() || is_connector(chars[right_start]))
        {
            if is_connector(chars[right_start]) && right_connector.is_none() {
                right_connector = Some(chars[right_start]);
            }
            right_start += 1;
        }
        let right: String = chars[right_start..].iter().collect();

        // Punctuation on the left, already emitted into `out`.
        let left_trimmed_len = out.trim_end().len();
        out.truncate(left_trimmed_len);
        let left_connector = out.chars().last().filter(|c| is_connector(*c));

        let at_text_start = out.is_empty();
        let at_sentence_start = at_text_start || ends_sentence(&out);
        let at_text_end = right.trim().is_empty();
        let before_terminator = right.starts_with(is_terminator);

        if at_sentence_start {
            // Nothing to keep: drop right connectors, maybe capitalize.
        } else if at_text_end || before_terminator {
            if left_connector.is_some() {
                out.pop();
            }
        } else if let Some(lc) = left_connector {
            if right_connector.is_some() {
                let before = sentence_before(&out[..out.len() - lc.len_utf8()]).trim();
                let lone_intro_word = !before.is_empty() && !before.contains(char::is_whitespace);
                let other_commas = before.contains(',') || sentence_after(&right).contains(',');
                if !(lone_intro_word || other_commas) {
                    out.pop();
                }
            }
        } else if let Some(rc) = right_connector {
            out.push(rc);
        }

        if !out.is_empty() && !before_terminator && !at_text_end {
            out.push(' ');
        }

        let mut rest = right.chars();
        if capitalize && at_sentence_start {
            if let Some(first) = rest.next() {
                out.extend(first.to_uppercase());
            }
        }
        out.extend(rest);
        return finish_filler_runs(out);
    }

    out
}

/// Continue removing filler runs after the first one has been handled.
fn finish_filler_runs(text: String) -> String {
    if text.contains(is_filler_mark) {
        remove_filler_runs(&text)
    } else {
        text
    }
}

/// Remove the words the disfluency tagger labeled and repair the
/// punctuation and capital they leave behind.
///
/// The tagger labels tokens. What a label may delete is decided here, and it
/// is less than the model asks for:
///
/// - Whole written words only. The model splits "that's", "1.2" and
///   "well-known" into several tokens and can label one of them, which used
///   to leave "'s", ".2" or "-known" in the text. A word goes when every
///   part of it is labeled, and not otherwise.
/// - Never a punctuation mark by its label. A labeled comma used to be cut
///   out along with the space after it, joining its neighbours ("a flight,
///   no" became "a flightno"). A removed word takes the connector that
///   closes it, and the rest is settled by `remove_filler_runs`, the same
///   rules that tidy up after a filler: the capital of a removed sentence
///   opener moves to the word that now opens the sentence, a connector
///   stranded at either end of a sentence goes, and no space is left in
///   front of a full stop.
/// - Never a whole sentence. If the model labels every word of one, that
///   sentence is kept as it was, so a dictation cannot be erased either.
fn remove_disfluencies(text: &str, tokens: &[disfluency::TaggedToken]) -> String {
    let spoken = |token: &&disfluency::TaggedToken| token.text.contains(char::is_alphanumeric);

    let sentences = tokens.last().map_or(0, |token| token.sentence + 1);
    let mut keeps_a_word = vec![false; sentences];
    for token in tokens.iter().filter(spoken) {
        keeps_a_word[token.sentence] |= !token.disfluent;
    }

    let mut marked = String::with_capacity(text.len());
    let mut cursor = 0;
    // The tokenizer covers every character that is not whitespace, so tokens
    // that touch make up one written word with its punctuation.
    for word in tokens.chunk_by(|left, right| left.end == right.start) {
        let (Some(first), Some(last)) = (word.iter().find(spoken), word.iter().rfind(spoken))
        else {
            continue;
        };
        let labeled = word.iter().filter(spoken).all(|token| token.disfluent);
        if !labeled || !keeps_a_word[first.sentence] {
            continue;
        }
        marked.push_str(&text[cursor..first.start]);
        marked.push(if first.text.starts_with(char::is_uppercase) {
            FILLER_UPPER
        } else {
            FILLER_LOWER
        });
        // A connector that closes a removed word marks where the speaker
        // broke off, so it goes with the word ("to the store, the store on
        // Main Street").
        cursor = word
            .iter()
            .skip_while(|token| token.end <= last.end)
            .take_while(|token| token.text.chars().all(is_connector))
            .last()
            .map_or(last.end, |token| token.end);
    }
    // Fluent streaming deltas carry their own separators. With nothing
    // removed there is nothing to clean up.
    if cursor == 0 {
        return text.to_string();
    }
    marked.push_str(&text[cursor..]);

    // Only discard separators created by removing a word, not the original
    // segment boundary carried by a streaming backend.
    let leading = &text[..text.len() - text.trim_start().len()];
    let trailing = &text[text.trim_end().len()..];
    format!("{leading}{}{trailing}", remove_filler_runs(&marked).trim())
}

/// Apply the resident ELECTRA keep/delete cleaner while preserving any
/// leading/trailing whitespace carried by a streaming segment.
fn clean_with_electra(cleaner: &electra_cleanup::ElectraCleaner, text: &str) -> String {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return text.to_string();
    }
    let leading = &text[..text.len() - text.trim_start().len()];
    let trailing = &text[text.trim_end().len()..];
    format!("{leading}{}{trailing}", cleaner.clean(trimmed))
}

/// Where a converted symbol sits in relation to the words around it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Attachment {
    /// `clean_punctuation_spacing` decides the spacing.
    Free,
    /// Attaches to the word that follows, like an opening bracket.
    Opening,
    /// Attaches to the word before, like a closing bracket or a comma.
    Closing,
    /// Ends a sentence: attaches to the word before, and the next letter is
    /// capitalised.
    Terminator,
}

/// Spoken phrases and the symbols they convert to.
///
/// The phrases become one regex alternation, which matches its branches in
/// order. Where one phrase is a prefix of another, the longer phrase must come
/// first, or only its prefix is matched.
const PUNCTUATION_MAP: &[(&str, &str, Attachment)] = {
    use Attachment::{Closing, Free, Opening, Terminator};

    &[
        // Multi-word phrases first
        ("full stop", ".", Terminator),
        ("question mark", "?", Terminator),
        ("exclamation mark", "!", Terminator),
        ("exclamation point", "!", Terminator),
        ("open parenthesis", ATTACH_OPEN_PAREN, Opening),
        ("close parenthesis", ATTACH_CLOSE_PAREN, Closing),
        ("open paren", ATTACH_OPEN_PAREN, Opening),
        ("close paren", ATTACH_CLOSE_PAREN, Closing),
        ("open bracket", ATTACH_OPEN_BRACKET, Opening),
        ("close bracket", ATTACH_CLOSE_BRACKET, Closing),
        ("open brace", ATTACH_OPEN_BRACE, Opening),
        ("close brace", ATTACH_CLOSE_BRACE, Closing),
        ("at sign", ATTACH_AT, Free),
        ("at symbol", ATTACH_AT, Free),
        ("dollar sign", ATTACH_DOLLAR, Free),
        ("percent sign", "%", Free),
        ("plus sign", "+", Free),
        ("equals sign", "=", Free),
        ("forward slash", "/", Free),
        ("single quote", "'", Free),
        ("double quote", "\"", Free),
        ("new paragraph", "\n\n", Free),
        ("new line", "\n", Free),
        // Single words
        ("period", ".", Terminator),
        ("comma", ",", Closing),
        ("colon", ":", Closing),
        ("semicolon", ";", Closing),
        ("dash", "-", Free),
        ("hyphen", "-", Free),
        ("underscore", "_", Free),
        ("hash", ATTACH_HASH, Free),
        ("hashtag", ATTACH_HASH, Free),
        ("percent", "%", Free),
        ("ampersand", "&", Free),
        ("asterisk", "*", Free),
        ("plus", "+", Free),
        ("equals", "=", Free),
        ("slash", "/", Free),
        ("backslash", "\\", Free),
        ("pipe", "|", Free),
        ("tilde", "~", Free),
        ("backtick", "`", Free),
        ("tab", "\t", Free),
    ]
};

/// Characters a sentence can open with before its first letter.
const SENTENCE_OPENERS: [char; 5] = ['"', '\'', '(', '[', '{'];

/// The pattern that finds every spoken phrase in one pass, together with the
/// punctuation an engine may have added around it.
///
/// The punctuation around a phrase is captured rather than baked in, so one
/// pattern serves every attachment and the caller decides what to keep.
fn spoken_punctuation_pattern() -> String {
    let phrases = PUNCTUATION_MAP
        .iter()
        .map(|(phrase, _, _)| regex::escape(phrase))
        .collect::<Vec<_>>()
        .join("|");

    format!(r"(?i)(?P<lead>[.,;:!?]?[ \t]*)\b(?P<phrase>{phrases})\b[.,!?;:]?(?P<trail>[ \t]*)")
}

/// Push `text`, capitalising its first letter when a dictated terminator
/// precedes it.
///
/// Whitespace and opening symbols are passed over, so the letter after
/// `. "` or `. (` is the one capitalised. Any other character ends the search,
/// whether or not it has an upper-case form.
fn push_capitalising(result: &mut String, capitalise_next: &mut bool, text: &str) {
    if *capitalise_next {
        for (offset, character) in text.char_indices() {
            if character.is_whitespace() || SENTENCE_OPENERS.contains(&character) {
                continue;
            }

            *capitalise_next = false;
            result.push_str(&text[..offset]);
            result.extend(character.to_uppercase());
            result.push_str(&text[offset + character.len_utf8()..]);
            return;
        }
    }

    result.push_str(text);
}

impl TextProcessor {
    /// Convert phrases in one pass so a later conversion cannot consume an
    /// inserted symbol as engine-added punctuation.
    fn convert_spoken_punctuation(&self, text: &str) -> String {
        let mut result = String::with_capacity(text.len());
        let mut capitalise_next = false;
        let mut converted_to = 0;
        let mut trailing_spacing = 0;

        for captures in self.spoken_re.captures_iter(text) {
            let (Some(whole), Some(phrase)) = (captures.get(0), captures.name("phrase")) else {
                continue;
            };
            let Some((_, symbol, attachment)) = PUNCTUATION_MAP
                .iter()
                .find(|(spoken, _, _)| spoken.eq_ignore_ascii_case(phrase.as_str()))
            else {
                continue;
            };

            if whole.start() == converted_to
                && matches!(attachment, Attachment::Closing | Attachment::Terminator)
            {
                result.truncate(result.len() - trailing_spacing);
            }
            push_capitalising(
                &mut result,
                &mut capitalise_next,
                &text[converted_to..whole.start()],
            );
            if !matches!(attachment, Attachment::Closing | Attachment::Terminator) {
                let lead = captures.name("lead").map_or("", |lead| lead.as_str());
                push_capitalising(&mut result, &mut capitalise_next, lead);
            }
            push_capitalising(&mut result, &mut capitalise_next, symbol);
            if matches!(attachment, Attachment::Terminator) {
                capitalise_next = true;
            }
            trailing_spacing = 0;
            if !matches!(attachment, Attachment::Opening) {
                let trail = captures.name("trail").map_or("", |trail| trail.as_str());
                push_capitalising(&mut result, &mut capitalise_next, trail);
                trailing_spacing = trail.len();
            }
            converted_to = whole.end();
        }
        push_capitalising(&mut result, &mut capitalise_next, &text[converted_to..]);

        result
    }
}

/// Punctuation that takes no space before it, which is language-specific.
///
/// English closes up against `? ! : ;`. French does not: it requires a
/// (narrow, non-breaking) space before them, so "Bonjour ! Ça va ?" is
/// correct and stripping that space is a typographic error. Same defect
/// class as #566 - a language-blind rule applied to every transcription.
fn tight_punctuation(language: Option<&str>) -> &'static [char] {
    match language.map(|l| l.split(['-', '_']).next().unwrap_or(l)) {
        // French keeps its space before the "high" punctuation marks.
        Some("fr") => &['.', ',', ')', ']', '}'],
        _ => &['.', ',', '?', '!', ':', ';', ')', ']', '}'],
    }
}

/// Sentinel-wrapped symbols. Spoken punctuation emits these so the spacing
/// pass can tell "the user said 'dollar sign'" from "the engine wrote $25".
/// U+E000..U+E002 are private-use, so they cannot occur in real transcription.
const ATTACH_AT: &str = "\u{e000}@\u{e000}";
const ATTACH_DOLLAR: &str = "\u{e001}$\u{e001}";
const ATTACH_HASH: &str = "\u{e002}#\u{e002}";
const ATTACH_OPEN_PAREN: &str = "\u{e003}(\u{e003}";
const ATTACH_CLOSE_PAREN: &str = "\u{e004})\u{e004}";
const ATTACH_OPEN_BRACKET: &str = "\u{e005}[\u{e005}";
const ATTACH_CLOSE_BRACKET: &str = "\u{e006}]\u{e006}";
const ATTACH_OPEN_BRACE: &str = "\u{e007}{\u{e007}";
const ATTACH_CLOSE_BRACE: &str = "\u{e008}}\u{e008}";

/// Collapse whitespace either side of a sentinel-wrapped symbol, then drop
/// the sentinels. "hash include" -> "#include"; "cost $25" is untouched
/// because nothing wrapped that dollar sign.
fn glue_attached_symbols(text: &str) -> String {
    let mut result = text.to_string();
    for sentinel in [
        '\u{e000}', '\u{e001}', '\u{e002}', '\u{e003}', '\u{e004}', '\u{e005}', '\u{e006}',
        '\u{e007}', '\u{e008}',
    ] {
        let s = sentinel.to_string();
        // Whitespace outside the sentinels goes away; repeat so runs collapse.
        while result.contains(&format!(" {}", s)) {
            result = result.replace(&format!(" {}", s), &s);
        }
        while result.contains(&format!("{} ", s)) {
            result = result.replace(&format!("{} ", s), &s);
        }
        result = result.replace(&s, "");
    }
    result
}

/// Clean up spacing around punctuation marks
fn clean_punctuation_spacing(text: &str, tight: &[char]) -> String {
    let mut result = text.to_string();

    // Remove space before punctuation that shouldn't have it. Which marks
    // those are depends on the language: see tight_punctuation.
    for punct in tight {
        result = result.replace(&format!(" {}", punct), &punct.to_string());
    }

    // Glue #, @ and $ to their neighbours - but only the ones spoken
    // punctuation just inserted, which are the only ones wrapped in
    // sentinels. Stripping every " $" unconditionally also ate the space in
    // an engine's own output ("it will cost $25" -> "cost$25").
    result = glue_attached_symbols(&result);

    // Remove spaces around newlines and tabs
    result = result.replace(" \n", "\n");
    result = result.replace("\n ", "\n");
    result = result.replace(" \t", "\t");
    result = result.replace("\t ", "\t");

    result
}

#[cfg(test)]
mod tests {
    /// The same LARD notice warns once per process; a different one (the
    /// configuration changed) warns again.
    #[test]
    fn a_lard_notice_warns_once_per_reason() {
        let mut seen = Vec::new();
        assert!(super::note_once(
            &mut seen,
            "nothing says your Soniox dictation is English"
        ));
        assert!(!super::note_once(
            &mut seen,
            "nothing says your Soniox dictation is English"
        ));
        assert!(super::note_once(&mut seen, "text.language is de"));
        assert!(!super::note_once(&mut seen, "text.language is de"));
    }

    fn lard_processor(language: &str, model: &std::path::Path) -> super::TextProcessor {
        let config: crate::config::TextConfig = toml::from_str(&format!(
            "lard_disfluency = true\nlard_model_path = {:?}\nfilter_filler_words = false",
            model.to_string_lossy()
        ))
        .unwrap();
        super::TextProcessor::new_for_language(&config, Some(language))
    }

    /// The daemon's processor for a whole configuration with LARD on and the
    /// pinned model: what `Daemon::new` builds.
    fn lard_processor_for(mut config: crate::config::Config) -> super::TextProcessor {
        config.text.lard_disfluency = true;
        config.text.filter_filler_words = false;
        config.text.lard_model_path = Some(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("assets/models/lard-disfluency-v1.vxdf"),
        );
        super::TextProcessor::new_for_config(&config.text, config.text_language(), &config)
    }

    const DISFLUENT: &str = "I need a flight no I need a hotel";
    const CLEANED: &str = "I need a hotel";

    fn engine_config(
        engine: crate::config::TranscriptionEngine,
        model: &str,
    ) -> crate::config::Config {
        let mut config = crate::config::Config::default();
        config.set_model_for(engine, model);
        config
    }

    /// LARD used to be unreachable for engines with no language setting.
    /// It now runs when the model can only write English.
    #[test]
    fn lard_runs_for_an_english_only_model_without_a_language_setting() {
        use crate::config::TranscriptionEngine::*;
        for (engine, model) in [
            (Parakeet, "parakeet-tdt-0.6b-v2"),
            (Parakeet, "parakeet-tdt-0.6b-v2-int8"),
            (Parakeet, "parakeet-unified-en-0.6b"),
            (Moonshine, "base"),
            (Moonshine, "tiny"),
            (Paraformer, "paraformer-en"),
        ] {
            let processor = lard_processor_for(engine_config(engine, model));
            assert_eq!(processor.process(DISFLUENT), CLEANED, "{model}");
        }

        // Engines with a language key left on automatic detection.
        let mut whisper = engine_config(Whisper, "base.en");
        whisper.whisper.language = crate::config::LanguageConfig::Single("auto".into());
        assert_eq!(lard_processor_for(whisper).process(DISFLUENT), CLEANED);
        let gguf = engine_config(Gguf, "moonshine-streaming-small-Q8_0.gguf");
        assert_eq!(gguf.gguf.as_ref().unwrap().language, "auto");
        assert_eq!(lard_processor_for(gguf).process(DISFLUENT), CLEANED);
        let mut openvino = engine_config(OpenVino, "base.en-int8");
        openvino.openvino.as_mut().unwrap().language = "auto".into();
        assert_eq!(lard_processor_for(openvino).process(DISFLUENT), CLEANED);
    }

    /// The default that must not move: a multilingual model on automatic
    /// detection with nothing declared keeps every word.
    #[test]
    fn lard_stays_off_for_a_multilingual_model_on_automatic() {
        use crate::config::TranscriptionEngine::*;
        for (engine, model) in [
            (Parakeet, "parakeet-tdt-0.6b-v3"),
            (Parakeet, "parakeet-tdt-0.6b-v3-int8"),
            (Parakeet, "parakeet-ultra-Q8_0.gguf"),
            (Parakeet, "/models/parakeet-tdt-0.6b-v2"),
            (Moonshine, "base-ja"),
            (SenseVoice, "sensevoice-small"),
            (Paraformer, "paraformer-zh"),
            (Dolphin, "dolphin-base"),
            (Omnilingual, "omnilingual-300m"),
            (Gguf, "Qwen3-ASR-0.6B-Q8_0.gguf"),
            (Soniox, "stt-rt-v4"),
        ] {
            let processor = lard_processor_for(engine_config(engine, model));
            assert_eq!(processor.process(DISFLUENT), DISFLUENT, "{model}");
        }
        let mut whisper = engine_config(Whisper, "large-v3-turbo");
        whisper.whisper.language = crate::config::LanguageConfig::Single("auto".into());
        assert_eq!(lard_processor_for(whisper).process(DISFLUENT), DISFLUENT);
    }

    /// Declaring the dictation language is what turns it on for those
    /// models, and only a declaration of English does.
    #[test]
    fn lard_runs_for_a_multilingual_model_once_english_is_declared() {
        use crate::config::TranscriptionEngine::*;
        for (engine, model) in [
            (Parakeet, "parakeet-tdt-0.6b-v3"),
            (Parakeet, "parakeet-ultra-Q8_0.gguf"),
            (SenseVoice, "sensevoice-small"),
            (Dolphin, "dolphin-base"),
            (Omnilingual, "omnilingual-300m"),
            (Soniox, "stt-rt-v4"),
        ] {
            for (declared, expected) in [
                ("en", CLEANED),
                ("en-US", CLEANED),
                ("fr", DISFLUENT),
                ("auto", DISFLUENT),
            ] {
                let mut config = engine_config(engine, model);
                config.text.language = declared.into();
                assert_eq!(
                    lard_processor_for(config).process(DISFLUENT),
                    expected,
                    "{model} / {declared}"
                );
            }
        }

        // A declaration never overrides what the engine was told, or a
        // model that only writes another language.
        let mut french = engine_config(Whisper, "large-v3-turbo");
        french.whisper.language = crate::config::LanguageConfig::Single("fr".into());
        french.text.language = "en".into();
        assert_eq!(lard_processor_for(french).process(DISFLUENT), DISFLUENT);
        let mut japanese = engine_config(Moonshine, "base-ja");
        japanese.text.language = "en".into();
        assert_eq!(lard_processor_for(japanese).process(DISFLUENT), DISFLUENT);
    }

    /// A `--model` override recording whose model is not known to write
    /// English skips LARD and nothing else.
    #[test]
    fn a_recording_that_is_not_english_skips_lard_only() {
        let mut config = engine_config(
            crate::config::TranscriptionEngine::Parakeet,
            "parakeet-tdt-0.6b-v2",
        );
        config
            .text
            .replacements
            .insert("hotel".into(), "Hotel".into());
        let processor = lard_processor_for(config);
        assert_eq!(processor.process(DISFLUENT), "I need a Hotel");
        assert_eq!(
            processor.process_recording(DISFLUENT, None, true),
            "I need a Hotel"
        );
        assert_eq!(
            processor.process_recording(DISFLUENT, None, false),
            "I need a flight no I need a Hotel"
        );
    }

    #[test]
    fn lard_preserves_fluent_streaming_segment_spacing() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("assets/models/lard-disfluency-v1.vxdf");
        let text = " Please book a hotel in Boston for Tuesday ";
        assert_eq!(lard_processor("en", &path).process(text), text);
    }

    #[test]
    fn lard_cleanup_is_opt_in_english_and_fail_open() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("assets/models/lard-disfluency-v1.vxdf");
        let text = "I need a flight no I need a hotel";
        assert_eq!(
            lard_processor("en-US", &path).process(text),
            "I need a hotel"
        );
        assert_eq!(lard_processor("fr", &path).process(text), text);
        assert_eq!(lard_processor("auto", &path).process(text), text);
        assert_eq!(
            lard_processor("en", std::path::Path::new("/missing/lard.vxdf")).process(text),
            text
        );
        let corrupt = tempfile::NamedTempFile::new().unwrap();
        assert_eq!(lard_processor("en", corrupt.path()).process(text), text);
        assert_eq!(
            super::TextProcessor::new(&crate::config::TextConfig {
                filter_filler_words: false,
                ..Default::default()
            })
            .process(text),
            text
        );
        assert_eq!(
            lard_processor("en", &path).process("Please book a hotel in Boston for Tuesday"),
            "Please book a hotel in Boston for Tuesday"
        );
    }

    fn lard(text: &str) -> String {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("assets/models/lard-disfluency-v1.vxdf");
        lard_processor("en", &path).process(text)
    }

    /// Reported against 1.3.1-rc1: the first "owl" was deleted because the
    /// word comes back in the next sentence, leaving "an old gray . The owl".
    /// Whether "that that" should lose a "that" is the model's call and not
    /// what this test is about.
    #[test]
    fn lard_keeps_a_word_that_the_next_sentence_repeats() {
        assert_eq!(
            lard(
                "After that, the fox walked slowly back to the forest, where it met an old \
                 gray owl. The owl said that that was the best story it had heard all week."
            ),
            "After that, the fox walked slowly back to the forest, where it met an old \
             gray owl. The owl said that was the best story it had heard all week."
        );
        for text in [
            "Send it to Bob. Bob will know.",
            "It works! It works really well.",
            "Is it done? It is done. Good. Good work everyone.",
        ] {
            assert_eq!(lard(text), text);
        }
    }

    /// Reported against 1.3.1-rc1: the first "Hello world" went and
    /// ", hello world!" was typed.
    #[test]
    fn lard_repairs_the_punctuation_and_capital_a_deletion_leaves() {
        assert_eq!(lard("Hello world, hello world!"), "Hello world!");
    }

    #[test]
    fn lard_keeps_numbers_that_differ() {
        for text in [
            "between 10 and 20 people came",
            "In 2025 and 2026 we shipped a lot.",
            "It costs 4.50 dollars",
        ] {
            assert_eq!(lard(text), text);
        }
        assert_eq!(lard("a table for 2 for 2 people"), "a table for 2 people");
    }

    #[test]
    fn lard_still_removes_a_restart_inside_a_sentence() {
        assert_eq!(lard("I want I want to go"), "I want to go");
        assert_eq!(
            lard("Okay. I want I want to go home. That is all."),
            "Okay. I want to go home. That is all."
        );
        assert_eq!(
            lard("Can you can you hear me? I can hear you."),
            "Can you hear me? I can hear you."
        );
        assert_eq!(
            lard("We went to the the store. The store was closed."),
            "We went to the store. The store was closed."
        );
    }

    /// Run the removal step on hand-labeled text: `[word]` is a token the
    /// model labeled. The real tagger supplies the tokens and sentences, and
    /// its own labels are thrown away.
    fn removal(labeled: &str) -> String {
        let model = include_bytes!("../../assets/models/lard-disfluency-v1.vxdf");
        let tagger = super::disfluency::DisfluencyTagger::from_bytes(model).unwrap();
        let mut text = String::new();
        let mut spans = Vec::new();
        for (index, part) in labeled.split(['[', ']']).enumerate() {
            if index % 2 == 1 {
                spans.push(text.len()..text.len() + part.len());
            }
            text.push_str(part);
        }
        let mut tokens = tagger.tag(&text);
        for token in &mut tokens {
            token.disfluent = spans
                .iter()
                .any(|span| span.start <= token.start && token.end <= span.end);
        }
        super::remove_disfluencies(&text, &tokens)
    }

    #[test]
    fn electra_model_auto_detects_and_gates_on_english_only() {
        let model_bytes = super::electra_cleanup::tests::build_synthetic_dcl1(
            &[
                "[PAD]", "[UNK]", "[CLS]", "[SEP]", "um", "uh", "we", "should", "meet", ",", ".",
                "bonjour", "le", "monde",
            ],
            &["um", "uh"],
            32,
            0.5,
        );
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cleanup.bin");
        std::fs::write(&path, &model_bytes).unwrap();

        // English runs ELECTRA cleanup and preserves streaming spacing.
        let en = lard_processor("en", &path);
        assert_eq!(en.process("Um, we should meet."), "We should meet.");
        assert_eq!(en.process(" Um, we should meet. "), " We should meet. ");
        // Per-recording non-English override skips ELECTRA cleanly.
        assert_eq!(
            en.process_recording("Um, we should meet.", None, false),
            "Um, we should meet."
        );

        // Explicit non-English languages never run DCL1; `auto` runs DCL1 only
        // on English text and leaves non-English untouched.
        for lang in ["fr", "de", "pt", "auto"] {
            let proc = lard_processor(lang, &path);
            assert_eq!(
                proc.process("Um, bonjour le monde."),
                "Um, bonjour le monde.",
                "ELECTRA DCL1 must not corrupt French for language {lang:?}"
            );
        }
        let auto_proc = lard_processor("auto", &path);
        assert_eq!(
            auto_proc.process("Um, we should meet."),
            "We should meet.",
            "ELECTRA DCL1 under language=auto should clean detected English"
        );
        assert_eq!(
            auto_proc.process_recording_with_detected_language(
                "Um, we should meet.",
                None,
                true,
                Some("fr"),
            ),
            "Um, we should meet.",
            "explicit non-English detected language overrides heuristic under auto"
        );

        // `problem_for` validates the DCL1 file without error for English and
        // `auto`/undeclared (runtime-gated by `is_english_text`), and reports
        // NotEnglish for explicit non-English.
        let cfg = crate::config::TextConfig {
            lard_disfluency: true,
            lard_model_path: Some(path.clone()),
            ..Default::default()
        };
        assert_eq!(crate::setup::lard::problem_for(&cfg, Some("en")), None);
        assert_eq!(crate::setup::lard::problem_for(&cfg, Some("auto")), None);
        assert_eq!(crate::setup::lard::problem_for(&cfg, None), None);
        assert!(matches!(
            crate::setup::lard::problem_for(&cfg, Some("fr")),
            Some(crate::setup::lard::Problem::NotEnglish(_))
        ));
    }

    #[test]
    fn electra_dcl2_model_is_multilingual_across_all_languages() {
        let model_bytes = super::electra_cleanup::tests::build_synthetic_dcl2(
            &[
                "[PAD]", "[UNK]", "[CLS]", "[SEP]", "Euh", "euh", "bonjour", "le", "monde", ",",
                ".", "えー", "今", "日", "。",
            ],
            &["Euh", "euh", "えー"],
            32,
            0.5,
        );
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cleanup-v2.bin");
        std::fs::write(&path, &model_bytes).unwrap();

        let cfg = crate::config::TextConfig {
            lard_disfluency: true,
            lard_model_path: Some(path.clone()),
            ..Default::default()
        };
        for lang in [None, Some("auto"), Some("en"), Some("fr"), Some("ja")] {
            assert_eq!(
                crate::setup::lard::problem_for(&cfg, lang),
                None,
                "DCL2 should never fail English-only check for {lang:?}"
            );
        }

        let fr = lard_processor("fr", &path);
        assert_eq!(fr.process("Euh, bonjour le monde."), "Bonjour le monde.");
        // Even with `english = false`, multilingual DCL2 runs!
        assert_eq!(
            fr.process_recording("Euh, bonjour le monde.", None, false),
            "Bonjour le monde."
        );

        let auto = lard_processor("auto", &path);
        assert_eq!(auto.process("Euh, bonjour le monde."), "Bonjour le monde.");
    }

    #[test]
    fn is_english_text_distinguishes_english_from_other_languages() {
        assert!(super::is_english_text(
            "We should meet at twenty five dollars."
        ));
        assert!(super::is_english_text("Please check this and let me know."));
        assert!(super::is_english_text("I'm ready to go now."));

        assert!(!super::is_english_text("Um, bonjour le monde."));
        assert!(!super::is_english_text(
            "Wir treffen uns heute nicht auf der Straße."
        ));
        assert!(!super::is_english_text("Por favor, dame una taza de café."));
        assert!(!super::is_english_text("Non sono sicuro di questo."));
        assert!(!super::is_english_text("开饭时间早上9点至下午5点。"));
        assert!(!super::is_english_text(""));
    }

    #[cfg(feature = "itn")]
    #[test]
    fn auto_language_gates_english_itn_without_corrupting_other_languages() {
        let cfg = crate::config::TextConfig {
            format_numbers: true,
            ..Default::default()
        };
        let auto = TextProcessor::new_for_language(&cfg, Some("auto"));
        assert_eq!(
            auto.process("I paid twenty five dollars for this."),
            "I paid $25 for this."
        );
        assert_eq!(
            auto.process("Je veux deux cents euros pour le café."),
            "Je veux deux cents euros pour le café."
        );
        // Explicit detected non-English also suppresses ITN under `auto`.
        assert_eq!(
            auto.process_recording_with_detected_language(
                "I paid twenty five dollars for this.",
                None,
                true,
                Some("de"),
            ),
            "I paid twenty five dollars for this."
        );
        // Explicit non-English config suppresses English ITN.
        let fr = TextProcessor::new_for_language(&cfg, Some("fr"));
        assert_eq!(
            fr.process("I paid twenty five dollars for this."),
            "I paid twenty five dollars for this."
        );
    }

    #[test]
    fn removing_a_sentence_opener_hands_on_its_capital() {
        assert_eq!(removal("[Hello] [world], hello world!"), "Hello world!");
        assert_eq!(removal("[The] the owl sat."), "The owl sat.");
        assert_eq!(
            removal("Okay. [I] [want] I want to go."),
            "Okay. I want to go."
        );
        assert_eq!(
            removal("[I] [need] [a] [flight][,] [no][,] I need a hotel"),
            "I need a hotel"
        );
        // Lower case stays lower case: plain CTC output has no capitals.
        assert_eq!(removal("[i] [want] i want to go"), "i want to go");
        // A capital in the middle of a sentence is a name, not an opener.
        assert_eq!(removal("so [I] I think so"), "so I think so");
    }

    #[test]
    fn removing_the_end_of_a_sentence_leaves_no_space_before_the_mark() {
        assert_eq!(
            removal("an old gray [owl]. The owl said"),
            "an old gray. The owl said"
        );
        assert_eq!(removal("We can go, [we] [can]."), "We can go.");
        assert_eq!(removal("Is that it [it]? Yes."), "Is that it? Yes.");
    }

    #[test]
    fn a_removed_word_takes_the_connector_that_closes_it() {
        assert_eq!(
            removal("I went to [the] [store], the store on Main Street"),
            "I went to the store on Main Street"
        );
        assert_eq!(
            removal("we could go, [we] [could], we could leave"),
            "we could go, we could leave"
        );
        assert_eq!(removal("(see [above], above)"), "(see above)");
    }

    /// A label on a punctuation mark alone used to delete the mark and the
    /// space after it, joining two words.
    #[test]
    fn a_labeled_punctuation_mark_is_not_removed() {
        for text in [
            "I need a flight[,] no, I need a hotel.",
            "It is done[.] No more.",
            "a push[-]to-talk tool",
            "Wait[.].. what",
        ] {
            assert_eq!(removal(text), text.replace(['[', ']'], ""));
        }
    }

    #[test]
    fn only_whole_words_are_removed() {
        for text in [
            "It costs [4].50 dollars",
            "[that]'s fine",
            "a [well]-known tool",
            "at [3]:30 today",
        ] {
            assert_eq!(removal(text), text.replace(['[', ']'], ""));
        }
        assert_eq!(removal("[That]['s] that's fine"), "That's fine");
        assert_eq!(
            removal("a [well][-][known] well-known tool"),
            "a well-known tool"
        );
    }

    #[test]
    fn a_sentence_the_model_labels_whole_is_kept() {
        assert_eq!(
            removal("It is done. [Good]. Good work."),
            "It is done. Good. Good work."
        );
        assert_eq!(removal("[No] [no] [no]"), "No no no");
        assert_eq!(removal("[Yes][.] [Yes] yes I can."), "Yes. Yes I can.");
    }

    #[test]
    fn removal_keeps_streaming_segment_separators() {
        assert_eq!(removal(" [I] [want] I want to go "), " I want to go ");
        assert_eq!(removal(" I want to go [go] "), " I want to go ");
        assert_eq!(removal(" nothing labeled "), " nothing labeled ");
    }

    /// #566: "um" is the masculine indefinite article in Portuguese, so the
    /// English filler list silently turned "Faça um commit" into
    /// "Faça commit" with nothing to tell the user why.
    #[test]
    fn portuguese_keeps_um() {
        let config = TextConfig {
            filter_filler_words: true,
            ..Default::default()
        };
        let pt = TextProcessor::new_for_language(&config, Some("pt"));
        assert_eq!(pt.process("Faça um commit"), "Faça um commit");

        // German uses it as a preposition; same protection.
        let de = TextProcessor::new_for_language(&config, Some("de"));
        assert_eq!(de.process("Gehen wir um die Ecke"), "Gehen wir um die Ecke");
    }

    /// The protection must not weaken English, where "um" is the canonical
    /// filler and removing it is the whole point of the feature.
    #[test]
    fn english_still_drops_um() {
        let config = TextConfig {
            filter_filler_words: true,
            ..Default::default()
        };
        let en = TextProcessor::new_for_language(&config, Some("en"));
        assert_eq!(en.process("so um let us commit"), "so let us commit");

        // Unknown or auto-detected language keeps the historical behaviour.
        let unknown = TextProcessor::new_for_language(&config, None);
        assert_eq!(unknown.process("so um let us commit"), "so let us commit");
    }

    /// An explicit list is the user's instruction, not our default, so it is
    /// honoured verbatim even where it collides.
    #[test]
    fn explicit_filler_list_is_not_narrowed() {
        let config = TextConfig {
            filter_filler_words: true,
            filler_words: vec!["um".to_string()],
            ..Default::default()
        };
        let pt = TextProcessor::new_for_language(&config, Some("pt"));
        assert_eq!(pt.process("Faça um commit"), "Faça commit");
    }

    /// Regional tags must resolve to their base language.
    #[test]
    fn regional_variants_resolve_to_base_language() {
        assert_eq!(filler_collisions(Some("pt-BR")), &["um"]);
        assert_eq!(filler_collisions(Some("pt_PT")), &["um"]);
        assert!(filler_collisions(Some("en-US")).is_empty());
    }
    use super::*;

    fn make_config(spoken_punctuation: bool, replacements: &[(&str, &str)]) -> TextConfig {
        TextConfig {
            spoken_punctuation,
            replacements: replacements
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
            smart_auto_submit: false,
            ..Default::default()
        }
    }

    fn make_config_with_submit(spoken_punctuation: bool) -> TextConfig {
        TextConfig {
            spoken_punctuation,
            replacements: HashMap::new(),
            smart_auto_submit: true,
            ..Default::default()
        }
    }

    /// #669/#581 regression gate: routing the streaming and transcribe-file
    /// paths through TextProcessor must not change what the batch path
    /// produces. Pins the exact output for a representative input that
    /// exercises replacements and spoken punctuation together.
    #[test]
    fn batch_pipeline_output_is_pinned() {
        let config = make_config(true, &[("vox type", "voxtype")]);
        let processor = TextProcessor::new(&config);

        assert_eq!(
            processor.process("hello comma I use vox type for dictation period"),
            "hello, I use voxtype for dictation."
        );
    }

    #[test]
    fn collapse_restarts_is_off_by_default() {
        let config = TextConfig::default();
        assert!(!config.collapse_restarts);
        let processor = TextProcessor::new(&config);
        let s = "in this migration? migration tool on the admin side?";
        assert_eq!(processor.process(s), s);
    }

    #[test]
    fn collapse_restarts_runs_in_the_pipeline_when_enabled() {
        let config = TextConfig {
            collapse_restarts: true,
            ..Default::default()
        };
        let processor = TextProcessor::new(&config);
        assert_eq!(
            processor.process("in this migration? migration tool on the admin side?"),
            "in this migration tool on the admin side?"
        );
    }

    #[test]
    fn restarts_see_boundaries_produced_by_spoken_punctuation() {
        // With spoken_punctuation on, the boundary arrives as the word
        // "period". Restart collapsing must run after the conversion or it
        // sees no boundary at all and does nothing.
        let config = TextConfig {
            collapse_restarts: true,
            spoken_punctuation: true,
            ..Default::default()
        };
        let processor = TextProcessor::new(&config);
        assert_eq!(
            processor.process(
                "are we looking at this migration period migration tool on the admin side period"
            ),
            "are we looking at this migration tool on the admin side."
        );
    }

    #[test]
    fn user_replacements_still_win_over_restart_collapsing() {
        // The user's rules run after restart collapsing, so they always get
        // the last word on the text.
        let mut config = TextConfig {
            collapse_restarts: true,
            ..Default::default()
        };
        config
            .replacements
            .insert("admin side".to_string(), "admin console".to_string());
        let processor = TextProcessor::new(&config);
        assert_eq!(
            processor.process("in this migration? migration tool on the admin side?"),
            "in this migration tool on the admin console?"
        );
    }

    #[test]
    fn test_spoken_punctuation_basic() {
        let config = make_config(true, &[]);
        let processor = TextProcessor::new(&config);

        assert_eq!(processor.process("hello period"), "hello.");
        assert_eq!(processor.process("hello comma world"), "hello, world");
        assert_eq!(processor.process("what question mark"), "what?");
    }

    #[test]
    fn test_spoken_punctuation_multi_word() {
        let config = make_config(true, &[]);
        let processor = TextProcessor::new(&config);

        assert_eq!(processor.process("open paren test close paren"), "(test)");
        assert_eq!(processor.process("hello exclamation mark"), "hello!");
    }

    #[test]
    fn test_spoken_punctuation_case_insensitive() {
        let config = make_config(true, &[]);
        let processor = TextProcessor::new(&config);

        assert_eq!(processor.process("hello PERIOD"), "hello.");
        assert_eq!(processor.process("hello Period"), "hello.");
    }

    #[test]
    fn test_word_replacements() {
        let config = make_config(false, &[("vox type", "voxtype")]);
        let processor = TextProcessor::new(&config);

        assert_eq!(
            processor.process("I use vox type for dictation"),
            "I use voxtype for dictation"
        );
    }

    #[test]
    fn test_word_replacements_case_insensitive() {
        let config = make_config(false, &[("rust", "Rust")]);
        let processor = TextProcessor::new(&config);

        assert_eq!(processor.process("I love RUST"), "I love Rust");
        assert_eq!(processor.process("rust is great"), "Rust is great");
    }

    #[test]
    fn test_word_replacements_keep_dollar_sign() {
        let config = make_config(
            false,
            &[
                ("my home", "$HOME"),
                ("five bucks", "$5"),
                ("one dollar", "$1"),
            ],
        );
        let processor = TextProcessor::new(&config);

        assert_eq!(processor.process("echo my home"), "echo $HOME");
        assert_eq!(processor.process("it costs five bucks"), "it costs $5");
        assert_eq!(processor.process("it costs one dollar"), "it costs $1");
    }

    #[test]
    fn test_disabled_processing() {
        let config = make_config(false, &[]);
        let processor = TextProcessor::new(&config);

        assert_eq!(processor.process("hello period"), "hello period");
    }

    #[test]
    fn test_combined_processing() {
        let config = make_config(true, &[("voxtype", "Voxtype")]);
        let processor = TextProcessor::new(&config);

        assert_eq!(processor.process("I use voxtype period"), "I use Voxtype.");
    }

    #[test]
    fn test_developer_punctuation() {
        let config = make_config(true, &[]);
        let processor = TextProcessor::new(&config);

        assert_eq!(
            processor.process("function open paren close paren"),
            "function()"
        );
        assert_eq!(
            processor.process("array open bracket close bracket"),
            "array[]"
        );
        assert_eq!(processor.process("hash include"), "#include");
        assert_eq!(processor.process("user at sign example"), "user@example");
    }

    #[test]
    fn french_keeps_its_space_before_high_punctuation() {
        // French typography requires a space before ? ! : ; - stripping it
        // is an error, the same language-blind class of bug as #566.
        let config = TextConfig {
            spoken_punctuation: true,
            ..Default::default()
        };
        let fr = TextProcessor::new_for_language(&config, Some("fr"));
        assert_eq!(fr.process("Bonjour ! Ça va ?"), "Bonjour ! Ça va ?");
        assert_eq!(
            fr.process("Attention : c'est important"),
            "Attention : c'est important"
        );
        // A space before a full stop or comma is still wrong in French.
        assert_eq!(fr.process("Bonjour , le monde ."), "Bonjour, le monde.");
    }

    #[test]
    fn english_still_closes_up_high_punctuation() {
        let config = TextConfig {
            spoken_punctuation: true,
            ..Default::default()
        };
        let en = TextProcessor::new_for_language(&config, Some("en"));
        assert_eq!(en.process("Hello ! How are you ?"), "Hello! How are you?");
        // And the language-agnostic constructor keeps English behaviour.
        let any = TextProcessor::new(&config);
        assert_eq!(any.process("Hello ! How are you ?"), "Hello! How are you?");
    }

    #[test]
    fn prose_parentheses_keep_their_leading_space() {
        // Gluing the space before "(" is a coding convention ("function(").
        // Applied to prose it produced "the result(see below)".
        let config = make_config(true, &[]);
        let processor = TextProcessor::new(&config);

        assert_eq!(
            processor.process("the result (see below) is fine"),
            "the result (see below) is fine"
        );
        assert_eq!(
            processor.process("we shipped it [finally] last week"),
            "we shipped it [finally] last week"
        );
    }

    #[test]
    fn engine_emitted_symbols_keep_their_spacing() {
        // Parakeet emits "$25" itself. The spoken-punctuation spacing pass
        // used to strip the space before any $, # or @, turning "it will
        // cost $25" into "cost$25".
        let config = make_config(true, &[]);
        let processor = TextProcessor::new(&config);

        assert_eq!(
            processor.process("It will cost $25 a month."),
            "It will cost $25 a month."
        );
        assert_eq!(
            processor.process("We have 50% coverage and #3 is open."),
            "We have 50% coverage and #3 is open."
        );
        assert_eq!(
            processor.process("Mail me at pete@tern.travel"),
            "Mail me at pete@tern.travel"
        );
    }

    #[test]
    fn test_newline_and_tab() {
        let config = make_config(true, &[]);
        let processor = TextProcessor::new(&config);

        assert_eq!(
            processor.process("line one new line line two"),
            "line one\nline two"
        );
        assert_eq!(processor.process("col one tab col two"), "col one\tcol two");
    }

    #[test]
    fn test_detect_submit_basic() {
        let config = make_config_with_submit(false);
        let processor = TextProcessor::new(&config);

        let (text, submit) = processor.detect_submit("hello world submit", None);
        assert_eq!(text, "hello world");
        assert!(submit);
    }

    #[test]
    fn test_detect_submit_with_period() {
        let config = make_config_with_submit(false);
        let processor = TextProcessor::new(&config);

        // spoken punctuation may add a period after "submit"
        let (text, submit) = processor.detect_submit("hello world submit.", None);
        assert_eq!(text, "hello world");
        assert!(submit);
    }

    #[test]
    fn test_detect_submit_with_exclamation() {
        let config = make_config_with_submit(false);
        let processor = TextProcessor::new(&config);

        let (text, submit) = processor.detect_submit("hello world submit!", None);
        assert_eq!(text, "hello world");
        assert!(submit);
    }

    #[test]
    fn test_detect_submit_uppercase() {
        let config = make_config_with_submit(false);
        let processor = TextProcessor::new(&config);

        let (text, submit) = processor.detect_submit("SUBMIT", None);
        assert_eq!(text, "");
        assert!(submit);
    }

    #[test]
    fn test_detect_submit_in_middle_no_match() {
        let config = make_config_with_submit(false);
        let processor = TextProcessor::new(&config);

        let (text, submit) = processor.detect_submit("Submit this please", None);
        assert_eq!(text, "Submit this please");
        assert!(!submit);
    }

    #[test]
    fn test_detect_submit_partial_word_no_match() {
        let config = make_config_with_submit(false);
        let processor = TextProcessor::new(&config);

        let (text, submit) = processor.detect_submit("submitted", None);
        assert_eq!(text, "submitted");
        assert!(!submit);
    }

    #[test]
    fn test_pipeline_spoken_punctuation_then_detect_submit() {
        // Simulates the full daemon pipeline: user says "hello world comma submit"
        // process() converts "comma" → "," then detect_submit() strips ", submit"
        let config = TextConfig {
            spoken_punctuation: true,
            replacements: HashMap::new(),
            smart_auto_submit: true,
            ..Default::default()
        };
        let processor = TextProcessor::new(&config);

        let processed = processor.process("hello world comma submit");
        let (text, submit) = processor.detect_submit(&processed, None);
        assert_eq!(text, "hello world");
        assert!(submit);
    }

    #[test]
    fn test_pipeline_spoken_punctuation_period_then_detect_submit() {
        // Simulates: user says "hello world period submit"
        // process() converts "period" → "." then detect_submit() strips " submit"
        // The period on the prior sentence is preserved.
        let config = TextConfig {
            spoken_punctuation: true,
            replacements: HashMap::new(),
            smart_auto_submit: true,
            ..Default::default()
        };
        let processor = TextProcessor::new(&config);

        let processed = processor.process("hello world period submit");
        let (text, submit) = processor.detect_submit(&processed, None);
        assert_eq!(text, "hello world.");
        assert!(submit);
    }

    #[test]
    fn test_detect_submit_strips_trailing_comma() {
        let config = make_config_with_submit(false);
        let processor = TextProcessor::new(&config);

        // "hello world, submit" - spoken punctuation may produce a comma before
        // "submit"; the dangling comma should be stripped from the result.
        let (text, submit) = processor.detect_submit("hello world, submit", None);
        assert_eq!(text, "hello world");
        assert!(submit);
    }

    #[test]
    fn test_detect_submit_strips_trailing_semicolon() {
        let config = make_config_with_submit(false);
        let processor = TextProcessor::new(&config);

        let (text, submit) = processor.detect_submit("hello world; submit", None);
        assert_eq!(text, "hello world");
        assert!(submit);
    }

    #[test]
    fn test_detect_submit_preserves_trailing_period() {
        let config = make_config_with_submit(false);
        let processor = TextProcessor::new(&config);

        // A sentence ending in ". submit" should keep the period on the prior sentence.
        let (text, submit) = processor.detect_submit("hello world. submit", None);
        assert_eq!(text, "hello world.");
        assert!(submit);
    }

    #[test]
    fn test_detect_submit_hyphenated_prefix_no_match() {
        let config = make_config_with_submit(false);
        let processor = TextProcessor::new(&config);

        // "pre-submit" ends with "submit" but hyphen is not a word boundary we
        // accept: saying "I need to pre-submit" should not fire auto-submit.
        let (text, submit) = processor.detect_submit("I need to pre-submit", None);
        assert_eq!(text, "I need to pre-submit");
        assert!(!submit);
    }

    #[test]
    fn test_detect_submit_disabled() {
        let config = make_config(false, &[]);
        let processor = TextProcessor::new(&config);

        let (text, submit) = processor.detect_submit("hello world submit", None);
        assert_eq!(text, "hello world submit");
        assert!(!submit);
    }

    #[test]
    fn test_detect_submit_cli_override_enable() {
        // Config has smart_auto_submit=false, but CLI forces it on
        let config = make_config(false, &[]);
        let processor = TextProcessor::new(&config);

        let (text, submit) = processor.detect_submit("hello world submit", Some(true));
        assert_eq!(text, "hello world");
        assert!(submit);
    }

    #[test]
    fn test_detect_submit_cli_override_disable() {
        // Config has smart_auto_submit=true, but CLI forces it off
        let config = make_config_with_submit(false);
        let processor = TextProcessor::new(&config);

        let (text, submit) = processor.detect_submit("hello world submit", Some(false));
        assert_eq!(text, "hello world submit");
        assert!(!submit);
    }

    #[test]
    fn test_replacements_match_spoken_words_before_punctuation() {
        // "slash pr" should match the replacement before "slash" is converted to "/"
        let config = make_config(true, &[("slash pr", "/pr")]);
        let processor = TextProcessor::new(&config);

        assert_eq!(processor.process("slash pr"), "/pr");
    }

    #[test]
    fn test_replacements_with_multiple_spoken_punctuation_words() {
        // "dash dash" should match the replacement before each "dash" is converted to "-"
        let config = make_config(true, &[("dash dash", "--")]);
        let processor = TextProcessor::new(&config);

        assert_eq!(processor.process("dash dash"), "--");
    }

    fn make_filler_config(enabled: bool, words: Option<Vec<&str>>) -> TextConfig {
        let filler_words = match words {
            Some(words) => words.into_iter().map(String::from).collect(),
            None => TextConfig::default().filler_words,
        };
        TextConfig {
            filter_filler_words: enabled,
            filler_words,
            ..Default::default()
        }
    }

    #[test]
    fn test_filler_filter_enabled_by_default() {
        // Filler-word filtering ships on by default. Existing users who want
        // the old behavior must opt out via `filter_filler_words = false`.
        let config = TextConfig::default();
        assert!(config.filter_filler_words);

        let processor = TextProcessor::new(&config);
        assert_eq!(processor.process("um hello"), "hello");
    }

    #[test]
    fn test_filler_filter_default_list() {
        // Sanity-check the documented default list.
        let config = TextConfig::default();
        assert_eq!(
            config.filler_words,
            vec!["uh", "um", "er", "ah", "eh", "hmm", "hm", "mm", "mhm"]
        );
    }

    #[test]
    fn test_filler_filter_enabled_basic() {
        let config = make_filler_config(true, None);
        let processor = TextProcessor::new(&config);

        assert_eq!(processor.process("um hello world"), "hello world");
        assert_eq!(processor.process("hello uh world"), "hello world");
        assert_eq!(processor.process("hello world um"), "hello world");
    }

    #[test]
    fn test_filler_filter_case_insensitive() {
        let config = make_filler_config(true, None);
        let processor = TextProcessor::new(&config);

        // A capitalized filler started the sentence, so the next word now does.
        assert_eq!(processor.process("UM hello"), "Hello");
        assert_eq!(processor.process("Um hello"), "Hello");
        assert_eq!(processor.process("Hmm I see"), "I see");
    }

    /// The punctuation a removed filler leaves behind, from real Whisper
    /// output (Kokoro clips through small.en) plus the edges around it.
    #[test]
    fn test_filler_removal_leaves_clean_punctuation() {
        let config = make_filler_config(true, None);
        let processor = TextProcessor::new(&config);

        let cases = [
            // A sentence-initial filler after a full stop used to leave ".,"
            // and a lowercase sentence.
            (
                "It costs $25 a month. Um, starting at 3:30 p.m. on Friday.",
                "It costs $25 a month. Starting at 3:30 p.m. on Friday.",
            ),
            // Commas Whisper put around a mid-sentence hesitation both go.
            (
                "One of the things we need is, um, more testing.",
                "One of the things we need is more testing.",
            ),
            // Start and end of the text.
            ("Um, so we ship it.", "So we ship it."),
            ("We ship it, uh", "We ship it"),
            ("We ship it, uh.", "We ship it."),
            // Before a question mark.
            ("Can you send it, um?", "Can you send it?"),
            ("Is it ready um?", "Is it ready?"),
            // Chains of fillers.
            ("Uh, um, we should ship.", "We should ship."),
            ("It is, uh, um, done.", "It is done."),
            ("Done. Uh, um, next item.", "Done. Next item."),
            // Commas that did real work stay as one.
            ("Well, um, I think so.", "Well, I think so."),
            (
                "We need eggs, um, milk, and bread.",
                "We need eggs, milk, and bread.",
            ),
            // A lowercase filler mid-sentence changes no capitals.
            ("we should um ship it", "we should ship it"),
            ("Done. um next item.", "Done. next item."),
            // Closing quote before the sentence start.
            (
                "He said \"done.\" Um, then left.",
                "He said \"done.\" Then left.",
            ),
        ];
        for (input, expected) in cases {
            assert_eq!(processor.process(input), expected, "input: {input:?}");
        }
    }

    #[test]
    fn test_filler_removal_without_fillers_changes_nothing() {
        let config = make_filler_config(true, None);
        let processor = TextProcessor::new(&config);

        for text in [
            "It costs $25 a month. Starting at 3:30 p.m. on Friday.",
            "Use e.g., this one. Then, that one!",
            "Well, I think so.",
            "summer, umbrella; erase: done.",
        ] {
            assert_eq!(processor.process(text), text);
        }
    }

    #[test]
    fn test_filler_removal_with_custom_non_english_fillers() {
        let config = make_filler_config(true, Some(vec!["euh", "bah"]));
        let processor = TextProcessor::new(&config);

        assert_eq!(
            processor.process("C'est prêt. Euh, on livre demain."),
            "C'est prêt. On livre demain."
        );
        assert_eq!(
            processor.process("Il faut, bah, plus de tests."),
            "Il faut plus de tests."
        );
    }

    #[test]
    fn filler_filter_catches_held_fillers() {
        // The case users actually report: a drawn-out filler while thinking.
        let config = make_filler_config(true, None);
        let processor = TextProcessor::new(&config);

        assert_eq!(processor.process("uhhhh hello world"), "hello world");
        assert_eq!(processor.process("ummm hello world"), "hello world");
        assert_eq!(processor.process("uhh ok then"), "ok then");
        assert_eq!(processor.process("hmmm let me think"), "let me think");
        assert_eq!(processor.process("well ahhh I see"), "well I see");
    }

    #[test]
    fn elongation_does_not_swallow_real_words() {
        let config = make_filler_config(true, None);
        let processor = TextProcessor::new(&config);

        // "er" stays exact: to err is human.
        assert_eq!(processor.process("to err is human"), "to err is human");
        // The classic boundary cases still hold with elongation enabled.
        assert_eq!(processor.process("an umbrella"), "an umbrella");
        assert_eq!(
            processor.process("summer hummingbird"),
            "summer hummingbird"
        );
        assert_eq!(processor.process("ahead of time"), "ahead of time");
    }

    #[test]
    fn test_filler_filter_respects_word_boundaries() {
        // The classic edge case: "um" inside "umbrella" must not be removed.
        let config = make_filler_config(true, None);
        let processor = TextProcessor::new(&config);

        assert_eq!(processor.process("umbrella"), "umbrella");
        assert_eq!(processor.process("an umbrella"), "an umbrella");
        assert_eq!(processor.process("summer"), "summer");
        assert_eq!(processor.process("hummingbird"), "hummingbird");
        assert_eq!(processor.process("erase the file"), "erase the file");
    }

    #[test]
    fn test_filler_filter_punctuation_cleanup_mid_sentence() {
        let config = make_filler_config(true, None);
        let processor = TextProcessor::new(&config);

        // The canonical example from the brief.
        assert_eq!(processor.process("Well, um, I think"), "Well, I think");
    }

    #[test]
    fn test_filler_filter_punctuation_cleanup_start() {
        let config = make_filler_config(true, None);
        let processor = TextProcessor::new(&config);

        assert_eq!(processor.process("um, hello world"), "hello world");
        assert_eq!(processor.process("uh hello world"), "hello world");
    }

    #[test]
    fn test_filler_filter_punctuation_cleanup_end() {
        let config = make_filler_config(true, None);
        let processor = TextProcessor::new(&config);

        assert_eq!(processor.process("hello world, um"), "hello world");
        assert_eq!(processor.process("hello world, uh."), "hello world.");
    }

    #[test]
    fn test_filler_filter_back_to_back_fillers() {
        let config = make_filler_config(true, None);
        let processor = TextProcessor::new(&config);

        assert_eq!(processor.process("um uh hello"), "hello");
        // Back-to-back fillers between commas collapse to a single comma:
        // "hello [um], [uh], world" -> "hello, world". This matches the
        // canonical "Well, um, I think" -> "Well, I think" treatment.
        assert_eq!(processor.process("hello um, uh, world"), "hello, world");
        assert_eq!(processor.process("um, uh, well"), "well");
    }

    #[test]
    fn test_filler_filter_preserves_sentence_punctuation() {
        let config = make_filler_config(true, None);
        let processor = TextProcessor::new(&config);

        // Sentence-final punctuation must survive even when a filler sits
        // immediately before it.
        assert_eq!(processor.process("hello um."), "hello.");
        assert_eq!(processor.process("hello um!"), "hello!");
        assert_eq!(processor.process("hello um?"), "hello?");
    }

    #[test]
    fn test_filler_filter_custom_list() {
        // Override the default list. "um" should now be preserved while
        // "like" and "you know" are stripped.
        let config = make_filler_config(true, Some(vec!["like", "you know"]));
        let processor = TextProcessor::new(&config);

        assert_eq!(processor.process("um like hello"), "um hello");
        assert_eq!(processor.process("hello you know world"), "hello world");
    }

    #[test]
    fn test_filler_filter_empty_list_is_noop() {
        // An empty list with the flag enabled should leave text untouched
        // rather than panic when building the regex.
        let config = make_filler_config(true, Some(vec![]));
        let processor = TextProcessor::new(&config);

        assert_eq!(processor.process("um hello"), "um hello");
    }

    #[test]
    fn test_filler_filter_runs_before_replacements() {
        // If a user maps "uh" to "uhhh" via word_replacements, the filler
        // filter strips "uh" first, so the replacement sees clean input.
        let mut config = make_filler_config(true, None);
        config
            .replacements
            .insert("hello".to_string(), "HELLO".to_string());
        let processor = TextProcessor::new(&config);

        assert_eq!(processor.process("um hello uh world"), "HELLO world");
    }

    #[test]
    fn test_filler_filter_with_spoken_punctuation() {
        // Pipeline interaction: filler is removed first, then "period" -> ".".
        let mut config = make_filler_config(true, None);
        config.spoken_punctuation = true;
        let processor = TextProcessor::new(&config);

        assert_eq!(processor.process("well um I think period"), "well I think.");
    }

    /// SenseVoice's GGUF arrives with transcribe.cpp's ITN already applied:
    /// cased, punctuated, numbers as digits. With every cleanup stage that
    /// could redo that work turned on, the daemon's processor must hand the
    /// text back as the engine wrote it.
    #[test]
    fn gguf_sensevoice_itn_output_is_not_normalized_twice() {
        let mut config = engine_config(
            crate::config::TranscriptionEngine::Gguf,
            "SenseVoiceSmall-Q8_0.gguf",
        );
        config.text.punctuation_casing = true;
        config.text.format_numbers = true;
        config.text.repair_sentence_breaks = true;
        config.text.collapse_restarts = true;
        let processor =
            super::TextProcessor::new_for_config(&config.text, config.text_language(), &config);
        for s in [
            "And so my fellow Americans ask not what your country can do for you, ask what you can do for your country.",
            "However, due to the slow communication channels, styles in the West could lag behind by 25 to 30 years.",
            "开饭时间早上9点至下午5点。",
            "うちの中学は弁当制で持っていきない場合は50円の学校販売のパンを買う。",
        ] {
            assert_eq!(processor.process(s), s);
        }
    }

    #[test]
    fn spoken_punctuation_drops_whisper_commas_and_duplicate_periods() {
        let config = make_config(true, &[]);
        let processor = TextProcessor::new(&config);

        assert_eq!(
            processor.process("Hello, period, period, period, lol."),
            "Hello... Lol."
        );
        assert_eq!(
            processor.process("Hello, comma, world, period."),
            "Hello, world."
        );
        assert_eq!(
            processor.process("Are you coming, question mark."),
            "Are you coming?"
        );
        // Ordinary punctuation without spoken words stays intact.
        assert_eq!(processor.process("Wait... really?"), "Wait... really?");
    }

    #[test]
    fn strip_model_punctuation_keeps_only_spoken_punctuation() {
        let config = TextConfig {
            strip_model_punctuation: true,
            ..make_config(true, &[])
        };
        let tp = TextProcessor::new(&config);

        assert_eq!(
            tp.process("Hello, how are you? Fine. Thanks comma Pat period"),
            "Hello how are you Fine Thanks, Pat."
        );
        // Punctuation inside a token is part of it, not a sentence mark.
        assert_eq!(
            tp.process("Version 3.5 ships at 10:30."),
            "Version 3.5 ships at 10:30"
        );
        // What the model types for a spoken word is replaced, not stripped.
        assert_eq!(tp.process("Wait, question mark."), "Wait?");
    }

    #[test]
    fn strip_model_punctuation_keeps_replacement_output() {
        let config = TextConfig {
            strip_model_punctuation: true,
            ..make_config(false, &[("sign off", "Cheers.")])
        };
        let tp = TextProcessor::new(&config);
        assert_eq!(tp.process("Thanks. Sign off."), "Thanks Cheers.");
    }

    #[test]
    fn model_punctuation_is_kept_by_default() {
        let tp = TextProcessor::new(&make_config(false, &[]));
        assert_eq!(tp.process("Hello, world."), "Hello, world.");
    }

    #[test]
    fn test_spoken_punctuation_absorbs_engine_punctuation() {
        let config = make_config(true, &[]);
        let processor = TextProcessor::new(&config);

        assert_eq!(
            processor.process(
                "Hello World Full Stop. This is a really lovely piece of software. Full stop."
            ),
            "Hello World. This is a really lovely piece of software."
        );
    }

    #[test]
    fn test_spoken_punctuation_absorbs_a_connector_before_a_terminator() {
        let config = make_config(true, &[]);
        let processor = TextProcessor::new(&config);

        assert_eq!(
            processor.process(
                "Hello world, full stop. this is a really lovely piece of software, full stop."
            ),
            "Hello world. This is a really lovely piece of software."
        );
    }

    #[test]
    fn test_spoken_terminator_capitalises_the_next_sentence() {
        let config = make_config(true, &[]);
        let processor = TextProcessor::new(&config);

        assert_eq!(
            processor.process("one thing period another thing"),
            "one thing. Another thing"
        );
        // An opening symbol between the terminator and the next word is
        // passed over.
        assert_eq!(
            processor.process("one thing full stop \"another thing\""),
            "one thing. \"Another thing\""
        );
        // Casing elsewhere in the engine's text is left alone.
        assert_eq!(
            processor.process("one thing. another thing"),
            "one thing. another thing"
        );
    }

    #[test]
    fn test_spoken_punctuation_period_absorbs_engine_punctuation() {
        let config = make_config(true, &[]);
        let processor = TextProcessor::new(&config);

        assert_eq!(processor.process("Stop period. Next"), "Stop. Next");
    }

    #[test]
    fn test_spoken_punctuation_words_in_sequence_keep_both_symbols() {
        let config = make_config(true, &[]);
        let processor = TextProcessor::new(&config);

        // Each phrase absorbs only the character touching it, so dictating two
        // punctuation words in a row still produces both symbols.
        assert_eq!(processor.process("full stop comma"), ".,");
        assert_eq!(processor.process("Full stop. Comma."), ".,");
    }

    #[test]
    fn test_bare_quote_and_unquote_are_not_converted() {
        let config = make_config(true, &[]);
        let processor = TextProcessor::new(&config);

        assert_eq!(
            processor.process("get a quote for the job"),
            "get a quote for the job"
        );
        assert_eq!(processor.process("unquote"), "unquote");
        // "double quote" still converts on its own.
        assert_eq!(processor.process("a double quote b"), "a \" b");
    }

    #[test]
    fn test_spoken_punctuation_absorbs_decoration_around_each_phrase() {
        let config = make_config(true, &[]);
        let processor = TextProcessor::new(&config);

        // (raw engine output, typed text)
        let cases = [
            // The engine ended the sentence before the dictated terminator.
            ("Hello world. Full stop.", "Hello world."),
            // A connector before a symbol that attaches to the word before it.
            ("world, comma next", "world, next"),
            ("world, colon next", "world: next"),
            ("close paren.", ")"),
            // A free-standing symbol drops only the decoration after it.
            ("new line.", "\n"),
            ("hash.", "#"),
            // The engine's own sentence end survives before a free-standing
            // symbol.
            ("Hello world. New line", "Hello world.\n"),
        ];
        for (input, expected) in cases {
            assert_eq!(processor.process(input), expected, "input: {input:?}");
        }
    }

    /// Feed `deltas` the way a streaming session does: process the stable
    /// prefix after each one, then everything at the end. Fails if text
    /// already at the cursor would have to be taken back.
    fn stream_through(tp: &TextProcessor, deltas: &[&str]) -> String {
        let mut source = String::new();
        let mut typed = String::new();
        for delta in deltas {
            source.push_str(delta);
            let wanted = tp.process(&source[..tp.stable_prefix_len(&source)]);
            assert!(
                wanted.starts_with(&typed),
                "{deltas:?}: typed {typed:?}, then processing wanted {wanted:?}"
            );
            typed = wanted;
        }
        let all = tp.process(&source);
        assert!(
            all.starts_with(&typed),
            "{deltas:?}: typed {typed:?}, but the whole transcript is {all:?}"
        );
        all
    }

    #[test]
    fn stable_prefix_is_everything_when_nothing_could_match() {
        let config = TextConfig {
            filter_filler_words: false,
            ..make_config(false, &[])
        };
        let tp = TextProcessor::new(&config);
        assert_eq!(tp.stable_prefix_len("Hello com"), "Hello com".len());
    }

    #[test]
    fn stable_prefix_holds_back_a_phrase_still_arriving() {
        let tp = TextProcessor::new(&make_config(true, &[("fox type", "voxtype")]));
        let held = |text: &'static str| &text[tp.stable_prefix_len(text)..];

        assert_eq!(held("Hello com"), " com");
        assert_eq!(held("Hello comma"), " comma"); // could still be "commas"
        assert_eq!(held("Is it done question"), " question");
        assert_eq!(held("I use fox"), " fox");
        assert_eq!(held("Hello world"), "");
        assert_eq!(held("The command"), "");
        assert_eq!(held("Hello comma how"), "");
    }

    #[test]
    fn stable_prefix_does_not_split_a_whole_match() {
        // "sign of" might become the replacement "sign off", but cutting
        // there would split "dollar sign" from its first word.
        let tp = TextProcessor::new(&make_config(true, &[("sign off", "bye")]));
        let text = "pay dollar sign of";
        assert_eq!(&text[..tp.stable_prefix_len(text)], "pay");
    }

    #[test]
    fn streamed_phrases_split_across_chunks_still_convert() {
        let tp = TextProcessor::new(&make_config(true, &[("fox type", "voxtype")]));

        assert_eq!(
            stream_through(
                &tp,
                &["Hello", " com", "ma how", " are you", " question", " mark"]
            ),
            "Hello, how are you?"
        );
        assert_eq!(
            stream_through(&tp, &["I use fox", " type", " daily period"]),
            "I use voxtype daily."
        );
        assert_eq!(
            stream_through(&tp, &["um", " so new", " line next"]),
            "so\nnext"
        );
        assert_eq!(
            stream_through(&tp, &["The command", " works"]),
            "The command works"
        );
    }

    /// Every way of splitting a transcript into two or three chunks must
    /// type the same text as batch processing, without taking any back.
    #[test]
    fn streaming_matches_batch_for_every_split() {
        let tp = TextProcessor::new(&make_config(true, &[("fox type", "voxtype")]));
        for transcript in [
            "Hello comma how are you question mark",
            "um I use fox type at sign home new line Thanks, Pat.",
        ] {
            let batch = tp.process(transcript);
            let cuts: Vec<usize> = transcript.char_indices().map(|(i, _)| i).skip(1).collect();
            for (n, &a) in cuts.iter().enumerate() {
                let (first, rest) = transcript.split_at(a);
                assert_eq!(stream_through(&tp, &[first, rest]), batch);
                for &b in &cuts[n + 1..] {
                    let (second, third) = rest.split_at(b - a);
                    assert_eq!(stream_through(&tp, &[first, second, third]), batch);
                }
            }
        }
    }
}
