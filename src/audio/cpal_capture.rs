//! cpal-based audio capture
//!
//! Uses the cpal crate for cross-platform audio input.
//! Works with PipeWire, PulseAudio, and ALSA backends.
//!
//! Note: cpal::Stream is not Send, so we run the audio capture in a
//! dedicated thread and communicate via channels.

use super::pre_roll::PreRollBuffer;
use super::{AudioCapture, CaptureRetention, WarmResume};
use crate::config::AudioConfig;
use crate::error::AudioError;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use tokio::sync::{mpsc, oneshot};

/// How long `start()` waits for the capture thread to confirm the stream is
/// running before returning anyway.
const STREAM_READY_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(3);

/// Commands sent to the audio capture thread
enum CaptureCommand {
    Stop(oneshot::Sender<Vec<f32>>),
    /// Get current samples and clear the buffer (for continuous recording)
    GetSamples(oneshot::Sender<Vec<f32>>),
    /// End the current take while keeping the capture stream alive in warm idle,
    /// buffering the last `pre_roll_ms` milliseconds in memory (#1191).
    ParkWarm {
        pre_roll_ms: u32,
        response_tx: oneshot::Sender<(Vec<f32>, bool)>,
    },
    /// Resume a parked warm stream for a new take, returning any buffered
    /// pre-roll samples (#1191).
    ResumeWarm {
        retention: CaptureRetention,
        tx: mpsc::Sender<Vec<f32>>,
        response_tx: oneshot::Sender<Result<Vec<f32>, AudioError>>,
    },
}

enum CaptureSinkMode {
    Active {
        retention: CaptureRetention,
        samples: Vec<f32>,
        tx: mpsc::Sender<Vec<f32>>,
    },
    WarmIdle {
        pre_roll: PreRollBuffer,
    },
}

/// Shared sink receiving resampled 16 kHz mono chunks from the audio callback.
///
/// Extracted so both `build_stream` and deterministic unit tests exercise the
/// exact same retention, warm-idle pre-roll, chunk-delivery, and stop-flush
/// behaviour (#953, #1191).
#[derive(Clone)]
struct CaptureSink {
    mode: Arc<Mutex<CaptureSinkMode>>,
    captured_samples: Arc<AtomicU64>,
}

impl CaptureSink {
    fn new(
        retention: CaptureRetention,
        tx: mpsc::Sender<Vec<f32>>,
        captured_samples: Arc<AtomicU64>,
    ) -> Self {
        Self {
            mode: Arc::new(Mutex::new(CaptureSinkMode::Active {
                retention,
                samples: Vec::new(),
                tx,
            })),
            captured_samples,
        }
    }

    fn push(&self, chunk: Vec<f32>) {
        if chunk.is_empty() {
            return;
        }
        let Ok(mut guard) = self.mode.lock() else {
            return;
        };
        match &mut *guard {
            CaptureSinkMode::Active {
                retention,
                samples,
                tx,
            } => {
                self.captured_samples
                    .fetch_add(chunk.len() as u64, Ordering::Relaxed);
                if *retention == CaptureRetention::Retain {
                    samples.extend_from_slice(&chunk);
                }
                // Bounded, non-blocking delivery (ignore full/closed receiver).
                let _ = tx.try_send(chunk);
            }
            CaptureSinkMode::WarmIdle { pre_roll } => {
                // Keep only the bounded rolling pre-roll window while warm;
                // nothing goes to any OSD/streaming channel.
                pre_roll.push(&chunk);
            }
        }
    }

    fn take_samples(&self) -> Vec<f32> {
        let mut guard = self.mode.lock().unwrap();
        match &mut *guard {
            CaptureSinkMode::Active {
                retention: CaptureRetention::Retain,
                samples,
                ..
            } => std::mem::take(samples),
            CaptureSinkMode::Active {
                retention: CaptureRetention::ChannelOnly,
                ..
            }
            | CaptureSinkMode::WarmIdle { .. } => Vec::new(),
        }
    }

    /// Transition from `Active` to `WarmIdle`, returning the finished take's
    /// retained samples (empty in `ChannelOnly` mode) and dropping the old
    /// chunk channel sender so any active chunk pump terminates cleanly.
    fn enter_warm(&self, sample_rate: u32, pre_roll_ms: u32) -> Vec<f32> {
        let mut guard = self.mode.lock().unwrap();
        let collected = match &mut *guard {
            CaptureSinkMode::Active {
                retention: CaptureRetention::Retain,
                samples,
                ..
            } => std::mem::take(samples),
            CaptureSinkMode::Active {
                retention: CaptureRetention::ChannelOnly,
                ..
            }
            | CaptureSinkMode::WarmIdle { .. } => Vec::new(),
        };
        *guard = CaptureSinkMode::WarmIdle {
            pre_roll: PreRollBuffer::new(sample_rate, pre_roll_ms),
        };
        collected
    }

