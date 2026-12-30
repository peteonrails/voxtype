//! evdev-based hotkey listener with device hotplug support
//!
//! Uses the Linux evdev interface to detect key presses at the kernel level.
//! This works on all Wayland compositors because it bypasses the display server.
//!
//! Uses inotify to detect device changes (hotplug, screenlock, suspend/resume)
//! and automatically re-enumerates devices when needed.
//!
//! Reading /dev/input/* needs the `input` group, a grant with a real security
//! cost (any program can then read every keystroke), so this listener is the
//! fallback to compositor keybindings, not the default recommendation.

use super::{HotkeyEvent, HotkeyListener};
use crate::config::{ActivationMode, HotkeyConfig};
use crate::error::HotkeyError;
use evdev::{Device, EventType, KeyCode as Key};
use inotify::{Inotify, WatchMask};
use std::collections::{HashMap, HashSet};
use std::os::fd::{FromRawFd, OwnedFd};
use std::os::unix::io::{AsRawFd, RawFd};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::mpsc;

/// How often the listener checks that its devices are still there (#445).
const VALIDATION_INTERVAL: Duration = Duration::from_secs(30);

/// Wakes the listener thread to stop it: an eventfd that `wait_for_input`
/// polls along with the devices, so the thread can sleep until there is
/// input instead of waking every 100 ms to check for a stop.
struct StopSignal(OwnedFd);

impl StopSignal {
    fn new() -> std::io::Result<Self> {
        // SAFETY: eventfd takes no pointers.
        let fd = unsafe { libc::eventfd(0, libc::EFD_CLOEXEC | libc::EFD_NONBLOCK) };
        if fd < 0 {
            return Err(std::io::Error::last_os_error());
        }
        // SAFETY: fd is a new descriptor that nothing else owns.
        Ok(Self(unsafe { OwnedFd::from_raw_fd(fd) }))
    }

    fn raise(&self) {
        let one: u64 = 1;
        // SAFETY: writes the 8 bytes of a live u64 to an eventfd we own. It
        // can only fail if the counter is full, which still reads as raised.
        unsafe {
            libc::write(
                self.0.as_raw_fd(),
                (&one as *const u64).cast(),
                std::mem::size_of::<u64>(),
            )
        };
    }

    /// Whether `raise` was called. Never blocks, and leaves the signal raised.
    fn is_raised(&self) -> bool {
        let mut fd = libc::pollfd {
            fd: self.0.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: one valid pollfd and a zero timeout.
        let rc = unsafe { libc::poll(&mut fd, 1, 0) };
        rc > 0 && fd.revents & libc::POLLIN != 0
    }

    fn as_raw_fd(&self) -> RawFd {
        self.0.as_raw_fd()
    }
}

/// evdev-based hotkey listener
pub struct EvdevListener {
    /// Configured trigger keys (primary key first, deduplicated)
    target_keys: Vec<Key>,
    /// Modifier keys that must be held
    modifier_keys: HashSet<Key>,
    /// Optional cancel key
    cancel_key: Option<Key>,
    paste_last: Option<KeyCombo>,
    /// Optional model modifier key (when held, use secondary model)
    model_modifier: Option<Key>,
    /// Secondary model to use when model_modifier is held
    secondary_model: Option<String>,
    /// Modifier keys that activate named profiles for post-processing
    profile_modifiers: HashMap<Key, String>,
    /// Modifier keys that pick the Whisper language for one recording
    language_modifiers: HashMap<Key, String>,
    /// Minimum hold time before a release counts as dictation (push-to-talk
    /// only); earlier releases send TooShort (discard) instead. Zero disables.
    min_hold: Duration,
    /// Double-tap latch (push_to_talk only), with its tap length and window
    double_tap_latch: Option<(Duration, Duration)>,
    /// Whether the daemon is recording, set through `set_recording`
    recording: Arc<AtomicBool>,
    /// Cancel when another key is pressed with the hotkey held
    cancel_on_other_key: bool,
    /// Signal to stop the listener task
    stop_signal: Option<Arc<StopSignal>>,
}

impl Drop for EvdevListener {
    /// Stops the listener thread, as dropping its stop channel used to.
    fn drop(&mut self) {
        let _ = self.stop();
    }
}

/// Parse all configured hotkey trigger names from `HotkeyConfig::all_keys`,
/// failing if any name is unrecognized and deduplicating resolved `Key`s while
/// preserving order (e.g. `INSERT` and `KEY_INSERT` collapse to one entry).
fn parse_target_keys(config: &HotkeyConfig) -> Result<Vec<Key>, HotkeyError> {
    let mut target_keys = Vec::new();
    for key_name in config.all_keys() {
        let key = parse_key_name(&key_name)?;
        if !target_keys.contains(&key) {
            target_keys.push(key);
        }
    }
    Ok(target_keys)
}

impl EvdevListener {
    /// Create a new evdev listener for the configured hotkey(s)
    pub fn new(config: &HotkeyConfig) -> Result<Self, HotkeyError> {
        let target_keys = parse_target_keys(config)?;

        let modifier_keys = config
            .modifiers
            .iter()
            .map(|k| parse_key_name(k))
            .collect::<Result<HashSet<_>, _>>()?;

        // Parse optional cancel key
        let cancel_key = config
            .cancel_key
            .as_ref()
            .map(|k| parse_key_name(k))
            .transpose()?;

        let paste_last = config
            .paste_last_key
            .as_deref()
            .filter(|k| !k.trim().is_empty())
            .map(parse_key_combo)
            .transpose()?;

        // Parse optional model modifier key
        let model_modifier = config
            .model_modifier
            .as_ref()
            .map(|k| parse_key_name(k))
            .transpose()?;

        // Parse profile modifier keys
        let profile_modifiers = config
            .profile_modifiers
            .iter()
            .map(|(k, v)| Ok((parse_key_name(k)?, v.clone())))
            .collect::<Result<HashMap<Key, String>, HotkeyError>>()?;

        let language_modifiers = config
            .language_modifiers
            .iter()
            .map(|(k, v)| Ok((parse_key_name(k)?, v.clone())))
            .collect::<Result<HashMap<Key, String>, HotkeyError>>()?;

        // Warn if profile modifier keys overlap with required modifiers or model modifier
        for (key, profile_name) in &profile_modifiers {
            if modifier_keys.contains(key) {
                tracing::warn!(
                    "Profile modifier {:?} for profile '{}' is also a required modifier — \
                     every hotkey press will activate this profile",
                    key,
                    profile_name
                );
            }
            if model_modifier == Some(*key) {
                tracing::warn!(
                    "Profile modifier {:?} for profile '{}' is also the model modifier — \
                     holding this key will activate both a model override and a profile override",
                    key,
                    profile_name
                );
            }
        }

        // Verify we can access /dev/input (permission check)
        std::fs::read_dir("/dev/input")
            .map_err(|e| HotkeyError::DeviceAccess(format!("/dev/input: {}", e)))?;

        // min_hold only makes sense in push-to-talk mode: in toggle mode a
        // short press IS the intended action (start recording).
        let min_hold = if config.mode == ActivationMode::PushToTalk {
            Duration::from_millis(config.min_hold_ms)
        } else {
            if config.min_hold_ms > 0 {
                tracing::warn!("hotkey.min_hold_ms is ignored in toggle mode");
            }
            Duration::ZERO
        };
        if !min_hold.is_zero() {
            tracing::info!(
                "Hotkey releases before {:?} will cancel the recording (min_hold_ms = {})",
                min_hold,
                config.min_hold_ms
            );
        }

        Ok(Self {
            target_keys,
            modifier_keys,
            cancel_key,
            paste_last,
            model_modifier,
            secondary_model: None, // Set later via set_secondary_model
            profile_modifiers,
            language_modifiers,
            min_hold,
            double_tap_latch: (config.double_tap_latch
                && config.mode == ActivationMode::PushToTalk)
                .then(|| {
                    (
                        Duration::from_millis(config.double_tap_max_tap_ms.into()),
                        Duration::from_millis(config.double_tap_window_ms.into()),
                    )
                }),
            recording: Arc::new(AtomicBool::new(false)),
            cancel_on_other_key: config.cancel_on_other_key,
            stop_signal: None,
        })
    }

    /// Set the secondary model to use when model_modifier is held
    pub fn set_secondary_model(&mut self, model: Option<String>) {
        self.secondary_model = model;
    }
}

impl HotkeyListener for EvdevListener {
    fn start(&mut self) -> Result<mpsc::Receiver<HotkeyEvent>, HotkeyError> {
        let (tx, rx) = mpsc::channel(32);
        let stop = Arc::new(StopSignal::new().map_err(|e| {
            HotkeyError::DeviceAccess(format!("Failed to create the stop eventfd: {}", e))
        })?);
        // A second start replaces the first listener, which stops.
        if let Some(previous) = self.stop_signal.replace(Arc::clone(&stop)) {
            previous.raise();
        }

        let target_keys = self.target_keys.clone();
        let modifier_keys = self.modifier_keys.clone();
        let cancel_key = self.cancel_key;
        let paste_last = self.paste_last.clone();
        let model_modifier = self.model_modifier;
        let secondary_model = self.secondary_model.clone();
        let profile_modifiers = self.profile_modifiers.clone();
        let language_modifiers = self.language_modifiers.clone();
        let min_hold = self.min_hold;
        let tap_latch = self
            .double_tap_latch
            .map(|(tap_max, window)| TapLatch::new(tap_max, window));
        let recording = Arc::clone(&self.recording);
        let cancel_on_other_key = self.cancel_on_other_key;

        // Open the keyboards here rather than in the task, so a daemon with
        // no usable keyboard (most often a missing 'input' group) gets the
        // error back instead of a listener thread that quietly exits.
        //
        // Every key the loop reacts to, so a non-keyboard device carrying one
        // of them (a mouse with the hotkey on a side button) gets opened too.
        let mut watched_keys: HashSet<Key> = HashSet::new();
        watched_keys.extend(target_keys.iter().copied());
        watched_keys.extend(modifier_keys.iter().copied());
        watched_keys.extend(cancel_key);
        if let Some(combo) = &paste_last {
            watched_keys.insert(combo.key);
            watched_keys.extend(combo.modifiers.iter().flatten().copied());
            tracing::info!("Paste-last key: {:?}", combo);
        }
        watched_keys.extend(model_modifier);
        watched_keys.extend(profile_modifiers.keys().copied());
        watched_keys.extend(language_modifiers.keys().copied());
        let manager = DeviceManager::new(watched_keys)?;

        let state = EvdevHotkeyState::new(
            target_keys,
            modifier_keys,
            cancel_key,
            paste_last,
            model_modifier,
            secondary_model,
            profile_modifiers,
            language_modifiers,
            min_hold,
            tap_latch,
            cancel_on_other_key,
        );

        // Spawn the listener task
        tokio::task::spawn_blocking(move || {
            if let Err(e) = evdev_listener_loop(manager, state, recording, tx, stop) {
                tracing::error!("Hotkey listener error: {}", e);
            }
        });

        Ok(rx)
    }

    fn stop(&mut self) -> Result<(), HotkeyError> {
        if let Some(stop) = self.stop_signal.take() {
            stop.raise();
        }
        Ok(())
    }

    fn set_recording(&self, recording: bool) {
        self.recording.store(recording, Ordering::Relaxed);
    }
}

/// Manages input devices with hotplug detection via inotify
struct DeviceManager {
    /// Map of device path to opened device
    devices: HashMap<PathBuf, Device>,
    /// Keys this listener is configured to watch.
    ///
    /// A device is worth opening if it reports one of these, even when it is
    /// not a keyboard. Without this a mouse never gets opened, so a
    /// `BTN_SIDE` hotkey parses correctly and then silently never fires
    /// (#546).
    watched_keys: HashSet<Key>,
    /// inotify instance watching /dev/input
    inotify: Inotify,
    /// Buffer for inotify events
    inotify_buffer: [u8; 1024],
    /// Last time we did a full validation
    last_validation: Instant,
    /// First event device that could not be opened for lack of permission
    denied_device: Option<PathBuf>,
}

impl DeviceManager {
    /// Create a new device manager with inotify watcher
    fn new(watched_keys: HashSet<Key>) -> Result<Self, HotkeyError> {
        let inotify = Inotify::init().map_err(|e| {
            HotkeyError::DeviceAccess(format!("Failed to initialize inotify: {}", e))
        })?;

        // Watch /dev/input for device creation, deletion, and permission
        // updates (udev applies root:input 0660 via IN_ATTRIB, #842).
        inotify
            .watches()
            .add(
                "/dev/input",
                WatchMask::CREATE | WatchMask::DELETE | WatchMask::ATTRIB,
            )
            .map_err(|e| HotkeyError::DeviceAccess(format!("Failed to watch /dev/input: {}", e)))?;

        let mut manager = Self {
            devices: HashMap::new(),
            inotify,
            inotify_buffer: [0u8; 1024],
            watched_keys,
            last_validation: Instant::now(),
            denied_device: None,
        };

        // Initial device enumeration
        manager.enumerate_devices()?;

        if manager.devices.is_empty() {
            let denied = manager
                .denied_device
                .as_ref()
                .map(|p| p.to_string_lossy().into_owned());
            let status = super::access::input_group_status();
            return Err(super::access::no_keyboard_error(denied.as_deref(), status));
        }

        Ok(manager)
    }

