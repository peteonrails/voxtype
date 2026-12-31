//! Splitting long audio into model-sized windows, and stitching the results
//! back together.
//!
//! Several ONNX engines have a hard ceiling on how much audio one forward
//! pass can take, and we were handing them whole recordings regardless. The
//! failures differ by engine — Cohere degenerates past its declared 35-second
//! clip window and its memory use climbs with the frame count (#551), while
//! Parakeet TDT aborts outright with a broadcast error from a fixed-size
//! attention bias (#288) — but the shape of the fix is the same: cut the
//! audio into overlapping windows, transcribe each, and rejoin.
//!
//! This module deliberately holds no engine types, so it compiles and its
//! tests run without the `cohere` or `parakeet` features. Both of those need
//! an ONNX Runtime prebuilt to link, which CI and most development machines
//! do not have, and logic that only gets exercised on a release builder is
//! logic nobody is checking.

use super::lines::TimedWord;

/// Time tolerance (seconds) around a window overlap region when selecting
/// candidate words for stitching, accommodating minor word-timing jitter
/// between independent encoder passes.
const OVERLAP_TIME_MARGIN_SECS: f32 = 0.75;
/// Maximum timestamp difference (seconds) between two matched words in
/// consecutive windows for them to be treated as the same spoken word.
const MAX_MATCH_TIME_DIFF_SECS: f32 = 2.5;
/// Tighter timestamp difference for single-word interior anchor matches.
const SINGLE_WORD_ANCHOR_MAX_DIFF_SECS: f32 = 0.75;

/// Sample offsets of each window over `sample_count` samples.
///
/// Windows are `window` samples long and advance by `window - overlap`, so
/// consecutive windows share `overlap` samples of audio. The last window is
/// truncated at the end of the buffer rather than padded.
///
/// Returns a single full-length window when the audio already fits, so the
/// caller's short-input path stays byte-identical to a non-windowed run.
pub fn windows(sample_count: usize, window: usize, overlap: usize) -> Vec<(usize, usize)> {
    if sample_count == 0 || window == 0 {
        return Vec::new();
    }
    if sample_count <= window {
        return vec![(0, sample_count)];
    }

    // Clamped so a misconfigured overlap cannot stall the loop.
    let stride = window.saturating_sub(overlap).max(1);
    let mut out = Vec::new();
    let mut start = 0usize;
    loop {
        let end = (start + window).min(sample_count);
        out.push((start, end));
        if end == sample_count {
            break;
        }
        start += stride;
    }
    out
}

/// Overlapping windows whose right boundary is shifted up to `search` samples
/// earlier to land on the quietest pause near `start + window`, preventing
/// hard mid-word cuts while preserving overlap for stitching (#1053).
///
/// Short audio (`<= window`) returns a single `(0, samples.len())` span,
/// keeping short dictations identical to a non-windowed run.
pub fn quiet_windows(
    samples: &[f32],
    window: usize,
    overlap: usize,
    search: usize,
) -> Vec<(usize, usize)> {
    let sample_count = samples.len();
    if sample_count == 0 || window == 0 {
        return Vec::new();
    }
    if sample_count <= window {
        return vec![(0, sample_count)];
    }

    let overlap_clamped = overlap.min(window.saturating_sub(1));
    let mut out = Vec::new();
    let mut start = 0usize;
    while sample_count - start > window {
        let target = start + window;
        let cut = if search == 0 {
            target
        } else {
            let high = target.min(sample_count - 1);
            let min_cut = (start + overlap_clamped + 1).min(high);
            let low = target.saturating_sub(search).max(min_cut);
            super::cohere_chunking::quietest_cut(samples, low, high, target)
        };
        out.push((start, cut));
        start = cut.saturating_sub(overlap_clamped).max(start + 1);
    }
    out.push((start, sample_count));
    out
}

