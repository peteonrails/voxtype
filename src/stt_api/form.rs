//! The `multipart/form-data` body of `POST /v1/audio/transcriptions`.

use bytes::Bytes;
use futures_util::Stream;
use hyper::StatusCode;

use super::ApiError;
use crate::transcribe::RequestHints;

/// Text fields are short; only `file` may approach the upload limit.
const TEXT_FIELD_LIMIT: u64 = 64 * 1024;

/// `response_format`, as OpenAI spells it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResponseFormat {
    Json,
    Text,
    VerboseJson,
    Srt,
    Vtt,
}

impl ResponseFormat {
    pub const NAMES: &'static [&'static str] = &["json", "text", "srt", "verbose_json", "vtt"];

    pub fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "json" => Self::Json,
            "text" => Self::Text,
            "verbose_json" => Self::VerboseJson,
            "srt" => Self::Srt,
            "vtt" => Self::Vtt,
            _ => return None,
        })
    }

    /// Whether the response needs segment timestamps.
    pub fn timed(self) -> bool {
        matches!(self, Self::VerboseJson | Self::Srt | Self::Vtt)
    }
}

/// A validated transcription request.
#[derive(Debug)]
pub struct TranscriptionForm {
    pub file: Bytes,
    /// What the client sent. Every value is served by the configured model.
    pub model: Option<String>,
    pub hints: RequestHints,
    pub response_format: ResponseFormat,
}

/// The multipart boundary from a `Content-Type` header, or a 400 saying the
/// body must be `multipart/form-data`.
pub fn boundary(content_type: Option<&str>) -> Result<String, ApiError> {
    content_type
        .and_then(|ct| multer::parse_boundary(ct).ok())
        .ok_or_else(|| {
            ApiError::invalid(
                None,
                "invalid_content_type",
                "The request body must be multipart/form-data with a `file` field.",
            )
        })
}

/// Read and validate the form. `max_upload` bounds the whole body.
pub async fn parse<S, E>(
    boundary: String,
    body: S,
    max_upload: u64,
) -> Result<TranscriptionForm, ApiError>
where
    S: Stream<Item = Result<Bytes, E>> + Send + 'static,
    E: Into<Box<dyn std::error::Error + Send + Sync>> + 'static,
{
    let limits = multer::SizeLimit::new()
        // Headers and the text fields ride along with the file.
        .whole_stream(max_upload + 2 * TEXT_FIELD_LIMIT)
        .per_field(max_upload)
        .for_field("model", TEXT_FIELD_LIMIT)
        .for_field("language", TEXT_FIELD_LIMIT)
        .for_field("prompt", TEXT_FIELD_LIMIT)
        .for_field("response_format", TEXT_FIELD_LIMIT)
        .for_field("temperature", TEXT_FIELD_LIMIT)
        .for_field("stream", TEXT_FIELD_LIMIT);
    let mut multipart = multer::Multipart::with_constraints(
        body,
        boundary,
        multer::Constraints::new().size_limit(limits),
    );

    let mut file = None;
    let mut model = None;
    let mut hints = RequestHints::default();
    let mut response_format = ResponseFormat::Json;

    while let Some(field) = multipart
        .next_field()
        .await
        .map_err(|e| multipart_error(e, max_upload))?
    {
        let name = field.name().unwrap_or_default().to_string();
        if name == "file" {
            let bytes = field
                .bytes()
                .await
                .map_err(|e| multipart_error(e, max_upload))?;
            if file.is_none() {
                file = Some(bytes);
            }
            continue;
        }
        let value = field
            .text()
            .await
            .map_err(|e| multipart_error(e, max_upload))?;
        let value = value.trim();
        match name.as_str() {
            "model" => model = non_empty(value),
            "language" => hints.language = language(value)?,
            "prompt" => hints.prompt = prompt(value)?,
            "response_format" if !value.is_empty() => {
                response_format = ResponseFormat::parse(value).ok_or_else(|| {
                    ApiError::invalid(
                        Some("response_format"),
                        "invalid_value",
                        format!(
                            "'{}' is not a supported response_format. Use one of: {}.",
                            value,
                            ResponseFormat::NAMES.join(", ")
                        ),
                    )
                })?;
            }
            "temperature" if !value.is_empty() => hints.temperature = Some(temperature(value)?),
            "stream" if value.eq_ignore_ascii_case("true") => {
                return Err(ApiError::invalid(
                    Some("stream"),
                    "unsupported_value",
                    "Streaming transcription is not supported. Send stream=false or leave it out.",
                ));
            }
            // timestamp_granularities[], include[], chunking_strategy and
            // anything newer are accepted and ignored.
            _ => {}
        }
    }

    let file = file.ok_or_else(|| {
        ApiError::invalid(
            Some("file"),
            "missing_required_parameter",
            "You must provide an audio file in the `file` field.",
        )
    })?;
    if file.is_empty() {
        return Err(ApiError::invalid(
            Some("file"),
            "empty_file",
            "The uploaded file is empty.",
        ));
    }

    Ok(TranscriptionForm {
        file,
        model,
        hints,
        response_format,
    })
}

