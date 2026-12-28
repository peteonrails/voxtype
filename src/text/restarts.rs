//! Restart and repetition disfluency removal.
//!
//! Speakers who interrupt themselves usually restart the phrase by repeating
//! a word they already said, and the ASR engine plants a sentence boundary at
//! the interruption point because the speaker paused there:
//!
//! ```text
//! ... and the independent tool. the independent booking migration tool
//!         ^^^^^^^^^^^^^^^^^^^^^^  reparandum + false boundary
//!                                 ^^^^^^^^^^^^^^^^ repair restarts with a repeat
//! ```
//!
//! Deleting the reparandum and its boundary yields the sentence the speaker
//! meant. This module implements that, plus the simpler adjacent-repetition
//! case ("the the the") and explicit editing phrases ("I'm sorry", "scratch
//! that").
//!
//! Everything here is deliberately conservative: a false positive silently
//! deletes words the user said, which is worse than leaving a disfluency in.

use regex::Regex;
use std::sync::OnceLock;

/// Longest reparandum we will delete, in tokens. A self-correction that runs
/// longer than this is more likely to be a real sentence we would be eating.
const MAX_REPARANDUM_TOKENS: usize = 8;

/// Longest repeated anchor we try to match.
const MAX_ANCHOR_TOKENS: usize = 4;

/// A single-token anchor must be at least this long once normalized. Short
/// repeats across a sentence boundary are usually legitimate ("Send it to
/// Bob. Bob will know.").
const MIN_SINGLE_ANCHOR_LEN: usize = 4;

/// Guard passes so a pathological input cannot loop forever.
const MAX_PASSES: usize = 12;

/// Words too common to trust as a single-token restart anchor. A lone "this"
/// or "there" repeating across a boundary is ordinary English, not a restart.
const FUNCTION_WORDS: &[&str] = &[
    "that", "this", "these", "those", "they", "them", "their", "there", "then", "than", "with",
    "what", "when", "which", "while", "would", "could", "should", "have", "has", "had", "been",
    "were", "was", "will", "your", "yours", "ours", "from", "into", "just", "also", "only", "some",
    "such", "here", "does", "did", "not", "and", "but", "for", "the", "you", "our", "its",
];

/// Adjacent repeats that are ordinary English rather than a stutter.
const LEGITIMATE_DOUBLES: &[&str] = &["had", "that", "very", "no", "yes", "ha", "so"];

/// Phrases that can only be an instruction when spoken on their own, between
/// two pauses. Inside a clause they are ordinary words: "he told me to
/// scratch that lottery ticket".
const COMMAND_PHRASES: &[&str] = &["scratch that", "strike that"];

/// Phrases that introduce a correction, but more often do not: "I'm sorry,
/// but I can't make it", "it's fine, I mean, it could be better". These only
/// retract a clause that the words after them start again.
const CORRECTION_PHRASES: &[&str] = &[
    "i am sorry",
    "i'm sorry",
    "i meant to say",
    "or rather",
    "i mean",
];

/// Verbs that open unrelated clauses the same way: "I was late. I'm sorry, I
/// was stuck in traffic."
const AUXILIARIES: &[&str] = &[
    "am", "are", "is", "was", "were", "have", "has", "had", "do", "did", "will", "can",
];

/// Connectives kept at the head of a clause when its body is retracted, so
/// "..., so X. I'm sorry, Y" keeps the "so" and becomes "..., so Y".
const KEPT_CONNECTIVES: &[&str] = &["so", "and", "but", "because", "or", "then"];

fn word_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"[\p{Alphabetic}\p{Nd}][\p{Alphabetic}\p{Nd}'\u{2019}_-]*")
            .expect("BUG: word regex is a compile-time constant and must be valid")
    })
}

/// A word occurrence with its byte span in the source string.
#[derive(Debug, Clone)]
struct Tok {
    start: usize,
    end: usize,
    lower: String,
    /// Plural-insensitive form, so "line" and "Lines" compare equal.
    stem: String,
}

fn stem_of(lower: &str) -> String {
    // Only strip a single trailing "s", and only when enough stem remains, so
    // "is" and "as" survive intact while "lines" folds onto "line".
    if lower.len() >= 4 {
        if let Some(rest) = lower.strip_suffix('s') {
            if rest.len() >= 3 && !rest.ends_with('s') {
                return rest.to_string();
            }
        }
    }
    lower.to_string()
}

