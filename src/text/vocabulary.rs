//! Conservative post-hoc spelling correction for the top-level and
//! profile vocabularies.
//!
//! Combines exact normalized matching, Double Metaphone + Levenshtein, and
//! confusion-weighted phonetic edit distance (doubled-letter squashing,
//! confusable phonetic groups, and 1–3 word spans ported from
//! `omarchy-dictation`'s `words.c`).
//!
//! Follow-up: `words.c` also pairs candidate spans with an acoustic
//! log-probability rescorer (`revise`); adding that rescorer is deferred until
//! `voxasr` exposes a forced-alignment / transcript log-probability scoring
//! hook.

use crate::config::{Config, VocabularyConfig};
use regex::Regex;
use rphonetic::{DoubleMetaphone, Encoder};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

struct ProfileVocabulary {
    own: ReloadingVocabulary,
    merged: Option<Vocabulary>,
    synced_global_generation: u64,
}

/// The vocabularies recordings use: the top-level `[vocabulary]`, and for each
/// profile with a vocabulary of its own, the top-level terms followed by the
/// profile's. Both reload their `terms_file` on mtime change at recording
/// start (#1194).
pub struct Vocabularies {
    global: Option<ReloadingVocabulary>,
    global_generation: u64,
    profiles: HashMap<String, ProfileVocabulary>,
}

impl Vocabularies {
    /// Load every vocabulary `config` names. An unreadable `terms_file` logs a
    /// warning and disables only file terms while keeping inline terms active.
    pub fn load(config: &Config) -> Self {
        let global = if config.vocabulary.is_configured() {
            let (reloading, error) = ReloadingVocabulary::load(&config.vocabulary);
            if let Some(error) = error {
                tracing::warn!(%error, "Global vocabulary terms_file unavailable");
            }
            Some(reloading)
        } else {
            None
        };
        let global_vocab = global.as_ref().and_then(ReloadingVocabulary::vocabulary);

        let profiles = config
            .profiles
            .iter()
            .filter(|(_, profile)| profile.vocabulary.is_configured())
            .map(|(name, profile)| {
                let (own, error) = ReloadingVocabulary::load(&profile.vocabulary);
                if let Some(error) = error {
                    tracing::warn!(
                        profile = %name,
                        %error,
                        "Profile vocabulary terms_file unavailable"
                    );
                }
                let merged = merge_vocabularies(global_vocab, own.vocabulary());
                (
                    name.clone(),
                    ProfileVocabulary {
                        own,
                        merged,
                        synced_global_generation: 0,
                    },
                )
            })
            .collect();

        Self {
            global,
            global_generation: 0,
            profiles,
        }
    }

    /// Reload the global `terms_file` (if configured) and the active profile's
    /// `terms_file` (if `profile` has one) when either changed on disk (#1194).
    /// Unrelated profiles are not `stat`'d or reloaded.
    pub fn refresh_for_profile(&mut self, profile: Option<&str>) {
        if let Some(global) = &mut self.global {
            match global.refresh() {
                Ok(true) => {
                    self.global_generation += 1;
                    tracing::info!("Reloaded global vocabulary terms_file");
                }
                Ok(false) => {}
                Err(error) => {
                    tracing::warn!(
                        %error,
                        "Failed to reload global vocabulary terms_file; keeping previous terms"
                    );
                }
            }
        }

        if let Some(name) = profile {
            if let Some(entry) = self.profiles.get_mut(name) {
                let own_changed = match entry.own.refresh() {
                    Ok(true) => {
                        tracing::info!(profile = %name, "Reloaded profile vocabulary terms_file");
                        true
                    }
                    Ok(false) => false,
                    Err(error) => {
                        tracing::warn!(
                            profile = %name,
                            %error,
                            "Failed to reload profile vocabulary terms_file; keeping previous terms"
                        );
                        false
                    }
                };
                if own_changed || entry.synced_global_generation != self.global_generation {
                    let global_vocab = self
                        .global
                        .as_ref()
                        .and_then(ReloadingVocabulary::vocabulary);
                    entry.merged = merge_vocabularies(global_vocab, entry.own.vocabulary());
                    entry.synced_global_generation = self.global_generation;
                }
            }
        }
    }

    /// The vocabulary of a recording with `profile`: the profile's, which
    /// starts with the top-level terms, or else the top-level one.
    pub fn for_profile(&self, profile: Option<&str>) -> Option<&Vocabulary> {
        if let Some(entry) = profile.and_then(|name| self.profiles.get(name)) {
            entry.merged.as_ref()
        } else {
            self.global
                .as_ref()
                .and_then(ReloadingVocabulary::vocabulary)
        }
    }
}

/// Prepared vocabulary. Empty, repeated or invalid entries are ignored.
pub struct Vocabulary {
    terms: Vec<Term>,
    word_re: Regex,
}

struct Term {
    display: String,
    letters: String,
    squashed: String,
    words: usize,
    primary: String,
    alternate: String,
}

