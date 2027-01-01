//! Named presets for the OpenAI-compatible remote backend.
//!
//! A preset fills in the endpoint, model and API key lookup for a hosted
//! provider so a user can write `remote_provider = "groq"` instead of
//! looking up URLs and model ids, and it carries the request quirks each
//! provider documents. It is only used when the user sets `[whisper]
//! remote_provider`, and the endpoint and model it supplies yield to
//! `remote_endpoint` and `remote_model` when those are set too.
//!
//! Each entry cites the provider's own documentation, checked 2026-11-28.

/// What to do with the `language` field when `language = "auto"`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AutoLanguage {
    /// Leave the field out, unless `remote_send_auto_language` asks for it.
    Omit,
    /// Always send `language=auto`: the provider defaults to English
    /// without it.
    Send,
    /// Never send `auto`, whatever `remote_send_auto_language` says: the
    /// provider rejects it.
    Never,
}

/// One hosted provider's defaults and quirks.
#[derive(Debug, Clone, Copy)]
pub struct RemoteProvider {
    /// The value of `[whisper] remote_provider`.
    pub id: &'static str,
    /// Display name for messages and the TUI.
    pub name: &'static str,
    /// Base URL. The OpenAI paths are appended the usual way, so a final
    /// `/v1` is reused rather than doubled.
    pub endpoint: &'static str,
    /// Model sent when `remote_model` is unset.
    pub model: &'static str,
    /// Model sent to `/audio/translations` when `translate = true` and
    /// `remote_model` is unset, or `None` when the provider has no
    /// translation endpoint voxtype can use.
    pub translation_model: Option<&'static str>,
    /// Environment variables holding the API key, in the order they are
    /// read: `VOXTYPE_<ID>_API_KEY`, then the provider's own variable. The
    /// key files after them are named after `id`.
    pub key_env: &'static [&'static str],
    pub auto_language: AutoLanguage,
    /// Whether the endpoint takes the `prompt` field.
    pub prompt: bool,
    /// Whether the endpoint takes the `response_format` field.
    pub response_format: bool,
    /// Whether `response_format=verbose_json` returns segment timestamps,
    /// so meeting chunks are worth asking for them.
    pub segments: bool,
    /// Where the provider documents the endpoint.
    pub docs_url: &'static str,
}