fn tokenize(text: &str) -> Vec<Tok> {
    word_re()
        .find_iter(text)
        .map(|m| {
            let lower = m.as_str().to_lowercase();
            Tok {
                start: m.start(),
                end: m.end(),
                stem: stem_of(&lower),
                lower,
            }
        })
        .collect()
}

/// Whether the gap between two tokens carries a sentence terminator.
fn gap_is_sentence_boundary(text: &str, a: &Tok, b: &Tok) -> bool {
    text[a.end..b.start].contains(['.', '?', '!'])
}

/// Whether the gap carries any clause-or-stronger break.
fn gap_is_clause_break(text: &str, a: &Tok, b: &Tok) -> bool {
    text[a.end..b.start].contains(['.', '?', '!', ',', ';', ':'])
}

/// Re-case `repair` to match how `anchor` was written, so removing a false
/// boundary does not leave a stray capital mid-sentence.
fn recase_like(anchor: &str, repair: &str) -> Option<String> {
    let anchor_lower = anchor.chars().next()?.is_lowercase();
    let mut chars = repair.chars();
    let first = chars.next()?;
    if anchor_lower && first.is_uppercase() {
        // Leave acronyms ("API") alone; only fix Title-case words.
        if repair.chars().skip(1).any(|c| c.is_uppercase()) {
            return None;
        }
        let mut out = first.to_lowercase().to_string();
        out.push_str(chars.as_str());
        return Some(out);
    }
    None
}

/// Find one repeat-anchored restart and return the edit to apply:
/// `(delete_from, delete_to, optional replacement for the repair's first word)`.
fn find_restart(text: &str, toks: &[Tok]) -> Option<(usize, usize, Option<String>)> {
    for i in 0..toks.len().saturating_sub(1) {
        if !gap_is_sentence_boundary(text, &toks[i], &toks[i + 1]) {
            continue;
        }
        let repair_start = i + 1;
        let max_anchor = MAX_ANCHOR_TOKENS.min(toks.len() - repair_start).min(i + 1);

        // Prefer the longest anchor: "the independent" beats a bare "the".
        for len in (1..=max_anchor).rev() {
            // The anchor has to carry at least one content word. Without
            // this, "That is the plan. That is what we agreed." matches on
            // the bare function words "that is" and loses a whole sentence.
            let has_content = (0..len).any(|k| {
                let t = &toks[repair_start + k];
                t.stem.len() >= MIN_SINGLE_ANCHOR_LEN && !FUNCTION_WORDS.contains(&t.stem.as_str())
            });
            if !has_content {
                continue;
            }
            // The anchor must end at or before the boundary, and the span we
            // delete has to stay short.
            let highest_j = (i + 1).saturating_sub(len);
            let lowest_j = (i + 2).saturating_sub(MAX_REPARANDUM_TOKENS.min(i + 2));
            for j in (lowest_j..=highest_j).rev() {
                let matches = (0..len).all(|k| toks[j + k].stem == toks[repair_start + k].stem);
                if !matches {
                    continue;
                }
                // Never delete across a boundary that sits inside the
                // reparandum: that would eat a whole prior sentence.
                let crosses =
                    (j..i).any(|k| gap_is_sentence_boundary(text, &toks[k], &toks[k + 1]));
                if crosses {
                    continue;
                }
                let recased = recase_like(&text[toks[j].start..toks[j].end], {
                    &text[toks[repair_start].start..toks[repair_start].end]
                });
                return Some((toks[j].start, toks[repair_start].start, recased));
            }
        }
    }
    None
}

/// Whether the sentence in `repair` starts the clause `retracted` again: the
/// same first word, ignoring a contraction ("it is not" / "it's not"), and
/// then the same second word or a content word in common.
fn restates(text: &str, retracted: &[Tok], repair: &[Tok]) -> bool {
    let opening = |toks: &[Tok]| {
        toks.first()
            .and_then(|t| t.lower.split(['\'', '\u{2019}']).next())
            .map(str::to_owned)
    };
    if opening(retracted).is_none() || opening(retracted) != opening(repair) {
        return false;
    }
    if let (Some(a), Some(b)) = (retracted.get(1), repair.get(1)) {
        if a.lower == b.lower && !AUXILIARIES.contains(&a.lower.as_str()) {
            return true;
        }
    }
    let sentence_len = repair
        .windows(2)
        .position(|w| text[w[0].end..w[1].start].contains(['.', '!', '?']))
        .map_or(repair.len(), |i| i + 1);
    repair[..sentence_len]
        .iter()
        .skip(1)
        .take(MAX_REPARANDUM_TOKENS)
        .filter(|t| {
            t.lower == "not"
                || (t.lower.len() >= MIN_SINGLE_ANCHOR_LEN
                    && !FUNCTION_WORDS.contains(&t.lower.as_str()))
        })
        .any(|t| retracted[1..].iter().any(|r| r.stem == t.stem))
}