    /// Enumerate all keyboard devices and open them
    fn enumerate_devices(&mut self) -> Result<(), HotkeyError> {
        let input_dir = std::fs::read_dir("/dev/input")
            .map_err(|e| HotkeyError::DeviceAccess(format!("/dev/input: {}", e)))?;

        for entry in input_dir.flatten() {
            let path = entry.path();

            // Only look at event* devices
            let is_event_device = path
                .file_name()
                .and_then(|n| n.to_str())
                .map(|n| n.starts_with("event"))
                .unwrap_or(false);

            if !is_event_device {
                continue;
            }

            // Skip if already open
            if self.devices.contains_key(&path) {
                continue;
            }

            // Try to open and check if it's a keyboard
            self.try_open_device(&path);
        }

        Ok(())
    }

    /// Try to open a device and add it if it's a keyboard
    fn try_open_device(&mut self, path: &PathBuf) {
        match Device::open(path) {
            Ok(device) => {
                // Skip virtual keyboards created by text-injection tools
                // (dotool, ydotool, xdotool). voxtype types its transcription out
                // through one of these; grabbing it back is pointless and, when the
                // tool tears down its short-lived uinput device, leaves a stale fd
                // that spins fetch_events() at 100% CPU. See issue #445.
                let is_injection_device = device.name().map(is_injection_keyboard).unwrap_or(false);
                if is_injection_device {
                    tracing::debug!("Skipping virtual injection keyboard: {:?}", device.name());
                    return;
                }

                // Open a device if it is a keyboard, or if it reports one of
                // the keys we were actually asked to watch. The second case is
                // what makes a mouse side button usable (#546): it carries no
                // letter keys, so the keyboard test alone rejects it and the
                // configured hotkey never fires.
                let keys = device.supported_keys();
                let is_keyboard = keys
                    .map(|k| {
                        k.contains(Key::KEY_A)
                            && k.contains(Key::KEY_Z)
                            && k.contains(Key::KEY_ENTER)
                    })
                    .unwrap_or(false);
                let has_watched_key = keys
                    .map(|k| self.watched_keys.iter().any(|w| k.contains(*w)))
                    .unwrap_or(false);

                if is_keyboard || has_watched_key {
                    // Set device to non-blocking mode
                    let fd = device.as_raw_fd();
                    unsafe {
                        let flags = libc::fcntl(fd, libc::F_GETFL);
                        if flags != -1 {
                            libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK);
                        }
                    }

                    tracing::info!(
                        "Opened input device: {:?} ({:?}){}",
                        path,
                        device.name().unwrap_or("unknown"),
                        if is_keyboard {
                            ""
                        } else {
                            " [watched key only]"
                        }
                    );
                    self.devices.insert(path.clone(), device);
                }
            }
            Err(e) => {
                if e.kind() == std::io::ErrorKind::PermissionDenied {
                    if self.denied_device.is_none() {
                        self.denied_device = Some(path.clone());
                    }
                } else {
                    tracing::trace!("Skipping {:?}: {}", path, e);
                }
            }
        }
    }

    /// Check inotify for device changes (non-blocking)
    /// Returns true if devices changed
    fn check_for_device_changes(&mut self) -> bool {
        // Set inotify to non-blocking for this check
        let fd = self.inotify.as_raw_fd();
        unsafe {
            let flags = libc::fcntl(fd, libc::F_GETFL);
            if flags != -1 {
                libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK);
            }
        }

        let events = match self.inotify.read_events(&mut self.inotify_buffer) {
            Ok(events) => events,
            Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                return false;
            }
            Err(e) => {
                tracing::warn!("inotify read error: {}", e);
                return false;
            }
        };

        let mut changed = false;
        for event in events {
            if let Some(name) = event.name {
                let name_str = name.to_string_lossy();
                if name_str.starts_with("event") {
                    let path = PathBuf::from("/dev/input").join(&*name_str);

                    if event.mask.contains(inotify::EventMask::CREATE) {
                        tracing::debug!("Device created: {:?}", path);
                        changed = true;
                    } else if event.mask.contains(inotify::EventMask::DELETE) {
                        tracing::debug!("Device removed: {:?}", path);
                        self.devices.remove(&path);
                        changed = true;
                    } else if event.mask.contains(inotify::EventMask::ATTRIB)
                        && !self.devices.contains_key(&path)
                    {
                        tracing::debug!("Device attributes changed (retrying open): {:?}", path);
                        changed = true;
                    }
                }
            }
        }

        changed
    }

    /// Handle device changes - wait for settle, then close and reopen ALL
    /// keyboards (not just new ones).
    ///
    /// Re-enumeration alone (skip-already-open) leaves the SAME file
    /// descriptors in place. When an input device appears or disappears in
    /// rapid succession (uinput create/destroy, USB replug), the kernel-side
    /// state of an existing fd can become stale: the fd is technically open
    /// and poll() reports it readable, but fetch_events() silently stops
    /// delivering key events.
    fn handle_device_changes(&mut self) {
        // Wait for devices to settle (USB enumeration can be slow)
        std::thread::sleep(Duration::from_millis(150));

        let count = self.devices.len();
        self.devices.clear();
        tracing::debug!(
            "Device change: closed {} keyboard(s), re-opening all",
            count
        );

        if let Err(e) = self.enumerate_devices() {
            tracing::warn!("Device enumeration failed: {}", e);
        }

        tracing::info!("Devices updated: {} keyboard(s) active", self.devices.len());
    }

    /// Validate that all devices are still accessible
    /// Returns true if any device was removed
    fn validate_devices(&mut self) -> bool {
        let mut stale_paths = Vec::new();

        for (path, device) in &self.devices {
            let fd = device.as_raw_fd();
            let link_path = format!("/proc/self/fd/{}", fd);

            // Check if the symlink still points to a valid device
            let is_valid = std::fs::read_link(&link_path)
                .map(|target| target.exists())
                .unwrap_or(false);

            if !is_valid {
                tracing::debug!("Device no longer valid: {:?}", path);
                stale_paths.push(path.clone());
            }
        }

        for path in &stale_paths {
            self.devices.remove(path);
        }

        !stale_paths.is_empty()
    }

    /// Poll all devices for events, handling errors gracefully
    fn poll_events(&mut self) -> Vec<(Key, i32)> {
        let mut events = Vec::new();
        let mut error_paths = Vec::new();

        for (path, device) in &mut self.devices {
            // Detect a hung-up / disconnected fd before reading. When a uinput
            // device (e.g. dotool's virtual keyboard) is destroyed, its fd can be
            // left in a state where fetch_events() never returns ENODEV and instead
            // spins at 100% CPU. poll() reliably reports POLLHUP/POLLERR/POLLNVAL for
            // such a dead fd, so we drop it before ever calling fetch_events().
            if fd_is_hung_up(device.as_raw_fd()) {
                tracing::debug!("Device hung up (POLLHUP/POLLERR): {:?}", path);
                error_paths.push(path.clone());
                continue;
            }

            match device.fetch_events() {
                Ok(device_events) => {
                    for event in device_events {
                        if event.event_type() == EventType::KEY {
                            events.push((Key::new(event.code()), event.value()));
                        }
                    }
                }
                Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    // No events available, this is normal for non-blocking
                }
                Err(e) => {
                    // Any other error (ENODEV, EIO, ...) means the device is gone or
                    // unusable - drop it rather than retrying forever.
                    tracing::debug!("Device read error on {:?}: {} - removing", path, e);
                    error_paths.push(path.clone());
                }
            }
        }

        // Remove devices that returned errors
        for path in error_paths {
            self.devices.remove(&path);
        }

        events
    }

    /// Block until a device or the inotify watch has something to read, `stop`
    /// is raised, or `timeout` passes. A hung-up fd also wakes it, so
    /// `poll_events` can drop it.
    fn wait_for_input(&self, stop: &StopSignal, timeout: Duration) {
        let mut fds: Vec<libc::pollfd> = std::iter::once(self.inotify.as_raw_fd())
            .chain(std::iter::once(stop.as_raw_fd()))
            .chain(self.devices.values().map(|d| d.as_raw_fd()))
            .map(|fd| libc::pollfd {
                fd,
                events: libc::POLLIN,
                revents: 0,
            })
            .collect();
        // Rounded up: a wait cut to 0 ms would spin until the deadline.
        let timeout_ms = timeout.as_nanos().div_ceil(1_000_000).min(i32::MAX as u128) as i32;
        // SAFETY: fds is a valid pollfd slice for the duration of the call,
        // and every descriptor in it is owned by self.
        let rc = unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, timeout_ms) };
        // EINTR just ends the wait early; the loop rechecks everything anyway.
        // Any other error returns at once on every call, so sleep instead of
        // letting the loop spin at full speed.
        if rc < 0 && std::io::Error::last_os_error().kind() != std::io::ErrorKind::Interrupted {
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// Check if we have any devices
    fn has_devices(&self) -> bool {
        !self.devices.is_empty()
    }
}

/// Reset hotkey tracking after an input-device change, returning the event the
/// caller must send first.
///
/// Returns `Some(Released)` when a hotkey was held as the device list changed.
/// Dropping that release strands the daemon mid-recording: the real key-up
/// that follows is discarded by the `0 if active_key == Some(key)` guard, so
/// nothing stops the recording and it runs to `max_duration_secs`.
///
/// Not a rare race. The recommended ydotool output driver creates a virtual
/// keyboard on every paste, raising exactly this device-change event, so one
/// dictation can arm the bug for the next (#556).
fn reset_for_device_change(
    active_key: &mut Option<Key>,
    active_modifiers: &mut HashSet<Key>,
    model_modifier_held: &mut bool,
    held_profile_modifiers: &mut HashSet<Key>,
    last_pressed_profile: &mut Option<String>,
) -> Option<HotkeyEvent> {
    let was_pressed = active_key.take().is_some();

    active_modifiers.clear();
    *model_modifier_held = false;
    held_profile_modifiers.clear();
    *last_pressed_profile = None;

    was_pressed.then_some(HotkeyEvent::Released)
}

/// What an event on a configured target key means for the recording.
#[derive(Debug, PartialEq, Eq)]
enum TargetKeyAction {
    Press,
    Release,
    Ignore,
}

/// Classify an event on a configured target key.
///
/// Tracks which specific key started the recording (`active_key`) so that when
/// multiple hotkeys are configured, pressing or releasing another listed hotkey
/// while already recording is ignored and only releasing `active_key` stops
/// the recording.
///
/// Modifiers gate only the press. The release must end the recording no
/// matter which modifiers are still held: with `key = "RIGHTALT"` and
/// `modifiers = ["RIGHTCTRL"]`, letting go of Ctrl before Alt would otherwise
/// drop the Alt release and leave the recording running to
/// `max_duration_secs`.
///
/// When a wireless keyboard (such as Logitech Bolt/Unifying receivers) wakes
/// from RF sleep after an idle period, the initial key-down event (`value = 1`)
/// can be lost during the RF link handshake while the user holds the push-to-talk key.
/// Treating `value = 2` (repeat) as a press when `active_key.is_none()` ensures
/// recording starts immediately without requiring a second press.
fn target_key_action(
    key: Key,
    value: i32,
    active_key: Option<Key>,
    modifiers_satisfied: bool,
) -> TargetKeyAction {
    match value {
        1 | 2 if active_key.is_none() && modifiers_satisfied => TargetKeyAction::Press,
        0 if active_key == Some(key) => TargetKeyAction::Release,
        _ => TargetKeyAction::Ignore,
    }
}

/// What the double-tap latch does with a hotkey press or release.
#[derive(Debug, PartialEq, Eq)]
enum TapAction {
    /// Handle the event as usual.
    Pass,
    /// Drop the event; the recording keeps running.
    Swallow,
    /// Drop the event and stop the latched recording.
    Stop,
}

