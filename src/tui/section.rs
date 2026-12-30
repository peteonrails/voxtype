//! The pages listed down the left side.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Section {
    Basics,
    Health,
    Engine,
    Cloud,
    Hotkey,
    Audio,
    Output,
    Text,
    Vad,
    Meeting,
    History,
    Notifications,
    Osd,
    Waybar,
    Advanced,
    Build,
}

impl Section {
    /// Page order: the essentials, then the path a dictation takes, then the
    /// status around it, then everything else.
    pub const ALL: &'static [Section] = &[
        Section::Basics,
        Section::Health,
        Section::Engine,
        Section::Cloud,
        Section::Hotkey,
        Section::Audio,
        Section::Vad,
        Section::Output,
        Section::Text,
        Section::Notifications,
        Section::Osd,
        Section::Waybar,
        Section::Meeting,
        Section::History,
        Section::Advanced,
        Section::Build,
    ];

    /// The page's name, in the list and on its pane.
    pub const fn label(self) -> &'static str {
        match self {
            Section::Basics => "Basics",
            Section::Health => "Health",
            Section::Engine => "Local",
            Section::Cloud => "Cloud",
            Section::Hotkey => "Hotkey",
            Section::Audio => "Audio",
            Section::Output => "Output",
            Section::Text => "Text cleanup",
            Section::Vad => "Voice detection",
            Section::Meeting => "Meeting",
            Section::History => "History",
            Section::Notifications => "Notifications",
            Section::Osd => "On-screen display",
            Section::Waybar => "Status",
            Section::Advanced => "Advanced",
            Section::Build => "Build",
        }
    }

    /// Pages in the same group sit together in the list; a blank line
    /// separates groups.
    pub const fn group(self) -> u8 {
        match self {
            Section::Basics | Section::Health => 0,
            Section::Engine
            | Section::Cloud
            | Section::Hotkey
            | Section::Audio
            | Section::Vad
            | Section::Output
            | Section::Text => 1,
            Section::Notifications | Section::Osd | Section::Waybar => 2,
            Section::Meeting | Section::History | Section::Advanced | Section::Build => 3,
        }
    }

    /// What the page covers, shown under `?`.
    pub const fn summary(self) -> &'static str {
        match self {
            Section::Basics => "The settings most people change",
            Section::Health => "Configuration advisor and health suggestions",
            Section::Engine => "VoxASR local models, language and tuning",
            Section::Cloud => "Cloud providers and API keys",
            Section::Hotkey => "Listener, hotkey, mode, cancel key",
            Section::Audio => "Microphone, recording limit, media, sounds",
            Section::Vad => "Skipping silence before transcription",
            Section::Output => "How text reaches the focused window",
            Section::Text => "Cleanup, spoken punctuation and replacements",
            Section::Notifications => "Desktop notifications",
            Section::Osd => "The overlay shown while recording",
            Section::Waybar => "Tray icon and Waybar icons",
            Section::Meeting => "Meeting transcription",
            Section::History => "Dictation history and its privacy",
            Section::Advanced => "Eager processing, GPU device, streaming",
            Section::Build => "Single-binary runtime, GPU/SIMD, and 1.x cleanup",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The list puts a blank line wherever the group changes, so a group
    /// split across two runs would be drawn as two groups.
    #[test]
    fn each_group_is_one_contiguous_run() {
        let mut seen: Vec<u8> = Vec::new();
        for section in Section::ALL {
            let group = section.group();
            if seen.last() != Some(&group) {
                assert!(!seen.contains(&group), "group {group} appears twice");
                seen.push(group);
            }
        }
    }

    #[test]
    fn every_page_is_listed_once() {
        for (i, a) in Section::ALL.iter().enumerate() {
            for b in &Section::ALL[i + 1..] {
                assert_ne!(a, b);
            }
        }
        assert_eq!(Section::ALL.len(), 16);
    }

    #[test]
    fn history_configurator_has_a_discoverable_section() {
        assert!(
            Section::ALL
                .iter()
                .any(|section| section.label() == "History"),
            "History collection/privacy settings need their own configurator page"
        );
    }

    /// `voxtype config schema` groups keys under the page that shows them,
    /// so every schema section must be a page here, in the same order.
    #[test]
    fn schema_sections_are_the_pages_in_list_order() {
        let pages: Vec<&str> = Section::ALL
            .iter()
            .filter(|s| !matches!(s, Section::Basics | Section::Health | Section::Build))
            .map(|s| s.label())
            .collect();
        assert_eq!(pages, crate::config::schema::SECTIONS);
    }
}