/// True when every sample in the window sits below -120 dBFS (pure digital
/// silence). Skipping dead-zero windows avoids wasted passes and silence
/// hallucinations without ever risking dropping quiet speech.
pub fn is_digital_silence(samples: &[f32]) -> bool {
    samples.iter().all(|&s| s.abs() < 1e-6)
}

fn norm_word(w: &str) -> String {
    w.trim_matches(|c: char| !c.is_alphanumeric())
        .to_lowercase()
}

/// Reconstruct clean transcript text from stitched [`TimedWord`]s, joining
/// punctuation-only tokens without a leading space (matching `lines_from_words`).
pub fn join_timed_words(words: &[TimedWord]) -> String {
    let mut out = String::new();
    for w in words {
        let piece = w.text.trim();
        if piece.is_empty() {
            continue;
        }
        if !out.is_empty() && !piece.chars().all(|c| c.is_ascii_punctuation()) {
            out.push(' ');
        }
        out.push_str(piece);
    }
    out
}

/// Stitch `next` (whose timestamps are already shifted to absolute recording
/// seconds) onto `acc`, deduplicating words inside `overlap_range` when the
/// two windows overlap in time.
///
/// Only words near `overlap_range` participate in matching, so repeated
/// phrases separated by silence or non-overlapping windows are never falsely
/// deleted (#1053).
pub fn merge_overlapping_words(
    acc: &mut Vec<TimedWord>,
    next: Vec<TimedWord>,
    overlap_range: Option<(f32, f32)>,
) {
    if next.is_empty() {
        return;
    }
    if acc.is_empty() {
        *acc = next;
        return;
    }

    let Some((ov_start, ov_end)) = overlap_range.filter(|(s, e)| e > s) else {
        acc.extend(next);
        return;
    };

    // Restrict overlap matching to words that actually land in/near the
    // shared audio region. If either side is silent through the overlap,
    // plain concatenation keeps both passes intact.
    let Some(acc_ov_start) = acc
        .iter()
        .position(|w| w.end_secs >= ov_start - OVERLAP_TIME_MARGIN_SECS)
    else {
        acc.extend(next);
        return;
    };
    let Some(next_ov_end) = next
        .iter()
        .rposition(|w| w.start_secs <= ov_end + OVERLAP_TIME_MARGIN_SECS)
        .map(|idx| idx + 1)
    else {
        acc.extend(next);
        return;
    };

    let acc_tail = &acc[acc_ov_start..];
    let next_head = &next[..next_ov_end];
    let acc_norms: Vec<String> = acc_tail.iter().map(|w| norm_word(&w.text)).collect();
    let next_norms: Vec<String> = next_head.iter().map(|w| norm_word(&w.text)).collect();

    // Tier 1: exact suffix of acc_tail == prefix of next_head with plausible
    // timestamps (matches merge_overlapping, scoped strictly to the overlap).
    let max_k = acc_tail.len().min(next_head.len());
    for k in (1..=max_k).rev() {
        let a_slice = &acc_tail[acc_tail.len() - k..];
        let a_norm = &acc_norms[acc_norms.len() - k..];
        let b_slice = &next_head[..k];
        let b_norm = &next_norms[..k];
        let matches = a_norm
            .iter()
            .zip(b_norm.iter())
            .zip(a_slice.iter().zip(b_slice.iter()))
            .all(|((na, nb), (wa, wb))| {
                !na.is_empty()
                    && na == nb
                    && (wa.start_secs - wb.start_secs).abs() <= MAX_MATCH_TIME_DIFF_SECS
            });
        if matches {
            acc.extend(next.into_iter().skip(k));
            return;
        }
    }

    // Tier 2: longest contiguous interior anchor inside the overlap. Handles
    // mid-word truncation at the right edge of window i or number/formatting
    // drift at the left edge of window i+1 (e.g. "41" vs "forty one").
    let mid_secs = 0.5 * (ov_start + ov_end);
    let mut best_anchor: Option<(usize, usize, usize, f32, f32)> = None;
    for i in 0..acc_tail.len() {
        if acc_norms[i].is_empty() {
            continue;
        }
        for j in 0..next_head.len() {
            if acc_norms[i] != next_norms[j] {
                continue;
            }
            let mut run = 0usize;
            let mut dt_sum = 0.0f32;
            while i + run < acc_tail.len() && j + run < next_head.len() {
                let na = &acc_norms[i + run];
                let nb = &next_norms[j + run];
                if na.is_empty() || na != nb {
                    break;
                }
                let dt = (acc_tail[i + run].start_secs - next_head[j + run].start_secs).abs();
                if dt > MAX_MATCH_TIME_DIFF_SECS {
                    break;
                }
                dt_sum += dt;
                run += 1;
            }
            if run == 0 {
                continue;
            }
            let avg_dt = dt_sum / run as f32;
            if run == 1 && avg_dt > SINGLE_WORD_ANCHOR_MAX_DIFF_SECS {
                continue;
            }
            let anchor_center = 0.5 * (acc_tail[i].start_secs + acc_tail[i + run - 1].end_secs);
            let dist_mid = (anchor_center - mid_secs).abs();
            let better = match best_anchor {
                None => true,
                Some((_, _, best_run, best_dt, best_dist)) => {
                    run > best_run
                        || (run == best_run
                            && (avg_dt + 0.05 < best_dt
                                || ((avg_dt - best_dt).abs() <= 0.05 && dist_mid < best_dist)))
                }
            };
            if better {
                best_anchor = Some((i, j, run, avg_dt, dist_mid));
            }
        }
    }

    if let Some((i, j, run, _, _)) = best_anchor {
        acc.truncate(acc_ov_start + i + run);
        acc.extend(next.into_iter().skip(j + run));
        return;
    }

    // Tier 3: no matching anchor words inside the overlap — splice cleanly at
    // the overlap midpoint so both passes keep their interior away from edges
    // without duplicating the overlap window.
    let keep_acc = acc_ov_start
        + acc_tail
            .iter()
            .take_while(|w| 0.5 * (w.start_secs + w.end_secs) < mid_secs)
            .count();
    let skip_next = next_head
        .iter()
        .take_while(|w| 0.5 * (w.start_secs + w.end_secs) < mid_secs)
        .count();
    acc.truncate(keep_acc);
    acc.extend(next.into_iter().skip(skip_next));
}