/// Double-tap latch for push-to-talk (`hotkey.double_tap_latch`).
///
/// A short tap doesn't stop the recording straight away: it leaves it running
/// for `window`. A second press within the window latches the recording on
/// until the next press. No second press means it was a single tap, and the
/// recording is cancelled.
///
/// A latched recording can also end without the hotkey: the cancel key,
/// `voxtype record cancel` or `stop`, `max_duration_secs`. So the press after
/// a latch stops the recording only if the daemon is still recording, and
/// otherwise starts a new one like any press.
#[derive(Debug)]
struct TapLatch {
    /// Longest press that still counts as a tap.
    tap_max: Duration,
    /// How long after a tap a second press latches.
    window: Duration,
    pressed_at: Option<Instant>,
    tap_deadline: Option<Instant>,
    latched: bool,
    swallow_release: bool,
}

impl TapLatch {
    fn new(tap_max: Duration, window: Duration) -> Self {
        Self {
            tap_max,
            window,
            pressed_at: None,
            tap_deadline: None,
            latched: false,
            swallow_release: false,
        }
    }

    fn press(&mut self, now: Instant, recording: bool) -> TapAction {
        if self.tap_deadline.take().is_some() {
            self.latched = true;
            self.swallow_release = true;
            return TapAction::Swallow;
        }
        if std::mem::take(&mut self.latched) && recording {
            self.swallow_release = true;
            return TapAction::Stop;
        }
        self.pressed_at = Some(now);
        TapAction::Pass
    }

    /// Something other than the hotkey cancelled the recording. Forgets the
    /// press in progress too, since its release may never get here.
    fn cancel(&mut self) {
        *self = Self::new(self.tap_max, self.window);
    }

    fn release(&mut self, now: Instant) -> TapAction {
        if std::mem::take(&mut self.swallow_release) {
            return TapAction::Swallow;
        }
        if self
            .pressed_at
            .take()
            .is_some_and(|t| now.duration_since(t) < self.tap_max)
        {
            self.tap_deadline = Some(now + self.window);
            return TapAction::Swallow;
        }
        TapAction::Pass
    }

    /// How long until a tap's window closes, while one is open.
    fn time_left(&self, now: Instant) -> Option<Duration> {
        self.tap_deadline.map(|d| d.saturating_duration_since(now))
    }

    /// True once, when a tap's window passes without a second press.
    fn single_tap_expired(&mut self, now: Instant) -> bool {
        if self.tap_deadline.is_some_and(|d| now >= d) {
            self.tap_deadline = None;
            return true;
        }
        false
    }
}

/// How soon after the hotkey another key must go down to count as a
/// shortcut. A chord like Right Ctrl+C lands well within it; a key pressed
/// later, mid-dictation, leaves the recording alone.
const SHORTCUT_WINDOW: Duration = Duration::from_millis(500);

/// Whether pressing `key` while the hotkey is held turns the hotkey into
/// part of a shortcut. Modifiers, mouse and other buttons (BTN_*), and the
/// keys voxtype itself reads with the hotkey don't.
fn is_shortcut_key(
    key: Key,
    target_keys: &[Key],
    model_modifier: Option<Key>,
    profile_modifiers: &HashMap<Key, String>,
    language_modifiers: &HashMap<Key, String>,
) -> bool {
    !(target_keys.contains(&key)
        || (0x100..0x160).contains(&key.code())
        || model_modifier == Some(key)
        || profile_modifiers.contains_key(&key)
        || language_modifiers.contains_key(&key)
        || matches!(
            key,
            Key::KEY_LEFTCTRL
                | Key::KEY_RIGHTCTRL
                | Key::KEY_LEFTSHIFT
                | Key::KEY_RIGHTSHIFT
                | Key::KEY_LEFTALT
                | Key::KEY_RIGHTALT
                | Key::KEY_LEFTMETA
                | Key::KEY_RIGHTMETA
        ))
}

/// Decide what a hotkey release means given how long it was held.
///
/// Held for at least `min_hold` (or `min_hold` disabled): a normal release,
/// transcribe. Shorter: the press was not dictation intent, so the daemon
/// should discard the recording (if any) without aborting an in-flight
/// transcription of a previous dictation (hence TooShort, not Cancel).
/// Exactly `min_hold` counts as long enough: the doc promises cancellation
/// only for releases *before* the duration.
fn release_event_for(held_for: Duration, min_hold: Duration) -> HotkeyEvent {
    if held_for < min_hold {
        HotkeyEvent::TooShort
    } else {
        HotkeyEvent::Released
    }
}

/// Event emitted when a single short tap's double-tap window expires without
/// a second tap. When `min_hold` is enabled, emit `TooShort` so it never
/// aborts an in-flight transcription of a previous dictation.
fn single_tap_expired_event(min_hold: Duration) -> HotkeyEvent {
    if min_hold.is_zero() {
        HotkeyEvent::Cancel
    } else {
        HotkeyEvent::TooShort
    }
}

/// Process a target-key release through `TapLatch` first, then `min_hold`.
/// Returns `None` if `TapLatch` swallowed the release (first tap waiting for
/// a possible second tap, or releasing the second/stop tap of a latch).
fn handle_target_release(
    tap_latch: Option<&mut TapLatch>,
    now: Instant,
    held_for: Duration,
    min_hold: Duration,
) -> Option<HotkeyEvent> {
    if tap_latch.map(|l| l.release(now)) == Some(TapAction::Swallow) {
        return None;
    }
    Some(release_event_for(held_for, min_hold))
}

/// Result of handling one evdev key event in [`EvdevHotkeyState`].
#[derive(Debug, PartialEq, Eq)]
struct KeyEventOutcome {
    event: Option<HotkeyEvent>,
    /// `Some(lang)` means the loop should update `LANGUAGE_OVERRIDE` to `lang`.
    language_update: Option<Option<String>>,
}

impl KeyEventOutcome {
    fn none() -> Self {
        Self {
            event: None,
            language_update: None,
        }
    }
}

/// Pure key-event state machine for the evdev listener.
///
/// Kept separate from `DeviceManager` and global state so multi-key PTT,
/// toggle, modifier, cancel, double-tap latch, and shortcut-cancel flows can
/// be exercised directly in unit tests without `/dev/input`.
struct EvdevHotkeyState {
    target_keys: Vec<Key>,
    modifier_keys: HashSet<Key>,
    cancel_key: Option<Key>,
    paste_last: Option<KeyCombo>,
    model_modifier: Option<Key>,
    secondary_model: Option<String>,
    profile_modifiers: HashMap<Key, String>,
    language_modifiers: HashMap<Key, String>,
    min_hold: Duration,
    tap_latch: Option<TapLatch>,
    cancel_on_other_key: bool,
    paste_last_held: HashSet<Key>,
    active_modifiers: HashSet<Key>,
    model_modifier_held: bool,
    held_profile_modifiers: HashSet<Key>,
    last_pressed_profile: Option<String>,
    active_key: Option<Key>,
    pressed_at: Instant,
    held_language: Option<String>,
}

impl EvdevHotkeyState {
    #[allow(clippy::too_many_arguments)]
    fn new(
        target_keys: Vec<Key>,
        modifier_keys: HashSet<Key>,
        cancel_key: Option<Key>,
        paste_last: Option<KeyCombo>,
        model_modifier: Option<Key>,
        secondary_model: Option<String>,
        profile_modifiers: HashMap<Key, String>,
        language_modifiers: HashMap<Key, String>,
        min_hold: Duration,
        tap_latch: Option<TapLatch>,
        cancel_on_other_key: bool,
    ) -> Self {
        Self {
            target_keys,
            modifier_keys,
            cancel_key,
            paste_last,
            model_modifier,
            secondary_model,
            profile_modifiers,
            language_modifiers,
            min_hold,
            tap_latch,
            cancel_on_other_key,
            paste_last_held: HashSet::new(),
            active_modifiers: HashSet::new(),
            model_modifier_held: false,
            held_profile_modifiers: HashSet::new(),
            last_pressed_profile: None,
            active_key: None,
            pressed_at: Instant::now(),
            held_language: None,
        }
    }

    fn reset_for_device_change(&mut self) -> Option<HotkeyEvent> {
        self.held_language = None;
        self.paste_last_held.clear();
        reset_for_device_change(
            &mut self.active_key,
            &mut self.active_modifiers,
            &mut self.model_modifier_held,
            &mut self.held_profile_modifiers,
            &mut self.last_pressed_profile,
        )
    }

    fn clear_for_stale_devices(&mut self) {
        self.active_modifiers.clear();
        self.model_modifier_held = false;
        self.held_profile_modifiers.clear();
        self.last_pressed_profile = None;
        self.held_language = None;
        self.paste_last_held.clear();
        self.active_key = None;
    }

    fn poll_single_tap_expiry(&mut self, now: Instant) -> Option<HotkeyEvent> {
        let latch = self.tap_latch.as_mut()?;
        if latch.single_tap_expired(now) {
            Some(single_tap_expired_event(self.min_hold))
        } else {
            None
        }
    }

    fn tap_latch_time_left(&self, now: Instant) -> Option<Duration> {
        self.tap_latch.as_ref().and_then(|l| l.time_left(now))
    }

    fn handle_key(
        &mut self,
        key: Key,
        value: i32,
        now: Instant,
        daemon_recording: bool,
    ) -> KeyEventOutcome {
        let mut outcome = KeyEventOutcome::none();

        // Track modifier state
        if self.modifier_keys.contains(&key) {
            match value {
                1 | 2 => {
                    self.active_modifiers.insert(key);
                }
                0 => {
                    self.active_modifiers.remove(&key);
                }
                _ => {}
            }
        }

        // Track model modifier state
        if let Some(mm) = self.model_modifier {
            if key == mm {
                match value {
                    1 | 2 => self.model_modifier_held = true,
                    0 => self.model_modifier_held = false,
                    _ => {}
                }
            }
        }

        // Track profile modifier state
        if let Some(profile_name) = self.profile_modifiers.get(&key) {
            match value {
                1 | 2 => {
                    self.held_profile_modifiers.insert(key);
                    self.last_pressed_profile = Some(profile_name.clone());
                }
                0 => {
                    self.held_profile_modifiers.remove(&key);
                    if self.held_profile_modifiers.is_empty() {
                        self.last_pressed_profile = None;
                    }
                }
                _ => {}
            }
        }

        if let Some(lang) = self.language_modifiers.get(&key) {
            match value {
                1 => {
                    self.held_language = Some(lang.clone());
                    if self.active_key.is_some() || daemon_recording {
                        tracing::debug!("Language {} picked during recording", lang);
                        outcome.language_update = Some(Some(lang.clone()));
                    }
                }
                0 => self.held_language = None,
                _ => {}
            }
        }

        if let Some(combo) = &self.paste_last {
            if combo.modifiers.iter().flatten().any(|m| *m == key) {
                match value {
                    1 => {
                        self.paste_last_held.insert(key);
                    }
                    0 => {
                        self.paste_last_held.remove(&key);
                    }
                    _ => {}
                }
            }
            if key == combo.key && value == 1 && combo.satisfied_by(&self.paste_last_held) {
                tracing::debug!("Paste-last key pressed");
                outcome.event = Some(HotkeyEvent::PasteLast);
                return outcome;
            }
        }

        // Check cancel key before shortcut-cancel so pressing the configured
        // cancel key keeps `active_key` held until released (preventing key
        // repeat from immediately restarting recording).
        if let Some(cancel) = self.cancel_key {
            if key == cancel && value == 1 {
                // Cancel key pressed (ignore repeats and releases)
                tracing::debug!("Cancel key pressed");
                if let Some(latch) = self.tap_latch.as_mut() {
                    latch.cancel();
                }
                outcome.event = Some(HotkeyEvent::Cancel);
                return outcome;
            }
        }

        if self.cancel_on_other_key
            && self.active_key.is_some()
            && value == 1
            && now.saturating_duration_since(self.pressed_at) < SHORTCUT_WINDOW
            && is_shortcut_key(
                key,
                &self.target_keys,
                self.model_modifier,
                &self.profile_modifiers,
                &self.language_modifiers,
            )
        {
            tracing::debug!(
                "{:?} pressed with the hotkey; cancelling the recording",
                key
            );
            self.active_key = None;
            if let Some(latch) = self.tap_latch.as_mut() {
                latch.cancel();
            }
            outcome.event = Some(HotkeyEvent::Cancel);
            return outcome;
        }

        // Check configured target keys
        if self.target_keys.contains(&key) {
            let modifiers_satisfied = self
                .modifier_keys
                .iter()
                .all(|m| self.active_modifiers.contains(m));

            match target_key_action(key, value, self.active_key, modifiers_satisfied) {
                TargetKeyAction::Press => {
                    self.active_key = Some(key);
                    self.pressed_at = now;

                    match self
                        .tap_latch
                        .as_mut()
                        .map(|l| l.press(now, daemon_recording))
                    {
                        Some(TapAction::Swallow) => {
                            tracing::debug!("Double tap, recording latched");
                            return outcome;
                        }
                        Some(TapAction::Stop) => {
                            tracing::debug!("Hotkey pressed while latched, stopping");
                            outcome.event = Some(HotkeyEvent::Released);
                            return outcome;
                        }
                        Some(TapAction::Pass) | None => {}
                    }

                    outcome.language_update = Some(self.held_language.clone());

                    // Determine model override based on model_modifier state
                    let model_override = if self.model_modifier_held {
                        self.secondary_model.clone()
                    } else {
                        None
                    };

                    // Determine profile override from held profile modifier keys
                    // If multiple are held, the most recently pressed wins
                    let profile_override = self.last_pressed_profile.clone();

                    if model_override.is_some() || profile_override.is_some() {
                        tracing::debug!(
                            "Hotkey {:?} pressed with model_override: {:?}, profile_override: {:?}",
                            key,
                            model_override,
                            profile_override
                        );
                    } else {
                        tracing::debug!("Hotkey {:?} pressed", key);
                    }

                    outcome.event = Some(HotkeyEvent::Pressed {
                        model_override,
                        profile_override,
                    });
                }
                TargetKeyAction::Release => {
                    self.active_key = None;
                    let held_for = now.saturating_duration_since(self.pressed_at);
                    let Some(event) = handle_target_release(
                        self.tap_latch.as_mut(),
                        now,
                        held_for,
                        self.min_hold,
                    ) else {
                        return outcome;
                    };
                    tracing::debug!(
                        "Hotkey {:?} released after {:?}: {:?}",
                        key,
                        held_for,
                        event
                    );
                    outcome.event = Some(event);
                }
                TargetKeyAction::Ignore => {}
            }
        }

        outcome
    }
}

