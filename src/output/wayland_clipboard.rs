//! Direct Wayland clipboard data-source (`zwlr_data_control_v1`).
//!
//! Used by paste mode so VoxType can observe whether any client actually
//! requested the clipboard contents *after* the synthetic paste keystroke was
//! sent. Background clipboard watchers (e.g. `wl-paste --watch`) may read
//! immediately when the selection changes, during `pre_type_delay_ms`; by
//! comparing the read counter before and after the paste keystroke, VoxType can
//! tell when nothing consumed the paste (for example, no text input was
//! focused) and keep the dictation on the normal clipboard instead of restoring
//! the previous clipboard over it.

use std::io::Write;
use std::os::fd::AsRawFd;
use std::os::unix::net::UnixStream;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;
use tokio::sync::Notify;
use wayland_client::protocol::{wl_registry, wl_seat};
use wayland_client::{Connection, Dispatch, QueueHandle};
use wayland_protocols_wlr::data_control::v1::client::{
    zwlr_data_control_device_v1::ZwlrDataControlDeviceV1,
    zwlr_data_control_manager_v1::ZwlrDataControlManagerV1,
    zwlr_data_control_offer_v1::ZwlrDataControlOfferV1,
    zwlr_data_control_source_v1::{self, ZwlrDataControlSourceV1},
};

const SENSITIVE_MIME: &str = "x-kde-passwordManagerHint";

const TEXT_MIMES: &[&str] = &[
    super::clipboard::WL_COPY_TEXT_MIME,
    "text/plain",
    "UTF8_STRING",
    "STRING",
    "TEXT",
];

/// Outcome of waiting for a paste consumer after sending the paste keystroke.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PasteObservation {
    /// A Wayland client requested the offered text after the baseline count.
    Consumed,
    /// Another clipboard selection replaced our offer before any paste arrived.
    Cancelled,
    /// No client requested the offered text before the timeout elapsed.
    NotConsumed,
}

struct OfferState {
    seat: Option<wl_seat::WlSeat>,
    manager: Option<ZwlrDataControlManagerV1>,
    text: Vec<u8>,
    text_sends: Arc<AtomicUsize>,
    cancelled: Arc<AtomicBool>,
    notify: Arc<Notify>,
}

impl Dispatch<wl_registry::WlRegistry, ()> for OfferState {
    fn event(
        state: &mut Self,
        registry: &wl_registry::WlRegistry,
        event: wl_registry::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let wl_registry::Event::Global {
            name,
            interface,
            version,
        } = event
        {
            match interface.as_str() {
                "wl_seat" if state.seat.is_none() => {
                    state.seat =
                        Some(registry.bind::<wl_seat::WlSeat, _, _>(name, version.min(1), qh, ()));
                }
                "zwlr_data_control_manager_v1" if state.manager.is_none() => {
                    state.manager = Some(registry.bind::<ZwlrDataControlManagerV1, _, _>(
                        name,
                        version.min(2),
                        qh,
                        (),
                    ));
                }
                _ => {}
            }
        }
    }
}

