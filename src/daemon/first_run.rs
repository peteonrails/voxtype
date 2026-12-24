//! The daemon's side of the first run: with no usable local model and no
//! cloud setup, offer one notification with "Download a model" and "Use
//! the cloud", carry out the answer in the background, and pick the
//! downloaded model up for the next dictation. See `crate::first_run`.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Instant;

use super::Daemon;
use crate::config::{Config, DictationSource};
use crate::first_run;
#[cfg(any(target_os = "linux", target_os = "macos"))]
use crate::first_run::Choice;

/// What the background flow reports back to the event loop.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(any(target_os = "linux", target_os = "macos")), allow(dead_code))]
pub(super) enum FirstRunEvent {
    /// The recommended model is on disk and config.toml names it.
    Downloaded,
}

pub(super) struct FirstRun {
    #[cfg_attr(not(any(target_os = "linux", target_os = "macos")), allow(dead_code))]
    tx: tokio::sync::mpsc::UnboundedSender<FirstRunEvent>,
    /// Read by the event loop directly: a method borrowing all of the
    /// daemon would conflict with the other `select!` arms.
    pub(super) rx: tokio::sync::mpsc::UnboundedReceiver<FirstRunEvent>,
    /// A notification or download is in flight; never stack a second.
    busy: Arc<AtomicBool>,
    /// The choice was needed when the daemon started, so the startup
    /// model-failure notice is left out: one notice, not two.
    pub(super) needed_at_startup: bool,
    /// Offers made when a recording finds no model, at most every five
    /// minutes.
    gate: crate::failure_notice::NoticeGate,
    /// Offers made, for tests, which never post a real notification.
    #[cfg(test)]
    pub(super) offers: usize,
}

impl Default for FirstRun {
    fn default() -> Self {
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        Self {
            tx,
            rx,
            busy: Arc::new(AtomicBool::new(false)),
            needed_at_startup: false,
            gate: Default::default(),
            #[cfg(test)]
            offers: 0,
        }
    }
}

/// Nothing to dictate with: no local model on disk and no cloud engine.
pub(super) fn needs_choice(config: &Config) -> bool {
    !config.setup_configured(DictationSource::Cloud) && !first_run::local_model_ready(config)
}

impl Daemon {
    /// Offer the first-run choice, unless one is already on screen or
    /// downloading.
    pub(super) fn offer_first_run(&mut self) {
        if self.first_run.busy.swap(true, Ordering::AcqRel) {
            return;
        }
        #[cfg(test)]
        {
            self.first_run.offers += 1;
            self.first_run.busy.store(false, Ordering::Release);
            return;
        }
        #[cfg_attr(test, allow(unreachable_code))]
        let recommended = first_run::recommend(self.plain_config());
        tracing::info!(
            model = %recommended.model,
            "No local model and no cloud engine; offering to download a model or use the cloud"
        );
        let busy = self.first_run.busy.clone();
        // Linux notifications carry the two choices as buttons.
        #[cfg(target_os = "linux")]
        {
            let tx = self.first_run.tx.clone();
            let config_path = self.config_path.clone();
            tokio::spawn(async move {
                let choice = match first_run::notify::ask(&recommended).await {
                    Ok(choice) => choice,
                    Err(e) => {
                        tracing::warn!("Could not show the first-run notification: {e}");
                        Choice::Later
                    }
                };
                match choice {
                    Choice::Download => {
                        tracing::info!("Downloading {} for the local setup", recommended.model);
                        match first_run::download_with_progress(
                            config_path.as_deref(),
                            &recommended,
                        )
                        .await
                        {
                            Ok(()) => {
                                let _ = tx.send(FirstRunEvent::Downloaded);
                            }
                            Err(e) => tracing::error!("Model download failed: {e}"),
                        }
                    }
                    Choice::Cloud => {
                        crate::tray::open_cloud_settings().await;
                    }
                    Choice::Later => {}
                }
                busy.store(false, Ordering::Release);
            });
        }
        // macOS: a native dialog with the same three choices. Later, or a
        // dialog that could not be shown, leaves the plain notification.
        #[cfg(target_os = "macos")]
        {
            let tx = self.first_run.tx.clone();
            let config_path = self.config_path.clone();
            tokio::spawn(async move {
                let asked = recommended.clone();
                let choice = match tokio::task::spawn_blocking(move || {
                    first_run::macos::ask(&asked)
                })
                .await
                {
                    Ok(Ok(choice)) => choice,
                    Ok(Err(e)) => {
                        tracing::warn!("Could not show the first-run dialog: {e}");
                        Choice::Later
                    }
                    Err(e) => {
                        tracing::warn!("The first-run dialog failed: {e}");
                        Choice::Later
                    }
                };
                match choice {
                    Choice::Download => {
                        tracing::info!("Downloading {} for the local setup", recommended.model);
                        match first_run::download_with_progress(
                            config_path.as_deref(),
                            &recommended,
                        )
                        .await
                        {
                            Ok(()) => {
                                let _ = tx.send(FirstRunEvent::Downloaded);
                            }
                            Err(e) => tracing::error!("Model download failed: {e}"),
                        }
                    }
                    Choice::Cloud => {
                        let opened =
                            tokio::task::spawn_blocking(first_run::macos::open_configure).await;
                        if !matches!(opened, Ok(Ok(()))) {
                            tracing::warn!("Could not open voxtype configure: {opened:?}");
                            let (summary, body) = first_run::plain_notice(&recommended);
                            crate::notification::send(summary, &body).await;
                        }
                    }
                    Choice::Later => {
                        let (summary, body) = first_run::plain_notice(&recommended);
                        crate::notification::send(summary, &body).await;
                    }
                }
                busy.store(false, Ordering::Release);
            });
        }
        // Elsewhere: say what to run.
        #[cfg(not(any(target_os = "linux", target_os = "macos")))]
        tokio::spawn(async move {
            let (summary, body) = first_run::plain_notice(&recommended);
            crate::notification::send(summary, &body).await;
            busy.store(false, Ordering::Release);
        });
    }

