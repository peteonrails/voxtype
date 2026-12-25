//! Inverse text normalization for dictated numbers, money and times.
//!
//! Turns spoken forms into written ones: "twenty five dollars" -> "$25",
//! "three thirty p m" -> "3:30 p.m.". The conversion itself comes from
//! `text-processing-rs`, a Rust port of NeMo's WFST grammars.
//!
//! # Why this module exists rather than calling the crate directly
//!
//! The crate is tuned for numeric utterances, and applied to free prose it
//! does real damage, because English number words are also ordinary words:
//!
//! ```text
//! one of the things we need  ->  1 of the things we need
//! no one knows               ->  no 1 knows
//! the first thing            ->  the 1st thing
//! send it to pete at ...     ->  sendittopete@...   (spaces eaten)
//! ```
//!
//! Dictation is mostly prose, so this module only lets the converter near
//! text that looks like it is actually about a quantity, and then rejects any
//! individual rewrite that turns a lone number word into a digit. What is
//! left converts the cases worth converting and leaves prose alone.

use std::collections::HashSet;
use std::sync::OnceLock;

/// Words that make a sentence plausibly about a quantity.
const CURRENCY: &[&str] = &[
    "dollar", "dollars", "cent", "cents", "euro", "euros", "pound", "pounds", "pence", "yen",
    "percent",
];

/// Time-of-day markers.
const TIME_MARKERS: &[&str] = &["am", "pm", "a.m.", "p.m.", "o'clock", "oclock"];

/// Units common enough in dictation to be worth converting alongside.
const UNITS: &[&str] = &[
    "minute",
    "minutes",
    "hour",
    "hours",
    "day",
    "days",
    "week",
    "weeks",
    "month",
    "months",
    "year",
    "years",
    "megabyte",
    "megabytes",
    "gigabyte",
    "gigabytes",
    "kilometre",
    "kilometres",
    "kilometer",
    "kilometers",
    "mile",
    "miles",
    "degree",
    "degrees",
];

/// Number words, used to spot a compound like "twenty five".
const NUMBER_WORDS: &[&str] = &[
    "zero",
    "one",
    "two",
    "three",
    "four",
    "five",
    "six",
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
    "million",
    "billion",
];

/// Single words that must never become digits on their own. These are the
/// ones that read as prose far more often than as quantities.
const NEVER_ALONE: &[&str] = &[
    "one", "two", "three", "first", "second", "third", "fourth", "fifth", "sixth", "seventh",
    "eighth", "ninth", "tenth", "no", "a", "an",
];

/// Words the converter always writes as a symbol ("period" -> "."), each also
/// ordinary vocabulary. For its two-word names ("question mark", "at sign")
/// the word listed is enough to stop the match.
const SYMBOL_WORDS: &[&str] = &[
    "period",
    "comma",
    "semicolon",
    "ellipsis",
    "ampersand",
    "asterisk",
    "hash",
    "percent",
    "plus",
    "equals",
    "tilde",
    "pipe",
    "exclamation",
    "mark",
    "sign",
    "quote",
    "parenthesis",
    "bracket",
    "brace",
];

/// Symbol words that also spell out a web address ("example dot com slash
/// docs").
const ADDRESS_SYMBOL_WORDS: &[&str] = &["dot", "colon", "dash", "hyphen", "slash", "underscore"];

/// Symbol words that join two numbers ("five dash one", "two plus two").
const NUMBER_JOINERS: &[&str] = &["dot", "colon", "dash", "hyphen", "slash", "plus", "equals"];

/// Put in front of a word to stop the converter recognising it. A control
/// character, so it cannot collide with transcribed text, and one byte long:
/// the converter mixes byte and character offsets when it restores capitals.
const SHIELD: char = '\u{1A}';

fn set_of(words: &'static [&'static str]) -> HashSet<&'static str> {
    words.iter().copied().collect()
}

fn number_words() -> &'static HashSet<&'static str> {
    static S: OnceLock<HashSet<&'static str>> = OnceLock::new();
    S.get_or_init(|| set_of(NUMBER_WORDS))
}

fn never_alone() -> &'static HashSet<&'static str> {
    static S: OnceLock<HashSet<&'static str>> = OnceLock::new();
    S.get_or_init(|| set_of(NEVER_ALONE))
}

fn normalize_word(w: &str) -> String {
    w.trim_matches(|c: char| !c.is_alphanumeric() && c != '.' && c != '\'')
        .to_lowercase()
}

