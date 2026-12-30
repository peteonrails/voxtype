//! Platform-independent multi-key hotkey matching state machine used by the
//! macOS `rdev` listener (`src/hotkey_macos.rs`).
//!
//! Kept outside the `#[cfg(target_os = "macos")]` gate so its matching logic
//! is compiled and unit-tested on Linux as well.

#![cfg_attr(not(target_os = "macos"), allow(dead_code))]

use std::time::{Duration, Instant};

/// How soon after a hotkey goes down another key must be pressed to count as
/// a shortcut when `cancel_on_other_key` is enabled.
pub const SHORTCUT_WINDOW: Duration = Duration::from_millis(500);

/// Default minimum interval between accepted hotkey presses on macOS.
pub const DEFAULT_DEBOUNCE: Duration = Duration::from_millis(100);

/// Pure event produced by [`MacosHotkeyMatcher`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MatcherEvent {
    Pressed {
        model_override: Option<String>,
        profile_override: Option<String>,
    },
    Released,
    Cancel,
}

/// Configuration for [`MacosHotkeyMatcher`].
#[derive(Debug, Clone)]
pub struct MatcherConfig<K> {
    pub target_keys: Vec<K>,
    pub modifier_keys: Vec<K>,
    pub cancel_key: Option<K>,
    pub model_modifier: Option<K>,
    pub secondary_model: Option<String>,
    pub profile_modifiers: Vec<(K, String)>,
    pub cancel_on_other_key: bool,
    pub debounce: Duration,
}

/// Tracks multi-key press/release state, modifiers, cancel key, and shortcut
/// cancellation for the macOS `rdev` listener.
///
/// Only requires `K: Copy + Eq` so it works directly with `rdev::Key` without
/// depending on `rdev` at compile time on non-macOS platforms.
#[derive(Debug)]
pub struct MacosHotkeyMatcher<K> {
    target_keys: Vec<K>,
    modifier_keys: Vec<K>,
    cancel_key: Option<K>,
    model_modifier: Option<K>,
    secondary_model: Option<String>,
    profile_modifiers: Vec<(K, String)>,
    cancel_on_other_key: bool,
    debounce: Duration,
    active_key: Option<K>,
    pressed_at: Option<Instant>,
    last_press: Option<Instant>,
    active_modifiers: Vec<K>,
    model_modifier_held: bool,
    held_profile_modifiers: Vec<(K, String)>,
}

impl<K: Copy + Eq> MacosHotkeyMatcher<K> {
    pub fn new(config: MatcherConfig<K>) -> Self {
        let mut target_keys = Vec::with_capacity(config.target_keys.len());
        for key in config.target_keys {
            if !target_keys.contains(&key) {
                target_keys.push(key);
            }
        }
        let mut modifier_keys = Vec::with_capacity(config.modifier_keys.len());
        for key in config.modifier_keys {
            if !modifier_keys.contains(&key) {
                modifier_keys.push(key);
            }
        }

        Self {
            target_keys,
            modifier_keys,
            cancel_key: config.cancel_key,
            model_modifier: config.model_modifier,
            secondary_model: config.secondary_model,
            profile_modifiers: config.profile_modifiers,
            cancel_on_other_key: config.cancel_on_other_key,
            debounce: config.debounce,
            active_key: None,
            pressed_at: None,
            last_press: None,
            active_modifiers: Vec::new(),
            model_modifier_held: false,
            held_profile_modifiers: Vec::new(),
        }
    }

    pub fn is_watched_trigger(&self, key: K) -> bool {
        self.target_keys.contains(&key) || self.cancel_key == Some(key)
    }

    #[cfg(test)]
    pub fn active_key(&self) -> Option<K> {
        self.active_key
    }

    fn is_shortcut_key(&self, key: K, is_modifier_key: bool) -> bool {
        !(is_modifier_key
            || self.target_keys.contains(&key)
            || self.modifier_keys.contains(&key)
            || self.cancel_key == Some(key)
            || self.model_modifier == Some(key)
            || self.profile_modifiers.iter().any(|(k, _)| *k == key))
    }