/// Main listener loop running in a blocking task
fn evdev_listener_loop(
    mut manager: DeviceManager,
    mut state: EvdevHotkeyState,
    recording: Arc<AtomicBool>,
    tx: mpsc::Sender<HotkeyEvent>,
    stop: Arc<StopSignal>,
) -> Result<(), HotkeyError> {
    let set_language = |lang: Option<String>| {
        if let Ok(mut guard) = crate::transcribe::whisper::LANGUAGE_OVERRIDE.lock() {
            *guard = lang;
        }
    };

    let keys_desc = if state.target_keys.len() == 1 {
        format!("{:?}", state.target_keys[0])
    } else {
        format!("{:?}", state.target_keys)
    };

    if let Some(cancel) = state.cancel_key {
        tracing::info!(
            "Listening for {} (with modifiers: {:?}) and cancel key {:?} on {} device(s)",
            keys_desc,
            state.modifier_keys,
            cancel,
            manager.devices.len()
        );
    } else {
        tracing::info!(
            "Listening for {} (with modifiers: {:?}) on {} device(s)",
            keys_desc,
            state.modifier_keys,
            manager.devices.len()
        );
    }

    if let Some(mm) = state.model_modifier {
        if let Some(ref model) = state.secondary_model {
            tracing::info!(
                "Model modifier {:?} configured for secondary model '{}'",
                mm,
                model
            );
        }
    }

    loop {
        // Check for stop signal (non-blocking)
        if stop.is_raised() {
            tracing::debug!("Hotkey listener stopping");
            return Ok(());
        }

        // Check inotify for device changes
        if manager.check_for_device_changes() {
            if let Some(event) = state.reset_for_device_change() {
                tracing::warn!(
                    "Input devices changed while the hotkey was held; releasing \
                     so the recording does not run to the duration cap"
                );
                if tx.blocking_send(event).is_err() {
                    return Ok(()); // Channel closed
                }
            }
            manager.handle_device_changes();
        }

        // Periodic validation (every 30 seconds)
        if manager.last_validation.elapsed() > VALIDATION_INTERVAL {
            if manager.validate_devices() {
                // Devices were removed, clear state
                state.clear_for_stale_devices();
                tracing::debug!("Stale devices removed during validation");
            }
            manager.last_validation = Instant::now();
        }

        // If no devices, try to find some
        if !manager.has_devices() {
            tracing::warn!("No keyboard devices available, waiting...");
            std::thread::sleep(Duration::from_secs(1));
            if let Err(e) = manager.enumerate_devices() {
                tracing::debug!("Enumeration failed: {}", e);
            }
            continue;
        }

        if let Some(event) = state.poll_single_tap_expiry(Instant::now()) {
            tracing::debug!("Single tap expired, discarding the recording ({:?})", event);
            if tx.blocking_send(event).is_err() {
                return Ok(()); // Channel closed
            }
        }

        // Poll all devices for events
        for (key, value) in manager.poll_events() {
            let outcome = state.handle_key(
                key,
                value,
                Instant::now(),
                recording.load(Ordering::Relaxed),
            );
            if let Some(lang) = outcome.language_update {
                set_language(lang);
            }
            if let Some(event) = outcome.event {
                if tx.blocking_send(event).is_err() {
                    return Ok(()); // Channel closed
                }
            }
        }

        // Sleep until a key event, a device change or a stop; at the latest,
        // until the next periodic validation is due (or a single tap's
        // double-tap window closes).
        let mut timeout = VALIDATION_INTERVAL.saturating_sub(manager.last_validation.elapsed());
        if let Some(left) = state.tap_latch_time_left(Instant::now()) {
            // Rounded up: poll() takes whole milliseconds.
            timeout = timeout.min(left + Duration::from_micros(999));
        }
        manager.wait_for_input(&stop, timeout);
    }
}

/// Parse a key name string to evdev Key
/// A key with the modifiers that must be held for it, such as Ctrl+Alt+V.
/// Each modifier is a set of keys, any one of which counts: "CTRL" is either
/// control key, "LEFTCTRL" only the left one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct KeyCombo {
    pub key: Key,
    pub modifiers: Vec<Vec<Key>>,
}

impl KeyCombo {
    fn satisfied_by(&self, held: &HashSet<Key>) -> bool {
        self.modifiers
            .iter()
            .all(|any_of| any_of.iter().any(|k| held.contains(k)))
    }
}

/// Parse "CTRL+ALT+V", "LEFTSHIFT+F9" or a bare "F9". The last part is the
/// key; everything before it is a modifier.
pub(crate) fn parse_key_combo(text: &str) -> Result<KeyCombo, HotkeyError> {
    let parts: Vec<&str> = text.split('+').map(str::trim).collect();
    if parts.iter().any(|p| p.is_empty()) {
        return Err(HotkeyError::UnknownKey(text.to_string()));
    }
    let (key, modifiers) = parts.split_last().expect("split always yields a part");
    let modifiers = modifiers
        .iter()
        .map(|name| match name.to_ascii_uppercase().as_str() {
            "CTRL" | "CONTROL" => Ok(vec![Key::KEY_LEFTCTRL, Key::KEY_RIGHTCTRL]),
            "ALT" => Ok(vec![Key::KEY_LEFTALT, Key::KEY_RIGHTALT]),
            "SHIFT" => Ok(vec![Key::KEY_LEFTSHIFT, Key::KEY_RIGHTSHIFT]),
            "SUPER" | "META" | "WIN" => Ok(vec![Key::KEY_LEFTMETA, Key::KEY_RIGHTMETA]),
            _ => parse_key_name(name).map(|k| vec![k]),
        })
        .collect::<Result<Vec<_>, _>>()?;
    let key = match letter_or_digit(key) {
        // A letter or digit on its own would fire while typing.
        Some(_) if modifiers.is_empty() => {
            return Err(HotkeyError::UnknownKey(format!(
                "{text}. A letter or digit needs a modifier, such as CTRL+ALT+{}",
                key.to_ascii_uppercase()
            )))
        }
        Some(key) => key,
        None => parse_key_name(key)?,
    };
    Ok(KeyCombo { key, modifiers })
}

/// Letters and digits are usable inside a combination. They are not in
/// `parse_key_name`, which names keys that work as a hotkey on their own.
fn letter_or_digit(name: &str) -> Option<Key> {
    const LETTERS: [Key; 26] = [
        Key::KEY_A,
        Key::KEY_B,
        Key::KEY_C,
        Key::KEY_D,
        Key::KEY_E,
        Key::KEY_F,
        Key::KEY_G,
        Key::KEY_H,
        Key::KEY_I,
        Key::KEY_J,
        Key::KEY_K,
        Key::KEY_L,
        Key::KEY_M,
        Key::KEY_N,
        Key::KEY_O,
        Key::KEY_P,
        Key::KEY_Q,
        Key::KEY_R,
        Key::KEY_S,
        Key::KEY_T,
        Key::KEY_U,
        Key::KEY_V,
        Key::KEY_W,
        Key::KEY_X,
        Key::KEY_Y,
        Key::KEY_Z,
    ];
    const DIGITS: [Key; 10] = [
        Key::KEY_0,
        Key::KEY_1,
        Key::KEY_2,
        Key::KEY_3,
        Key::KEY_4,
        Key::KEY_5,
        Key::KEY_6,
        Key::KEY_7,
        Key::KEY_8,
        Key::KEY_9,
    ];
    let mut chars = name.chars();
    let (c, None) = (chars.next()?.to_ascii_uppercase(), chars.next()) else {
        return None;
    };
    match c {
        'A'..='Z' => Some(LETTERS[(c as u8 - b'A') as usize]),
        '0'..='9' => Some(DIGITS[(c as u8 - b'0') as usize]),
        _ => None,
    }
}