/// Whether a sentence is worth handing to the converter at all.
fn has_quantity_trigger(sentence: &str) -> bool {
    let words: Vec<String> = sentence.split_whitespace().map(normalize_word).collect();

    let marker = words.iter().any(|w| {
        CURRENCY.contains(&w.as_str())
            || TIME_MARKERS.contains(&w.as_str())
            || UNITS.contains(&w.as_str())
    });
    if marker {
        return true;
    }
    // "a m" / "p m" arrive as two tokens from most engines.
    for pair in words.windows(2) {
        if (pair[0] == "a" || pair[0] == "p") && pair[1] == "m" {
            return true;
        }
    }
    // A compound number ("twenty five") is a quantity almost by definition.
    words
        .windows(2)
        .any(|p| number_words().contains(p[0].as_str()) && number_words().contains(p[1].as_str()))
}

/// Reject a rewrite that turns a single prose-heavy word into a digit.
fn rewrite_is_safe(before: &[&str], after: &[&str]) -> bool {
    // Eating whitespace across several words is the email/URL failure mode.
    if before.len() > 1 && after.len() == 1 && after[0].contains('@') {
        return false;
    }
    if before.len() == 1 {
        let w = normalize_word(before[0]);
        if never_alone().contains(w.as_str()) {
            return false;
        }
    }
    true
}

/// Split on sentence terminators, keeping the terminator with its sentence.
///
/// A full stop is not automatically a sentence end. Splitting naively cut
/// "Meet me at 3.30 p.m." into three fragments, none of which still looked
/// like a time, so nothing was converted. A terminator only ends a sentence
/// when it is not inside a decimal, not part of a single-letter abbreviation
/// ("p.m.", "e.g."), and is followed by whitespace then a capital - or by
/// nothing at all.
fn sentences(text: &str) -> Vec<&str> {
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let mut out = Vec::new();
    let mut start = 0usize;

    for (idx, &(_, c)) in chars.iter().enumerate() {
        if !matches!(c, '.' | '!' | '?') {
            continue;
        }
        let prev = idx.checked_sub(1).map(|k| chars[k].1);
        let next = chars.get(idx + 1).map(|&(_, c)| c);

        if c == '.' {
            // A decimal point: "3.30".
            if prev.is_some_and(|p| p.is_ascii_digit()) && next.is_some_and(|n| n.is_ascii_digit())
            {
                continue;
            }
            // A single-letter abbreviation: the "p." and "m." of "p.m.".
            let two_back = idx.checked_sub(2).map(|k| chars[k].1);
            if prev.is_some_and(|p| p.is_alphabetic())
                && two_back.is_none_or(|b| !b.is_alphanumeric())
            {
                continue;
            }
        }

        // Only a capital (or the end of the text) starts a new sentence.
        let mut j = idx + 1;
        while let Some(&(_, w)) = chars.get(j) {
            if w.is_whitespace() {
                j += 1;
            } else {
                break;
            }
        }
        match chars.get(j) {
            Some(&(_, w)) if !w.is_uppercase() => continue,
            _ => {}
        }

        let cut = chars.get(j).map(|&(k, _)| k).unwrap_or(text.len());
        out.push(&text[start..cut]);
        start = cut;
    }

    if start < text.len() {
        out.push(&text[start..]);
    }
    out
}