/// Every preset, in the order the TUI and `--help` list them.
pub const REMOTE_PROVIDERS: &[RemoteProvider] = &[
    // https://console.groq.com/docs/speech-to-text
    // https://console.groq.com/docs/api-reference
    // Translation is whisper-large-v3 only; turbo is transcription only.
    RemoteProvider {
        id: "groq",
        name: "Groq",
        endpoint: "https://api.groq.com/openai/v1",
        model: "whisper-large-v3-turbo",
        translation_model: Some("whisper-large-v3"),
        key_env: &["VOXTYPE_GROQ_API_KEY", "GROQ_API_KEY"],
        auto_language: AutoLanguage::Omit,
        prompt: true,
        response_format: true,
        segments: true,
        docs_url: "https://console.groq.com/docs/speech-to-text",
    },
    // https://developers.openai.com/api/docs/guides/speech-to-text
    // https://developers.openai.com/api/docs/models/gpt-transcribe
    // https://developers.openai.com/api/docs/deprecations
    // gpt-transcribe replaces gpt-4o-transcribe and whisper-1, which both
    // shut down 2027-02-26 together with /v1/audio/translations, so the
    // preset offers no translation. gpt-transcribe returns json only.
    RemoteProvider {
        id: "openai",
        name: "OpenAI",
        endpoint: "https://api.openai.com/v1",
        model: "gpt-transcribe",
        translation_model: None,
        key_env: &["VOXTYPE_OPENAI_API_KEY", "OPENAI_API_KEY"],
        auto_language: AutoLanguage::Omit,
        prompt: true,
        response_format: true,
        segments: false,
        docs_url: "https://developers.openai.com/api/docs/guides/speech-to-text",
    },
    // https://docs.together.ai/reference/audio-transcriptions
    // https://docs.together.ai/docs/inference/transcription/overview
    // The reference gives "en" as the language default, so auto-detect has
    // to be asked for. Translation takes the target language, English by
    // default.
    RemoteProvider {
        id: "together",
        name: "Together AI",
        endpoint: "https://api.together.ai/v1",
        model: "openai/whisper-large-v3",
        translation_model: Some("openai/whisper-large-v3"),
        key_env: &["VOXTYPE_TOGETHER_API_KEY", "TOGETHER_API_KEY"],
        auto_language: AutoLanguage::Send,
        prompt: true,
        response_format: true,
        segments: true,
        docs_url: "https://docs.together.ai/docs/inference/transcription/overview",
    },
    // https://docs.mistral.ai/api/endpoint/audio/transcriptions
    // https://docs.mistral.ai/studio/audio/speech-to-text
    // https://docs.mistral.ai/studio/audio/migrate-from-voxtral-2
    // No translation endpoint. `prompt` and `response_format` are not
    // documented, and any language other than a two-letter code is a 422.
    RemoteProvider {
        id: "mistral",
        name: "Mistral (Voxtral)",
        endpoint: "https://api.mistral.ai/v1",
        model: "voxtral-mini-transcribe-3",
        translation_model: None,
        key_env: &["VOXTYPE_MISTRAL_API_KEY", "MISTRAL_API_KEY"],
        auto_language: AutoLanguage::Never,
        prompt: false,
        response_format: false,
        segments: false,
        docs_url: "https://docs.mistral.ai/studio/audio/speech-to-text",
    },
    // https://docs.aiapi.network/api-reference/transcriptions
    // No translation endpoint. `language` is documented as a code such as
    // "en", with no `auto` value. whisper-large-v3 refuses
    // response_format=verbose_json there (tested 2027-01-01), so there are
    // no segment timestamps.
    RemoteProvider {
        id: "aiapi_network",
        name: "AI API",
        endpoint: "https://api.aiapi.network/v1",
        model: "whisper-large-v3",
        translation_model: None,
        key_env: &["VOXTYPE_AIAPI_NETWORK_API_KEY", "AIAPI_NETWORK_API_KEY"],
        auto_language: AutoLanguage::Never,
        prompt: true,
        response_format: true,
        segments: false,
        docs_url: "https://docs.aiapi.network/api-reference/transcriptions",
    },
];

impl RemoteProvider {
    /// The provider's own key variable, such as `GROQ_API_KEY`.
    pub fn api_key_env(&self) -> &'static str {
        self.key_env[self.key_env.len() - 1]
    }
}

/// The accepted values of `[whisper] remote_provider`.
pub const REMOTE_PROVIDER_IDS: &[&str] =
    &["groq", "openai", "together", "mistral", "aiapi_network"];

/// The preset named `id`, ignoring case and surrounding space.
pub fn remote_provider(id: &str) -> Option<&'static RemoteProvider> {
    let id = id.trim();
    REMOTE_PROVIDERS
        .iter()
        .find(|p| p.id.eq_ignore_ascii_case(id))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_id_list_matches_the_table() {
        let ids: Vec<&str> = REMOTE_PROVIDERS.iter().map(|p| p.id).collect();
        assert_eq!(ids, REMOTE_PROVIDER_IDS);
    }

    #[test]
    fn every_preset_uses_https_and_names_a_key_variable() {
        for p in REMOTE_PROVIDERS {
            assert!(p.endpoint.starts_with("https://"), "{}", p.id);
            assert!(p.docs_url.starts_with("https://"), "{}", p.id);
            assert!(p.api_key_env().ends_with("_API_KEY"), "{}", p.id);
            assert_eq!(
                p.key_env[0],
                format!("VOXTYPE_{}_API_KEY", p.id.to_ascii_uppercase())
            );
            assert!(!p.model.is_empty(), "{}", p.id);
        }
    }

    #[test]
    fn lookup_ignores_case_and_space() {
        assert_eq!(remote_provider(" Groq ").map(|p| p.id), Some("groq"));
        assert!(remote_provider("nope").is_none());
    }

    /// gpt-4o-transcribe and whisper-1 shut down 2027-02-26.
    #[test]
    fn openai_preset_avoids_the_retiring_models() {
        let openai = remote_provider("openai").unwrap();
        assert_eq!(openai.model, "gpt-transcribe");
        assert_eq!(openai.translation_model, None);
    }
}