/// Find an explicit editing phrase and the retracted clause before it.
fn find_editing_phrase(text: &str, toks: &[Tok]) -> Option<(usize, usize)> {
    for phrase in COMMAND_PHRASES.iter().chain(CORRECTION_PHRASES) {
        let words: Vec<&str> = phrase.split(' ').collect();
        for start in 0..toks.len() {
            if start + words.len() > toks.len() {
                break;
            }
            if !(0..words.len()).all(|k| toks[start + k].lower == words[k]) {
                continue;
            }
            // The phrase only retracts something if a clause precedes it.
            // Someone retracting it pauses first.
            if start == 0 || !gap_is_clause_break(text, &toks[start - 1], &toks[start]) {
                continue;
            }
            // The retracted clause ends just before the phrase, so start the
            // walk there rather than at the phrase itself.
            let mut clause_start = start - 1;
            while clause_start > 0
                && !gap_is_clause_break(text, &toks[clause_start - 1], &toks[clause_start])
            {
                clause_start -= 1;
            }
            let end_tok = start + words.len() - 1;
            let repair = &toks[end_tok + 1..];
            // Keep a leading connective: "..., so X. I'm sorry, Y" -> "..., so Y".
            // One that is said again goes with its clause.
            let connective = &toks[clause_start].lower;
            if KEPT_CONNECTIVES.contains(&connective.as_str())
                && clause_start + 1 < start
                && repair.first().is_none_or(|t| t.lower != *connective)
            {
                clause_start += 1;
            }
            if start - clause_start > MAX_REPARANDUM_TOKENS {
                continue;
            }
            let retracts = if COMMAND_PHRASES.contains(phrase) {
                repair
                    .first()
                    .is_none_or(|next| gap_is_clause_break(text, &toks[end_tok], next))
            } else {
                restates(text, &toks[clause_start..start], repair)
            };
            if !retracts {
                continue;
            }
            // Swallow the phrase's trailing comma and spacing.
            let mut cut_to = toks[end_tok].end;
            let tail: &str = &text[cut_to..];
            let consumed: usize = tail
                .char_indices()
                .take_while(|(_, c)| c.is_whitespace() || *c == ',' || *c == ':')
                .map(|(i, c)| i + c.len_utf8())
                .last()
                .unwrap_or(0);
            cut_to += consumed;
            // "Scratch that." is a sentence of its own. Its full stop goes
            // with it, or deleting the clause before it leaves ". We ...".
            let rest = &text[cut_to..];
            if rest.starts_with(['.', '!', '?']) {
                cut_to += 1;
                cut_to += text[cut_to..].len() - text[cut_to..].trim_start().len();
            }
            // A retraction that opens the text takes the leading whitespace
            // with it, so the next sentence starts the output.
            let mut from = toks[clause_start].start;
            if text[..from].trim().is_empty() {
                from = 0;
            }
            return Some((from, cut_to));
        }
    }
    None
}

/// Collapse runs of the same word repeated back to back ("the the the").
fn collapse_adjacent(text: &str, toks: &[Tok]) -> Option<(usize, usize)> {
    for i in 0..toks.len().saturating_sub(1) {
        let a = &toks[i];
        let b = &toks[i + 1];
        if a.lower != b.lower || LEGITIMATE_DOUBLES.contains(&a.lower.as_str()) {
            continue;
        }
        // Only a bare space may separate a stutter; punctuation means the
        // speaker meant it.
        if text[a.end..b.start].chars().any(|c| !c.is_whitespace()) {
            continue;
        }
        return Some((a.start, b.start));
    }
    None
}

/// Whether byte offset `at` begins a sentence in `text`.
fn is_sentence_start(text: &str, at: usize) -> bool {
    let before = text[..at].trim_end();
    before.is_empty() || before.ends_with(['.', '!', '?'])
}