/// Split hyphenated number compounds so the converter can see them:
/// "Twenty-five" -> "Twenty five". Only fires when both halves are number
/// words, so "well-known" and "twenty-odd" are untouched.
fn despace_hyphenated_numbers(sentence: &str) -> String {
    sentence
        .split_whitespace()
        .map(|word| {
            let core = word.trim_matches(|c: char| !c.is_alphanumeric() && c != '-');
            if let Some((a, b)) = core.split_once('-') {
                if number_words().contains(a.to_lowercase().as_str())
                    && number_words().contains(b.to_lowercase().as_str())
                {
                    return word.replacen('-', " ", 1);
                }
            }
            word.to_string()
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn is_number(word: &str) -> bool {
    let word = normalize_word(word);
    number_words().contains(word.as_str()) || word.starts_with(|c: char| c.is_ascii_digit())
}

/// Whether a sentence spells out a web address. "The dot" and a "dot" that
/// ends a clause are the word.
fn has_address(words: &[&str]) -> bool {
    words
        .iter()
        .any(|w| matches!(normalize_word(w).as_str(), "http" | "https"))
        || words.windows(3).any(|w| {
            w[1].eq_ignore_ascii_case("dot")
                && !matches!(
                    normalize_word(w[0]).as_str(),
                    "the" | "a" | "this" | "that" | "each" | "every"
                )
        })
}

/// Hide symbol words from the converter where they are prose: "the trial
/// period ends in a week" must not become "the trial . ends in a week".
///
/// Spoken punctuation has its own setting and has already run by now, so a
/// "period" still in the text is the word. A symbol word stays visible where
/// it belongs to a quantity ("ten percent", "five dash one") or an address.
fn shield_symbol_words(sentence: &str) -> String {
    let words: Vec<&str> = sentence.split_whitespace().collect();
    let has_address = has_address(&words);
    words
        .iter()
        .enumerate()
        .map(|(i, word)| {
            let name = word
                .trim_matches(|c: char| !c.is_alphanumeric())
                .to_lowercase();
            let name = name.as_str();
            let symbol = SYMBOL_WORDS.contains(&name)
                || (ADDRESS_SYMBOL_WORDS.contains(&name) && !has_address);
            let after_number = i > 0 && is_number(words[i - 1]);
            let before_number = words.get(i + 1).is_some_and(|next| is_number(next));
            let in_quantity = after_number
                && (name == "percent" || (before_number && NUMBER_JOINERS.contains(&name)));
            if symbol && !in_quantity {
                format!("{SHIELD}{word}")
            } else {
                word.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// The converter emits a zero-padded hour ("03:30 p.m."), which is wrong for
/// a 12-hour clock.
fn strip_leading_zero_hour(text: &str) -> String {
    static RE: OnceLock<regex::Regex> = OnceLock::new();
    let re = RE.get_or_init(|| {
        regex::Regex::new(r"\b0(\d:\d{2})")
            .expect("BUG: leading-zero regex is a compile-time constant and must be valid")
    });
    re.replace_all(text, "$1").into_owned()
}

/// Engines write a clock time with a full stop ("3.30 p.m."). Only rewrite
/// when a meridiem marker follows, so a decimal or a price is never touched.
fn fix_time_separator(text: &str) -> String {
    static RE: OnceLock<regex::Regex> = OnceLock::new();
    let re = RE.get_or_init(|| {
        regex::Regex::new(r"(?i)\b(\d{1,2})\.(\d{2})(\s*[ap]\.?m\.?)")
            .expect("BUG: time-separator regex is a compile-time constant and must be valid")
    });
    re.replace_all(text, "$1:$2$3").into_owned()
}

/// Apply inverse text normalization, conservatively.
pub fn apply(text: &str) -> String {
    let opts = text_processing_rs::NormalizeOptions {
        concat_compound_numbers: false,
        max_span_tokens: None,
        // "give me a second" must not become "a 2nd".
        disable_bare_second: true,
    };

    let mut out = String::with_capacity(text.len());
    for sentence in sentences(text) {
        if !has_quantity_trigger(sentence) {
            out.push_str(sentence);
            continue;
        }
        // Engines hyphenate compounds ("Twenty-five dollars"), which the
        // converter's grammars do not recognise. Feed it spaced words but
        // reconcile against what the user actually said.
        let spaced = despace_hyphenated_numbers(sentence);
        let shielded = shield_symbol_words(&spaced);
        let converted = text_processing_rs::normalize_sentence_with_options(&shielded, opts);
        let converted = converted.replace(SHIELD, "");
        let converted = strip_leading_zero_hour(&converted);
        let converted = fix_time_separator(&converted);
        out.push_str(&reconcile(sentence, &converted));
    }
    out
}

/// Accept the converter's rewrites one at a time, keeping the original words
/// wherever a rewrite looks like prose damage.
fn reconcile(original: &str, converted: &str) -> String {
    use super::diff::{word_diff, SpanKind};

    let spans = word_diff(original, converted);
    let mut parts: Vec<String> = Vec::new();
    let mut i = 0usize;
    while i < spans.len() {
        match spans[i].kind {
            SpanKind::Same => parts.push(spans[i].text.clone()),
            SpanKind::Deleted => {
                // A deletion followed by an insertion is one replacement.
                let inserted = spans
                    .get(i + 1)
                    .filter(|s| s.kind == SpanKind::Inserted)
                    .map(|s| s.text.clone());
                let before: Vec<&str> = spans[i].text.split_whitespace().collect();
                match inserted {
                    Some(after_text) => {
                        let after: Vec<&str> = after_text.split_whitespace().collect();
                        if rewrite_is_safe(&before, &after) {
                            parts.push(after_text);
                        } else {
                            parts.push(spans[i].text.clone());
                        }
                        i += 1; // consume the insertion too
                    }
                    // Pure deletion: the converter dropped words. Never
                    // silently lose dictation, so keep them.
                    None => parts.push(spans[i].text.clone()),
                }
            }
            SpanKind::Inserted => parts.push(spans[i].text.clone()),
        }
        i += 1;
    }

    // Preserve the original's trailing whitespace so sentences rejoin cleanly.
    let trailing: String = original
        .chars()
        .rev()
        .take_while(|c| c.is_whitespace())
        .collect();
    format!("{}{}", parts.join(" "), trailing)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Real Parakeet output, dictated by the maintainer. These are the cases
    /// that must not regress: the engine already normalises some numbers and
    /// hyphenates compounds, so the input here is not raw spoken form.
    #[test]
    fn real_engine_output_prose_is_untouched() {
        for s in [
            "22 open issues.",
            "One of the things we need.",
            "No one knows.",
            "The first thing we need.",
            "Send it to Pete at turn.travel.",
            "Version one point two point three",
        ] {
            assert_eq!(apply(s), s, "must not rewrite: {s}");
        }
    }

    /// SenseVoice through the GGUF worker applies its own ITN (transcribe.cpp
    /// 0.5 turned it on by default), so its text arrives cased, punctuated
    /// and with numbers already written as digits. Running ours on top must
    /// leave it as the engine wrote it.
    #[test]
    fn sensevoice_itn_output_is_untouched() {
        for s in [
            "And so my fellow Americans ask not what your country can do for you, ask what you can do for your country.",
            "However, due to the slow communication channels, styles in the West could lag behind by 25 to 30 years.",
            "开饭时间早上9点至下午5点。",
            "うちの中学は弁当制で持っていきない場合は50円の学校販売のパンを買う。",
        ] {
            assert_eq!(apply(s), s, "must not rewrite: {s}");
        }
    }

    #[test]
    fn hyphenated_currency_converts() {
        assert_eq!(apply("Twenty-five dollars a month."), "$25 a month.");
    }

    #[test]
    fn spoken_form_currency_and_time_convert() {
        assert_eq!(
            apply("it will cost twenty five dollars a month"),
            "it will cost $25 a month"
        );
        assert_eq!(apply("meet me at three thirty p m"), "meet me at 3:30 p.m.");
    }

    #[test]
    fn a_lone_number_word_never_becomes_a_digit() {
        // Even inside a sentence the converter is allowed to touch, a bare
        // prose-heavy number word is kept.
        assert_eq!(
            apply("one of the things costs twenty five dollars"),
            "one of the things costs $25"
        );
    }

    #[test]
    fn bare_second_stays_a_second() {
        assert_eq!(apply("give me a second"), "give me a second");
        assert_eq!(
            apply("give me a second, it costs twenty five dollars"),
            "give me a second, it costs $25"
        );
    }

    #[test]
    fn sentences_without_a_quantity_are_skipped_entirely() {
        let s = "We shipped the cleanup pipeline and it works well.";
        assert_eq!(apply(s), s);
    }

    #[test]
    fn multi_sentence_text_keeps_its_shape() {
        let out = apply("No one knows. It costs twenty five dollars. The first thing we need.");
        assert_eq!(out, "No one knows. It costs $25. The first thing we need.");
    }

    #[test]
    fn hyphen_splitting_only_applies_to_number_pairs() {
        let s = "It is a well-known follow-up issue.";
        assert_eq!(apply(s), s);
    }

    #[test]
    fn engine_clock_times_get_a_colon() {
        assert_eq!(apply("Meet me at 3.30 p.m."), "Meet me at 3:30 p.m.");
        assert_eq!(apply("Standup is 4.15 a.m."), "Standup is 4:15 a.m.");
    }

    #[test]
    fn decimals_and_prices_keep_their_full_stop() {
        // No meridiem marker, so these must not become clock times.
        assert_eq!(apply("it costs $3.30 a month"), "it costs $3.30 a month");
        assert_eq!(apply("version 1.20 shipped"), "version 1.20 shipped");
    }

    #[test]
    fn symbol_words_in_prose_stay_words() {
        for s in [
            "The trial period ends in a week, so add a comma after the name.",
            "A small percent of days were wet.",
            "In a week, period.",
        ] {
            assert_eq!(apply(s), s, "must not rewrite: {s}");
        }
        assert_eq!(
            apply("The two day trial period costs twenty five dollars."),
            "The two day trial period costs $25."
        );
        assert_eq!(
            apply("Three hundred and fifty dollars plus tax."),
            "$350 plus tax."
        );
        assert_eq!(
            apply("is the question mark twenty five dollars"),
            "is the question mark $25"
        );
        assert_eq!(
            apply("The dot and the dash cost twenty five dollars."),
            "The dot and the dash cost $25."
        );
        assert_eq!(
            apply("Step one, period two costs twenty five dollars."),
            "Step one, period two costs $25."
        );
        // Hiding a word must not cost a later one its capital.
        assert_eq!(
            apply("The period with Doctor Smith lasts a week or so."),
            "The period with Dr. Smith lasts a week or so."
        );
    }

    #[test]
    fn symbol_words_inside_a_quantity_or_address_still_convert() {
        assert_eq!(apply("It is ten percent less."), "It is 10 % less.");
        assert_eq!(
            apply("call five five five dash one two three four in five minutes flat"),
            "call 555 - 1234 in 5 minutes flat"
        );
        assert_eq!(
            apply("go to example dot com slash docs and pay twenty five dollars"),
            "go to example.com/docs and pay twenty five dollars"
        );
        assert_eq!(
            apply("Go to https colon slash slash example dot com and pay twenty five dollars."),
            "Go to https://example.com and pay twenty five dollars."
        );
    }
}