impl Dispatch<wl_seat::WlSeat, ()> for OfferState {
    fn event(
        _: &mut Self,
        _: &wl_seat::WlSeat,
        _: wl_seat::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ZwlrDataControlManagerV1, ()> for OfferState {
    fn event(
        _: &mut Self,
        _: &ZwlrDataControlManagerV1,
        _: <ZwlrDataControlManagerV1 as wayland_client::Proxy>::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ZwlrDataControlDeviceV1, ()> for OfferState {
    fn event(
        _: &mut Self,
        _: &ZwlrDataControlDeviceV1,
        event: <ZwlrDataControlDeviceV1 as wayland_client::Proxy>::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        // Destroy incoming offers from other clients so we don't leak proxies.
        if let wayland_protocols_wlr::data_control::v1::client::zwlr_data_control_device_v1::Event::DataOffer { id } = event {
            id.destroy();
        }
    }

    wayland_client::event_created_child!(OfferState, ZwlrDataControlDeviceV1, [
        wayland_protocols_wlr::data_control::v1::client::zwlr_data_control_device_v1::EVT_DATA_OFFER_OPCODE => (ZwlrDataControlOfferV1, ()),
    ]);
}

impl Dispatch<ZwlrDataControlOfferV1, ()> for OfferState {
    fn event(
        _: &mut Self,
        _: &ZwlrDataControlOfferV1,
        _: <ZwlrDataControlOfferV1 as wayland_client::Proxy>::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ZwlrDataControlSourceV1, ()> for OfferState {
    fn event(
        state: &mut Self,
        _: &ZwlrDataControlSourceV1,
        event: zwlr_data_control_source_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            zwlr_data_control_source_v1::Event::Send { mime_type, fd } => {
                let mut file = std::fs::File::from(fd);
                if mime_type == SENSITIVE_MIME {
                    let _ = file.write_all(b"secret");
                    tracing::debug!("Wayland paste offer served sensitive hint");
                } else {
                    let _ = file.write_all(&state.text);
                    drop(file);
                    let count = state.text_sends.fetch_add(1, Ordering::SeqCst) + 1;
                    tracing::debug!(
                        mime_type = %mime_type,
                        text_sends = count,
                        "Wayland paste offer served text request"
                    );
                    state.notify.notify_waiters();
                }
            }
            zwlr_data_control_source_v1::Event::Cancelled => {
                tracing::debug!("Wayland paste offer cancelled by new selection");
                state.cancelled.store(true, Ordering::SeqCst);
                state.notify.notify_waiters();
            }
            _ => {}
        }
    }
}

/// Active transient Wayland clipboard offer owned by VoxType during a paste.
pub struct WaylandPasteOffer {
    text_sends: Arc<AtomicUsize>,
    cancelled: Arc<AtomicBool>,
    notify: Arc<Notify>,
    wake_tx: Option<UnixStream>,
    thread: Option<JoinHandle<()>>,
}

impl WaylandPasteOffer {
    /// Publish `text` as a sensitive Wayland clipboard selection and begin
    /// serving paste requests on a background thread.
    ///
    /// Returns `Err` if the Wayland compositor or `zwlr_data_control_manager_v1`
    /// is unavailable, allowing callers to fall back to `wl-copy`.
    pub fn start(text: &str) -> Result<Self, String> {
        let conn = Connection::connect_to_env()
            .map_err(|e| format!("failed to connect to Wayland: {e}"))?;
        let display = conn.display();
        let mut event_queue = conn.new_event_queue::<OfferState>();
        let qh = event_queue.handle();

        let text_sends = Arc::new(AtomicUsize::new(0));
        let cancelled = Arc::new(AtomicBool::new(false));
        let notify = Arc::new(Notify::new());

        let mut state = OfferState {
            seat: None,
            manager: None,
            text: text.as_bytes().to_vec(),
            text_sends: text_sends.clone(),
            cancelled: cancelled.clone(),
            notify: notify.clone(),
        };

        let _registry = display.get_registry(&qh, ());
        event_queue
            .roundtrip(&mut state)
            .map_err(|e| format!("Wayland registry roundtrip failed: {e}"))?;

        let seat = state
            .seat
            .clone()
            .ok_or_else(|| "Wayland compositor advertised no wl_seat".to_string())?;
        let manager = state.manager.clone().ok_or_else(|| {
            "Wayland compositor advertised no zwlr_data_control_manager_v1".to_string()
        })?;

        let source = manager.create_data_source(&qh, ());
        for mime in TEXT_MIMES {
            source.offer((*mime).to_string());
        }
        source.offer(SENSITIVE_MIME.to_string());

        let device = manager.get_data_device(&seat, &qh, ());
        device.set_selection(Some(&source));

        // Ensure the compositor has accepted our selection before returning.
        event_queue
            .roundtrip(&mut state)
            .map_err(|e| format!("Wayland set_selection roundtrip failed: {e}"))?;

        let (wake_rx, wake_tx) =
            UnixStream::pair().map_err(|e| format!("failed to create wake pipe: {e}"))?;
        let _ = wake_rx.set_nonblocking(true);

        let thread_cancelled = cancelled.clone();
        let thread = std::thread::Builder::new()
            .name("voxtype-wl-clip".to_string())
            .spawn(move || {
                // Keep Wayland proxies alive for the lifetime of the thread.
                let _keep_alive = (device, source);
                let wake_fd = wake_rx.as_raw_fd();

                loop {
                    if event_queue.dispatch_pending(&mut state).is_err() {
                        break;
                    }
                    if thread_cancelled.load(Ordering::SeqCst) {
                        break;
                    }
                    if event_queue.flush().is_err() {
                        break;
                    }

                    let Some(guard) = event_queue.prepare_read() else {
                        continue;
                    };

                    let wl_fd = guard.connection_fd().as_raw_fd();
                    let mut fds = [
                        libc::pollfd {
                            fd: wl_fd,
                            events: libc::POLLIN,
                            revents: 0,
                        },
                        libc::pollfd {
                            fd: wake_fd,
                            events: libc::POLLIN,
                            revents: 0,
                        },
                    ];

                    let ret =
                        unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, -1) };
                    if ret < 0 {
                        let err = std::io::Error::last_os_error();
                        drop(guard);
                        if err.kind() == std::io::ErrorKind::Interrupted {
                            continue;
                        }
                        break;
                    }

                    // Wake pipe readable or closed -> caller dropped the offer.
                    if fds[1].revents != 0 {
                        drop(guard);
                        break;
                    }

                    if fds[0].revents & (libc::POLLERR | libc::POLLHUP | libc::POLLNVAL) != 0 {
                        drop(guard);
                        break;
                    }

                    if fds[0].revents & libc::POLLIN != 0 {
                        if guard.read().is_err() {
                            break;
                        }
                    } else {
                        drop(guard);
                    }
                }
            })
            .map_err(|e| format!("failed to spawn Wayland clipboard thread: {e}"))?;

        Ok(Self {
            text_sends,
            cancelled,
            notify,
            wake_tx: Some(wake_tx),
            thread: Some(thread),
        })
    }

    /// Number of text paste requests served so far.
    pub fn text_send_count(&self) -> usize {
        self.text_sends.load(Ordering::SeqCst)
    }

    /// Wait up to `timeout` for a text paste request beyond `baseline`.
    pub async fn wait_for_paste_since(
        &self,
        baseline: usize,
        timeout: Duration,
    ) -> PasteObservation {
        let deadline = tokio::time::Instant::now() + timeout;
        loop {
            let notified = self.notify.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();

            if self.text_sends.load(Ordering::SeqCst) > baseline {
                return PasteObservation::Consumed;
            }
            if self.cancelled.load(Ordering::SeqCst) {
                return PasteObservation::Cancelled;
            }

            let now = tokio::time::Instant::now();
            if now >= deadline {
                return PasteObservation::NotConsumed;
            }

            if tokio::time::timeout(deadline - now, notified)
                .await
                .is_err()
            {
                // Final re-check in case a send raced with the timeout.
                if self.text_sends.load(Ordering::SeqCst) > baseline {
                    return PasteObservation::Consumed;
                }
                if self.cancelled.load(Ordering::SeqCst) {
                    return PasteObservation::Cancelled;
                }
                return PasteObservation::NotConsumed;
            }
        }
    }
}

impl Drop for WaylandPasteOffer {
    fn drop(&mut self) {
        // Closing the write end wakes poll() on wake_rx immediately.
        self.wake_tx.take();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    #[ignore = "requires a live Wayland compositor with zwlr_data_control_manager_v1"]
    async fn live_wayland_detects_unconsumed_and_consumed_paste() {
        // Case 1: No client reads after pre_type_delay_ms -> NotConsumed.
        let offer = WaylandPasteOffer::start("voxtype-live-probe-1").expect("Wayland offer");
        tokio::time::sleep(Duration::from_millis(120)).await;
        let baseline = offer.text_send_count();
        let obs = offer
            .wait_for_paste_since(baseline, Duration::from_millis(350))
            .await;
        eprintln!(
            "case1: baseline_before_wait={baseline} after={} obs={obs:?}",
            offer.text_send_count()
        );
        assert_eq!(obs, PasteObservation::NotConsumed);
        drop(offer);

        // Case 2: A client reads after baseline -> Consumed.
        let offer = WaylandPasteOffer::start("voxtype-live-probe-2").expect("Wayland offer");
        tokio::time::sleep(Duration::from_millis(120)).await;
        let baseline = offer.text_send_count();
        let pasted = tokio::process::Command::new("wl-paste")
            .args(["--type", "text/plain;charset=utf-8", "--no-newline"])
            .output()
            .await
            .expect("wl-paste");
        assert!(pasted.status.success());
        assert_eq!(
            String::from_utf8_lossy(&pasted.stdout),
            "voxtype-live-probe-2"
        );
        let obs = offer
            .wait_for_paste_since(baseline, Duration::from_millis(350))
            .await;
        eprintln!(
            "case2: baseline_before_paste={baseline} after={} obs={obs:?}",
            offer.text_send_count()
        );
        assert_eq!(obs, PasteObservation::Consumed);
        drop(offer);
    }
}
