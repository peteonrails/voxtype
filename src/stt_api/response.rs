//! Response bodies for each `response_format`, in OpenAI's shapes.

use serde_json::json;

use super::ResponseFormat;
use crate::transcribe::TimedSegment;

/// What a transcription produced, ready to format.
#[derive(Debug, Clone, PartialEq)]
pub struct Transcript {
    pub text: String,
    /// Segment timings. Empty for the untimed formats.
    pub segments: Vec<TimedSegment>,
    /// Length of the decoded audio.
    pub duration_secs: f32,
    /// ISO-639-1 code of the language, when known.
    pub language: Option<String>,
    pub temperature: f32,
}

/// The body and its content type.
pub fn render(format: ResponseFormat, transcript: &Transcript) -> (String, &'static str) {
    const JSON: &str = "application/json";
    const TEXT: &str = "text/plain; charset=utf-8";
    match format {
        ResponseFormat::Json => (
            json!({ "text": transcript.text, "usage": usage(transcript) }).to_string(),
            JSON,
        ),
        ResponseFormat::Text => (format!("{}\n", transcript.text), TEXT),
        ResponseFormat::VerboseJson => (verbose_json(transcript).to_string(), JSON),
        ResponseFormat::Srt => (srt(&transcript.segments), TEXT),
        ResponseFormat::Vtt => (vtt(&transcript.segments), "text/vtt; charset=utf-8"),
    }
}

/// OpenAI bills transcription by audio duration and reports it as
/// `usage: {type: "duration", seconds}` in whole seconds.
fn usage(transcript: &Transcript) -> serde_json::Value {
    json!({ "type": "duration", "seconds": transcript.duration_secs.ceil() as u64 })
}

fn verbose_json(transcript: &Transcript) -> serde_json::Value {
    let segments: Vec<_> = transcript
        .segments
        .iter()
        .enumerate()
        .map(|(id, segment)| {
            json!({
                "id": id,
                "seek": 0,
                "start": round(segment.start_secs),
                "end": round(segment.end_secs),
                // OpenAI's segment text keeps Whisper's leading space.
                "text": format!(" {}", segment.text.trim()),
                "tokens": [],
                "temperature": transcript.temperature,
                "avg_logprob": 0.0,
                "compression_ratio": 0.0,
                "no_speech_prob": 0.0,
            })
        })
        .collect();
    json!({
        "task": "transcribe",
        "language": language_name(transcript.language.as_deref()),
        "duration": round(transcript.duration_secs),
        "text": transcript.text,
        "segments": segments,
        "usage": usage(transcript),
    })
}

fn round(secs: f32) -> f64 {
    (secs as f64 * 100.0).round() / 100.0
}

/// verbose_json names the language in English, lowercase ("english"), as
/// Whisper does.
fn language_name(code: Option<&str>) -> String {
    code.and_then(|c| {
        let id = voxasr::whisper_model::lang_id(c)?;
        voxasr::whisper_model::LANGUAGES
            .iter()
            .find(|&&(_, i, _)| i == id)
            .map(|&(_, _, full)| full)
    })
    .map(str::to_string)
    .or_else(|| code.map(str::to_string))
    .unwrap_or_else(|| "unknown".to_string())
}

fn srt(segments: &[TimedSegment]) -> String {
    let mut out = String::new();
    for (i, segment) in segments.iter().enumerate() {
        out.push_str(&format!(
            "{}\n{} --> {}\n{}\n\n",
            i + 1,
            timestamp(segment.start_secs, ','),
            timestamp(segment.end_secs, ','),
            segment.text.trim()
        ));
    }
    out
}

fn vtt(segments: &[TimedSegment]) -> String {
    let mut out = String::from("WEBVTT\n\n");
    for segment in segments {
        out.push_str(&format!(
            "{} --> {}\n{}\n\n",
            timestamp(segment.start_secs, '.'),
            timestamp(segment.end_secs, '.'),
            segment.text.trim()
        ));
    }
    out
}

/// `HH:MM:SS,mmm` (SRT) or `HH:MM:SS.mmm` (VTT).
fn timestamp(secs: f32, separator: char) -> String {
    let ms = (secs.max(0.0) as f64 * 1000.0).round() as u64;
    format!(
        "{:02}:{:02}:{:02}{}{:03}",
        ms / 3_600_000,
        ms / 60_000 % 60,
        ms / 1000 % 60,
        separator,
        ms % 1000
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Transcript {
        Transcript {
            text: "Hello there. General Kenobi.".into(),
            segments: vec![
                TimedSegment {
                    text: "Hello there.".into(),
                    start_secs: 0.0,
                    end_secs: 1.5,
                    words: Vec::new(),
                },
                TimedSegment {
                    text: " General Kenobi.".into(),
                    start_secs: 1.5,
                    end_secs: 3725.25,
                    words: Vec::new(),
                },
            ],
            duration_secs: 3725.3,
            language: Some("en".into()),
            temperature: 0.0,
        }
    }

    #[test]
    fn json_is_text_and_usage() {
        let (body, ct) = render(ResponseFormat::Json, &sample());
        assert_eq!(ct, "application/json");
        let v: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(v["text"], "Hello there. General Kenobi.");
        assert_eq!(v["usage"]["type"], "duration");
        assert_eq!(v["usage"]["seconds"], 3726);
    }

    #[test]
    fn text_ends_with_a_newline() {
        let (body, ct) = render(ResponseFormat::Text, &sample());
        assert_eq!(body, "Hello there. General Kenobi.\n");
        assert!(ct.starts_with("text/plain"));
    }

    #[test]
    fn srt_and_vtt_number_and_time_each_segment() {
        let (body, _) = render(ResponseFormat::Srt, &sample());
        assert_eq!(
            body,
            "1\n00:00:00,000 --> 00:00:01,500\nHello there.\n\n\
             2\n00:00:01,500 --> 01:02:05,250\nGeneral Kenobi.\n\n"
        );
        let (body, ct) = render(ResponseFormat::Vtt, &sample());
        assert_eq!(ct, "text/vtt; charset=utf-8");
        assert_eq!(
            body,
            "WEBVTT\n\n00:00:00.000 --> 00:00:01.500\nHello there.\n\n\
             00:00:01.500 --> 01:02:05.250\nGeneral Kenobi.\n\n"
        );
    }

    #[test]
    fn verbose_json_has_openai_fields() {
        let (body, _) = render(ResponseFormat::VerboseJson, &sample());
        let v: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(v["task"], "transcribe");
        assert_eq!(v["language"], "english");
        assert_eq!(v["duration"], 3725.3);
        assert_eq!(v["segments"][1]["id"], 1);
        assert_eq!(v["segments"][1]["text"], " General Kenobi.");
        assert_eq!(v["segments"][1]["end"], 3725.25);
        for key in [
            "seek",
            "tokens",
            "temperature",
            "avg_logprob",
            "compression_ratio",
            "no_speech_prob",
        ] {
            assert!(v["segments"][0].get(key).is_some(), "{key}");
        }
    }

    #[test]
    fn unknown_language_is_reported_as_unknown() {
        assert_eq!(language_name(None), "unknown");
        assert_eq!(language_name(Some("de")), "german");
        assert_eq!(language_name(Some("zzz")), "zzz");
    }
}