    /// Process a key-down event at `now`.
    ///
    /// `on_console_allowed` gates starting/cancelling a recording so a
    /// background login session does not react to another user's console input.
    pub fn on_key_press(
        &mut self,
        key: K,
        now: Instant,
        on_console_allowed: bool,
        is_modifier_key: bool,
    ) -> Option<MatcherEvent> {
        if self.modifier_keys.contains(&key) && !self.active_modifiers.contains(&key) {
            self.active_modifiers.push(key);
        }

        if self.model_modifier == Some(key) {
            self.model_modifier_held = true;
        }

        if let Some((_, profile)) = self.profile_modifiers.iter().find(|(k, _)| *k == key) {
            let profile = profile.clone();
            self.held_profile_modifiers.retain(|(k, _)| *k != key);
            self.held_profile_modifiers.push((key, profile));
        }

        if self.cancel_key == Some(key) {
            if !on_console_allowed {
                return None;
            }
            return Some(MatcherEvent::Cancel);
        }

        if self.cancel_on_other_key
            && self.active_key.is_some()
            && self
                .pressed_at
                .is_some_and(|t| now.saturating_duration_since(t) < SHORTCUT_WINDOW)
            && self.is_shortcut_key(key, is_modifier_key)
        {
            self.active_key = None;
            self.pressed_at = None;
            return Some(MatcherEvent::Cancel);
        }

        if self.target_keys.contains(&key) {
            if !on_console_allowed {
                return None;
            }
            if self.active_key.is_some() {
                return None;
            }
            let modifiers_satisfied = self
                .modifier_keys
                .iter()
                .all(|m| self.active_modifiers.contains(m));
            if !modifiers_satisfied {
                return None;
            }
            if self
                .last_press
                .is_some_and(|last| now.saturating_duration_since(last) <= self.debounce)
            {
                return None;
            }

            self.active_key = Some(key);
            self.pressed_at = Some(now);
            self.last_press = Some(now);

            let model_override = if self.model_modifier_held {
                self.secondary_model.clone()
            } else {
                None
            };
            let profile_override = self.held_profile_modifiers.last().map(|(_, p)| p.clone());

            return Some(MatcherEvent::Pressed {
                model_override,
                profile_override,
            });
        }

        None
    }