pub(crate) fn parse_key_name(name: &str) -> Result<Key, HotkeyError> {
    let trimmed = name.trim();

    // Try parsing as a prefixed numeric keycode (e.g. "wev_234", "evtest_226")
    if let Some(key) = parse_prefixed_keycode(trimmed)? {
        return Ok(key);
    }

    // Bare numeric values are ambiguous — require a prefix
    if trimmed.parse::<u16>().is_ok() || trimmed.starts_with("0x") || trimmed.starts_with("0X") {
        return Err(HotkeyError::UnknownKey(format!(
            "{}. Bare numeric keycodes are ambiguous (wev/xev and evtest use different numbering).\n  \
             Use a prefix: WEV_234, X11_234, XEV_234 (XKB keycode, offset by 8) or EVTEST_226 (kernel keycode)",
            name
        )));
    }

    // Normalize: uppercase and replace - or space with _
    let normalized: String = trimmed
        .chars()
        .map(|c| match c {
            '-' | ' ' => '_',
            c => c.to_ascii_uppercase(),
        })
        .collect();

    // Mouse and other non-keyboard buttons live in the same evdev keycode
    // space under a BTN_ prefix, so they are usable as hotkeys once we stop
    // assuming every name is a KEY_ (#546). Recognize the prefix with or
    // without it, the way the KEY_ names already are.
    if let Some(key) = parse_button_name(&normalized) {
        return Ok(key);
    }

    // Add KEY_ prefix if not present
    let key_name = if normalized.starts_with("KEY_") {
        normalized
    } else {
        format!("KEY_{}", normalized)
    };

    // Map common key names to evdev Key variants
    let key = match key_name.as_str() {
        // Lock keys (good hotkey candidates)
        "KEY_SCROLLLOCK" => Key::KEY_SCROLLLOCK,
        "KEY_PAUSE" => Key::KEY_PAUSE,
        "KEY_CAPSLOCK" => Key::KEY_CAPSLOCK,
        "KEY_NUMLOCK" => Key::KEY_NUMLOCK,
        "KEY_INSERT" => Key::KEY_INSERT,
        // PC keyboards send PrintScreen as KEY_SYSRQ
        "KEY_PRINTSCREEN" | "KEY_SYSRQ" => Key::KEY_SYSRQ,

        // Modifier keys
        "KEY_LEFTALT" | "KEY_LALT" => Key::KEY_LEFTALT,
        "KEY_RIGHTALT" | "KEY_RALT" => Key::KEY_RIGHTALT,
        "KEY_LEFTCTRL" | "KEY_LCTRL" => Key::KEY_LEFTCTRL,
        "KEY_RIGHTCTRL" | "KEY_RCTRL" => Key::KEY_RIGHTCTRL,
        "KEY_LEFTSHIFT" | "KEY_LSHIFT" => Key::KEY_LEFTSHIFT,
        "KEY_RIGHTSHIFT" | "KEY_RSHIFT" => Key::KEY_RIGHTSHIFT,
        "KEY_LEFTMETA" | "KEY_LMETA" | "KEY_SUPER" => Key::KEY_LEFTMETA,
        "KEY_RIGHTMETA" | "KEY_RMETA" => Key::KEY_RIGHTMETA,

        // Function keys (F13-F24 are often unused and make good hotkeys)
        "KEY_F1" => Key::KEY_F1,
        "KEY_F2" => Key::KEY_F2,
        "KEY_F3" => Key::KEY_F3,
        "KEY_F4" => Key::KEY_F4,
        "KEY_F5" => Key::KEY_F5,
        "KEY_F6" => Key::KEY_F6,
        "KEY_F7" => Key::KEY_F7,
        "KEY_F8" => Key::KEY_F8,
        "KEY_F9" => Key::KEY_F9,
        "KEY_F10" => Key::KEY_F10,
        "KEY_F11" => Key::KEY_F11,
        "KEY_F12" => Key::KEY_F12,
        "KEY_F13" => Key::KEY_F13,
        "KEY_F14" => Key::KEY_F14,
        "KEY_F15" => Key::KEY_F15,
        "KEY_F16" => Key::KEY_F16,
        "KEY_F17" => Key::KEY_F17,
        "KEY_F18" => Key::KEY_F18,
        "KEY_F19" => Key::KEY_F19,
        "KEY_F20" => Key::KEY_F20,
        "KEY_F21" => Key::KEY_F21,
        "KEY_F22" => Key::KEY_F22,
        "KEY_F23" => Key::KEY_F23,
        "KEY_F24" => Key::KEY_F24,

        // Navigation keys
        "KEY_HOME" => Key::KEY_HOME,
        "KEY_END" => Key::KEY_END,
        "KEY_PAGEUP" => Key::KEY_PAGEUP,
        "KEY_PAGEDOWN" => Key::KEY_PAGEDOWN,
        "KEY_DELETE" => Key::KEY_DELETE,

        // Common keys that might be used
        "KEY_SPACE" => Key::KEY_SPACE,
        "KEY_ENTER" => Key::KEY_ENTER,
        "KEY_TAB" => Key::KEY_TAB,
        "KEY_BACKSPACE" => Key::KEY_BACKSPACE,
        "KEY_ESC" | "KEY_ESCAPE" => Key::KEY_ESC,
        "KEY_GRAVE" | "KEY_BACKTICK" => Key::KEY_GRAVE,

        // Alphanumeric keys (from evdev scancodes: letters follow keyboard
        // layout order, digits are KEY_1..KEY_9 then KEY_0)
        "KEY_1" => Key::KEY_1,
        "KEY_2" => Key::KEY_2,
        "KEY_3" => Key::KEY_3,
        "KEY_4" => Key::KEY_4,
        "KEY_5" => Key::KEY_5,
        "KEY_6" => Key::KEY_6,
        "KEY_7" => Key::KEY_7,
        "KEY_8" => Key::KEY_8,
        "KEY_9" => Key::KEY_9,
        "KEY_0" => Key::KEY_0,
        "KEY_Q" => Key::KEY_Q,
        "KEY_W" => Key::KEY_W,
        "KEY_E" => Key::KEY_E,
        "KEY_R" => Key::KEY_R,
        "KEY_T" => Key::KEY_T,
        "KEY_Y" => Key::KEY_Y,
        "KEY_U" => Key::KEY_U,
        "KEY_I" => Key::KEY_I,
        "KEY_O" => Key::KEY_O,
        "KEY_P" => Key::KEY_P,
        "KEY_A" => Key::KEY_A,
        "KEY_S" => Key::KEY_S,
        "KEY_D" => Key::KEY_D,
        "KEY_F" => Key::KEY_F,
        "KEY_G" => Key::KEY_G,
        "KEY_H" => Key::KEY_H,
        "KEY_J" => Key::KEY_J,
        "KEY_K" => Key::KEY_K,
        "KEY_L" => Key::KEY_L,
        "KEY_Z" => Key::KEY_Z,
        "KEY_X" => Key::KEY_X,
        "KEY_C" => Key::KEY_C,
        "KEY_V" => Key::KEY_V,
        "KEY_B" => Key::KEY_B,
        "KEY_N" => Key::KEY_N,
        "KEY_M" => Key::KEY_M,

        // Media keys
        "KEY_MUTE" => Key::KEY_MUTE,
        "KEY_VOLUMEDOWN" => Key::KEY_VOLUMEDOWN,
        "KEY_VOLUMEUP" => Key::KEY_VOLUMEUP,
        "KEY_PLAYPAUSE" => Key::KEY_PLAYPAUSE,
        "KEY_NEXTSONG" => Key::KEY_NEXTSONG,
        "KEY_PREVIOUSSONG" => Key::KEY_PREVIOUSSONG,
        "KEY_RECORD" => Key::KEY_RECORD,
        "KEY_REWIND" => Key::KEY_REWIND,
        "KEY_FASTFORWARD" => Key::KEY_FASTFORWARD,
        "KEY_MEDIA" => Key::KEY_MEDIA,

        // If not found, return error with suggestions
        _ => {
            return Err(HotkeyError::UnknownKey(format!(
                "{}. Try: SCROLLLOCK, PAUSE, MEDIA, F13-F24, a mouse button (BTN_SIDE, BTN_EXTRA, BTN_FORWARD, BTN_BACK), or a prefixed keycode (e.g. EVTEST_226, WEV_234). Run 'evtest' to find key names",
                name
            )));
        }
    };

    Ok(key)
}

/// Resolve a `BTN_*` button name, with or without the prefix.
///
/// Mice report their side and thumb buttons as `BTN_SIDE`, `BTN_EXTRA`,
/// `BTN_FORWARD`, `BTN_BACK` and `BTN_TASK`, which is what someone means by
/// "the extra button on my mouse" (#546). They are ordinary keycodes to
/// evdev, so once the name resolves the rest of the listener needs no
/// special handling.
///
/// `BTN_LEFT` and `BTN_RIGHT` are deliberately absent. Binding push-to-talk
/// to primary click makes the desktop unusable, and the request behind this
/// was for the buttons that are otherwise going to waste.
fn parse_button_name(normalized: &str) -> Option<Key> {
    let name = if normalized.starts_with("BTN_") {
        normalized.to_string()
    } else {
        format!("BTN_{}", normalized)
    };

    Some(match name.as_str() {
        "BTN_SIDE" => Key::BTN_SIDE,
        "BTN_EXTRA" => Key::BTN_EXTRA,
        "BTN_FORWARD" => Key::BTN_FORWARD,
        "BTN_BACK" => Key::BTN_BACK,
        "BTN_TASK" => Key::BTN_TASK,
        "BTN_MIDDLE" => Key::BTN_MIDDLE,
        _ => return None,
    })
}

/// XKB keycodes are offset by 8 from Linux kernel keycodes
const XKB_OFFSET: u16 = 8;

/// Try to parse a prefixed numeric keycode string.
///
/// Supported prefixes:
/// - `wev_`, `x11_`, `xev_` — XKB keycode (subtract 8 to get kernel keycode)
/// - `evtest_` — raw kernel keycode (used directly)
///
/// Returns `Ok(None)` if the string doesn't match any prefix pattern.
/// Returns `Ok(Some(key))` on successful parse.
/// Returns `Err` if the prefix is recognized but the number is invalid.
fn parse_prefixed_keycode(s: &str) -> Result<Option<Key>, HotkeyError> {
    let normalized = s.to_ascii_uppercase();

    let (number_str, is_xkb) = if let Some(n) = normalized.strip_prefix("WEV_") {
        (n, true)
    } else if let Some(n) = normalized.strip_prefix("X11_") {
        (n, true)
    } else if let Some(n) = normalized.strip_prefix("XEV_") {
        (n, true)
    } else if let Some(n) = normalized.strip_prefix("EVTEST_") {
        (n, false)
    } else {
        return Ok(None);
    };

    let code: u16 = if let Some(hex) = number_str.strip_prefix("0X") {
        u16::from_str_radix(hex, 16)
    } else {
        number_str.parse()
    }
    .map_err(|_| {
        HotkeyError::UnknownKey(format!(
            "{}. The value after the prefix must be a decimal or 0x-prefixed hex number",
            s
        ))
    })?;

    let kernel_code = if is_xkb {
        code.checked_sub(XKB_OFFSET).ok_or_else(|| {
            HotkeyError::UnknownKey(format!(
                "{}. XKB keycode must be >= {} (the XKB offset)",
                s, XKB_OFFSET
            ))
        })?
    } else {
        code
    };

    tracing::debug!(
        "Parsed numeric keycode '{}' as kernel keycode {}",
        s,
        kernel_code
    );

    Ok(Some(Key::new(kernel_code)))
}

/// Returns true if a device name belongs to a text-injection virtual keyboard
/// (dotool, ydotool, wtype, xdotool). voxtype types its transcription out through
/// one of these; grabbing it back is pointless and, when the tool tears down its
/// short-lived uinput device, leaves a stale fd that spins fetch_events() at 100%
/// CPU. See issue #445.
fn is_injection_keyboard(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    n.contains("dotool")
        || n.contains("wtype")
        || n.contains("xdotool")
        || name == "Voxtype virtual keyboard"
}

/// Return true if `fd` is hung up, errored, or invalid according to poll().
///
/// When a uinput device (e.g. dotool's virtual keyboard) is destroyed, its
/// still-open fd can stop returning ENODEV from fetch_events() and instead spin
/// one thread at 100% CPU. poll() reliably reports POLLHUP/POLLERR/POLLNVAL for
/// such a dead fd, so poll_events() drops it before ever calling fetch_events().
/// See issue #445.
fn fd_is_hung_up(fd: RawFd) -> bool {
    let mut pfd = libc::pollfd {
        fd,
        events: libc::POLLIN,
        revents: 0,
    };
    let pret = unsafe { libc::poll(&mut pfd, 1, 0) };
    pret > 0 && (pfd.revents & (libc::POLLHUP | libc::POLLERR | libc::POLLNVAL)) != 0
}

#[cfg(test)]
mod tests {
    #[test]
    fn key_combos_parse_with_either_side_modifiers() {
        let combo = super::parse_key_combo("ctrl+ALT + V").unwrap();
        assert_eq!(combo.key, Key::KEY_V);
        assert_eq!(combo.modifiers.len(), 2);
        let mut held = HashSet::new();
        assert!(!combo.satisfied_by(&held));
        held.insert(Key::KEY_RIGHTCTRL);
        assert!(!combo.satisfied_by(&held));
        held.insert(Key::KEY_LEFTALT);
        assert!(combo.satisfied_by(&held));

        let bare = super::parse_key_combo("F9").unwrap();
        assert_eq!(bare.key, Key::KEY_F9);
        assert!(bare.satisfied_by(&HashSet::new()));

        let one_side = super::parse_key_combo("LEFTSHIFT+F9").unwrap();
        assert_eq!(one_side.modifiers, vec![vec![Key::KEY_LEFTSHIFT]]);

        assert!(
            super::parse_key_combo("V").is_err(),
            "a bare letter fires while typing"
        );
        assert_eq!(
            super::parse_key_combo("super+shift+7").unwrap().key,
            Key::KEY_7
        );
        assert!(super::parse_key_combo("CTRL+").is_err());
        assert!(super::parse_key_combo("CTRL+NOTAKEY").is_err());
    }

    /// #546: a mouse's spare buttons are ordinary evdev keycodes, and the
    /// parser used to force a KEY_ prefix onto every name, so "BTN_SIDE"
    /// became "KEY_BTN_SIDE" and failed to resolve.
    #[test]
    fn mouse_buttons_parse_as_hotkeys() {
        assert_eq!(parse_key_name("BTN_SIDE").unwrap(), Key::BTN_SIDE);
        assert_eq!(parse_key_name("BTN_EXTRA").unwrap(), Key::BTN_EXTRA);
        assert_eq!(parse_key_name("BTN_FORWARD").unwrap(), Key::BTN_FORWARD);
        assert_eq!(parse_key_name("BTN_BACK").unwrap(), Key::BTN_BACK);
        assert_eq!(parse_key_name("BTN_TASK").unwrap(), Key::BTN_TASK);
        assert_eq!(parse_key_name("BTN_MIDDLE").unwrap(), Key::BTN_MIDDLE);
    }

    /// The same spelling flexibility the KEY_ names get: prefix optional,
    /// case and separators normalized.
    #[test]
    fn mouse_button_names_normalize_like_key_names() {
        assert_eq!(parse_key_name("side").unwrap(), Key::BTN_SIDE);
        assert_eq!(parse_key_name("btn-extra").unwrap(), Key::BTN_EXTRA);
        assert_eq!(parse_key_name(" btn side ").unwrap(), Key::BTN_SIDE);
    }

    /// Primary click is not offered. Push-to-talk on left button makes the
    /// desktop unusable, and someone typing "BTN_LEFT" should get the error
    /// listing the buttons that are safe rather than a working footgun.
    #[test]
    fn primary_mouse_buttons_are_not_bindable() {
        assert!(parse_key_name("BTN_LEFT").is_err());
        assert!(parse_key_name("BTN_RIGHT").is_err());
    }