fn non_empty(value: &str) -> Option<String> {
    (!value.is_empty()).then(|| value.to_string())
}

fn prompt(value: &str) -> Result<Option<String>, ApiError> {
    if value.contains('\0') {
        return Err(ApiError::invalid(
            Some("prompt"),
            "invalid_value",
            "The `prompt` field must not contain NUL bytes.",
        ));
    }
    Ok(non_empty(value))
}

/// ISO-639-1 (two letters) or a three-letter code for languages without one.
fn language(value: &str) -> Result<Option<String>, ApiError> {
    if value.is_empty() {
        return Ok(None);
    }
    let code = value.to_ascii_lowercase();
    if (2..=3).contains(&code.len()) && code.bytes().all(|b| b.is_ascii_lowercase()) {
        Ok(Some(code))
    } else {
        Err(ApiError::invalid(
            Some("language"),
            "invalid_language_format",
            format!(
                "Invalid language '{}'. Language must be an ISO-639-1 code such as 'en' or 'de'.",
                value
            ),
        ))
    }
}

fn temperature(value: &str) -> Result<f32, ApiError> {
    match value.parse::<f32>() {
        Ok(t) if (0.0..=1.0).contains(&t) => Ok(t),
        _ => Err(ApiError::invalid(
            Some("temperature"),
            "invalid_value",
            format!("Invalid temperature '{}'. Use a number from 0 to 1.", value),
        )),
    }
}

fn multipart_error(error: multer::Error, max_upload: u64) -> ApiError {
    match error {
        multer::Error::StreamSizeExceeded { .. } | multer::Error::FieldSizeExceeded { .. } => {
            too_large(max_upload)
        }
        other => ApiError::invalid(
            None,
            "invalid_multipart",
            format!("Could not read the multipart body: {}", other),
        ),
    }
}

/// 413 for an upload over `[api] max_upload_mb`.
pub fn too_large(max_upload: u64) -> ApiError {
    ApiError::invalid(
        Some("file"),
        "file_too_large",
        format!(
            "The upload is larger than this server accepts ({} MB). Raise [api] max_upload_mb to allow it.",
            max_upload / (1024 * 1024)
        ),
    )
    .with_status(StatusCode::PAYLOAD_TOO_LARGE)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_parse_by_openai_name() {
        for name in ResponseFormat::NAMES {
            assert!(ResponseFormat::parse(name).is_some(), "{name}");
        }
        assert_eq!(ResponseFormat::parse("JSON"), None);
        assert!(ResponseFormat::parse("srt").unwrap().timed());
        assert!(!ResponseFormat::parse("text").unwrap().timed());
    }

    #[test]
    fn languages_must_be_codes() {
        assert_eq!(language("EN").unwrap().as_deref(), Some("en"));
        assert_eq!(language("yue").unwrap().as_deref(), Some("yue"));
        assert_eq!(language("").unwrap(), None);
        assert!(language("english").is_err());
        assert!(language("en-US").is_err());
    }

    #[test]
    fn temperature_is_zero_to_one() {
        assert_eq!(temperature("0.2").unwrap(), 0.2);
        assert!(temperature("1.5").is_err());
        assert!(temperature("warm").is_err());
    }

    #[test]
    fn boundary_needs_multipart() {
        assert_eq!(
            boundary(Some("multipart/form-data; boundary=abc")).unwrap(),
            "abc"
        );
        assert_eq!(
            boundary(Some("application/json")).unwrap_err().code,
            "invalid_content_type"
        );
        assert!(boundary(None).is_err());
    }
}