    /// Process a key-up event. Releases are never gated on console focus or
    /// currently held modifiers so an active recording can always stop cleanly.
    pub fn on_key_release(&mut self, key: K) -> Option<MatcherEvent> {
        self.active_modifiers.retain(|k| *k != key);

        if self.model_modifier == Some(key) {
            self.model_modifier_held = false;
        }

        self.held_profile_modifiers.retain(|(k, _)| *k != key);

        if self.active_key == Some(key) {
            self.active_key = None;
            self.pressed_at = None;
            return Some(MatcherEvent::Released);
        }

        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum TestKey {
        Insert,
        RightAlt,
        LeftCtrl,
        LeftShift,
        RightShift,
        Esc,
        KeyC,
    }

    impl TestKey {
        fn is_modifier(self) -> bool {
            matches!(
                self,
                TestKey::RightAlt | TestKey::LeftCtrl | TestKey::LeftShift | TestKey::RightShift
            )
        }
    }

    fn base_config() -> MatcherConfig<TestKey> {
        MatcherConfig {
            target_keys: vec![TestKey::Insert, TestKey::RightAlt],
            modifier_keys: Vec::new(),
            cancel_key: None,
            model_modifier: None,
            secondary_model: None,
            profile_modifiers: Vec::new(),
            cancel_on_other_key: false,
            debounce: DEFAULT_DEBOUNCE,
        }
    }

    #[test]
    fn ptt_tracks_active_key_and_ignores_other_configured_hotkey() {
        let mut m = MacosHotkeyMatcher::new(base_config());
        let t0 = Instant::now();
        let ms = |n| t0 + Duration::from_millis(n);

        // Primary key starts recording
        assert_eq!(
            m.on_key_press(TestKey::Insert, t0, true, TestKey::Insert.is_modifier()),
            Some(MatcherEvent::Pressed {
                model_override: None,
                profile_override: None,
            })
        );
        assert_eq!(m.active_key(), Some(TestKey::Insert));

        // Pressing secondary hotkey while primary is held is ignored
        assert_eq!(
            m.on_key_press(
                TestKey::RightAlt,
                ms(200),
                true,
                TestKey::RightAlt.is_modifier()
            ),
            None
        );
        assert_eq!(m.active_key(), Some(TestKey::Insert));

        // Releasing secondary hotkey does NOT stop recording
        assert_eq!(m.on_key_release(TestKey::RightAlt), None);
        assert_eq!(m.active_key(), Some(TestKey::Insert));

        // Releasing primary (active) key stops recording
        assert_eq!(
            m.on_key_release(TestKey::Insert),
            Some(MatcherEvent::Released)
        );
        assert_eq!(m.active_key(), None);
    }

    #[test]
    fn ptt_secondary_key_can_start_and_stop_recording() {
        let mut m = MacosHotkeyMatcher::new(base_config());
        let t0 = Instant::now();
        let ms = |n| t0 + Duration::from_millis(n);

        assert_eq!(
            m.on_key_press(TestKey::RightAlt, t0, true, TestKey::RightAlt.is_modifier()),
            Some(MatcherEvent::Pressed {
                model_override: None,
                profile_override: None,
            })
        );
        assert_eq!(m.active_key(), Some(TestKey::RightAlt));

        // Primary key pressed and released while secondary is held: ignored
        assert_eq!(
            m.on_key_press(
                TestKey::Insert,
                ms(200),
                true,
                TestKey::Insert.is_modifier()
            ),
            None
        );
        assert_eq!(m.on_key_release(TestKey::Insert), None);

        // Releasing secondary key stops recording
        assert_eq!(
            m.on_key_release(TestKey::RightAlt),
            Some(MatcherEvent::Released)
        );
    }

    #[test]
    fn toggle_sequence_works_across_different_configured_keys() {
        let mut m = MacosHotkeyMatcher::new(base_config());
        let t0 = Instant::now();
        let ms = |n| t0 + Duration::from_millis(n);

        // Tap Insert to start (in toggle mode daemon starts on Pressed, ignores Released)
        assert!(matches!(
            m.on_key_press(TestKey::Insert, t0, true, false),
            Some(MatcherEvent::Pressed { .. })
        ));
        assert_eq!(
            m.on_key_release(TestKey::Insert),
            Some(MatcherEvent::Released)
        );

        // Tap RightAlt after debounce to stop
        assert!(matches!(
            m.on_key_press(TestKey::RightAlt, ms(250), true, true),
            Some(MatcherEvent::Pressed { .. })
        ));
        assert_eq!(
            m.on_key_release(TestKey::RightAlt),
            Some(MatcherEvent::Released)
        );
    }

    #[test]
    fn rapid_press_release_never_drops_second_release() {
        let mut m = MacosHotkeyMatcher::new(base_config());
        let t0 = Instant::now();
        let ms = |n| t0 + Duration::from_millis(n);

        // Press at 0ms, release at 60ms
        assert!(matches!(
            m.on_key_press(TestKey::Insert, t0, true, false),
            Some(MatcherEvent::Pressed { .. })
        ));
        assert_eq!(
            m.on_key_release(TestKey::Insert),
            Some(MatcherEvent::Released)
        );

        // Press secondary key at 105ms (>100ms after last press), release at 120ms (<100ms after last release)
        assert!(matches!(
            m.on_key_press(TestKey::RightAlt, ms(105), true, true),
            Some(MatcherEvent::Pressed { .. })
        ));
        assert_eq!(
            m.on_key_release(TestKey::RightAlt),
            Some(MatcherEvent::Released)
        );
        assert_eq!(m.active_key(), None);
    }

    #[test]
    fn modifiers_model_and_profile_modifiers_apply_to_secondary_key() {
        let mut cfg = base_config();
        cfg.modifier_keys = vec![TestKey::LeftCtrl];
        cfg.model_modifier = Some(TestKey::LeftShift);
        cfg.secondary_model = Some("large-v3-turbo".to_string());
        cfg.profile_modifiers = vec![(TestKey::RightShift, "formal".to_string())];
        let mut m = MacosHotkeyMatcher::new(cfg);
        let t0 = Instant::now();
        let ms = |n| t0 + Duration::from_millis(n);

        // Secondary key without required modifier is ignored
        assert_eq!(m.on_key_press(TestKey::RightAlt, t0, true, true), None);

        // Hold required modifier + model modifier + profile modifier, then press secondary key
        assert_eq!(m.on_key_press(TestKey::LeftCtrl, ms(50), true, true), None);
        assert_eq!(m.on_key_press(TestKey::LeftShift, ms(60), true, true), None);
        assert_eq!(
            m.on_key_press(TestKey::RightShift, ms(70), true, true),
            None
        );
        assert_eq!(
            m.on_key_press(TestKey::RightAlt, ms(150), true, true),
            Some(MatcherEvent::Pressed {
                model_override: Some("large-v3-turbo".to_string()),
                profile_override: Some("formal".to_string()),
            })
        );

        // Releasing required modifier first does not drop the subsequent release of RightAlt
        assert_eq!(m.on_key_release(TestKey::LeftCtrl), None);
        assert_eq!(
            m.on_key_release(TestKey::RightAlt),
            Some(MatcherEvent::Released)
        );
    }

    #[test]
    fn cancel_key_and_cancel_on_other_key_apply_to_secondary_key() {
        let mut cfg = base_config();
        cfg.cancel_key = Some(TestKey::Esc);
        cfg.cancel_on_other_key = true;
        let mut m = MacosHotkeyMatcher::new(cfg);
        let t0 = Instant::now();
        let ms = |n| t0 + Duration::from_millis(n);

        // Start with secondary key
        assert!(matches!(
            m.on_key_press(TestKey::RightAlt, t0, true, true),
            Some(MatcherEvent::Pressed { .. })
        ));

        // Pressing primary hotkey within 500ms does NOT trigger cancel_on_other_key
        assert_eq!(m.on_key_press(TestKey::Insert, ms(100), true, false), None);
        assert_eq!(m.active_key(), Some(TestKey::RightAlt));

        // Pressing regular key C within 500ms triggers cancel_on_other_key
        assert_eq!(
            m.on_key_press(TestKey::KeyC, ms(200), true, false),
            Some(MatcherEvent::Cancel)
        );
        assert_eq!(m.active_key(), None);
        assert_eq!(m.on_key_release(TestKey::RightAlt), None);

        // Start again with secondary key, then press cancel_key (Esc)
        assert!(matches!(
            m.on_key_press(TestKey::RightAlt, ms(400), true, true),
            Some(MatcherEvent::Pressed { .. })
        ));
        assert_eq!(
            m.on_key_press(TestKey::Esc, ms(500), true, false),
            Some(MatcherEvent::Cancel)
        );
        // Key repeat on still-held secondary key does NOT restart recording
        assert_eq!(m.on_key_press(TestKey::RightAlt, ms(700), true, true), None);
    }

    #[test]
    fn console_focus_gates_presses_and_cancel_but_not_release() {
        let mut cfg = base_config();
        cfg.cancel_key = Some(TestKey::Esc);
        let mut m = MacosHotkeyMatcher::new(cfg);
        let t0 = Instant::now();
        let ms = |n| t0 + Duration::from_millis(n);

        // Inactive console session cannot start or cancel
        assert_eq!(m.on_key_press(TestKey::RightAlt, t0, false, true), None);
        assert_eq!(m.on_key_press(TestKey::Esc, ms(150), false, false), None);

        // Active session starts on secondary key
        assert!(matches!(
            m.on_key_press(TestKey::RightAlt, ms(300), true, true),
            Some(MatcherEvent::Pressed { .. })
        ));

        // Release still stops recording even if session is no longer active
        assert_eq!(
            m.on_key_release(TestKey::RightAlt),
            Some(MatcherEvent::Released)
        );
    }
}