    /// Transition from `WarmIdle` back to `Active` for a new take, draining
    /// the pre-roll ring buffer. In `Retain` mode the pre-roll is prepended to
    /// the take's internal buffer; live `captured_samples` starts at 0.
    fn resume_warm(
        &self,
        retention: CaptureRetention,
        tx: mpsc::Sender<Vec<f32>>,
    ) -> Result<Vec<f32>, AudioError> {
        let mut guard = self.mode.lock().unwrap();
        let pre_roll = match &mut *guard {
            CaptureSinkMode::WarmIdle { pre_roll } => pre_roll.take(),
            CaptureSinkMode::Active { .. } => {
                return Err(AudioError::StreamError(
                    "audio capture is not in warm idle state".to_string(),
                ));
            }
        };
        let initial_samples = if retention == CaptureRetention::Retain {
            pre_roll.clone()
        } else {
            Vec::new()
        };
        self.captured_samples.store(0, Ordering::Relaxed);
        *guard = CaptureSinkMode::Active {
            retention,
            samples: initial_samples,
            tx,
        };
        Ok(pre_roll)
    }

    fn finish_stop(&self, tail: Vec<f32>) -> Vec<f32> {
        let mut guard = self.mode.lock().unwrap();
        match &mut *guard {
            CaptureSinkMode::Active {
                retention: CaptureRetention::Retain,
                samples,
                ..
            } => {
                if !tail.is_empty() {
                    self.captured_samples
                        .fetch_add(tail.len() as u64, Ordering::Relaxed);
                    samples.extend_from_slice(&tail);
                }
                // Taken, not cloned: a long recording can exceed 100 MB, and
                // on macOS a leaked stream closure can still hold this buffer.
                std::mem::take(samples)
            }
            CaptureSinkMode::Active {
                retention: CaptureRetention::ChannelOnly,
                tx,
                ..
            } => {
                if !tail.is_empty() {
                    self.captured_samples
                        .fetch_add(tail.len() as u64, Ordering::Relaxed);
                    let _ = tx.try_send(tail);
                }
                Vec::new()
            }
            CaptureSinkMode::WarmIdle { pre_roll } => {
                pre_roll.clear();
                Vec::new()
            }
        }
    }
}

fn finalize_stop_samples(
    retention: CaptureRetention,
    samples: Vec<f32>,
    was_warm: bool,
) -> Result<Vec<f32>, AudioError> {
    if !was_warm && retention == CaptureRetention::Retain && samples.is_empty() {
        return Err(AudioError::EmptyRecording);
    }
    Ok(samples)
}

/// Parameters for building an audio input stream
struct StreamBuildParams {
    sink: CaptureSink,
    source_channels: usize,
    /// Shared with the capture thread so the tail can be flushed on stop.
    /// The resampler lags its input by a chunk, so without this the last
    /// ~21ms of every recording stays stuck in the delay line (#641).
    resampler: Arc<Mutex<Option<super::resampler::StreamResampler>>>,
}

/// cpal-based audio capture implementation
pub struct CpalCapture {
    /// Audio configuration
    config: AudioConfig,
    /// Whether this capture retains a full PCM buffer or streams channel-only.
    retention: CaptureRetention,
    /// True while parked in warm idle between takes (#1191).
    warm: bool,
    /// Total resampled live samples seen during the active/most-recent take.
    captured_samples: Arc<AtomicU64>,
    /// Command sender to the capture thread
    cmd_tx: Option<std::sync::mpsc::Sender<CaptureCommand>>,
    /// Handle to the capture thread
    thread_handle: Option<thread::JoinHandle<()>>,
}

impl CpalCapture {
    /// Create a new cpal audio capture instance with full-buffer retention.
    pub fn new(config: &AudioConfig) -> Result<Self, AudioError> {
        Self::with_retention(config, CaptureRetention::Retain)
    }

    /// Create a new cpal audio capture instance with an explicit retention policy.
    pub fn with_retention(
        config: &AudioConfig,
        retention: CaptureRetention,
    ) -> Result<Self, AudioError> {
        Ok(Self {
            config: config.clone(),
            retention,
            warm: false,
            captured_samples: Arc::new(AtomicU64::new(0)),
            cmd_tx: None,
            thread_handle: None,
        })
    }
}

/// Find an audio input device by name with flexible matching.
///
/// Matching strategy (in order):
/// 1. Exact match (case-sensitive)
/// 2. Exact match (case-insensitive)
/// 3. Substring match: device name contains the search term (case-insensitive)
///
/// This allows users to specify either:
/// - Full cpal device names: "alsa_input.pci-0000_00_1f.3.analog-stereo"
/// - PipeWire/PulseAudio short names: "vox_buffer"
/// - Partial device names: "analog-stereo"
///
/// Select the best matching audio device index from collected device names.
///
/// Matching priority:
/// 1. Exact match (case-sensitive)
/// 2. Exact match (case-insensitive)
/// 3. Substring match (case-insensitive)
fn select_device_index(
    names: &[Option<String>],
    device_name: &str,
) -> Option<(usize, &'static str)> {
    let search_lower = device_name.to_lowercase();

    if let Some(idx) = names.iter().position(|n| n.as_deref() == Some(device_name)) {
        return Some((idx, "exact"));
    }

    if let Some(idx) = names.iter().position(|n| {
        n.as_deref()
            .is_some_and(|s| s.to_lowercase() == search_lower)
    }) {
        return Some((idx, "case-insensitive"));
    }

    if let Some(idx) = names.iter().position(|n| {
        n.as_deref()
            .is_some_and(|s| s.to_lowercase().contains(&search_lower))
    }) {
        return Some((idx, "substring"));
    }

    None
}