    /// The suggestion text is the only place a user learns mouse buttons are
    /// an option, since they will not guess the BTN_ spelling.
    #[test]
    fn unknown_key_error_mentions_mouse_buttons() {
        let err = parse_key_name("NOT_A_REAL_KEY").unwrap_err().to_string();
        assert!(
            err.contains("BTN_SIDE"),
            "the error should point at mouse buttons, got: {err}"
        );
    }

    /// Adding the BTN_ branch must not shadow any existing key name.
    #[test]
    fn keyboard_names_still_resolve() {
        assert_eq!(parse_key_name("SCROLLLOCK").unwrap(), Key::KEY_SCROLLLOCK);
        assert_eq!(parse_key_name("KEY_PAUSE").unwrap(), Key::KEY_PAUSE);
        assert_eq!(parse_key_name("leftalt").unwrap(), Key::KEY_LEFTALT);
    }
    use super::*;

    fn test_latch(tap_max_ms: u64, window_ms: u64) -> TapLatch {
        TapLatch::new(
            Duration::from_millis(tap_max_ms),
            Duration::from_millis(window_ms),
        )
    }

    #[test]
    fn test_tap_latch_double_tap_latches_until_next_press() {
        let t0 = Instant::now();
        let ms = |n| t0 + Duration::from_millis(n);
        let mut latch = test_latch(250, 300);
        assert_eq!(latch.press(t0, true), TapAction::Pass);
        assert_eq!(latch.release(ms(100)), TapAction::Swallow);
        assert_eq!(latch.press(ms(250), true), TapAction::Swallow);
        assert_eq!(latch.release(ms(300)), TapAction::Swallow);
        assert!(!latch.single_tap_expired(ms(10_000)));
        assert_eq!(latch.press(ms(10_000), true), TapAction::Stop);
        assert_eq!(latch.release(ms(10_100)), TapAction::Swallow);
        // Back to plain push-to-talk.
        assert_eq!(latch.press(ms(20_000), true), TapAction::Pass);
        assert_eq!(latch.release(ms(25_000)), TapAction::Pass);
    }

    #[test]
    fn test_tap_latch_single_tap_expires() {
        let t0 = Instant::now();
        let mut latch = test_latch(250, 300);
        latch.press(t0, true);
        assert_eq!(
            latch.release(t0 + Duration::from_millis(100)),
            TapAction::Swallow
        );
        assert_eq!(
            latch.time_left(t0 + Duration::from_millis(200)),
            Some(Duration::from_millis(200))
        );
        assert!(!latch.single_tap_expired(t0 + Duration::from_millis(200)));
        assert!(latch.single_tap_expired(t0 + Duration::from_millis(400)));
        assert!(!latch.single_tap_expired(t0 + Duration::from_millis(500)));
        assert_eq!(
            latch.press(t0 + Duration::from_millis(600), true),
            TapAction::Pass
        );
    }

    #[test]
    fn test_tap_latch_long_press_is_plain_push_to_talk() {
        let t0 = Instant::now();
        let mut latch = test_latch(250, 300);
        assert_eq!(latch.press(t0, true), TapAction::Pass);
        assert_eq!(latch.release(t0 + Duration::from_secs(3)), TapAction::Pass);
        assert!(!latch.single_tap_expired(t0 + Duration::from_secs(10)));
    }

    #[test]
    fn test_tap_latch_uses_configured_timings() {
        let t0 = Instant::now();
        let ms = |n| t0 + Duration::from_millis(n);
        let mut latch = test_latch(180, 400);
        latch.press(t0, true);
        assert_eq!(latch.release(ms(200)), TapAction::Pass);
        latch.press(ms(1_000), true);
        assert_eq!(latch.release(ms(1_100)), TapAction::Swallow);
        assert_eq!(latch.press(ms(1_450), true), TapAction::Swallow);
    }

    #[test]
    fn test_tap_latch_press_after_recording_ended_starts_a_new_one() {
        let t0 = Instant::now();
        let ms = |n| t0 + Duration::from_millis(n);
        let mut latch = test_latch(250, 300);
        latch.press(t0, true);
        latch.release(ms(100));
        assert_eq!(latch.press(ms(250), true), TapAction::Swallow);
        assert_eq!(latch.release(ms(300)), TapAction::Swallow);
        // `voxtype record cancel` or max_duration_secs ended it.
        assert_eq!(latch.press(ms(10_000), false), TapAction::Pass);
        assert_eq!(latch.release(ms(15_000)), TapAction::Pass);
        assert_eq!(latch.press(ms(20_000), true), TapAction::Pass);
    }

    #[test]
    fn test_tap_latch_cancel_key_ends_the_window() {
        let t0 = Instant::now();
        let ms = |n| t0 + Duration::from_millis(n);
        let mut latch = test_latch(250, 300);
        latch.press(t0, true);
        latch.release(ms(100));
        latch.cancel();
        assert!(!latch.single_tap_expired(ms(1_000)));
        assert_eq!(latch.press(ms(1_000), false), TapAction::Pass);
        assert_eq!(latch.release(ms(4_000)), TapAction::Pass);
        // Cancelled while the second press of a double tap is held.
        latch.press(ms(5_000), true);
        latch.release(ms(5_100));
        assert_eq!(latch.press(ms(5_200), true), TapAction::Swallow);
        latch.cancel();
        assert_eq!(latch.press(ms(6_000), false), TapAction::Pass);
        assert_eq!(latch.release(ms(9_000)), TapAction::Pass);
    }

    #[test]
    fn test_is_shortcut_key() {
        let profiles = HashMap::from([(Key::KEY_RIGHTALT, "formal".to_string())]);
        let languages = HashMap::from([(Key::KEY_F14, "pt".to_string())]);
        let targets = [Key::KEY_RIGHTCTRL, Key::KEY_INSERT];
        let shortcut = |k| is_shortcut_key(k, &targets, Some(Key::KEY_F13), &profiles, &languages);
        assert!(shortcut(Key::KEY_C));
        assert!(shortcut(Key::KEY_ENTER));
        assert!(!shortcut(Key::KEY_RIGHTCTRL));
        assert!(!shortcut(Key::KEY_INSERT));
        assert!(!shortcut(Key::KEY_LEFTSHIFT));
        assert!(!shortcut(Key::KEY_RIGHTALT));
        assert!(!shortcut(Key::KEY_F13));
        assert!(!shortcut(Key::KEY_F14));
        assert!(!shortcut(Key::BTN_LEFT));
        assert!(!shortcut(Key::BTN_RIGHT));
    }

    /// #556: a device change while the hotkey is held must synthesize a
    /// release. Without it the real key-up is dropped by the `0 if active_key == Some(key)`
    /// guard and the recording runs to max_duration_secs — the reporter
    /// measured 61% of recordings dropped and 9% hitting the cap.
    #[test]
    fn device_change_while_held_emits_release() {
        let mut active_key = Some(Key::KEY_SCROLLLOCK);
        let mut mods: HashSet<Key> = HashSet::from([Key::KEY_LEFTALT]);
        let mut model_held = true;
        let mut profile_mods: HashSet<Key> = HashSet::from([Key::KEY_LEFTSHIFT]);
        let mut last_profile = Some("slack".to_string());

        let event = reset_for_device_change(
            &mut active_key,
            &mut mods,
            &mut model_held,
            &mut profile_mods,
            &mut last_profile,
        );

        assert!(
            matches!(event, Some(HotkeyEvent::Released)),
            "a held hotkey must be released when devices change"
        );
        // State is cleared either way.
        assert!(active_key.is_none());
        assert!(mods.is_empty());
        assert!(!model_held);
        assert!(profile_mods.is_empty());
        assert!(last_profile.is_none());
    }

    /// Releasing a required modifier before the hotkey must still end the
    /// recording. Gating the release on modifiers left it running to
    /// max_duration_secs.
    #[test]
    fn release_ends_recording_after_modifier_released_first() {
        assert_eq!(
            target_key_action(Key::KEY_RIGHTALT, 0, Some(Key::KEY_RIGHTALT), false),
            TargetKeyAction::Release
        );
        assert_eq!(
            target_key_action(Key::KEY_RIGHTALT, 0, Some(Key::KEY_RIGHTALT), true),
            TargetKeyAction::Release
        );
    }

    #[test]
    fn press_requires_modifiers() {
        assert_eq!(
            target_key_action(Key::KEY_SCROLLLOCK, 1, None, true),
            TargetKeyAction::Press
        );
        assert_eq!(
            target_key_action(Key::KEY_SCROLLLOCK, 1, None, false),
            TargetKeyAction::Ignore
        );
    }

    #[test]
    fn repeats_and_stray_releases_are_ignored() {
        assert_eq!(
            target_key_action(Key::KEY_SCROLLLOCK, 2, Some(Key::KEY_SCROLLLOCK), true),
            TargetKeyAction::Ignore
        );
        assert_eq!(
            target_key_action(Key::KEY_SCROLLLOCK, 1, Some(Key::KEY_SCROLLLOCK), true),
            TargetKeyAction::Ignore
        );
        assert_eq!(
            target_key_action(Key::KEY_SCROLLLOCK, 0, None, false),
            TargetKeyAction::Ignore
        );
    }

    /// The common case: devices change while nothing is held. Emitting a
    /// spurious release here would stop a recording the user never started.
    #[test]
    fn device_change_while_idle_emits_nothing() {
        let mut active_key = None;
        let mut mods: HashSet<Key> = HashSet::new();
        let mut model_held = false;
        let mut profile_mods: HashSet<Key> = HashSet::new();
        let mut last_profile: Option<String> = None;

        let event = reset_for_device_change(
            &mut active_key,
            &mut mods,
            &mut model_held,
            &mut profile_mods,
            &mut last_profile,
        );

        assert!(
            event.is_none(),
            "idle device change must not emit a release"
        );
        assert!(active_key.is_none());
    }

    /// When waking from wireless RF sleep, the initial press (value=1) is lost in
    /// the RF handshake; the first event received while held is repeat (value=2).
    /// It must trigger the press.
    #[test]
    fn repeat_on_idle_triggers_press_for_wireless_wake() {
        assert_eq!(
            target_key_action(Key::KEY_SCROLLLOCK, 2, None, true),
            TargetKeyAction::Press
        );
        assert_eq!(
            target_key_action(Key::KEY_SCROLLLOCK, 2, None, false),
            TargetKeyAction::Ignore
        );
    }

    // --- Multi-hotkey state machine tests (#1093) ---------------------------

    fn multi_key_state() -> EvdevHotkeyState {
        EvdevHotkeyState::new(
            vec![Key::KEY_INSERT, Key::KEY_RIGHTALT],
            HashSet::new(),
            None,
            None,
            None,
            None,
            HashMap::new(),
            HashMap::new(),
            Duration::ZERO,
            None,
            false,
        )
    }

    #[test]
    fn parse_target_keys_deduplicates_aliases_and_rejects_bad_additional_key() {
        let cfg = HotkeyConfig {
            key: "INSERT".to_string(),
            additional_keys: vec!["KEY_INSERT".to_string(), "RIGHTALT".to_string()],
            ..Default::default()
        };
        assert_eq!(
            parse_target_keys(&cfg).unwrap(),
            vec![Key::KEY_INSERT, Key::KEY_RIGHTALT]
        );

        let bad = HotkeyConfig {
            key: "INSERT".to_string(),
            additional_keys: vec!["NOT_A_REAL_KEY".to_string()],
            ..Default::default()
        };
        assert!(parse_target_keys(&bad).is_err());
    }

    #[test]
    fn multi_key_ptt_stops_only_when_active_key_is_released() {
        let mut state = multi_key_state();
        let t0 = Instant::now();
        let ms = |n| t0 + Duration::from_millis(n);

        // Key A starts recording
        let out = state.handle_key(Key::KEY_INSERT, 1, t0, false);
        assert_eq!(
            out.event,
            Some(HotkeyEvent::Pressed {
                model_override: None,
                profile_override: None,
            })
        );
        assert_eq!(state.active_key, Some(Key::KEY_INSERT));

        // Key B pressed while key A is held is ignored
        assert_eq!(
            state.handle_key(Key::KEY_RIGHTALT, 1, ms(100), true).event,
            None
        );
        assert_eq!(
            state.handle_key(Key::KEY_RIGHTALT, 2, ms(150), true).event,
            None
        );
        assert_eq!(state.active_key, Some(Key::KEY_INSERT));

        // Key B released while key A is still held does NOT stop recording
        assert_eq!(
            state.handle_key(Key::KEY_RIGHTALT, 0, ms(200), true).event,
            None
        );
        assert_eq!(state.active_key, Some(Key::KEY_INSERT));

        // Key A released stops recording
        assert_eq!(
            state.handle_key(Key::KEY_INSERT, 0, ms(400), true).event,
            Some(HotkeyEvent::Released)
        );
        assert_eq!(state.active_key, None);
    }

