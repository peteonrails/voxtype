//! Local OpenAI-compatible speech-to-text API (`[api]`, issue #244).
//!
//! The daemon serves `POST /v1/audio/transcriptions` and `GET /v1/models`
//! next to hotkey dictation, using the model it already has loaded, so tools
//! that take an OpenAI base URL (the OpenAI SDKs, Pipecat, LiveKit Agents,
//! VoiceMode, aider) can transcribe with voxtype.
//!
//! The server does not touch daemon state itself. Before each transcription
//! it asks a [`Backend`] for the engine. The daemon's backend answers from
//! its event loop and refuses while a dictation or meeting is under way, so
//! an API request never starts work on the model while the user is using it.
//! Tests drive the same server with a fake backend.
//!
//! Policy while busy:
//! - Dictation or meeting in progress: 503 with `Retry-After`. The hotkey
//!   always wins. An API request already transcribing when a dictation
//!   starts is allowed to finish; nothing is cancelled.
//! - Another API request transcribing: wait in a FIFO queue of at most
//!   `[api] max_queued_requests`, then 429 with `Retry-After`.
//!
//! When a bearer key is configured (see [`key`]), every request except
//! `GET /healthz` must carry it, or gets 401.

mod audio;
mod error;
mod form;
pub mod key;
mod response;
mod server;

use std::sync::Arc;

use async_trait::async_trait;

use crate::config::Config;
use crate::transcribe::Transcriber;

pub use error::ApiError;
pub use form::ResponseFormat;
pub use key::{ApiKey, KeyError, KeySource};
pub use server::{adopt_or_bind, serve, Ffmpeg, ServeOptions, ServerHandle};

/// The model id every client may send, whatever the daemon runs. OpenAI's
/// own name for its Whisper transcription model, and the default in most
/// tools.
pub const WHISPER_1: &str = "whisper-1";

/// What `GET /v1/models` advertises.
#[derive(Debug, Clone, PartialEq)]
pub struct ModelInfo {
    /// The configured model, as `voxtype` names it (for example `base.en`
    /// or `parakeet-tdt-0.6b-v3`).
    pub id: String,
    /// The engine serving it (for example `whisper`).
    pub engine: String,
}

impl ModelInfo {
    pub fn from_config(config: &Config) -> Self {
        let name = config.model_name();
        // A model configured as a path is advertised by its file name.
        let id = std::path::Path::new(name)
            .file_stem()
            .filter(|_| name.contains('/'))
            .and_then(|stem| stem.to_str())
            .unwrap_or(name)
            .to_string();
        Self {
            id,
            engine: config.engine.to_string(),
        }
    }
}

/// Why the engine cannot take an API request right now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BusyReason {
    /// A dictation is recording, transcribing or typing.
    Dictation,
    /// A meeting (or its sound check) is running.
    Meeting,
}

/// The daemon's answer to a lease request.
pub enum Lease {
    /// Transcribe with this engine, the one dictation uses.
    Ready(Arc<dyn Transcriber>),
    /// No engine is resident (`on_demand_loading`, or one discarded after a
    /// failure): build one from this config for the request, then drop it.
    Load(Box<Config>),
    /// Try again later.
    Busy(BusyReason),
    /// The engine cannot be used, with the reason.
    Unavailable(String),
}

/// Where the server gets its engine. The daemon implements this over a
/// channel into its event loop; tests implement it directly.
#[async_trait]
pub trait Backend: Send + Sync + 'static {
    /// The model `GET /v1/models` lists.
    fn model(&self) -> ModelInfo;

    /// The engine for one transcription, or why there is none.
    async fn lease(&self) -> Lease;

    /// A transcription panicked inside the engine, which may now hold
    /// inconsistent state. The daemon discards its instance (#643).
    fn engine_panicked(&self) {}
}

/// Messages from the server into the daemon's event loop.
pub enum DaemonRequest {
    Lease(tokio::sync::oneshot::Sender<Lease>),
    EnginePanicked,
}

/// [`Backend`] for the daemon: forwards to its event loop, which owns the
/// engine and knows whether a dictation or meeting is running.
pub struct DaemonBackend {
    model: ModelInfo,
    tx: tokio::sync::mpsc::Sender<DaemonRequest>,
}

impl DaemonBackend {
    pub fn new(model: ModelInfo, tx: tokio::sync::mpsc::Sender<DaemonRequest>) -> Self {
        Self { model, tx }
    }
}

#[async_trait]
impl Backend for DaemonBackend {
    fn model(&self) -> ModelInfo {
        self.model.clone()
    }

    async fn lease(&self) -> Lease {
        let (reply, answer) = tokio::sync::oneshot::channel();
        if self.tx.send(DaemonRequest::Lease(reply)).await.is_err() {
            return Lease::Unavailable("the daemon is shutting down".into());
        }
        answer
            .await
            .unwrap_or_else(|_| Lease::Unavailable("the daemon is shutting down".into()))
    }

    fn engine_panicked(&self) {
        let _ = self.tx.try_send(DaemonRequest::EnginePanicked);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn model_paths_are_advertised_by_file_name() {
        let mut config = Config::default();
        config.whisper.model = "base.en".into();
        assert_eq!(ModelInfo::from_config(&config).id, "base.en");
        assert_eq!(ModelInfo::from_config(&config).engine, "whisper");
        config.whisper.model = "/models/ggml-large-v3-turbo.bin".into();
        assert_eq!(ModelInfo::from_config(&config).id, "ggml-large-v3-turbo");
    }
}