/// Stitch `(window_span, text, words)` passes produced over overlapping
/// windows of a long recording into a single transcript and monotonic
/// [`TimedWord`] stream with absolute recording timestamps (#1053).
pub fn stitch_window_passes(
    passes: Vec<((usize, usize), String, Vec<TimedWord>)>,
    sample_rate: usize,
) -> (String, Vec<TimedWord>) {
    let sr = sample_rate.max(1) as f32;
    let mut stitched_words: Vec<TimedWord> = Vec::new();
    let mut fallback_text = String::new();
    let mut any_text_without_words = false;
    let mut prev_end_secs: Option<f32> = None;

    for ((begin, end), raw_text, mut words) in passes {
        let trimmed = raw_text.trim();
        let begin_secs = begin as f32 / sr;
        let end_secs = end as f32 / sr;
        if trimmed.is_empty() && words.is_empty() {
            continue;
        }
        let overlap_range = prev_end_secs
            .filter(|&prev_end| prev_end > begin_secs)
            .map(|prev_end| (begin_secs, prev_end));

        if !trimmed.is_empty() {
            fallback_text = if overlap_range.is_some() {
                merge_overlapping(&fallback_text, trimmed)
            } else if fallback_text.is_empty() {
                trimmed.to_string()
            } else {
                format!("{fallback_text} {trimmed}")
            };
        }

        if words.is_empty() {
            if !trimmed.is_empty() {
                any_text_without_words = true;
            }
        } else {
            for w in &mut words {
                w.start_secs += begin_secs;
                w.end_secs += begin_secs;
            }
            merge_overlapping_words(&mut stitched_words, words, overlap_range);
        }

        prev_end_secs = Some(end_secs);
    }

    if stitched_words.is_empty() || any_text_without_words {
        (fallback_text, stitched_words)
    } else {
        let text = join_timed_words(&stitched_words);
        (text, stitched_words)
    }
}