    #[test]
    fn multi_key_ptt_secondary_key_starts_and_stops_independently() {
        let mut state = multi_key_state();
        let t0 = Instant::now();
        let ms = |n| t0 + Duration::from_millis(n);

        // Secondary key (RIGHTALT) starts recording
        assert_eq!(
            state.handle_key(Key::KEY_RIGHTALT, 1, t0, false).event,
            Some(HotkeyEvent::Pressed {
                model_override: None,
                profile_override: None,
            })
        );

        // Primary key pressed and released while secondary is active: ignored
        assert_eq!(
            state.handle_key(Key::KEY_INSERT, 1, ms(100), true).event,
            None
        );
        assert_eq!(
            state.handle_key(Key::KEY_INSERT, 0, ms(200), true).event,
            None
        );

        // Releasing secondary key stops recording
        assert_eq!(
            state.handle_key(Key::KEY_RIGHTALT, 0, ms(300), true).event,
            Some(HotkeyEvent::Released)
        );
    }

    #[test]
    fn multi_key_toggle_mode_allows_switching_keys_between_start_and_stop() {
        let mut state = multi_key_state();
        let t0 = Instant::now();
        let ms = |n| t0 + Duration::from_millis(n);

        // Tap key A (daemon starts recording on Pressed, ignores Released in toggle mode)
        assert!(matches!(
            state.handle_key(Key::KEY_INSERT, 1, t0, false).event,
            Some(HotkeyEvent::Pressed { .. })
        ));
        assert_eq!(
            state.handle_key(Key::KEY_INSERT, 0, ms(50), true).event,
            Some(HotkeyEvent::Released)
        );

        // Tap key B to stop recording
        assert!(matches!(
            state.handle_key(Key::KEY_RIGHTALT, 1, ms(500), true).event,
            Some(HotkeyEvent::Pressed { .. })
        ));
        assert_eq!(
            state.handle_key(Key::KEY_RIGHTALT, 0, ms(550), false).event,
            Some(HotkeyEvent::Released)
        );
    }

    #[test]
    fn multi_key_modifiers_cancel_and_overrides_apply_to_secondary_key() {
        let mut state = EvdevHotkeyState::new(
            vec![Key::KEY_INSERT, Key::KEY_RIGHTALT],
            HashSet::from([Key::KEY_LEFTCTRL]),
            Some(Key::KEY_ESC),
            None,
            Some(Key::KEY_LEFTSHIFT),
            Some("large-v3-turbo".to_string()),
            HashMap::from([(Key::KEY_LEFTALT, "formal".to_string())]),
            HashMap::from([(Key::KEY_RIGHTSHIFT, "pt".to_string())]),
            Duration::ZERO,
            None,
            true,
        );
        let t0 = Instant::now();
        let ms = |n| t0 + Duration::from_millis(n);

        // Secondary key without required modifier is ignored
        assert_eq!(
            state.handle_key(Key::KEY_RIGHTALT, 1, t0, false).event,
            None
        );

        // Hold required modifier + model + profile + language modifiers, then press secondary key
        state.handle_key(Key::KEY_LEFTCTRL, 1, ms(10), false);
        state.handle_key(Key::KEY_LEFTSHIFT, 1, ms(20), false);
        state.handle_key(Key::KEY_LEFTALT, 1, ms(30), false);
        state.handle_key(Key::KEY_RIGHTSHIFT, 1, ms(40), false);
        let pressed = state.handle_key(Key::KEY_RIGHTALT, 1, ms(50), false);
        assert_eq!(
            pressed.event,
            Some(HotkeyEvent::Pressed {
                model_override: Some("large-v3-turbo".to_string()),
                profile_override: Some("formal".to_string()),
            })
        );
        assert_eq!(pressed.language_update, Some(Some("pt".to_string())));

        // Pressing primary hotkey within cancel_on_other_key window does NOT cancel
        assert_eq!(
            state.handle_key(Key::KEY_INSERT, 1, ms(100), true).event,
            None
        );
        assert_eq!(state.active_key, Some(Key::KEY_RIGHTALT));

        // Pressing cancel_key cancels recording and keeps active_key so repeat doesn't restart
        assert_eq!(
            state.handle_key(Key::KEY_ESC, 1, ms(120), true).event,
            Some(HotkeyEvent::Cancel)
        );
        assert_eq!(
            state.handle_key(Key::KEY_RIGHTALT, 2, ms(150), false).event,
            None
        );

        // Releasing required modifier before active key still releases active key
        state.handle_key(Key::KEY_LEFTCTRL, 0, ms(200), false);
        assert_eq!(
            state.handle_key(Key::KEY_RIGHTALT, 0, ms(220), false).event,
            Some(HotkeyEvent::Released)
        );
        assert_eq!(state.active_key, None);

        // cancel_on_other_key cancels recording started by secondary key on non-hotkey key
        state.handle_key(Key::KEY_LEFTCTRL, 1, ms(400), false);
        assert!(matches!(
            state.handle_key(Key::KEY_RIGHTALT, 1, ms(410), false).event,
            Some(HotkeyEvent::Pressed { .. })
        ));
        assert_eq!(
            state.handle_key(Key::KEY_C, 1, ms(460), true).event,
            Some(HotkeyEvent::Cancel)
        );
        assert_eq!(state.active_key, None);
    }

    #[test]
    fn multi_key_double_tap_latch_and_min_hold_apply_across_keys() {
        let mut state = EvdevHotkeyState::new(
            vec![Key::KEY_INSERT, Key::KEY_RIGHTALT],
            HashSet::new(),
            None,
            None,
            None,
            None,
            HashMap::new(),
            HashMap::new(),
            Duration::from_millis(500),
            Some(TapLatch::new(
                Duration::from_millis(250),
                Duration::from_millis(300),
            )),
            false,
        );
        let t0 = Instant::now();
        let ms = |n| t0 + Duration::from_millis(n);

        // Double-tap primary key to latch
        assert!(matches!(
            state.handle_key(Key::KEY_INSERT, 1, t0, false).event,
            Some(HotkeyEvent::Pressed { .. })
        ));
        assert_eq!(
            state.handle_key(Key::KEY_INSERT, 0, ms(80), true).event,
            None
        );
        assert_eq!(
            state.handle_key(Key::KEY_INSERT, 1, ms(160), true).event,
            None
        );
        assert_eq!(
            state.handle_key(Key::KEY_INSERT, 0, ms(220), true).event,
            None
        );

        // Stop the latched recording with the secondary key
        assert_eq!(
            state.handle_key(Key::KEY_RIGHTALT, 1, ms(2000), true).event,
            Some(HotkeyEvent::Released)
        );
        assert_eq!(
            state
                .handle_key(Key::KEY_RIGHTALT, 0, ms(2060), false)
                .event,
            None
        );

        // Hold secondary key for 350ms (> max_tap 250ms, < min_hold 500ms) -> TooShort
        assert!(matches!(
            state
                .handle_key(Key::KEY_RIGHTALT, 1, ms(3000), false)
                .event,
            Some(HotkeyEvent::Pressed { .. })
        ));
        assert_eq!(
            state.handle_key(Key::KEY_RIGHTALT, 0, ms(3350), true).event,
            Some(HotkeyEvent::TooShort)
        );

        // Device change while secondary key is held emits Released
        assert!(matches!(
            state
                .handle_key(Key::KEY_RIGHTALT, 1, ms(4000), false)
                .event,
            Some(HotkeyEvent::Pressed { .. })
        ));
        assert_eq!(state.reset_for_device_change(), Some(HotkeyEvent::Released));
        assert_eq!(state.active_key, None);
    }

    #[test]
    fn injection_keyboards_are_skipped() {
        // "dotool" substring also covers ydotool
        assert!(is_injection_keyboard("dotool"));
        assert!(is_injection_keyboard("ydotool"));
        assert!(is_injection_keyboard("ydotool virtual keyboard"));
        assert!(is_injection_keyboard("wtype"));
        assert!(is_injection_keyboard("xdotool"));
        assert!(is_injection_keyboard("Voxtype virtual keyboard"));
        // case-insensitive
        assert!(is_injection_keyboard("YDOTOOL Virtual Device"));
    }

    #[test]
    fn real_keyboards_are_not_skipped() {
        assert!(!is_injection_keyboard("AT Translated Set 2 keyboard"));
        assert!(!is_injection_keyboard("Logitech USB Keyboard"));
        assert!(!is_injection_keyboard("Apple Inc. Magic Keyboard"));
        assert!(!is_injection_keyboard("Keychron K2"));
        assert!(!is_injection_keyboard("Power Button"));
    }

    // --- stop signal --------------------------------------------------------

    #[test]
    fn stop_signal_stays_raised_once_raised() {
        let stop = StopSignal::new().unwrap();
        assert!(!stop.is_raised());
        stop.raise();
        assert!(stop.is_raised());
        assert!(stop.is_raised(), "checking must not clear it");
        stop.raise();
        assert!(stop.is_raised());
    }