fn find_audio_device(host: &cpal::Host, device_name: &str) -> Result<cpal::Device, AudioError> {
    use cpal::traits::{DeviceTrait, HostTrait};

    let mut devices: Vec<(cpal::Device, Option<String>)> = host
        .input_devices()
        .map_err(|e| AudioError::Connection(e.to_string()))?
        .map(|d| {
            let name = d.name().ok();
            (d, name)
        })
        .collect();

    let names: Vec<Option<String>> = devices.iter().map(|(_, n)| n.clone()).collect();

    // Return the matched device directly from the first enumeration rather
    // than re-enumerating ALSA/PipeWire input_devices() (#1110).
    if let Some((idx, kind)) = select_device_index(&names, device_name) {
        let (device, matched_name) = devices.swap_remove(idx);
        tracing::debug!(
            "Found audio device by {} match: {} (searched for: {})",
            kind,
            matched_name.as_deref().unwrap_or(device_name),
            device_name
        );
        return Ok(device);
    }

    // No match found - provide helpful error with available devices
    let device_names: Vec<&str> = names.iter().filter_map(|n| n.as_deref()).collect();
    let available = if device_names.is_empty() {
        "No audio input devices found.".to_string()
    } else {
        format!(
            "Available devices:\n{}",
            device_names
                .iter()
                .map(|n| format!("  - {}", n))
                .collect::<Vec<_>>()
                .join("\n")
        )
    };

    Err(AudioError::DeviceNotFoundWithList {
        requested: device_name.to_string(),
        available,
    })
}

#[async_trait::async_trait]
impl AudioCapture for CpalCapture {
    async fn start(&mut self) -> Result<mpsc::Receiver<Vec<f32>>, AudioError> {
        use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};

        // Find the device and its config before spawning the capture
        // thread. ALSA blocks forever here when a sound server's socket
        // exists but nothing answers, and this runs on the daemon's event
        // loop, so it gets a deadline and a thread of its own.
        let wanted = self.config.device.clone();
        let lookup = move || -> Result<(cpal::Device, cpal::SupportedStreamConfig), AudioError> {
            let host = cpal::default_host();
            let device = if wanted == "default" {
                host.default_input_device()
                    .ok_or_else(|| AudioError::DeviceNotFound("default".to_string()))?
            } else {
                find_audio_device(&host, &wanted)?
            };
            let config = device
                .default_input_config()
                .map_err(|e| AudioError::Connection(e.to_string()))?;
            Ok((device, config))
        };
        let timeout = super::devices::SOUND_SERVER_TIMEOUT;
        let (device, supported_config) = super::devices::bounded_async(timeout, lookup)
            .await
            .ok_or(AudioError::NoSoundServer(timeout.as_secs()))??;

        let device_name = device.name().unwrap_or_else(|_| "unknown".to_string());
        tracing::info!("Using audio device: {}", device_name);

        let source_sample_rate = supported_config.sample_rate().0;
        let source_channels = supported_config.channels() as usize;
        let target_sample_rate = self.config.sample_rate;
        let sample_format = supported_config.sample_format();

        tracing::debug!(
            "Device config: {} Hz, {} channel(s), format: {:?}",
            source_sample_rate,
            source_channels,
            sample_format
        );

        // Create channels
        let (chunk_tx, chunk_rx) = mpsc::channel(64);
        let (cmd_tx, cmd_rx) = std::sync::mpsc::channel::<CaptureCommand>();
        // The stream is built on the capture thread. Its outcome comes back
        // here so a device that refuses to open fails `start()` instead of
        // handing back a receiver that never yields a sample.
        let (ready_tx, ready_rx) = oneshot::channel::<Result<(), String>>();

        // Shared state
        self.captured_samples.store(0, Ordering::Relaxed);
        let sink = CaptureSink::new(self.retention, chunk_tx, self.captured_samples.clone());
        let sink_for_thread = sink.clone();

