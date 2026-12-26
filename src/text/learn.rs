//! Phrase-level diff for `voxtype learn`.
//!
//! Compares a user-corrected dictation against the last transcript using
//! Ratcliff/Obershelp sequence matching. Only `Replace` opcodes become
//! `(spoken, replacement)` entries for `[text.replacements]`; pure inserts and
//! deletes are ignored, and low-similarity selections are refused so an
//! unrelated highlight cannot pollute the replacement table.

use std::path::{Path, PathBuf};

/// Minimum character-level similarity required to accept a correction.
pub const MIN_SIMILARITY: f64 = 0.35;

/// Outcome of comparing the last transcript against corrected text.
#[derive(Debug, Clone, PartialEq)]
pub enum LearnDiff {
    /// Trimmed texts are identical.
    Identical,
    /// Character similarity is below [`MIN_SIMILARITY`].
    TooDifferent { ratio: f64 },
    /// Texts are similar enough, but every edit is an insertion or deletion.
    NoReplacements,
    /// One or more `(from, to)` phrase replacements extracted from the diff.
    Replacements(Vec<(String, String)>),
}

/// Diff `transcript` against `corrected` and return replacement pairs.
pub fn diff_replacements(transcript: &str, corrected: &str) -> LearnDiff {
    let old = transcript.trim();
    let new = corrected.trim();

    if old == new {
        return LearnDiff::Identical;
    }

    let ratio = char_similarity(old, new);
    if ratio < MIN_SIMILARITY {
        return LearnDiff::TooDifferent { ratio };
    }

    let old_words: Vec<&str> = old.split_whitespace().collect();
    let new_words: Vec<&str> = new.split_whitespace().collect();
    let pairs = extract_replace_pairs(&old_words, &new_words);
    if pairs.is_empty() {
        LearnDiff::NoReplacements
    } else {
        LearnDiff::Replacements(pairs)
    }
}

/// Runtime file where the daemon persists the most recent raw transcript.
pub fn last_transcript_path() -> PathBuf {
    crate::config::Config::runtime_dir().join("last-transcript")
}

/// Persist the latest raw transcript for `voxtype learn`.
pub fn record_last_transcript(text: &str) {
    if let Err(err) = write_last_transcript(&last_transcript_path(), text) {
        tracing::debug!("Failed to record last transcript: {err}");
    }
}

fn write_last_transcript(path: &Path, text: &str) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, text)
}

/// Load the last transcript from the runtime file, falling back to journald.
pub fn load_last_transcript() -> Option<String> {
    read_last_transcript(&last_transcript_path()).or_else(load_last_transcript_from_journal)
}