    /// At startup: offer the choice when there is nothing to dictate with.
    pub(super) fn offer_first_run_at_startup(&mut self) {
        if self.first_run.needed_at_startup {
            self.offer_first_run();
        }
    }

    /// A recording found no model. When that is because nothing was ever
    /// set up, offer the first-run choice instead of the model-failure
    /// notice. Returns whether it did.
    pub(super) fn offer_first_run_for_missing_model(&mut self) -> bool {
        if !needs_choice(self.plain_config()) {
            return false;
        }
        if self
            .first_run
            .gate
            .should_notify("first-run", Instant::now())
        {
            self.offer_first_run();
        }
        true
    }

    /// Carry out what the flow reported. `idle` says no recording is in
    /// progress, so the setup can be switched now.
    pub(super) async fn handle_first_run_event(&mut self, event: FirstRunEvent, idle: bool) {
        match event {
            FirstRunEvent::Downloaded => {
                self.adopt_local_setup_from_file();
                self.model_failed_at_startup = false;
                let _ = std::fs::remove_file(
                    Config::runtime_dir().join(crate::status_json::MODEL_UNAVAILABLE_FILE),
                );
                if idle {
                    // Start loading it now rather than at the next keypress.
                    self.select_setup_for_recording(None).await;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn resolved(toml: &str) -> Config {
        let mut config: Config = toml::from_str(toml).unwrap();
        config.resolve_dictation();
        config
    }

    #[test]
    fn a_missing_model_with_no_cloud_needs_the_choice() {
        assert!(needs_choice(&resolved(
            "[whisper]\nmodel = \"/nonexistent/voxtype-test/ggml-missing.bin\"\n"
        )));
        // A cloud engine is enough to dictate.
        assert!(!needs_choice(&resolved(
            "[whisper]\nmodel = \"/nonexistent/voxtype-test/ggml-missing.bin\"\n[dictation]\ncloud_engine = \"soniox\"\n"
        )));
    }

    #[tokio::test]
    async fn a_recording_without_a_model_offers_the_choice_once() {
        let mut daemon = Daemon::new(
            resolved("[whisper]\nmodel = \"/nonexistent/voxtype-test/ggml-missing.bin\"\n"),
            None,
        );
        assert!(daemon.offer_first_run_for_missing_model());
        assert!(daemon.offer_first_run_for_missing_model());
        // The second failure inside five minutes does not offer again.
        assert_eq!(daemon.first_run.offers, 1);
    }
}