        // Spawn audio capture thread
        let thread_handle = thread::spawn(move || {
            // Build stream config
            let stream_config = cpal::StreamConfig {
                channels: supported_config.channels(),
                sample_rate: supported_config.sample_rate(),
                buffer_size: cpal::BufferSize::Default,
            };

            // A stream error is terminal for that stream: cpal will deliver no
            // further callbacks. Logging alone left capture silently dead
            // until the daemon restarted, which is what a USB or Bluetooth
            // microphone disconnect looks like in practice (#642).
            //
            // The flag is read by `is_stream_dead` so `start()` can rebuild
            // rather than hand back a stream that will never produce a sample.
            let stream_dead = Arc::new(AtomicBool::new(false));
            let stream_dead_for_cb = stream_dead.clone();
            let device_label = device_name.clone();
            let err_fn = move |err| {
                tracing::error!("Audio stream error, capture is now dead: {}", err);
                stream_dead_for_cb.store(true, Ordering::SeqCst);
            };

            // One resampler for the life of the stream, shared with the stop
            // path so its delay line can be drained.
            let resampler: Arc<Mutex<Option<super::resampler::StreamResampler>>> =
                Arc::new(Mutex::new(if source_sample_rate == target_sample_rate {
                    None
                } else {
                    match super::resampler::StreamResampler::new(
                        source_sample_rate,
                        target_sample_rate,
                    ) {
                        Ok(r) => Some(r),
                        Err(e) => {
                            tracing::error!("{e}; capture will run without rate conversion");
                            None
                        }
                    }
                }));
            let resampler_for_stop = resampler.clone();

            // Create the input stream based on sample format
            let make_params = || StreamBuildParams {
                sink: sink_for_thread.clone(),
                source_channels,
                resampler: resampler.clone(),
            };

            let stream_result = match sample_format {
                cpal::SampleFormat::F32 => {
                    build_stream::<f32>(&device, &stream_config, make_params(), err_fn)
                }
                cpal::SampleFormat::I16 => {
                    build_stream::<i16>(&device, &stream_config, make_params(), err_fn)
                }
                cpal::SampleFormat::U16 => {
                    build_stream::<u16>(&device, &stream_config, make_params(), err_fn)
                }
                format => {
                    let _ = ready_tx.send(Err(format!("unsupported sample format {format:?}")));
                    return;
                }
            };

            let stream = match stream_result {
                Ok(s) => s,
                Err(e) => {
                    let _ = ready_tx.send(Err(format!("could not open the input stream: {e}")));
                    return;
                }
            };

            if let Err(e) = stream.play() {
                let _ = ready_tx.send(Err(format!("could not start the input stream: {e}")));
                return;
            }
            let _ = ready_tx.send(Ok(()));

            tracing::debug!("Audio capture thread started");

            // Handle commands in a loop
            loop {
                match cmd_rx.recv() {
                    Ok(CaptureCommand::Stop(response_tx)) => {
                        // Pause before dropping. On macOS, cpal 0.15 keeps a
                        // clone of a non-default device's stream inside its
                        // own disconnect listener, so dropping it alone never
                        // stops the AudioUnit: the callback keeps appending to
                        // `samples` after every recording and the daemon grows
                        // without bound.
                        let _ = stream.pause();
                        drop(stream);

                        // A stream error is terminal: cpal stops delivering
                        // callbacks, so whatever was captured before the error
                        // is all there is. Saying so beats handing back a
                        // truncated recording as though it were complete
                        // (#642).
                        if stream_dead.load(Ordering::SeqCst) {
                            tracing::error!(
                                "Audio device '{}' failed during this recording; \
                                 the transcript will be short or empty. \
                                 Reconnect the device and record again.",
                                device_label
                            );
                        }

                        // Drain whatever the resampler still holds. Its delay
                        // line is a chunk deep, so skipping this drops the end
                        // of every recording.
                        let tail = resampler_for_stop
                            .lock()
                            .ok()
                            .and_then(|mut guard| guard.as_mut().map(|r| r.flush()))
                            .unwrap_or_default();

                        // Hand over the collected samples (empty in ChannelOnly
                        // mode, without touching or cloning a full PCM buffer).
                        let collected = sink_for_thread.finish_stop(tail);

                        // Send samples back
                        let _ = response_tx.send(collected);
                        break;
                    }
                    Ok(CaptureCommand::GetSamples(response_tx)) => {
                        // Get and clear current samples (for continuous recording)
                        let samples = sink_for_thread.take_samples();
                        let _ = response_tx.send(samples);
                    }
                    Ok(CaptureCommand::ParkWarm {
                        pre_roll_ms,
                        response_tx,
                    }) => {
                        if stream_dead.load(Ordering::SeqCst) {
                            let _ = stream.pause();
                            drop(stream);
                            tracing::error!(
                                "Audio device '{}' failed during this recording; \
                                 not keeping stream warm.",
                                device_label
                            );
                            let tail = resampler_for_stop
                                .lock()
                                .ok()
                                .and_then(|mut guard| guard.as_mut().map(|r| r.flush()))
                                .unwrap_or_default();
                            let collected = sink_for_thread.finish_stop(tail);
                            let _ = response_tx.send((collected, false));
                            break;
                        }
                        let collected = sink_for_thread.enter_warm(target_sample_rate, pre_roll_ms);
                        let _ = response_tx.send((collected, true));
                    }
                    Ok(CaptureCommand::ResumeWarm {
                        retention,
                        tx,
                        response_tx,
                    }) => {
                        if stream_dead.load(Ordering::SeqCst) {
                            let _ = stream.pause();
                            drop(stream);
                            let _ = response_tx.send(Err(AudioError::StreamError(format!(
                                "warm audio device '{}' disconnected",
                                device_label
                            ))));
                            break;
                        }
                        let result = sink_for_thread.resume_warm(retention, tx);
                        let _ = response_tx.send(result);
                    }
                    Err(_) => {
                        // Channel closed, exit thread. Pause for the same
                        // reason as Stop: drop alone may not stop the unit.
                        tracing::debug!("Command channel closed");
                        let _ = stream.pause();
                        break;
                    }
                }
            }

            tracing::debug!("Audio capture thread stopped");
        });

