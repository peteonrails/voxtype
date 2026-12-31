//! A panic boundary around every call into a transcription engine.
//!
//! An engine that panics mid-call (in Rust code or across its FFI boundary,
//! with `panic = unwind`) is left in whatever state the panic interrupted.
//! [`Guarded`] catches the panic, turns it into an error for that one call,
//! and drops the engine, so the next call loads a fresh one instead of
//! reusing the suspect instance (#643). A process abort or a segfault is
//! not a panic and is not caught here; see [`crate::gpu_quarantine`].

use super::{RequestHints, RuntimeMetadata, StreamingTranscriber, TimedSegment, Transcriber};
use crate::error::TranscribeError;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::{Arc, Mutex, MutexGuard};

type Rebuild = dyn Fn() -> Result<Box<dyn Transcriber>, TranscribeError> + Send + Sync;

/// An engine behind a panic boundary, rebuilt after a panic.
pub struct Guarded {
    /// For log lines and errors, e.g. "Whisper"
    name: String,
    /// `None` after a panic, until the next call rebuilds it
    engine: Mutex<Option<Arc<dyn Transcriber>>>,
    rebuild: Box<Rebuild>,
    /// The vocabulary last set, applied again to a rebuilt engine
    vocabulary: Mutex<Vec<String>>,
    short_clips_are_cheap: bool,
    runtime: RuntimeMetadata,
}

impl Guarded {
    /// Guard `engine`; `rebuild` makes a replacement after a panic.
    pub fn new(
        name: impl Into<String>,
        engine: Box<dyn Transcriber>,
        rebuild: impl Fn() -> Result<Box<dyn Transcriber>, TranscribeError> + Send + Sync + 'static,
    ) -> Self {
        Self {
            name: name.into(),
            short_clips_are_cheap: engine.short_clips_are_cheap(),
            runtime: engine.runtime_metadata(),
            engine: Mutex::new(Some(Arc::from(engine))),
            rebuild: Box::new(rebuild),
            vocabulary: Mutex::new(Vec::new()),
        }
    }

    fn slot(&self) -> MutexGuard<'_, Option<Arc<dyn Transcriber>>> {
        self.engine.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The engine, rebuilding it if a panic dropped it.
    fn engine(&self) -> Result<Arc<dyn Transcriber>, TranscribeError> {
        let mut slot = self.slot();
        if let Some(engine) = slot.as_ref() {
            return Ok(engine.clone());
        }
        tracing::info!("Loading the {} engine again after it crashed", self.name);
        let fresh: Arc<dyn Transcriber> = catch_unwind(AssertUnwindSafe(|| (self.rebuild)()))
            .map_err(|panic| {
                TranscribeError::InitFailed(format!(
                    "the {} engine crashed while loading: {}",
                    self.name,
                    panic_message(&*panic)
                ))
            })??
            .into();
        let vocabulary = self
            .vocabulary
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        if !vocabulary.is_empty() {
            fresh.set_vocabulary(&vocabulary);
        }
        *slot = Some(fresh.clone());
        Ok(fresh)
    }

    /// Run `f` on the engine; a panic drops the engine and becomes an error.
    fn call<R>(
        &self,
        what: &str,
        f: impl FnOnce(&dyn Transcriber) -> Result<R, TranscribeError>,
    ) -> Result<R, TranscribeError> {
        let engine = self.engine()?;
        match catch_unwind(AssertUnwindSafe(|| f(engine.as_ref()))) {
            Ok(result) => result,
            Err(panic) => {
                let message = panic_message(&*panic);
                tracing::error!(
                    "The {} engine panicked during {}: {}. Dropping it; the next \
                     recording loads it again.",
                    self.name,
                    what,
                    message
                );
                let mut slot = self.slot();
                if slot.as_ref().is_some_and(|e| Arc::ptr_eq(e, &engine)) {
                    *slot = None;
                }
                Err(TranscribeError::InferenceFailed(format!(
                    "the {} engine crashed ({}); it is reloaded for the next recording",
                    self.name, message
                )))
            }
        }
    }
}

impl Transcriber for Guarded {
    fn transcribe(&self, samples: &[f32]) -> Result<String, TranscribeError> {
        self.call("transcription", |e| e.transcribe(samples))
    }

    fn transcribe_timed(&self, samples: &[f32]) -> Result<Vec<TimedSegment>, TranscribeError> {
        self.call("transcription", |e| e.transcribe_timed(samples))
    }

    fn transcribe_with_hints(
        &self,
        samples: &[f32],
        hints: &RequestHints,
    ) -> Result<String, TranscribeError> {
        self.call("transcription", |e| e.transcribe_with_hints(samples, hints))
    }

    fn transcribe_timed_with_hints(
        &self,
        samples: &[f32],
        hints: &RequestHints,
    ) -> Result<Vec<TimedSegment>, TranscribeError> {
        self.call("transcription", |e| {
            e.transcribe_timed_with_hints(samples, hints)
        })
    }

    fn short_clips_are_cheap(&self) -> bool {
        self.short_clips_are_cheap
    }