fn read_last_transcript(path: &Path) -> Option<String> {
    let contents = std::fs::read_to_string(path).ok()?;
    let trimmed = contents.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

fn load_last_transcript_from_journal() -> Option<String> {
    let output = std::process::Command::new("journalctl")
        .args([
            "--user",
            "-u",
            "voxtype",
            "--output=cat",
            "--no-pager",
            "-n",
            "500",
        ])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    stdout.lines().rev().find_map(parse_transcribed_line)
}

/// Parse a `Transcribed: "..."` tracing log line back into the raw transcript.
pub fn parse_transcribed_line(line: &str) -> Option<String> {
    const PREFIX: &str = "Transcribed: \"";
    let rest = &line[line.find(PREFIX)? + PREFIX.len()..];
    unescape_rust_debug_str(rest)
}

fn unescape_rust_debug_str(input: &str) -> Option<String> {
    let mut out = String::new();
    let mut chars = input.chars();
    while let Some(ch) = chars.next() {
        match ch {
            '"' => return Some(out),
            '\\' => match chars.next()? {
                '"' => out.push('"'),
                '\\' => out.push('\\'),
                'n' => out.push('\n'),
                'r' => out.push('\r'),
                't' => out.push('\t'),
                '\'' => out.push('\''),
                '0' => out.push('\0'),
                'u' => {
                    if chars.next() != Some('{') {
                        return None;
                    }
                    let mut hex = String::new();
                    loop {
                        match chars.next()? {
                            '}' => break,
                            digit => hex.push(digit),
                        }
                    }
                    let scalar = u32::from_str_radix(&hex, 16).ok()?;
                    out.push(char::from_u32(scalar)?);
                }
                other => out.push(other),
            },
            plain => out.push(plain),
        }
    }
    None
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EditKind {
    Equal,
    Replace,
    Insert,
    Delete,
}

struct EditSpan {
    kind: EditKind,
    a_start: usize,
    a_end: usize,
    b_start: usize,
    b_end: usize,
}

fn char_similarity(a: &str, b: &str) -> f64 {
    let a_chars: Vec<char> = a.chars().collect();
    let b_chars: Vec<char> = b.chars().collect();
    let total = a_chars.len() + b_chars.len();
    if total == 0 {
        return 1.0;
    }
    let matched: usize = matching_blocks(&a_chars, &b_chars)
        .into_iter()
        .map(|(_, _, len)| len)
        .sum();
    (2 * matched) as f64 / total as f64
}

fn extract_replace_pairs(old_words: &[&str], new_words: &[&str]) -> Vec<(String, String)> {
    let mut pairs = Vec::new();
    for span in diff_spans(old_words, new_words) {
        if span.kind != EditKind::Replace {
            continue;
        }
        let shared_len = (span.a_end - span.a_start).min(span.b_end - span.b_start);
        if shared_len == 0 {
            continue;
        }
        let from = old_words[span.a_start..span.a_start + shared_len].join(" ");
        let to = new_words[span.b_start..span.b_start + shared_len].join(" ");
        if from != to {
            pairs.push((from, to));
        }
    }
    pairs
}

fn diff_spans<T: PartialEq>(a: &[T], b: &[T]) -> Vec<EditSpan> {
    let mut ai = 0;
    let mut bi = 0;
    let mut spans = Vec::new();

    for (match_a, match_b, len) in matching_blocks(a, b) {
        let kind = match (ai < match_a, bi < match_b) {
            (true, true) => Some(EditKind::Replace),
            (true, false) => Some(EditKind::Delete),
            (false, true) => Some(EditKind::Insert),
            (false, false) => None,
        };
        if let Some(kind) = kind {
            spans.push(EditSpan {
                kind,
                a_start: ai,
                a_end: match_a,
                b_start: bi,
                b_end: match_b,
            });
        }
        ai = match_a + len;
        bi = match_b + len;
        if len > 0 {
            spans.push(EditSpan {
                kind: EditKind::Equal,
                a_start: match_a,
                a_end: ai,
                b_start: match_b,
                b_end: bi,
            });
        }
    }

    spans
}

fn matching_blocks<T: PartialEq>(a: &[T], b: &[T]) -> Vec<(usize, usize, usize)> {
    let mut blocks = Vec::new();
    find_matching_blocks(a, 0, a.len(), b, 0, b.len(), &mut blocks);
    blocks.push((a.len(), b.len(), 0));
    blocks
}

fn find_matching_blocks<T: PartialEq>(
    a: &[T],
    a_lo: usize,
    a_hi: usize,
    b: &[T],
    b_lo: usize,
    b_hi: usize,
    out: &mut Vec<(usize, usize, usize)>,
) {
    let (match_a, match_b, len) = longest_contiguous_match(a, a_lo, a_hi, b, b_lo, b_hi);
    if len == 0 {
        return;
    }
    if match_a > a_lo && match_b > b_lo {
        find_matching_blocks(a, a_lo, match_a, b, b_lo, match_b, out);
    }
    out.push((match_a, match_b, len));
    if match_a + len < a_hi && match_b + len < b_hi {
        find_matching_blocks(a, match_a + len, a_hi, b, match_b + len, b_hi, out);
    }
}

fn longest_contiguous_match<T: PartialEq>(
    a: &[T],
    a_lo: usize,
    a_hi: usize,
    b: &[T],
    b_lo: usize,
    b_hi: usize,
) -> (usize, usize, usize) {
    let width = b_hi.saturating_sub(b_lo);
    if width == 0 || a_lo >= a_hi {
        return (a_lo, b_lo, 0);
    }

    let mut best = (a_lo, b_lo, 0usize);
    let mut prev_row = vec![0usize; width];
    let mut curr_row = vec![0usize; width];

    for (i, a_elem) in a.iter().enumerate().take(a_hi).skip(a_lo) {
        for (col, b_elem) in b[b_lo..b_hi].iter().enumerate() {
            if a_elem == b_elem {
                let run = if col == 0 { 1 } else { prev_row[col - 1] + 1 };
                curr_row[col] = run;
                if run > best.2 {
                    best = (i + 1 - run, b_lo + col + 1 - run, run);
                }
            } else {
                curr_row[col] = 0;
            }
        }
        std::mem::swap(&mut prev_row, &mut curr_row);
        curr_row.fill(0);
    }

    best
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_phrase_replacement_from_edited_dictation() {
        let transcript = "Het omaar gielen nu, doet het niet.";
        let corrected = "Het Omarchy menu doet het niet.";
        assert_eq!(
            diff_replacements(transcript, corrected),
            LearnDiff::Replacements(vec![(
                "omaar gielen".to_string(),
                "Omarchy menu".to_string()
            )])
        );
    }

    #[test]
    fn identical_text_returns_identical() {
        let text = "Het Omarchy menu doet het niet.";
        assert_eq!(diff_replacements(text, text), LearnDiff::Identical);
        assert_eq!(
            diff_replacements("  hello world  ", "hello world"),
            LearnDiff::Identical
        );
    }

    #[test]
    fn low_similarity_selection_is_refused() {
        match diff_replacements(
            "Het omaar gielen nu, doet het niet.",
            "completely unrelated text about cooking pasta tonight",
        ) {
            LearnDiff::TooDifferent { ratio } => {
                assert!(
                    ratio < MIN_SIMILARITY,
                    "ratio {ratio} should be below {MIN_SIMILARITY}"
                );
            }
            other => panic!("expected TooDifferent, got {other:?}"),
        }
    }

    #[test]
    fn insert_and_delete_only_edits_produce_no_replacements() {
        assert_eq!(
            diff_replacements("hello world", "hello there world"),
            LearnDiff::NoReplacements
        );
        assert_eq!(
            diff_replacements("hello there world", "hello world"),
            LearnDiff::NoReplacements
        );
    }

    #[test]
    fn similarity_ratio_matches_expected_value() {
        let ratio = char_similarity(
            "Het omaar gielen nu, doet het niet.",
            "Het Omarchy menu doet het niet.",
        );
        assert!((ratio - 0.7878).abs() < 0.01, "unexpected ratio {ratio}");
        assert!(ratio > MIN_SIMILARITY);
    }

    #[test]
    fn parses_transcribed_debug_log_lines() {
        assert_eq!(
            parse_transcribed_line(r#"2026-08-30T18:40:21Z DEBUG Transcribed: "hello world""#),
            Some("hello world".to_string())
        );
        assert_eq!(
            parse_transcribed_line(r#"Transcribed: "say \"hi\"""#),
            Some(r#"say "hi""#.to_string())
        );
        assert_eq!(
            parse_transcribed_line(r#"Transcribed: "caf\u{e9}""#),
            Some("café".to_string())
        );
        assert_eq!(parse_transcribed_line("unrelated log line"), None);
    }

    #[test]
    fn last_transcript_file_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("last-transcript");
        write_last_transcript(&path, "Het omaar gielen nu, doet het niet.").unwrap();
        assert_eq!(
            read_last_transcript(&path).as_deref(),
            Some("Het omaar gielen nu, doet het niet.")
        );
        write_last_transcript(&path, "   \n").unwrap();
        assert!(read_last_transcript(&path).is_none());
    }
}