        match tokio::time::timeout(STREAM_READY_TIMEOUT, ready_rx).await {
            Ok(Ok(Err(message))) => {
                let _ = thread_handle.join();
                return Err(AudioError::StreamError(message));
            }
            Ok(Err(_)) => {
                let _ = thread_handle.join();
                return Err(AudioError::StreamError(
                    "the capture thread exited before the stream started".to_string(),
                ));
            }
            // A slow backend keeps the old behaviour: carry on and let the
            // stream deliver samples when it comes up.
            Err(_) => tracing::warn!(
                "Audio stream not confirmed after {:?}; continuing",
                STREAM_READY_TIMEOUT
            ),
            Ok(Ok(Ok(()))) => {}
        }

        self.warm = false;
        self.cmd_tx = Some(cmd_tx);
        self.thread_handle = Some(thread_handle);

        Ok(chunk_rx)
    }

    async fn stop(&mut self) -> Result<Vec<f32>, AudioError> {
        let was_warm = self.warm;
        self.warm = false;
        // Send stop command and get samples back
        let samples = if let Some(cmd_tx) = self.cmd_tx.take() {
            let (response_tx, response_rx) = oneshot::channel();

            if cmd_tx.send(CaptureCommand::Stop(response_tx)).is_ok() {
                // Wait for response (with generous timeout so load-induced
                // audio-thread teardown delays do not discard recordings, #914)
                const STOP_TIMEOUT_SECS: u32 = 10;
                match tokio::time::timeout(
                    std::time::Duration::from_secs(u64::from(STOP_TIMEOUT_SECS)),
                    response_rx,
                )
                .await
                {
                    Ok(Ok(samples)) => samples,
                    Ok(Err(_)) => {
                        return Err(AudioError::StreamError("Channel closed".to_string()))
                    }
                    Err(_) => {
                        tracing::warn!(
                            "Timed out after {}s waiting for audio capture thread to stop",
                            STOP_TIMEOUT_SECS
                        );
                        return Err(AudioError::Timeout(STOP_TIMEOUT_SECS));
                    }
                }
            } else {
                Vec::new()
            }
        } else {
            Vec::new()
        };

        // Wait for thread to finish
        if let Some(handle) = self.thread_handle.take() {
            let _ = handle.join();
        }

        let count = if !samples.is_empty() {
            samples.len() as u64
        } else {
            self.captured_samples.load(Ordering::Relaxed)
        };
        let duration_secs = count as f32 / self.config.sample_rate as f32;
        tracing::debug!(
            "Audio capture stopped: {} retained samples, {} captured ({:.2}s, retention={:?}, was_warm={})",
            samples.len(),
            count,
            duration_secs,
            self.retention,
            was_warm
        );

        finalize_stop_samples(self.retention, samples, was_warm)
    }

    async fn get_samples(&mut self) -> Vec<f32> {
        // Get current samples without stopping
        if let Some(ref cmd_tx) = self.cmd_tx {
            let (response_tx, response_rx) = oneshot::channel();

            if cmd_tx.send(CaptureCommand::GetSamples(response_tx)).is_ok() {
                // Wait for response (with short timeout)
                match tokio::time::timeout(std::time::Duration::from_millis(500), response_rx).await
                {
                    Ok(Ok(samples)) => return samples,
                    Ok(Err(_)) => {
                        tracing::warn!("get_samples: channel closed");
                    }
                    Err(_) => {
                        tracing::warn!("get_samples: timeout");
                    }
                }
            }
        }
        Vec::new()
    }

    fn captured_samples(&self) -> Option<u64> {
        Some(self.captured_samples.load(Ordering::Relaxed))
    }

    async fn park_warm(&mut self, pre_roll_ms: u32) -> Result<(Vec<f32>, bool), AudioError> {
        let Some(ref cmd_tx) = self.cmd_tx else {
            return Err(AudioError::EmptyRecording);
        };
        let (response_tx, response_rx) = oneshot::channel();
        if cmd_tx
            .send(CaptureCommand::ParkWarm {
                pre_roll_ms,
                response_tx,
            })
            .is_err()
        {
            self.cmd_tx = None;
            if let Some(handle) = self.thread_handle.take() {
                let _ = handle.join();
            }
            return Err(AudioError::StreamError(
                "Capture thread exited unexpectedly".to_string(),
            ));
        }

        const PARK_TIMEOUT_SECS: u32 = 5;
        match tokio::time::timeout(
            std::time::Duration::from_secs(u64::from(PARK_TIMEOUT_SECS)),
            response_rx,
        )
        .await
        {
            Ok(Ok((samples, true))) => {
                self.warm = true;
                tracing::debug!(
                    "Audio capture parked warm: {} retained samples (pre_roll={}ms)",
                    samples.len(),
                    pre_roll_ms
                );
                Ok((samples, true))
            }
            Ok(Ok((samples, false))) => {
                self.warm = false;
                self.cmd_tx = None;
                if let Some(handle) = self.thread_handle.take() {
                    let _ = handle.join();
                }
                finalize_stop_samples(self.retention, samples, false).map(|s| (s, false))
            }
            Ok(Err(_)) => {
                self.warm = false;
                self.cmd_tx = None;
                if let Some(handle) = self.thread_handle.take() {
                    let _ = handle.join();
                }
                Err(AudioError::StreamError("Channel closed".to_string()))
            }
            Err(_) => {
                self.warm = false;
                self.cmd_tx = None;
                tracing::warn!(
                    "Timed out after {}s parking audio capture warm",
                    PARK_TIMEOUT_SECS
                );
                Err(AudioError::Timeout(PARK_TIMEOUT_SECS))
            }
        }
    }

    async fn resume_warm(&mut self, retention: CaptureRetention) -> Result<WarmResume, AudioError> {
        let Some(ref cmd_tx) = self.cmd_tx else {
            return Err(AudioError::StreamError(
                "no warm capture stream available".to_string(),
            ));
        };
        let (chunk_tx, chunk_rx) = mpsc::channel(64);
        let (response_tx, response_rx) = oneshot::channel();
        if cmd_tx
            .send(CaptureCommand::ResumeWarm {
                retention,
                tx: chunk_tx,
                response_tx,
            })
            .is_err()
        {
            self.warm = false;
            self.cmd_tx = None;
            if let Some(handle) = self.thread_handle.take() {
                let _ = handle.join();
            }
            return Err(AudioError::StreamError(
                "warm capture thread exited".to_string(),
            ));
        }

        const RESUME_TIMEOUT_SECS: u32 = 3;
        match tokio::time::timeout(
            std::time::Duration::from_secs(u64::from(RESUME_TIMEOUT_SECS)),
            response_rx,
        )
        .await
        {
            Ok(Ok(Ok(pre_roll))) => {
                self.retention = retention;
                self.warm = false;
                tracing::debug!(
                    "Resumed warm audio capture with {} pre-roll samples (retention={:?})",
                    pre_roll.len(),
                    retention
                );
                Ok(WarmResume { chunk_rx, pre_roll })
            }
            Ok(Ok(Err(err))) => {
                self.warm = false;
                self.cmd_tx = None;
                if let Some(handle) = self.thread_handle.take() {
                    let _ = handle.join();
                }
                Err(err)
            }
            Ok(Err(_)) => {
                self.warm = false;
                self.cmd_tx = None;
                if let Some(handle) = self.thread_handle.take() {
                    let _ = handle.join();
                }
                Err(AudioError::StreamError("Channel closed".to_string()))
            }
            Err(_) => {
                self.warm = false;
                self.cmd_tx = None;
                Err(AudioError::Timeout(RESUME_TIMEOUT_SECS))
            }
        }
    }
}