    /// Also where an engine dropped after a panic is loaded again, while the
    /// user speaks.
    fn prepare(&self) {
        if let Err(e) = self.call("prepare", |e| {
            e.prepare();
            Ok(())
        }) {
            tracing::warn!("{}", e);
        }
    }

    fn set_vocabulary(&self, terms: &[String]) {
        *self.vocabulary.lock().unwrap_or_else(|e| e.into_inner()) = terms.to_vec();
        let _ = self.call("set_vocabulary", |e| {
            e.set_vocabulary(terms);
            Ok(())
        });
    }

    /// Streaming engines are never wrapped: their stream borrows the engine.
    fn as_streaming(&self) -> Option<&dyn StreamingTranscriber> {
        None
    }

    fn last_detected_language(&self) -> Option<String> {
        self.slot().as_ref()?.last_detected_language()
    }

    fn runtime_metadata(&self) -> RuntimeMetadata {
        self.slot()
            .as_ref()
            .map(|e| e.runtime_metadata())
            .unwrap_or_else(|| self.runtime.clone())
    }
}

fn panic_message(panic: &(dyn std::any::Any + Send)) -> String {
    panic
        .downcast_ref::<&str>()
        .map(|s| s.to_string())
        .or_else(|| panic.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "unknown panic".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    /// Engine number `id`: panics on the call numbered `panic_on` (counted
    /// across every engine), otherwise answers with its id and vocabulary.
    struct Engine {
        id: u32,
        calls: Arc<AtomicU32>,
        panic_on: u32,
        vocabulary: Mutex<Vec<String>>,
    }

    impl Transcriber for Engine {
        fn transcribe(&self, _samples: &[f32]) -> Result<String, TranscribeError> {
            if self.calls.fetch_add(1, Ordering::SeqCst) == self.panic_on {
                panic!("decoder state corrupt");
            }
            Ok(format!(
                "engine {} {:?}",
                self.id,
                self.vocabulary.lock().unwrap()
            ))
        }

        fn transcribe_with_hints(
            &self,
            _samples: &[f32],
            hints: &RequestHints,
        ) -> Result<String, TranscribeError> {
            Ok(format!("engine {} {:?}", self.id, hints.context))
        }

        fn set_vocabulary(&self, terms: &[String]) {
            *self.vocabulary.lock().unwrap() = terms.to_vec();
        }
    }

    fn guarded(panic_on: u32) -> (Guarded, Arc<AtomicU32>) {
        let calls = Arc::new(AtomicU32::new(0));
        let built = Arc::new(AtomicU32::new(0));
        let make = {
            let calls = calls.clone();
            move || -> Result<Box<dyn Transcriber>, TranscribeError> {
                Ok(Box::new(Engine {
                    id: built.fetch_add(1, Ordering::SeqCst),
                    calls: calls.clone(),
                    panic_on,
                    vocabulary: Mutex::new(Vec::new()),
                }))
            }
        };
        let first = make().unwrap();
        (Guarded::new("Test", first, make), calls)
    }

    #[test]
    fn hints_reach_the_engine() {
        let (g, _) = guarded(1);
        let hints = RequestHints {
            context: Some("before".to_string()),
            ..Default::default()
        };
        assert_eq!(
            g.transcribe_with_hints(&[0.0], &hints).unwrap(),
            r#"engine 0 Some("before")"#
        );
    }

    #[test]
    fn a_panic_is_an_error_and_the_next_call_gets_a_fresh_engine() {
        let (g, _) = guarded(1);
        g.set_vocabulary(&["voxtype".to_string()]);
        assert_eq!(g.transcribe(&[0.0]).unwrap(), r#"engine 0 ["voxtype"]"#);

        let err = g.transcribe(&[0.0]).unwrap_err().to_string();
        assert!(err.contains("Test engine crashed"), "{err}");
        assert!(err.contains("decoder state corrupt"), "{err}");

        // Rebuilt, with the recording's vocabulary applied again.
        assert_eq!(g.transcribe(&[0.0]).unwrap(), r#"engine 1 ["voxtype"]"#);
        assert_eq!(g.transcribe(&[0.0]).unwrap(), r#"engine 1 ["voxtype"]"#);
    }

    #[test]
    fn prepare_loads_the_engine_again_before_the_next_recording() {
        let (g, _) = guarded(0);
        assert!(g.transcribe(&[0.0]).is_err());
        assert!(g.slot().is_none());
        g.prepare();
        assert!(g.slot().is_some());
        assert_eq!(g.transcribe(&[0.0]).unwrap(), "engine 1 []");
    }

    #[test]
    fn a_failing_rebuild_is_an_error_not_a_panic() {
        let first: Box<dyn Transcriber> = Box::new(Engine {
            id: 0,
            calls: Arc::new(AtomicU32::new(0)),
            panic_on: 0,
            vocabulary: Mutex::new(Vec::new()),
        });
        let g = Guarded::new("Test", first, || panic!("model file vanished"));
        assert!(g.transcribe(&[0.0]).is_err());
        let err = g.transcribe(&[0.0]).unwrap_err().to_string();
        assert!(err.contains("crashed while loading"), "{err}");
    }
}