/// Join two consecutive window transcripts, dropping the text the shared
/// audio caused both of them to contain.
///
/// Consecutive windows overlap, so the tail of one and the head of the next
/// describe the same speech and usually decode to the same words. Take the
/// longest run of words that agrees and keep it once.
///
/// Comparison ignores case and surrounding punctuation, because the two
/// passes see different context and punctuate the shared region differently.
/// When nothing agrees — the overlap fell in silence, or the passes genuinely
/// disagree — fall back to plain concatenation. That repeats a few words,
/// where guessing at a join would delete speech, and repetition is the
/// failure a user can see and recover from.
pub fn merge_overlapping(acc: &str, next: &str) -> String {
    let next = next.trim();
    let acc = acc.trim();
    if acc.is_empty() {
        return next.to_string();
    }
    if next.is_empty() {
        return acc.to_string();
    }

    let norm = |w: &str| {
        w.trim_matches(|c: char| !c.is_alphanumeric())
            .to_lowercase()
    };
    let acc_words: Vec<&str> = acc.split_whitespace().collect();
    let next_words: Vec<&str> = next.split_whitespace().collect();

    // An overlap longer than either side cannot be a real repeat, and the
    // shared region is bounded by the overlap duration in any case.
    let max_k = acc_words.len().min(next_words.len()).min(64);
    for k in (1..=max_k).rev() {
        let tail = &acc_words[acc_words.len() - k..];
        let head = &next_words[..k];
        if tail
            .iter()
            .zip(head.iter())
            .all(|(a, b)| norm(a) == norm(b) && !norm(a).is_empty())
        {
            let rest = next_words[k..].join(" ");
            if rest.is_empty() {
                return acc.to_string();
            }
            return format!("{acc} {rest}");
        }
    }
    format!("{acc} {next}")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Consecutive windows share audio, so both transcribe the same speech.
    /// Keeping it once is the point; keeping it twice reads as a stutter, and
    /// keeping it zero times deletes what the user said.
    #[test]
    fn overlapping_windows_keep_the_shared_words_once() {
        assert_eq!(
            merge_overlapping("the quick brown fox jumps over", "jumps over the lazy dog"),
            "the quick brown fox jumps over the lazy dog"
        );
    }

    /// The two passes see different context, so they punctuate and capitalize
    /// the shared region differently. If that defeated the match, every merge
    /// would fall back to duplicating the overlap.
    #[test]
    fn overlap_matching_ignores_case_and_punctuation() {
        assert_eq!(
            merge_overlapping(
                "we should ship it on friday,",
                "Friday we can cut the release"
            ),
            "we should ship it on friday, we can cut the release"
        );
    }

    /// When the overlap lands in silence or the passes genuinely disagree,
    /// there is nothing to match. Concatenating repeats a few words; guessing
    /// at a join would delete speech.
    #[test]
    fn disagreeing_windows_concatenate_rather_than_drop_speech() {
        assert_eq!(
            merge_overlapping("first window ends here", "second window starts elsewhere"),
            "first window ends here second window starts elsewhere"
        );
    }

    /// A window that decodes to nothing must not erase what came before it or
    /// leave stray whitespace behind.
    #[test]
    fn empty_windows_are_absorbed() {
        assert_eq!(merge_overlapping("", "opening words"), "opening words");
        assert_eq!(merge_overlapping("kept text", ""), "kept text");
        assert_eq!(merge_overlapping("", ""), "");
        assert_eq!(merge_overlapping("kept text", "   "), "kept text");
    }

    /// A window whose entire content already appeared in the previous one
    /// adds nothing, and must not leave a trailing space.
    #[test]
    fn a_fully_contained_window_adds_nothing() {
        assert_eq!(
            merge_overlapping("alpha beta gamma", "beta gamma"),
            "alpha beta gamma"
        );
    }

    /// A run of pure punctuation normalizes to the empty string. Treating
    /// that as agreement would splice two unrelated windows together at an
    /// arbitrary point.
    #[test]
    fn punctuation_only_tokens_do_not_count_as_a_match() {
        let merged = merge_overlapping("the meeting ended ...", "... and then we left");
        assert!(
            merged.contains("the meeting ended") && merged.contains("and then we left"),
            "both windows must survive, got {merged:?}"
        );
    }

    /// Audio that already fits produces exactly one full-length window, so
    /// the caller's short path is the same code it always ran.
    #[test]
    fn short_audio_is_a_single_window() {
        assert_eq!(windows(1000, 4000, 500), vec![(0, 1000)]);
        assert_eq!(windows(4000, 4000, 500), vec![(0, 4000)]);
    }

    /// Windows must cover every sample and overlap by the requested amount,
    /// or the merge has nothing to match on and speech falls in the gaps.
    #[test]
    fn windows_cover_the_whole_buffer_and_overlap() {
        let w = windows(10_000, 4_000, 1_000);
        assert_eq!(w.first().unwrap().0, 0, "coverage must start at zero");
        assert_eq!(w.last().unwrap().1, 10_000, "coverage must reach the end");
        for pair in w.windows(2) {
            let (_, prev_end) = pair[0];
            let (next_start, _) = pair[1];
            assert!(
                next_start < prev_end,
                "consecutive windows must overlap, got {next_start} after {prev_end}"
            );
            assert_eq!(prev_end - next_start, 1_000, "overlap must be as requested");
        }
    }

    /// Degenerate inputs must terminate rather than loop forever building
    /// windows. An overlap at or beyond the window size is a configuration
    /// error, not a reason to hang the daemon.
    #[test]
    fn degenerate_parameters_still_terminate() {
        assert!(windows(0, 4_000, 500).is_empty());
        assert!(windows(10_000, 0, 500).is_empty());

        let w = windows(10_000, 4_000, 9_999);
        assert_eq!(w.last().unwrap().1, 10_000);
        assert!(!w.is_empty());
    }

    fn tw(text: &str, start_secs: f32, end_secs: f32) -> TimedWord {
        TimedWord {
            text: text.to_string(),
            start_secs,
            end_secs,
        }
    }

    #[test]
    fn quiet_windows_shifts_cuts_into_pauses_and_covers_entire_buffer() {
        const SR: usize = 16_000;
        let window = 60 * SR;
        let overlap = 5 * SR;
        let search = 3 * SR;

        // Short clip stays untouched as a single window.
        let short = vec![0.25f32; 45 * SR];
        assert_eq!(
            quiet_windows(&short, window, overlap, search),
            vec![(0, short.len())]
        );

        // 130s signal with an explicit pause centered at 58.2s (inside [57s, 60s]).
        let mut audio = vec![0.4f32; 130 * SR];
        let pause_center = 58 * SR + SR / 5;
        audio[pause_center - SR / 4..pause_center + SR / 4].fill(0.0);

        let spans = quiet_windows(&audio, window, overlap, search);
        assert_eq!(spans[0].0, 0);
        assert!(
            spans[0].1.abs_diff(pause_center) <= SR / 4,
            "first cut {} should land inside pause around {}",
            spans[0].1,
            pause_center
        );
        assert_eq!(spans.last().unwrap().1, audio.len());
        for &(a, b) in &spans {
            assert!(b > a && b - a <= window);
        }
        for pair in spans.windows(2) {
            assert_eq!(pair[0].1 - pair[1].0, overlap);
        }
    }

    #[test]
    fn stitch_window_passes_preserves_timestamps_across_one_hour_without_drops() {
        const SR: usize = 16_000;
        let spans = windows(3600 * SR, 60 * SR, 5 * SR);
        assert!(spans.len() > 60);

        // Build 720 distinct 5-second utterances across 0..3600s (one every 5s:
        // "Marker 0.", "Marker 1.", ..., "Marker 719."), emitting every
        // utterance whose span falls inside each window.
        let mut passes = Vec::new();
        for &(begin, end) in &spans {
            let w0 = begin as f32 / SR as f32;
            let w1 = end as f32 / SR as f32;
            let mut words = Vec::new();
            for u in 0..720usize {
                let u_start = u as f32 * 5.0 + 0.4;
                let u_mid = u_start + 0.6;
                let u_end = u_start + 1.4;
                if u_start >= w0 && u_end <= w1 {
                    words.push(tw("Marker", u_start - w0, u_mid - w0));
                    words.push(tw(&format!("{u}."), u_mid - w0, u_end - w0));
                }
            }
            let text = join_timed_words(&words);
            passes.push(((begin, end), text, words));
        }

        let (merged, stitched) = stitch_window_passes(passes, SR);
        assert_eq!(stitched.len(), 720 * 2);
        // Every single marker 0..719 appears once with exact cumulative timestamp.
        for u in 0..720usize {
            let w_label = &stitched[u * 2];
            let w_num = &stitched[u * 2 + 1];
            assert_eq!(w_label.text, "Marker");
            assert_eq!(w_num.text, format!("{u}."));
            let expected_start = u as f32 * 5.0 + 0.4;
            assert!(
                (w_label.start_secs - expected_start).abs() < 1e-2,
                "marker {u}: got {}, expected {expected_start}",
                w_label.start_secs
            );
        }
        assert!(merged.starts_with("Marker 0."));
        assert!(merged.ends_with("Marker 719."));

        // lines_from_words produces 720 timed segments spanning the full hour.
        let segments = super::super::lines::lines_from_words(&stitched);
        assert_eq!(segments.len(), 720);
        assert!((segments[0].start_secs - 0.4).abs() < 1e-2);
        assert!((segments[719].start_secs - (719.0 * 5.0 + 0.4)).abs() < 1e-2);
    }

    #[test]
    fn stitch_window_passes_recovers_truncated_boundary_via_interior_anchor() {
        const SR: usize = 16_000;
        // Reproduces the exact Parakeet TDT boundary artifact where window 0
        // truncates "Charlie forty one" to "Charlie forty" at 240s while
        // window 1 spells "41" as a digit at the left edge of the 5s overlap.
        let pass0_words = vec![
            tw("Alpha", 236.5, 236.9),
            tw("forty", 237.0, 237.2),
            tw("one,", 237.3, 237.6),
            tw("Bravo", 237.8, 238.2),
            tw("forty", 238.3, 238.5),
            tw("one,", 238.6, 238.9),
            tw("Charlie", 239.2, 239.6),
            tw("forty", 239.7, 239.95),
        ];
        // Window 1 starts at 235.0s, so local times are absolute - 235.0.
        let pass1_words = vec![
            tw("Alpha", 1.5, 1.9),
            tw("41", 2.0, 2.6),
            tw("Bravo", 2.8, 3.2),
            tw("forty", 3.3, 3.5),
            tw("one", 3.6, 3.9),
            tw("Charlie", 4.2, 4.6),
            tw("forty", 4.7, 4.95),
            tw("one.", 5.0, 5.4),
            tw("Alpha", 6.3, 6.7),
            tw("forty", 6.8, 7.1),
            tw("two.", 7.2, 7.6),
        ];

        let (text, words) = stitch_window_passes(
            vec![
                ((0, 240 * SR), join_timed_words(&pass0_words), pass0_words),
                (
                    (235 * SR, 285 * SR),
                    join_timed_words(&pass1_words),
                    pass1_words,
                ),
            ],
            SR,
        );

        assert_eq!(
            text,
            "Alpha forty one, Bravo forty one, Charlie forty one. Alpha forty two."
        );
        // Strictly monotonic timestamps with no duplicate "Alpha 41" or dropped "one."
        for pair in words.windows(2) {
            assert!(
                pair[1].start_secs >= pair[0].start_secs,
                "non-monotonic words: {pair:?}"
            );
        }
        assert!((words.last().unwrap().end_secs - 242.6).abs() < 1e-2);
    }

    #[test]
    fn stitch_window_passes_does_not_delete_repeated_phrases_across_silence() {
        const SR: usize = 16_000;
        // Window 0 (0..60s) has speech at 0..5s; windows 1 & 2 are silent;
        // window 3 (165..225s) starts with the exact same sentence at 180..185s.
        // Timestamp-blind merge_overlapping previously deleted window 3's copy.
        let sentence = |offset: f32| {
            vec![
                tw("This", offset + 0.0, offset + 0.3),
                tw("is", offset + 0.3, offset + 0.5),
                tw("a", offset + 0.5, offset + 0.6),
                tw("test.", offset + 0.6, offset + 1.0),
            ]
        };

        let (text, words) = stitch_window_passes(
            vec![
                ((0, 60 * SR), "This is a test.".into(), sentence(1.0)),
                ((55 * SR, 115 * SR), String::new(), Vec::new()),
                ((110 * SR, 170 * SR), String::new(), Vec::new()),
                (
                    (165 * SR, 225 * SR),
                    "This is a test.".into(),
                    sentence(15.0),
                ),
            ],
            SR,
        );
        assert_eq!(text, "This is a test. This is a test.");
        assert_eq!(words.len(), 8);
        assert!((words[0].start_secs - 1.0).abs() < 1e-2);
        assert!((words[4].start_secs - 180.0).abs() < 1e-2);

        // Even between adjacent overlapping windows [0..60s] and [55..115s],
        // when the overlap [55..60s] itself is silent, repeated words at 10s
        // and 75s must both survive.
        let (adj_text, adj_words) = stitch_window_passes(
            vec![
                ((0, 60 * SR), "This is a test.".into(), sentence(10.0)),
                (
                    (55 * SR, 115 * SR),
                    "This is a test.".into(),
                    sentence(20.0),
                ),
            ],
            SR,
        );
        assert_eq!(adj_text, "This is a test. This is a test.");
        assert_eq!(adj_words.len(), 8);
        assert!((adj_words[4].start_secs - 75.0).abs() < 1e-2);
    }

    #[test]
    fn stitch_window_passes_splices_disagreeing_overlap_at_midpoint() {
        const SR: usize = 16_000;
        // Overlap is [55.0, 60.0], midpoint is 57.5s. Completely different
        // spellings in the overlap still splice cleanly around 57.5s.
        let pass0 = vec![
            tw("alpha", 55.2, 56.0),
            tw("beta", 56.2, 57.0),
            tw("garbled_tail", 58.2, 59.5),
        ];
        let pass1 = vec![
            tw("garbled_head", 0.5, 1.5), // abs 55.5..56.5 (< 57.5)
            tw("gamma", 3.0, 3.8),        // abs 58.0..58.8 (>= 57.5)
            tw("delta", 6.0, 6.8),        // abs 61.0..61.8
        ];
        let (text, words) = stitch_window_passes(
            vec![
                ((0, 60 * SR), join_timed_words(&pass0), pass0),
                ((55 * SR, 115 * SR), join_timed_words(&pass1), pass1),
            ],
            SR,
        );
        assert_eq!(text, "alpha beta gamma delta");
        let starts: Vec<f32> = words.iter().map(|w| w.start_secs).collect();
        assert_eq!(starts, vec![55.2, 56.2, 58.0, 61.0]);
    }
}