/// Build an input stream for a specific sample type
fn build_stream<T>(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    params: StreamBuildParams,
    err_fn: impl Fn(cpal::StreamError) + Send + 'static,
) -> Result<cpal::Stream, AudioError>
where
    T: cpal::Sample + cpal::SizedSample + Send + 'static,
    f32: cpal::FromSample<T>,
{
    use cpal::traits::DeviceTrait;

    let StreamBuildParams {
        sink,
        source_channels,
        resampler,
    } = params;

    let stream = device
        .build_input_stream(
            config,
            move |data: &[T], _: &cpal::InputCallbackInfo| {
                // Convert to f32 and mix to mono
                let mono_f32: Vec<f32> = data
                    .chunks(source_channels)
                    .map(|frame| {
                        let sum: f32 = frame
                            .iter()
                            .map(|&s| <f32 as cpal::FromSample<T>>::from_sample_(s))
                            .sum();
                        sum / source_channels as f32
                    })
                    .collect();

                // Resample if needed. The resampler is stateful and lives as
                // long as the stream: converting each callback independently
                // reset the read position ~100 times a second and produced a
                // discontinuity at every chunk boundary (#641).
                let resampled = match resampler.lock() {
                    Ok(mut r) => match r.as_mut() {
                        Some(r) => r.push(&mono_f32),
                        None => mono_f32,
                    },
                    Err(_) => mono_f32,
                };

                sink.push(resampled);
            },
            err_fn,
            None,
        )
        .map_err(|e| AudioError::StreamError(e.to_string()))?;

    Ok(stream)
}

#[cfg(test)]
mod tests {
    use super::super::resampler::resample_buffer;

    // These moved off the removed linear-interpolation `resample()` and onto
    // the band-limited path (#641). They cover very short inputs, which is a
    // real case: a recording shorter than one FFT chunk still has to come out
    // the other side.