impl Vocabulary {
    /// Load inline terms and an optional JSON terms file. A terms file
    /// written `~/...` is read from the home directory.
    pub fn load(config: &VocabularyConfig) -> Result<Self, VocabularyLoadError> {
        read_terms(config).map(Self::from_terms)
    }

    /// The vocabulary of the top-level `[vocabulary]` table `config`: `None`
    /// when it holds no terms or names a terms file that cannot be read
    /// (logged).
    pub fn global(config: &VocabularyConfig) -> Option<Self> {
        if !config.is_configured() {
            return None;
        }
        match Self::load(config) {
            Ok(vocabulary) if !vocabulary.terms.is_empty() => Some(vocabulary),
            Ok(_) => None,
            Err(error) => {
                tracing::warn!(%error, "Global vocabulary disabled");
                None
            }
        }
    }

    fn from_terms(terms: Vec<String>) -> Self {
        let encoder = phonetic_encoder();
        let mut seen = HashSet::new();
        let terms = terms
            .into_iter()
            .filter_map(|display| {
                let display = display.trim().to_string();
                let letters = letters_only(&display);
                if letters.is_empty() || !seen.insert(letters.clone()) {
                    return None;
                }
                let words = display.split_whitespace().count().max(1);
                let squashed = squash_phonetic(&display);
                Some(Term {
                    primary: encoder.encode(&letters),
                    alternate: encoder.encode_alternate(&letters),
                    display,
                    letters,
                    squashed,
                    words,
                })
            })
            .collect();
        Self {
            terms,
            word_re: Regex::new(r"[\p{L}\p{N}]+(?:['’][\p{L}\p{N}]+)?")
                .expect("BUG: vocabulary token regex must compile"),
        }
    }

    /// Canonical terms, in configured order, for backend-native biasing.
    pub fn terms(&self) -> impl Iterator<Item = &str> {
        self.terms.iter().map(|term| term.display.as_str())
    }

    /// Correct unambiguous phonetic near-matches while preserving punctuation.
    pub fn correct(&self, text: &str) -> String {
        if self.terms.is_empty() {
            return text.to_string();
        }
        let tokens: Vec<_> = self.word_re.find_iter(text).collect();
        let encoder = phonetic_encoder();
        let mut edits = Vec::new();

        for start in 0..tokens.len() {
            let mut matches: Vec<(usize, usize, &str)> = Vec::new();
            for term in &self.terms {
                let min_words = term.words.saturating_sub(1).max(1);
                // Allow up to 3 words even for single-word terms so ASR splits
                // like "oh mar key" -> "Omarchy" or "hi per land" -> "Hyprland"
                // can match, provided the tokens are only separated by spaces,
                // hyphens, or apostrophes (never across clause punctuation).
                let max_words = (term.words + 1).max(3);
                // Pick at most one best span per `(start, term)` so a fuzzy
                // shorter/longer span never collides with an exact match for
                // the same term, while different terms that both match still
                // tie-break to no edit.
                let mut best_for_term: Option<(f32, usize, usize)> = None;
                for count in min_words..=max_words {
                    let Some(last) = tokens.get(start + count - 1) else {
                        continue;
                    };
                    if count > 1 && !span_joins_cleanly(text, &tokens[start..start + count]) {
                        continue;
                    }
                    let first = tokens[start];
                    let candidate = &text[first.start()..last.end()];
                    if protected(text, first.start(), last.end()) {
                        continue;
                    }
                    if candidate
                        .chars()
                        .any(|character| character.is_alphabetic() && !character.is_ascii())
                    {
                        continue;
                    }
                    let letters = letters_only(candidate);
                    let score = if letters.eq_ignore_ascii_case(&term.letters) {
                        Some(0.0_f32)
                    } else if term.letters.len() <= 5 || common_word(&letters) {
                        None
                    } else {
                        let distance = strsim::levenshtein(&letters, &term.letters);
                        let limit = if term.letters.len() == 6 {
                            1
                        } else {
                            (term.letters.len() / 4).max(1)
                        };
                        let dm_score = if distance <= limit {
                            let primary = encoder.encode(&letters);
                            let alternate = encoder.encode_alternate(&letters);
                            phonetic_match(&primary, &alternate, term).then(|| {
                                distance as f32 / letters.len().max(term.letters.len()) as f32
                            })
                        } else {
                            None
                        };
                        let confusion_score = phonetic_confusion_score(
                            text,
                            &tokens[start..start + count],
                            candidate,
                            &letters,
                            term,
                        );
                        match (dm_score, confusion_score) {
                            (Some(a), Some(b)) => Some(a.min(b)),
                            (Some(a), None) | (None, Some(a)) => Some(a),
                            (None, None) => None,
                        }
                    };

                    if let Some(score) = score {
                        let replace = match best_for_term {
                            None => true,
                            Some((best_score, _, _)) => score < best_score,
                        };
                        if replace {
                            best_for_term = Some((score, first.start(), last.end()));
                        }
                    }
                }
                if let Some((_, from, to)) = best_for_term {
                    matches.push((from, to, &term.display));
                }
            }
            matches.sort_unstable_by_key(|(from, to, _)| (*from, *to));
            matches.dedup_by_key(|(from, to, term)| (*from, *to, *term));
            if matches.len() == 1 {
                edits.push(matches[0]);
            }
        }

        edits.sort_unstable_by_key(|(from, to, _)| (*from, std::cmp::Reverse(*to)));
        let mut last_end = 0;
        edits.retain(|(from, to, _)| {
            if *from < last_end {
                false
            } else {
                last_end = *to;
                true
            }
        });
        let mut output = text.to_string();
        for (from, to, replacement) in edits.into_iter().rev() {
            output.replace_range(from..to, replacement);
        }
        output
    }
}