/// Restore the capital when a deletion removed the words that opened a
/// sentence. Deleting the reparandum of "It runs after the model. I'm sorry,
/// it runs before ..." otherwise leaves a lower-case "it" starting the text.
///
/// Only an all-lower-case word is touched, so "iPhone" is never mangled.
fn recapitalize_at(text: &mut String, at: usize) {
    if at > text.len() || !is_sentence_start(text, at) {
        return;
    }
    let rest = &text[at..];
    let word_end = rest.find(|c: char| c.is_whitespace()).unwrap_or(rest.len());
    let word = &rest[..word_end];
    if word.is_empty() || word.chars().any(|c| c.is_uppercase()) {
        return;
    }
    let Some(first) = word.chars().next() else {
        return;
    };
    if !first.is_lowercase() {
        return;
    }
    let upper: String = first.to_uppercase().collect();
    text.replace_range(at..at + first.len_utf8(), &upper);
}

/// Remove restart, editing-phrase and stutter disfluencies from `text`.
pub fn collapse_restarts(text: &str) -> String {
    let mut out = text.to_string();

    for _ in 0..MAX_PASSES {
        let toks = tokenize(&out);
        if toks.len() < 2 {
            break;
        }

        if let Some((from, to)) = collapse_adjacent(&out, &toks) {
            out.replace_range(from..to, "");
            recapitalize_at(&mut out, from);
            continue;
        }
        if let Some((from, to, recased)) = find_restart(&out, &toks) {
            if let Some(word) = recased {
                let repair = toks
                    .iter()
                    .find(|t| t.start == to)
                    .expect("BUG: repair token start came from this token list");
                out.replace_range(repair.start..repair.end, &word);
            }
            out.replace_range(from..to, "");
            recapitalize_at(&mut out, from);
            continue;
        }
        if let Some((from, to)) = find_editing_phrase(&out, &toks) {
            out.replace_range(from..to, "");
            recapitalize_at(&mut out, from);
            continue;
        }
        break;
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The three transcripts this feature was built from, pinned verbatim.
    #[test]
    fn real_dictation_restart_across_false_boundary() {
        let got = collapse_restarts(
            "In our cleanup tool, both the admin tool and the independent tool. \
             the independent booking migration tool that we're building for the advisors.",
        );
        assert_eq!(
            got,
            "In our cleanup tool, both the admin tool and the independent booking \
             migration tool that we're building for the advisors."
        );
    }

    #[test]
    fn real_dictation_single_word_anchor() {
        let got = collapse_restarts(
            "Are we looking at bookings or booking imports in this migration? \
             migration tool on the admin side?",
        );
        assert_eq!(
            got,
            "Are we looking at bookings or booking imports in this migration tool \
             on the admin side?"
        );
    }

    #[test]
    fn real_dictation_plural_variant_anchor_is_recased() {
        let got = collapse_restarts(
            "The preview shows me 60 held needs advisor consent line. Lines, so it is fine.",
        );
        assert_eq!(
            got,
            "The preview shows me 60 held needs advisor consent lines, so it is fine."
        );
    }

    #[test]
    fn real_dictation_editing_phrase_retracts_clause() {
        let got = collapse_restarts(
            "so it is not just a glitch. I'm sorry, it's not by design, it is a glitch.",
        );
        assert_eq!(got, "so it's not by design, it is a glitch.");
    }

    #[test]
    fn adjacent_stutter_collapses() {
        assert_eq!(
            collapse_restarts("so the the the point is"),
            "so the point is"
        );
        assert_eq!(collapse_restarts("I I I think so"), "I think so");
    }

    // --- guards: these must NOT be touched ---

    #[test]
    fn short_proper_noun_repeat_is_left_alone() {
        let s = "Send it to Bob. Bob will know.";
        assert_eq!(collapse_restarts(s), s);
    }

    #[test]
    fn pronoun_repeat_across_boundary_is_left_alone() {
        let s = "I like it. It is good.";
        assert_eq!(collapse_restarts(s), s);
    }

    #[test]
    fn function_word_repeat_across_boundary_is_left_alone() {
        let s = "That is the plan. That is what we agreed.";
        assert_eq!(collapse_restarts(s), s);
    }

    #[test]
    fn legitimate_doubles_survive() {
        assert_eq!(collapse_restarts("he had had enough"), "he had had enough");
        assert_eq!(
            collapse_restarts("it is very very good"),
            "it is very very good"
        );
    }

    #[test]
    fn setting_name_echo_is_left_alone() {
        // "Requires agency suppliers" is a literal setting name, not a restart:
        // there is no sentence boundary, so the restart rule must not fire.
        let s = "this host requires a Requires agency suppliers setting";
        assert_eq!(collapse_restarts(s), s);
    }

    #[test]
    fn plain_text_is_untouched() {
        let s = "The quick brown fox jumps over the lazy dog.";
        assert_eq!(collapse_restarts(s), s);
    }

    #[test]
    fn long_reparandum_is_not_eaten() {
        // A genuine repeated sentence opener far apart must not delete a clause.
        let s = "The migration ran overnight and finished without incident. \
                 The migration report is attached.";
        assert_eq!(collapse_restarts(s), s);
    }

    #[test]
    fn a_retracted_opening_clause_leaves_a_capital() {
        assert_eq!(
            collapse_restarts(
                "It runs after the model. I'm sorry, it runs before the output driver."
            ),
            "It runs before the output driver."
        );
    }

    #[test]
    fn a_retracted_opening_sentence_leaves_no_leading_space_or_stop() {
        // "Scratch that." ends in its own full stop; deleting the opening
        // sentence must not leave ". We" or " We" at the start of the text.
        assert_eq!(
            collapse_restarts(
                "I think we should ship it on Tuesday. Scratch that. We should ship it on Wednesday."
            ),
            "We should ship it on Wednesday."
        );
        // Same, with the leading space Whisper puts on its output.
        assert_eq!(
            collapse_restarts(" Ship it Tuesday. Scratch that. Ship it Wednesday."),
            "Ship it Wednesday."
        );
    }

    #[test]
    fn a_retraction_mid_text_keeps_one_space_between_sentences() {
        assert_eq!(
            collapse_restarts(
                "The plan is ready. We ship on Tuesday. Scratch that. We ship on Wednesday."
            ),
            "The plan is ready. We ship on Wednesday."
        );
    }

    #[test]
    fn recapitalization_only_touches_all_lowercase_words() {
        // "iPhone" must not become "IPhone".
        assert_eq!(
            collapse_restarts("It ships on Android. Scratch that. iPhone users get it first."),
            "iPhone users get it first."
        );
    }

    #[test]
    fn mid_sentence_deletions_do_not_capitalize() {
        assert_eq!(
            collapse_restarts("we need the independent tool. the independent booking tool"),
            "we need the independent booking tool"
        );
    }

    #[test]
    fn editing_phrases_in_ordinary_speech_are_left_alone() {
        for s in [
            "Tell him to scratch that lottery ticket.",
            "When it itches, scratch that spot.",
            "The cat wanted to scratch that.",
            "He was late, I mean really late.",
            "It's fine. I mean, it could be better.",
            "I told her I was running behind. I'm sorry, but I can't make it.",
            "I'm late. I'm sorry.",
            "The dinner was great. I meant to say thank you.",
            "Meet me on Tuesday, I mean, Wednesday.",
            "I want to go. I'm sorry, I have to stay.",
            "I like the idea. I mean, I see the problem too.",
            "I was late. I'm sorry, I was stuck in traffic.",
            "He broke the glass. I'm sorry, he's fine. Clean up the glass.",
        ] {
            assert_eq!(collapse_restarts(s), s, "must not delete: {s}");
        }
    }

    #[test]
    fn a_restated_clause_replaces_the_one_before_it() {
        for (said, meant) in [
            (
                "We ship on Tuesday, I mean, we ship on Wednesday.",
                "We ship on Wednesday.",
            ),
            (
                "Send it Tuesday, or rather send it Wednesday.",
                "Send it Wednesday.",
            ),
            (
                "The plan is ready. He was late, I mean he was really late.",
                "The plan is ready. He was really late.",
            ),
            (
                "So we ship on Tuesday. I'm sorry, so we ship on Wednesday.",
                "So we ship on Wednesday.",
            ),
        ] {
            assert_eq!(collapse_restarts(said), meant);
        }
    }

    #[test]
    fn a_final_scratch_that_drops_the_clause_before_it() {
        assert_eq!(collapse_restarts("Book the red car, scratch that."), "");
        assert_eq!(
            collapse_restarts("The van is booked. Book the red car. Scratch that."),
            "The van is booked. "
        );
    }
}