    #[test]
    fn test_resample_same_rate() {
        let samples = vec![1.0, 2.0, 3.0, 4.0];
        let result = resample_buffer(&samples, 16000, 16000);
        assert_eq!(result, samples);
    }

    #[test]
    fn test_resample_downsample() {
        let samples = vec![1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0];
        let result = resample_buffer(&samples, 48000, 16000);
        // 48000 -> 16000 is 3:1, so 8 samples land around 3.
        assert!(
            result.len() >= 2 && result.len() <= 4,
            "expected about 3 samples, got {}",
            result.len()
        );
    }

    #[test]
    fn test_resample_upsample() {
        let samples = vec![1.0, 2.0];
        let result = resample_buffer(&samples, 8000, 16000);
        assert_eq!(result.len(), 4);
    }

    #[test]
    fn test_resample_empty() {
        let samples: Vec<f32> = vec![];
        assert!(resample_buffer(&samples, 48000, 16000).is_empty());
    }

    #[test]
    fn select_device_index_prefers_exact_then_ci_then_substring() {
        let names = vec![
            Some("plughw:CARD=DuoCast,DEV=0".to_string()),
            Some("hw:CARD=DuoCast,DEV=0".to_string()),
            None,
            Some("default".to_string()),
        ];

        assert_eq!(
            super::select_device_index(&names, "hw:CARD=DuoCast,DEV=0"),
            Some((1, "exact"))
        );
        assert_eq!(
            super::select_device_index(&names, "HW:CARD=duocast,dev=0"),
            Some((1, "case-insensitive"))
        );
        assert_eq!(
            super::select_device_index(&names, "duocast"),
            Some((0, "substring"))
        );
        assert_eq!(super::select_device_index(&names, "nonexistent"), None);
    }

    #[test]
    fn channel_only_streams_chunks_without_retaining_samples() {
        let (tx, mut rx) = tokio::sync::mpsc::channel(8);
        let counter = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
        let sink =
            super::CaptureSink::new(super::CaptureRetention::ChannelOnly, tx, counter.clone());

        sink.push(vec![0.1, 0.2, 0.3]);
        sink.push(vec![0.4, 0.5]);

        // Retained buffer must never allocate or accumulate samples.
        {
            let guard = sink.mode.lock().unwrap();
            match &*guard {
                super::CaptureSinkMode::Active { samples, .. } => {
                    assert!(samples.is_empty());
                    assert_eq!(samples.capacity(), 0);
                }
                super::CaptureSinkMode::WarmIdle { .. } => panic!("expected active sink"),
            }
        }
        assert!(sink.take_samples().is_empty());

        let stopped = sink.finish_stop(vec![0.6]);
        assert!(stopped.is_empty());
        assert_eq!(counter.load(std::sync::atomic::Ordering::Relaxed), 6);

        assert_eq!(rx.try_recv().unwrap(), vec![0.1, 0.2, 0.3]);
        assert_eq!(rx.try_recv().unwrap(), vec![0.4, 0.5]);
        assert_eq!(rx.try_recv().unwrap(), vec![0.6]);
        assert!(rx.try_recv().is_err());

        assert!(
            super::finalize_stop_samples(super::CaptureRetention::ChannelOnly, stopped, false)
                .is_ok()
        );
    }

    #[test]
    fn retain_accumulates_full_buffer_and_flushes_tail() {
        let (tx, mut rx) = tokio::sync::mpsc::channel(8);
        let counter = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
        let sink = super::CaptureSink::new(super::CaptureRetention::Retain, tx, counter.clone());

        sink.push(vec![0.1, 0.2]);
        sink.push(vec![0.3, 0.4]);

        let stopped = sink.finish_stop(vec![0.5]);
        assert_eq!(stopped, vec![0.1, 0.2, 0.3, 0.4, 0.5]);
        assert_eq!(counter.load(std::sync::atomic::Ordering::Relaxed), 5);
        // Stop takes the buffer instead of cloning, leaving it empty.
        {
            let guard = sink.mode.lock().unwrap();
            match &*guard {
                super::CaptureSinkMode::Active { samples, .. } => assert!(samples.is_empty()),
                super::CaptureSinkMode::WarmIdle { .. } => panic!("expected active sink"),
            }
        }

        assert_eq!(rx.try_recv().unwrap(), vec![0.1, 0.2]);
        assert_eq!(rx.try_recv().unwrap(), vec![0.3, 0.4]);
        assert!(rx.try_recv().is_err());

        assert!(matches!(
            super::finalize_stop_samples(super::CaptureRetention::Retain, Vec::new(), false),
            Err(super::AudioError::EmptyRecording)
        ));
        // Stopping a parked warm stream with no active recording is not an error.
        assert!(
            super::finalize_stop_samples(super::CaptureRetention::Retain, Vec::new(), true).is_ok()
        );
        assert_eq!(
            super::finalize_stop_samples(super::CaptureRetention::Retain, stopped, false).unwrap(),
            vec![0.1, 0.2, 0.3, 0.4, 0.5]
        );
    }