fn expand_terms_path(configured: &Path) -> PathBuf {
    configured
        .to_str()
        .map_or_else(|| configured.to_path_buf(), crate::llm::expand_home)
}

/// Inline terms, then those of the JSON terms file, as configured. A terms
/// file written `~/...` is read from the home directory.
fn read_terms(config: &VocabularyConfig) -> Result<Vec<String>, VocabularyLoadError> {
    let mut terms = config.terms.clone();
    if let Some(configured) = &config.terms_file {
        let path = expand_terms_path(configured);
        terms.extend(read_terms_file(&path)?);
    }
    Ok(terms)
}

fn merge_vocabularies(
    global: Option<&Vocabulary>,
    profile: Option<&Vocabulary>,
) -> Option<Vocabulary> {
    let terms: Vec<String> = global
        .into_iter()
        .flat_map(Vocabulary::terms)
        .chain(profile.into_iter().flat_map(Vocabulary::terms))
        .map(str::to_string)
        .collect();
    if terms.is_empty() {
        return None;
    }
    let vocabulary = Vocabulary::from_terms(terms);
    (!vocabulary.terms.is_empty()).then_some(vocabulary)
}

fn letters_only(value: &str) -> String {
    value
        .chars()
        .filter(|c| c.is_ascii_alphabetic())
        .flat_map(char::to_lowercase)
        .collect()
}

fn protected(text: &str, from: usize, to: usize) -> bool {
    let start = text[..from]
        .rfind(char::is_whitespace)
        .map_or(0, |index| index + 1);
    let end = text[to..]
        .find(char::is_whitespace)
        .map_or(text.len(), |index| to + index);
    text[start..end].contains(['@', '/', '\\'])
}

/// Confusable phonetic letter groups from `omarchy-dictation`'s `words.c`.
/// Substitutions within a group cost `0.4` instead of `1.0`.
const PHONETIC_GROUPS: &[&str] = &[
    "aeiouyhw", "ckgqx", "szcx", "dt", "bp", "vfw", "mn", "jgyi", "lr",
];
/// Maximum normalized confusion-weighted edit distance accepted without an
/// acoustic rescorer. Conservative enough to keep trap words (`gitlab` vs
/// `GitHub` = 0.233) untouched while catching real ASR phonetic splits like
/// `oh mar key` -> `Omarchy` (0.114), `hi per land` -> `Hyprland` (0.133),
/// and `Vokstype` -> `Voxtype` (0.150).
const PHONETIC_CONFUSION_MAX_OFF: f32 = 0.22;