    #[test]
    fn stop_signal_wakes_a_thread_waiting_in_poll() {
        // The listener sleeps in poll() with the stop fd among its fds and a
        // timeout of up to 30 s; a stop must end that wait at once.
        let stop = Arc::new(StopSignal::new().unwrap());
        let raiser = Arc::clone(&stop);
        let waited = Instant::now();
        let thread = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(50));
            raiser.raise();
        });
        let mut fd = libc::pollfd {
            fd: stop.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        let rc = unsafe { libc::poll(&mut fd, 1, 30_000) };
        thread.join().unwrap();
        assert_eq!(rc, 1, "poll must return for the stop");
        assert!(waited.elapsed() < Duration::from_secs(5));
    }

    // --- poll-guard (anti-spin) coverage for issue #445 --------------------

    #[test]
    fn poll_guard_ignores_live_fd_but_flags_hangup() {
        // A live pipe (write end open, no data) must NOT be flagged: poll()
        // returns no revents, so poll_events() still calls fetch_events().
        let mut fds = [0 as libc::c_int; 2];
        assert_eq!(unsafe { libc::pipe(fds.as_mut_ptr()) }, 0, "pipe() failed");
        let (rd, wr) = (fds[0], fds[1]);
        assert!(!fd_is_hung_up(rd), "live fd must not be reported hung up");

        // Closing the write end hangs up the read end -> POLLHUP -> flagged,
        // which is exactly the condition poll_events() drops to avoid spinning.
        assert_eq!(unsafe { libc::close(wr) }, 0);
        assert!(fd_is_hung_up(rd), "hung-up fd must be flagged for removal");
        unsafe { libc::close(rd) };
    }

    #[test]
    fn poll_guard_drops_real_torn_down_evdev_device() {
        if !crate::test_support::real_input_devices_allowed(
            "poll_guard_drops_real_torn_down_evdev_device",
        ) {
            return;
        }
        use evdev::{uinput::VirtualDevice, AttributeSet};
        use std::thread::sleep;
        use std::time::Duration;

        // Build a NON-keyboard virtual device (one media key, no A/Z/Enter) so a
        // real voxtype instance's keyboard filter ignores it and is unaffected by
        // this test. The poll() guard is key-agnostic, so this still exercises it
        // against a genuine evdev fd torn down by UI_DEV_DESTROY.
        let mut keys = AttributeSet::<Key>::new();
        keys.insert(Key::KEY_PLAYPAUSE);
        let builder = match VirtualDevice::builder() {
            Ok(b) => b,
            Err(e) => {
                eprintln!("skipping: uinput unavailable ({e})");
                return;
            }
        };
        let builder = builder.name("voxtype-test-nonkbd");
        let builder = match builder.with_keys(&keys) {
            Ok(b) => b,
            Err(e) => {
                eprintln!("skipping: with_keys failed ({e})");
                return;
            }
        };
        let mut vdev = match builder.build() {
            Ok(d) => d,
            Err(e) => {
                eprintln!("skipping: build failed ({e})");
                return;
            }
        };

        // Resolve the /dev/input/eventN node the kernel created for it.
        let node = match vdev.enumerate_dev_nodes_blocking() {
            Ok(mut it) => match it.next() {
                Some(Ok(p)) => p,
                _ => {
                    eprintln!("skipping: no dev node for virtual device");
                    return;
                }
            },
            Err(e) => {
                eprintln!("skipping: enumerate_dev_nodes failed ({e})");
                return;
            }
        };

        // The kernel creates the event node before udev relabels it to group
        // `input`; retry briefly to beat that race before giving up.
        let mut opened = None;
        for _ in 0..50 {
            match Device::open(&node) {
                Ok(d) => {
                    opened = Some(d);
                    break;
                }
                Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
                    sleep(Duration::from_millis(20));
                }
                Err(e) => {
                    eprintln!("skipping: cannot open {node:?} ({e})");
                    return;
                }
            }
        }
        let dev = match opened {
            Some(d) => d,
            None => {
                eprintln!("skipping: {node:?} never became readable (udev perms)");
                return;
            }
        };
        let fd = dev.as_raw_fd();

        // While the device is alive the guard must NOT flag it.
        assert!(
            !fd_is_hung_up(fd),
            "live evdev device wrongly flagged hung up"
        );

        // Tear it down (UI_DEV_DESTROY on drop) and wait briefly for the kernel
        // to mark the now-orphaned fd. Without the guard, poll_events() would
        // spin on this fd at 100% CPU; with it, the fd is detected and dropped.
        drop(vdev);
        let mut flagged = false;
        for _ in 0..50 {
            if fd_is_hung_up(fd) {
                flagged = true;
                break;
            }
            sleep(Duration::from_millis(20));
        }
        assert!(
            flagged,
            "guard failed to flag a torn-down evdev fd; poll_events would spin"
        );
    }

    #[test]
    fn synced_fetch_recovers_multiple_held_keys_after_overflow() {
        if !crate::test_support::real_input_devices_allowed(
            "synced_fetch_recovers_multiple_held_keys_after_overflow",
        ) {
            return;
        }
        use evdev::{uinput::VirtualDevice, AttributeSet, InputEvent};
        use std::thread::sleep;
        use std::time::Duration;

        // evdev 0.12 loses the absolute key-code offset while compensating after
        // SYN_DROPPED. Multiple held keys can then make fetch_events() loop forever.
        // Create enough key traffic to overflow the kernel ring and require that
        // both held keys are restored by the next synchronized fetch.
        let mut keys = AttributeSet::<Key>::new();
        for code in 1..59 {
            keys.insert(Key::new(code));
        }

        let builder = match VirtualDevice::builder() {
            Ok(b) => b,
            Err(e) => {
                eprintln!("skipping: uinput unavailable ({e})");
                return;
            }
        };
        let builder = builder.name("voxtype-test-dotool-sync-overflow");
        let builder = match builder.with_keys(&keys) {
            Ok(b) => b,
            Err(e) => {
                eprintln!("skipping: with_keys failed ({e})");
                return;
            }
        };
        let mut output = match builder.build() {
            Ok(d) => d,
            Err(e) => {
                eprintln!("skipping: build failed ({e})");
                return;
            }
        };

        let node = match output.enumerate_dev_nodes_blocking() {
            Ok(mut nodes) => match nodes.next() {
                Some(Ok(path)) => path,
                _ => {
                    eprintln!("skipping: no event node for virtual device");
                    return;
                }
            },
            Err(e) => {
                eprintln!("skipping: enumerate_dev_nodes failed ({e})");
                return;
            }
        };

        let mut input = None;
        for _ in 0..50 {
            match Device::open(&node) {
                Ok(device) => {
                    input = Some(device);
                    break;
                }
                Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
                    sleep(Duration::from_millis(20));
                }
                Err(e) => {
                    eprintln!("skipping: cannot open {node:?} ({e})");
                    return;
                }
            }
        }
        let Some(mut input) = input else {
            eprintln!("skipping: {node:?} never became readable");
            return;
        };

        let key_event = |key: Key, value| InputEvent::new(EventType::KEY.0, key.code(), value);
        let key_click = |key: Key| [key_event(key, 1), key_event(key, 0)];

        output.emit(&[key_event(Key::KEY_A, 1)]).unwrap();
        output.emit(&[key_event(Key::KEY_B, 1)]).unwrap();
        for _ in 0..30 {
            output.emit(&key_click(Key::KEY_DOT)).unwrap();
        }

        // The overflow batch is discarded and marks the reader for state recovery.
        assert_eq!(input.fetch_events().unwrap().count(), 0);
        output.emit(&key_click(Key::KEY_DOT)).unwrap();

        let recovered: Vec<_> = input.fetch_events().unwrap().collect();
        for key in [Key::KEY_A, Key::KEY_B] {
            assert!(
                recovered.iter().any(|event| {
                    event.event_type() == EventType::KEY
                        && event.code() == key.code()
                        && event.value() == 1
                }),
                "missing recovered press for {key:?}: {recovered:?}"
            );
        }
    }

    #[test]
    fn test_parse_key_name() {
        assert_eq!(parse_key_name("SCROLLLOCK").unwrap(), Key::KEY_SCROLLLOCK);
        assert_eq!(parse_key_name("ScrollLock").unwrap(), Key::KEY_SCROLLLOCK);
        assert_eq!(
            parse_key_name("KEY_SCROLLLOCK").unwrap(),
            Key::KEY_SCROLLLOCK
        );
        assert_eq!(parse_key_name("F13").unwrap(), Key::KEY_F13);
        assert_eq!(parse_key_name("LEFTALT").unwrap(), Key::KEY_LEFTALT);
        assert_eq!(parse_key_name("LALT").unwrap(), Key::KEY_LEFTALT);
    }

    #[test]
    fn test_parse_media_keys() {
        assert_eq!(parse_key_name("MEDIA").unwrap(), Key::KEY_MEDIA);
        assert_eq!(parse_key_name("KEY_MEDIA").unwrap(), Key::KEY_MEDIA);
        assert_eq!(parse_key_name("RECORD").unwrap(), Key::KEY_RECORD);
        assert_eq!(parse_key_name("FASTFORWARD").unwrap(), Key::KEY_FASTFORWARD);
        assert_eq!(parse_key_name("REWIND").unwrap(), Key::KEY_REWIND);
    }

    #[test]
    fn test_parse_printscreen() {
        assert_eq!(parse_key_name("PRINTSCREEN").unwrap(), Key::KEY_SYSRQ);
        assert_eq!(parse_key_name("SYSRQ").unwrap(), Key::KEY_SYSRQ);
        assert_eq!(parse_key_name("KEY_SYSRQ").unwrap(), Key::KEY_SYSRQ);
    }

    #[test]
    fn test_parse_wev_keycode() {
        // wev shows XKB keycode 234 for KEY_MEDIA (kernel 226 + 8)
        assert_eq!(parse_key_name("wev_234").unwrap(), Key::KEY_MEDIA);
        assert_eq!(parse_key_name("WEV_234").unwrap(), Key::KEY_MEDIA);
        assert_eq!(parse_key_name("x11_234").unwrap(), Key::KEY_MEDIA);
        assert_eq!(parse_key_name("xev_234").unwrap(), Key::KEY_MEDIA);
    }

    #[test]
    fn test_parse_evtest_keycode() {
        // evtest shows raw kernel keycode 226 for KEY_MEDIA
        assert_eq!(parse_key_name("evtest_226").unwrap(), Key::KEY_MEDIA);
        assert_eq!(parse_key_name("EVTEST_226").unwrap(), Key::KEY_MEDIA);
        assert_eq!(parse_key_name("evtest_70").unwrap(), Key::KEY_SCROLLLOCK);
        // hex format
        assert_eq!(parse_key_name("evtest_0xe2").unwrap(), Key::KEY_MEDIA);
        assert_eq!(parse_key_name("EVTEST_0xE2").unwrap(), Key::KEY_MEDIA);
    }

    #[test]
    fn test_parse_wev_keycode_hex() {
        // XKB keycode 0xEA = 234 decimal, minus 8 = 226 = KEY_MEDIA
        assert_eq!(parse_key_name("wev_0xEA").unwrap(), Key::KEY_MEDIA);
        assert_eq!(parse_key_name("WEV_0xea").unwrap(), Key::KEY_MEDIA);
    }

    #[test]
    fn test_bare_numeric_keycode_rejected() {
        // Bare numbers should be rejected as ambiguous
        assert!(parse_key_name("226").is_err());
        assert!(parse_key_name("234").is_err());
        assert!(parse_key_name("0x226").is_err());
    }

    #[test]
    fn test_parse_key_name_error() {
        assert!(parse_key_name("INVALID_KEY_NAME").is_err());
    }

    // --- min_hold_ms & TapLatch interaction --------------------------------

    #[test]
    fn release_before_min_hold_is_too_short() {
        assert_eq!(
            release_event_for(Duration::from_millis(400), Duration::from_millis(1500)),
            HotkeyEvent::TooShort
        );
    }

    #[test]
    fn release_at_exactly_min_hold_transcribes() {
        assert_eq!(
            release_event_for(Duration::from_millis(1500), Duration::from_millis(1500)),
            HotkeyEvent::Released
        );
    }

    #[test]
    fn release_after_min_hold_transcribes() {
        assert_eq!(
            release_event_for(Duration::from_secs(4), Duration::from_millis(1500)),
            HotkeyEvent::Released
        );
    }

    #[test]
    fn min_hold_disabled_keeps_previous_behavior() {
        assert_eq!(
            release_event_for(Duration::from_millis(1), Duration::ZERO),
            HotkeyEvent::Released
        );
    }

    #[test]
    fn tap_latch_double_tap_latches_and_stop_tap_emits_released_with_min_hold() {
        let min_hold = Duration::from_millis(1000);
        let mut latch = TapLatch::new(Duration::from_millis(250), Duration::from_millis(300));
        let t0 = Instant::now();

        // First short tap: press passes, release is swallowed by TapLatch
        assert_eq!(latch.press(t0, false), TapAction::Pass);
        let t1 = t0 + Duration::from_millis(80);
        assert_eq!(
            handle_target_release(Some(&mut latch), t1, t1 - t0, min_hold),
            None
        );

        // Second tap within window: latches recording, release is swallowed
        let t2 = t1 + Duration::from_millis(100);
        assert_eq!(latch.press(t2, true), TapAction::Swallow);
        let t3 = t2 + Duration::from_millis(80);
        assert_eq!(
            handle_target_release(Some(&mut latch), t3, t3 - t2, min_hold),
            None
        );

        // Stop tap while latched: TapLatch::press returns Stop (which emits Released,
        // NOT TooShort), and its release is swallowed.
        let t4 = t3 + Duration::from_secs(3);
        assert_eq!(latch.press(t4, true), TapAction::Stop);
        let t5 = t4 + Duration::from_millis(50);
        assert_eq!(
            handle_target_release(Some(&mut latch), t5, t5 - t4, min_hold),
            None
        );
    }

    #[test]
    fn tap_latch_single_tap_expiry_emits_too_short_when_min_hold_enabled() {
        let min_hold = Duration::from_millis(1000);
        let mut latch = TapLatch::new(Duration::from_millis(250), Duration::from_millis(300));
        let t0 = Instant::now();

        assert_eq!(latch.press(t0, false), TapAction::Pass);
        let t1 = t0 + Duration::from_millis(100);
        assert_eq!(
            handle_target_release(Some(&mut latch), t1, t1 - t0, min_hold),
            None
        );

        // Window expires without a second tap
        let t_expire = t1 + Duration::from_millis(300);
        assert!(latch.single_tap_expired(t_expire));
        assert_eq!(single_tap_expired_event(min_hold), HotkeyEvent::TooShort);
        assert_eq!(
            single_tap_expired_event(Duration::ZERO),
            HotkeyEvent::Cancel
        );
    }

    #[test]
    fn tap_latch_hold_between_max_tap_and_min_hold_emits_too_short() {
        let min_hold = Duration::from_millis(1000);
        let mut latch = TapLatch::new(Duration::from_millis(250), Duration::from_millis(300));
        let t0 = Instant::now();

        assert_eq!(latch.press(t0, false), TapAction::Pass);
        // Held 500ms: longer than double_tap_max_tap_ms (250ms), shorter than min_hold (1000ms)
        let t1 = t0 + Duration::from_millis(500);
        assert_eq!(
            handle_target_release(Some(&mut latch), t1, t1 - t0, min_hold),
            Some(HotkeyEvent::TooShort)
        );
    }

    #[test]
    fn tap_latch_hold_at_least_min_hold_emits_released() {
        let min_hold = Duration::from_millis(1000);
        let mut latch = TapLatch::new(Duration::from_millis(250), Duration::from_millis(300));
        let t0 = Instant::now();

        assert_eq!(latch.press(t0, false), TapAction::Pass);
        let t1 = t0 + Duration::from_millis(1200);
        assert_eq!(
            handle_target_release(Some(&mut latch), t1, t1 - t0, min_hold),
            Some(HotkeyEvent::Released)
        );
    }
}