    #[test]
    fn retain_take_samples_drains_incrementally_for_eager_mode() {
        let (tx, _rx) = tokio::sync::mpsc::channel(8);
        let counter = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
        let sink = super::CaptureSink::new(super::CaptureRetention::Retain, tx, counter.clone());

        sink.push(vec![1.0, 2.0]);
        assert_eq!(sink.take_samples(), vec![1.0, 2.0]);
        assert!(sink.take_samples().is_empty());

        sink.push(vec![3.0]);
        assert_eq!(sink.finish_stop(vec![4.0]), vec![3.0, 4.0]);
        assert_eq!(counter.load(std::sync::atomic::Ordering::Relaxed), 4);
    }

    #[test]
    fn channel_only_is_nonblocking_when_channel_is_full() {
        let (tx, mut rx) = tokio::sync::mpsc::channel(1);
        let counter = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
        let sink =
            super::CaptureSink::new(super::CaptureRetention::ChannelOnly, tx, counter.clone());

        sink.push(vec![0.1, 0.2]);
        // Second push must drop cleanly via try_send without blocking or storing.
        sink.push(vec![0.3, 0.4]);

        assert_eq!(rx.try_recv().unwrap(), vec![0.1, 0.2]);
        assert!(rx.try_recv().is_err());
        {
            let guard = sink.mode.lock().unwrap();
            match &*guard {
                super::CaptureSinkMode::Active { samples, .. } => assert!(samples.is_empty()),
                super::CaptureSinkMode::WarmIdle { .. } => panic!("expected active sink"),
            }
        }
        assert_eq!(counter.load(std::sync::atomic::Ordering::Relaxed), 4);
    }

    #[test]
    fn warm_idle_buffers_pre_roll_and_prepends_on_resume() {
        let (tx1, mut rx1) = tokio::sync::mpsc::channel(8);
        let counter = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
        let sink = super::CaptureSink::new(super::CaptureRetention::Retain, tx1, counter.clone());

        // First take records [0.1, 0.2].
        sink.push(vec![0.1, 0.2]);
        let take1 = sink.enter_warm(16_000, 1); // 16-sample pre-roll window
        assert_eq!(take1, vec![0.1, 0.2]);
        // Old chunk sender is dropped on enter_warm, closing rx1 after buffered chunks.
        assert_eq!(rx1.try_recv().unwrap(), vec![0.1, 0.2]);
        assert!(matches!(
            rx1.try_recv(),
            Err(tokio::sync::mpsc::error::TryRecvError::Disconnected)
        ));

        // While warm, push 20 samples: only the newest 16 stay in pre-roll and
        // live captured_samples does not advance.
        let before = counter.load(std::sync::atomic::Ordering::Relaxed);
        let warm_audio: Vec<f32> = (0..20).map(|i| i as f32).collect();
        sink.push(warm_audio);
        assert_eq!(counter.load(std::sync::atomic::Ordering::Relaxed), before);

        // Resume for a second take in Retain mode: pre-roll is returned AND
        // prepended to the retained buffer, while live captured_samples resets to 0.
        let (tx2, mut rx2) = tokio::sync::mpsc::channel(8);
        let pre_roll = sink
            .resume_warm(super::CaptureRetention::Retain, tx2)
            .unwrap();
        assert_eq!(pre_roll.len(), 16);
        assert_eq!(pre_roll[0], 4.0);
        assert_eq!(*pre_roll.last().unwrap(), 19.0);
        assert_eq!(counter.load(std::sync::atomic::Ordering::Relaxed), 0);

        // Push live audio for take 2.
        sink.push(vec![100.0, 101.0]);
        assert_eq!(counter.load(std::sync::atomic::Ordering::Relaxed), 2);
        assert_eq!(rx2.try_recv().unwrap(), vec![100.0, 101.0]);

        let take2 = sink.finish_stop(Vec::new());
        assert_eq!(take2.len(), 18);
        assert_eq!(&take2[..16], pre_roll.as_slice());
        assert_eq!(&take2[16..], &[100.0, 101.0]);
    }

    #[test]
    fn warm_resume_channel_only_returns_pre_roll_without_retaining_buffer() {
        let (tx1, _rx1) = tokio::sync::mpsc::channel(8);
        let counter = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
        let sink = super::CaptureSink::new(super::CaptureRetention::Retain, tx1, counter.clone());

        let _ = sink.enter_warm(16_000, 1); // 16 samples
        sink.push(vec![0.5; 10]);

        let (tx2, mut rx2) = tokio::sync::mpsc::channel(8);
        let pre_roll = sink
            .resume_warm(super::CaptureRetention::ChannelOnly, tx2)
            .unwrap();
        assert_eq!(pre_roll, vec![0.5; 10]);

        sink.push(vec![0.9; 4]);
        assert_eq!(rx2.try_recv().unwrap(), vec![0.9; 4]);
        assert_eq!(counter.load(std::sync::atomic::Ordering::Relaxed), 4);
        assert!(sink.finish_stop(Vec::new()).is_empty());
    }
}