fn span_joins_cleanly(text: &str, tokens: &[regex::Match<'_>]) -> bool {
    tokens.windows(2).all(|pair| {
        let between = &text[pair[0].end()..pair[1].start()];
        !between.is_empty() && between.chars().all(|c| matches!(c, ' ' | '-' | '\'' | '’'))
    })
}

/// Lowercase ASCII alphanumerics with consecutive duplicate characters
/// collapsed (`"kuber netees"` -> `"kubernetes"`, `"terraform"` -> `"teraform"`).
fn squash_phonetic(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut prev: Option<u8> = None;
    for b in value.bytes() {
        if b.is_ascii_alphanumeric() {
            let lower = b.to_ascii_lowercase();
            if prev != Some(lower) {
                out.push(lower as char);
                prev = Some(lower);
            }
        }
    }
    out
}

fn same_or_confusable_letter(a: u8, b: u8) -> bool {
    if a == b {
        return true;
    }
    PHONETIC_GROUPS
        .iter()
        .any(|group| group.as_bytes().contains(&a) && group.as_bytes().contains(&b))
}

fn phonetic_swap_cost(a: u8, b: u8) -> f32 {
    if a == b {
        0.0
    } else if same_or_confusable_letter(a, b) {
        0.4
    } else {
        1.0
    }
}

/// Confusion-weighted edit distance (`0.4` within phonetic group, `0.8`
/// insertion/deletion, `1.0` other substitution).
fn phonetic_distance(a: &[u8], b: &[u8]) -> f32 {
    let m = b.len();
    let mut row: Vec<f32> = (0..=m).map(|j| 0.8 * j as f32).collect();
    for (i, &ac) in a.iter().enumerate() {
        let mut corner = row[0];
        row[0] = 0.8 * (i + 1) as f32;
        for (j, &bc) in b.iter().enumerate() {
            let sub = corner + phonetic_swap_cost(ac, bc);
            let ins_del = 0.8 + row[j + 1].min(row[j]);
            let best = sub.min(ins_del);
            corner = row[j + 1];
            row[j + 1] = best;
        }
    }
    row[m]
}

fn ends_with_possessive_s(s: &str) -> bool {
    let lower = s.to_ascii_lowercase();
    lower.ends_with("'s") || lower.ends_with("’s")
}

/// Conservative phonetic confusion match using doubled-letter squashing and
/// `words.c`'s confusion-weighted edit distance. Returns the normalized
/// distance in `[0.0, PHONETIC_CONFUSION_MAX_OFF]` on a match.
fn phonetic_confusion_score(
    text: &str,
    span_tokens: &[regex::Match<'_>],
    candidate: &str,
    letters: &str,
    term: &Term,
) -> Option<f32> {
    if term.squashed.len() < 6 {
        return None;
    }
    // Never strip a possessive "'s" or turn a plural ending in "s" into a
    // singular term that doesn't end in s/z/x (e.g. "agents" vs "agent-c").
    if ends_with_possessive_s(candidate) && !ends_with_possessive_s(&term.display) {
        return None;
    }
    if letters.ends_with('s') && !term.letters.ends_with(['s', 'z', 'x']) {
        return None;
    }

    let heard = squash_phonetic(candidate);
    if heard.is_empty() {
        return None;
    }
    let hb = heard.as_bytes();
    let tb = term.squashed.as_bytes();
    if !same_or_confusable_letter(hb[0], tb[0])
        || !same_or_confusable_letter(hb[hb.len() - 1], tb[tb.len() - 1])
    {
        return None;
    }
    let max_len = hb.len().max(tb.len());
    let len_diff = hb.len().abs_diff(tb.len());
    if (len_diff as f32) * 0.8 > PHONETIC_CONFUSION_MAX_OFF * max_len as f32 {
        return None;
    }
    let raw_dist = phonetic_distance(hb, tb);
    let off = raw_dist / max_len as f32;
    if off > PHONETIC_CONFUSION_MAX_OFF {
        return None;
    }

    // For multi-word spans, every edge token must genuinely contribute to the
    // match: never absorb a neighboring word ("on hyper land", "pipe wire and")
    // when dropping the first or last token already gives an equal or lower
    // normalized distance.
    if span_tokens.len() > 1 {
        let without_last = squash_phonetic(
            &text[span_tokens[0].start()..span_tokens[span_tokens.len() - 2].end()],
        );
        let without_first = squash_phonetic(
            &text[span_tokens[1].start()..span_tokens[span_tokens.len() - 1].end()],
        );
        let sub_off = |sub: &str| {
            let sb = sub.as_bytes();
            let denom = sb.len().max(tb.len()).max(1) as f32;
            phonetic_distance(sb, tb) / denom
        };
        if off >= sub_off(&without_last) || off >= sub_off(&without_first) {
            return None;
        }
    }

    Some(off)
}

fn phonetic_match(primary: &str, alternate: &str, term: &Term) -> bool {
    [primary, alternate]
        .iter()
        .filter(|key| !key.is_empty())
        .any(|key| key == &term.primary || key == &term.alternate)
}

// These are the ordinary words from the issue's pinned trap corpus. The
// strict phonetic + edit-distance gate remains the primary false-positive
// guard; this list protects known collisions without claiming a language-wide
// dictionary.
fn common_word(word: &str) -> bool {
    matches!(
        word,
        "wild" | "monarchy" | "hyperlink" | "pipe" | "tail" | "way" | "bar"
    )
}

/// Double Metaphone with codes of any length. The crate's default cuts each
/// code to four characters, which compares only the start of a word: it
/// encodes "agents" and "agentc" alike, so a plural or possessive one letter
/// from a term was replaced by the term.
fn phonetic_encoder() -> DoubleMetaphone {
    DoubleMetaphone::new(None)
}

fn read_terms_file(path: &Path) -> Result<Vec<String>, VocabularyLoadError> {
    let contents = fs::read_to_string(path).map_err(|source| VocabularyLoadError::Read {
        path: path.display().to_string(),
        source,
    })?;
    let parsed: Value =
        serde_json::from_str(&contents).map_err(|source| VocabularyLoadError::Json {
            path: path.display().to_string(),
            source,
        })?;
    let values = parsed
        .as_array()
        .ok_or_else(|| VocabularyLoadError::Shape {
            path: path.display().to_string(),
        })?;
    let mut terms = Vec::with_capacity(values.len());
    for value in values {
        let term = value.as_str().ok_or_else(|| VocabularyLoadError::Shape {
            path: path.display().to_string(),
        })?;
        terms.push(term.to_string());
    }
    Ok(terms)
}

fn build_vocabulary(
    inline_terms: &[String],
    file_terms: Option<Vec<String>>,
) -> Option<Vocabulary> {
    let mut terms = inline_terms.to_vec();
    if let Some(extra) = file_terms {
        terms.extend(extra);
    }
    if terms.is_empty() {
        return None;
    }
    let vocabulary = Vocabulary::from_terms(terms);
    (!vocabulary.terms.is_empty()).then_some(vocabulary)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FileStamp {
    modified: Option<SystemTime>,
    len: u64,
}

impl FileStamp {
    fn from_metadata(meta: &fs::Metadata) -> Self {
        Self {
            modified: meta.modified().ok(),
            len: meta.len(),
        }
    }
}

/// Profile vocabulary that reloads its `terms_file` when the file changes on
/// disk (#1194). Checking an unchanged file costs a single `stat`; a missing
/// file disables only file terms until it returns, and a parse failure keeps
/// the previous terms intact.
pub struct ReloadingVocabulary {
    inline_terms: Vec<String>,
    terms_file: Option<PathBuf>,
    vocabulary: Option<Vocabulary>,
    last_stamp: Option<FileStamp>,
}

impl ReloadingVocabulary {
    /// Load a profile's vocabulary at startup, returning any initial error
    /// loading `terms_file` while keeping inline terms active.
    pub fn load(config: &VocabularyConfig) -> (Self, Option<VocabularyLoadError>) {
        let Some(configured) = &config.terms_file else {
            return (
                Self {
                    inline_terms: config.terms.clone(),
                    terms_file: None,
                    vocabulary: build_vocabulary(&config.terms, None),
                    last_stamp: None,
                },
                None,
            );
        };
        let path = expand_terms_path(configured);

        let (vocabulary, last_stamp, error) = match fs::metadata(&path) {
            Ok(meta) => {
                let stamp = FileStamp::from_metadata(&meta);
                match read_terms_file(&path) {
                    Ok(file_terms) => (
                        build_vocabulary(&config.terms, Some(file_terms)),
                        Some(stamp),
                        None,
                    ),
                    Err(err) => (build_vocabulary(&config.terms, None), None, Some(err)),
                }
            }
            Err(source) => (
                build_vocabulary(&config.terms, None),
                None,
                Some(VocabularyLoadError::Read {
                    path: path.display().to_string(),
                    source,
                }),
            ),
        };

        (
            Self {
                inline_terms: config.terms.clone(),
                terms_file: Some(path),
                vocabulary,
                last_stamp,
            },
            error,
        )
    }

    /// `stat` the profile's `terms_file` and reload it if its mtime or size
    /// changed. Returns `Ok(true)` when the active vocabulary changed,
    /// `Ok(false)` when unchanged, or `Err` on a read/parse failure (keeping
    /// the previous vocabulary unchanged).
    pub fn refresh(&mut self) -> Result<bool, VocabularyLoadError> {
        let Some(path) = &self.terms_file else {
            return Ok(false);
        };

        match fs::metadata(path) {
            Err(source) if source.kind() == io::ErrorKind::NotFound => {
                if self.last_stamp.take().is_some() {
                    self.vocabulary = build_vocabulary(&self.inline_terms, None);
                    Ok(true)
                } else {
                    Ok(false)
                }
            }
            Err(source) => Err(VocabularyLoadError::Read {
                path: path.display().to_string(),
                source,
            }),
            Ok(meta) => {
                let stamp = FileStamp::from_metadata(&meta);
                if self.last_stamp == Some(stamp) {
                    return Ok(false);
                }
                let file_terms = read_terms_file(path)?;
                self.vocabulary = build_vocabulary(&self.inline_terms, Some(file_terms));
                self.last_stamp = Some(stamp);
                Ok(true)
            }
        }
    }

    /// The currently active vocabulary matcher, if any terms are loaded.
    pub fn vocabulary(&self) -> Option<&Vocabulary> {
        self.vocabulary.as_ref()
    }
}

#[derive(Debug, thiserror::Error)]
pub enum VocabularyLoadError {
    #[error("cannot read vocabulary file '{path}': {source}")]
    Read { path: String, source: io::Error },
    #[error("cannot parse vocabulary file '{path}' as JSON: {source}")]
    Json {
        path: String,
        source: serde_json::Error,
    },
    #[error("vocabulary file '{path}' must contain a JSON array of strings")]
    Shape { path: String },
}

#[cfg(test)]
mod tests {
    use super::{Vocabularies, Vocabulary};
    use crate::config::{TextConfig, VocabularyConfig};
    use crate::text::TextProcessor;
    use std::collections::HashMap;

    fn vocabulary(terms: &[&str]) -> Vocabulary {
        Vocabulary::from_terms(terms.iter().map(|term| (*term).to_string()).collect())
    }

    #[test]
    fn corrects_split_merged_and_misspelled_terms() {
        let vocabulary = vocabulary(&["Hyprland", "PipeWire", "Voxtype", "Shae Wilde"]);
        assert_eq!(
            vocabulary.correct("Hyper land uses pipe wire and VoxType by Shay Wilde."),
            "Hyprland uses PipeWire and Voxtype by Shae Wilde."
        );
    }

    #[test]
    fn phonetic_confusion_corrects_three_word_splits_doubled_letters_and_near_sounds() {
        let vocab = vocabulary(&["Omarchy", "Hyprland", "Kubernetes", "Terraform", "Voxtype"]);
        assert_eq!(
            vocab.correct(
                "Run oh mar key on hi per land with kuber netees, tera form, and Vokstype."
            ),
            "Run Omarchy on Hyprland with Kubernetes, Terraform, and Voxtype."
        );
        // Never merge spans across clause punctuation.
        assert_eq!(
            vocab.correct("Say oh, mar key please."),
            "Say oh, mar key please."
        );
        // Never absorb unrelated neighbor words or rewrite shorter prefixes.
        let agent_vocab = vocabulary(&["agent-c"]);
        assert_eq!(agent_vocab.correct("The agent ran."), "The agent ran.");
    }

    #[test]
    fn trap_sentence_is_unchanged() {
        let vocabulary = vocabulary(&["Hyprland", "Omarchy", "PipeWire", "Tailscale"]);
        let trap = "The wild monarchy hyperlink led to a pipe by the tail near the way bar.";
        assert_eq!(vocabulary.correct(trap), trap);
    }

    #[test]
    fn leaves_urls_emails_paths_and_short_terms_alone() {
        let vocabulary = vocabulary(&["GitHub", "Voxtype"]);
        let text = "gitlab@example.com /opt/voxtipe https://voxtipe.dev gitlab";
        assert_eq!(vocabulary.correct(text), text);
        assert_eq!(
            vocabulary.correct("Use Vox tipe 👍, not βeta."),
            "Use Voxtype 👍, not βeta."
        );
    }

    #[test]
    fn ties_are_unchanged_and_processing_is_idempotent() {
        let vocabulary = vocabulary(&["Hyprland", "Hyperland"]);
        let once = vocabulary.correct("Hiper land");
        assert_eq!(once, "Hiper land");
        assert_eq!(vocabulary.correct(&once), once);
    }

    #[test]
    fn a_word_one_letter_from_a_term_that_sounds_different_is_unchanged() {
        // Double Metaphone codes cut to four characters encode "agents" and
        // "agentc" alike (AJNT), and "Voxtype's" and "Voxtype" alike (FKST),
        // so the plural became the term and the possessive lost its "'s".
        let vocabulary = vocabulary(&["agent-c", "Voxtype"]);
        let text = "Sweep the agents, then read Voxtype's config.";
        assert_eq!(vocabulary.correct(text), text);
        assert_eq!(vocabulary.correct("Bump agent c."), "Bump agent-c.");
    }

    #[test]
    fn user_replacements_run_after_vocabulary() {
        let vocabulary = vocabulary(&["Voxtype"]);
        let processor = TextProcessor::new(&TextConfig {
            replacements: HashMap::from([("Voxtype".to_string(), "VOXTYPE".to_string())]),
            ..TextConfig::default()
        });

        assert_eq!(
            processor.process_with_vocabulary("Vox tipe", Some(&vocabulary)),
            "VOXTYPE"
        );
    }

    #[test]
    fn loads_and_merges_a_json_terms_file() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("terms.json");
        std::fs::write(&path, r#"["PipeWire", "Tailscale"]"#).unwrap();
        let vocabulary = Vocabulary::load(&VocabularyConfig {
            terms: vec!["Voxtype".to_string()],
            terms_file: Some(path),
        })
        .unwrap();

        assert_eq!(
            vocabulary.correct("Vox tipe uses pipe wire and tail scale"),
            "Voxtype uses PipeWire and Tailscale"
        );
    }

    fn set_mtime_offset_secs(path: &std::path::Path, secs: u64) {
        let target = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000 + secs);
        std::fs::OpenOptions::new()
            .write(true)
            .open(path)
            .unwrap()
            .set_modified(target)
            .unwrap();
    }

    fn active_terms(reloading: &super::ReloadingVocabulary) -> Vec<String> {
        reloading
            .vocabulary()
            .map(|v| v.terms().map(str::to_string).collect())
            .unwrap_or_default()
    }

    /// The vocabularies a config.toml holding `config` sets up.
    fn vocabularies(config: &str) -> Vocabularies {
        Vocabularies::load(&toml::from_str(config).unwrap())
    }

    fn terms_for(vocabularies: &Vocabularies, profile: Option<&str>) -> Vec<String> {
        vocabularies
            .for_profile(profile)
            .map(|vocabulary| vocabulary.terms().map(str::to_string).collect())
            .unwrap_or_default()
    }

    #[test]
    fn reloading_vocabulary_reloads_on_mtime_change_and_skips_when_unchanged() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("terms.json");
        std::fs::write(&path, r#"["PipeWire"]"#).unwrap();
        set_mtime_offset_secs(&path, 10);

        let (mut vocab, err) = super::ReloadingVocabulary::load(&VocabularyConfig {
            terms: vec!["Voxtype".to_string()],
            terms_file: Some(path.clone()),
        });
        assert!(err.is_none());
        assert_eq!(active_terms(&vocab), vec!["Voxtype", "PipeWire"]);

        // Same mtime and size: no reload.
        assert!(!vocab.refresh().unwrap());
        assert_eq!(active_terms(&vocab), vec!["Voxtype", "PipeWire"]);

        // Same length, different mtime: reloads.
        std::fs::write(&path, r#"["Hyprland"]"#).unwrap();
        set_mtime_offset_secs(&path, 20);
        assert!(vocab.refresh().unwrap());
        assert_eq!(active_terms(&vocab), vec!["Voxtype", "Hyprland"]);
        assert!(!vocab.refresh().unwrap());
    }

    #[test]
    fn reloading_vocabulary_missing_file_disables_file_terms_until_it_returns() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("dynamic.json");

        // Missing at startup: reports error, keeps inline terms active.
        let (mut vocab, err) = super::ReloadingVocabulary::load(&VocabularyConfig {
            terms: vec!["Voxtype".to_string()],
            terms_file: Some(path.clone()),
        });
        assert!(err.is_some());
        assert_eq!(active_terms(&vocab), vec!["Voxtype"]);
        assert!(!vocab.refresh().unwrap());

        // File appears later: loads file terms alongside inline terms.
        std::fs::write(&path, r#"["PipeWire"]"#).unwrap();
        set_mtime_offset_secs(&path, 10);
        assert!(vocab.refresh().unwrap());
        assert_eq!(active_terms(&vocab), vec!["Voxtype", "PipeWire"]);

        // File removed: drops file terms while preserving inline terms.
        std::fs::remove_file(&path).unwrap();
        assert!(vocab.refresh().unwrap());
        assert_eq!(active_terms(&vocab), vec!["Voxtype"]);
        // Repeated checks while still missing are a no-op.
        assert!(!vocab.refresh().unwrap());

        // File returns with updated terms.
        std::fs::write(&path, r#"["Tailscale"]"#).unwrap();
        set_mtime_offset_secs(&path, 20);
        assert!(vocab.refresh().unwrap());
        assert_eq!(active_terms(&vocab), vec!["Voxtype", "Tailscale"]);
    }

    #[test]
    fn reloading_vocabulary_invalid_json_keeps_previous_terms() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("terms.json");
        std::fs::write(&path, r#"["PipeWire"]"#).unwrap();
        set_mtime_offset_secs(&path, 10);

        let (mut vocab, err) = super::ReloadingVocabulary::load(&VocabularyConfig {
            terms: vec!["Voxtype".to_string()],
            terms_file: Some(path.clone()),
        });
        assert!(err.is_none());
        assert_eq!(active_terms(&vocab), vec!["Voxtype", "PipeWire"]);

        // Malformed JSON returns Err and preserves previous terms.
        std::fs::write(&path, r#"["unterminated"#).unwrap();
        set_mtime_offset_secs(&path, 20);
        assert!(vocab.refresh().is_err());
        assert_eq!(active_terms(&vocab), vec!["Voxtype", "PipeWire"]);

        // Wrong JSON shape also returns Err and preserves previous terms.
        std::fs::write(&path, r#"{"terms": ["Hyprland"]}"#).unwrap();
        set_mtime_offset_secs(&path, 30);
        assert!(vocab.refresh().is_err());
        assert_eq!(active_terms(&vocab), vec!["Voxtype", "PipeWire"]);

        // Once fixed, the next refresh picks up the new terms.
        std::fs::write(&path, r#"["Hyprland"]"#).unwrap();
        set_mtime_offset_secs(&path, 40);
        assert!(vocab.refresh().unwrap());
        assert_eq!(active_terms(&vocab), vec!["Voxtype", "Hyprland"]);
    }

    #[test]
    fn global_vocabulary_applies_with_or_without_a_profile() {
        let vocabularies = vocabularies(
            r#"
            [vocabulary]
            terms = ["Voxtype", "PipeWire"]

            [profiles.notes]
            post_process_command = "cat"
            "#,
        );

        for profile in [None, Some("notes"), Some("unknown")] {
            assert_eq!(
                terms_for(&vocabularies, profile),
                ["Voxtype", "PipeWire"],
                "{profile:?}"
            );
        }
    }

    #[test]
    fn profile_vocabulary_alone_applies_only_to_its_profile() {
        let vocabularies = vocabularies(
            r#"
            [profiles.code.vocabulary]
            terms = ["Hyprland"]
            "#,
        );

        assert_eq!(terms_for(&vocabularies, Some("code")), ["Hyprland"]);
        assert!(vocabularies.for_profile(None).is_none());
    }

    #[test]
    fn global_terms_come_first_and_profile_repeats_drop() {
        let vocabularies = vocabularies(
            r#"
            [vocabulary]
            terms = ["Voxtype", "PipeWire"]

            [profiles.code.vocabulary]
            terms = ["Hyprland", "pipewire", "Voxtype"]
            "#,
        );

        assert_eq!(
            terms_for(&vocabularies, Some("code")),
            ["Voxtype", "PipeWire", "Hyprland"]
        );
        assert_eq!(
            vocabularies
                .for_profile(Some("code"))
                .unwrap()
                .correct("vox type on hyper land with pipe wire"),
            "Voxtype on Hyprland with PipeWire"
        );
    }

    #[test]
    fn absent_or_empty_global_vocabulary_is_none() {
        for config in [
            "",
            "[vocabulary]",
            "[vocabulary]\nterms = []",
            "[vocabulary]\nterms = [\" \"]",
        ] {
            assert!(
                vocabularies(config).for_profile(None).is_none(),
                "{config:?}"
            );
        }
    }

    #[test]
    fn an_unreadable_terms_file_disables_only_its_file_terms() {
        let broken_profile = vocabularies(
            r#"
            [vocabulary]
            terms = ["Voxtype"]

            [profiles.broken_file_only.vocabulary]
            terms_file = "/nonexistent/voxtype-terms.json"

            [profiles.broken_with_inline.vocabulary]
            terms = ["Hyprland"]
            terms_file = "/nonexistent/voxtype-terms.json"
            "#,
        );
        assert_eq!(
            terms_for(&broken_profile, Some("broken_file_only")),
            ["Voxtype"]
        );
        assert_eq!(
            terms_for(&broken_profile, Some("broken_with_inline")),
            ["Voxtype", "Hyprland"]
        );

        let broken_global = vocabularies(
            r#"
            [vocabulary]
            terms_file = "/nonexistent/voxtype-terms.json"

            [profiles.code.vocabulary]
            terms = ["Hyprland"]
            "#,
        );
        assert!(broken_global.for_profile(None).is_none());
        assert_eq!(terms_for(&broken_global, Some("code")), ["Hyprland"]);
    }

    #[test]
    fn global_terms_file_reloads_and_updates_merged_profile() {
        let dir = tempfile::tempdir().unwrap();
        let global_path = dir.path().join("global.json");
        std::fs::write(&global_path, r#"["PipeWire"]"#).unwrap();
        set_mtime_offset_secs(&global_path, 10);

        let toml = format!(
            r#"
            [vocabulary]
            terms = ["Voxtype"]
            terms_file = "{}"

            [profiles.code.vocabulary]
            terms = ["Hyprland"]
            "#,
            global_path.display()
        );
        let mut vocabularies = vocabularies(&toml);
        assert_eq!(
            terms_for(&vocabularies, Some("code")),
            ["Voxtype", "PipeWire", "Hyprland"]
        );

        std::fs::write(&global_path, r#"["Tailscale"]"#).unwrap();
        set_mtime_offset_secs(&global_path, 20);
        vocabularies.refresh_for_profile(Some("code"));
        assert_eq!(terms_for(&vocabularies, None), ["Voxtype", "Tailscale"]);
        assert_eq!(
            terms_for(&vocabularies, Some("code")),
            ["Voxtype", "Tailscale", "Hyprland"]
        );
    }

    /// A terms file under the home directory can be written `~/...`, as
    /// config.toml paths usually are, in the top-level table and in a
    /// profile's. Runs in its own process with a scratch HOME, so it never
    /// reads the real home directory.
    #[test]
    fn terms_files_expand_a_leading_tilde() {
        let scratch = tempfile::tempdir().unwrap();
        if !crate::test_support::own_process(
            "text::vocabulary::tests::terms_files_expand_a_leading_tilde",
            |child| {
                child.env("HOME", scratch.path());
            },
        ) {
            return;
        }
        let home = std::path::PathBuf::from(std::env::var_os("HOME").unwrap());
        std::fs::write(home.join("global.json"), r#"["PipeWire", "Voxtype"]"#).unwrap();
        std::fs::write(home.join("code.json"), r#"["Hyprland"]"#).unwrap();

        let vocabularies = vocabularies(
            r#"
            [vocabulary]
            terms = ["Voxtype"]
            terms_file = "~/global.json"

            [profiles.code.vocabulary]
            terms_file = "~/code.json"
            "#,
        );

        assert_eq!(terms_for(&vocabularies, None), ["Voxtype", "PipeWire"]);
        assert_eq!(
            terms_for(&vocabularies, Some("code")),
            ["Voxtype", "PipeWire", "Hyprland"]
        );
    }
}
