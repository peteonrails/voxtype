//! Install commands for the distribution voxtype is running on.
//!
//! A fix that names a package manager has to name this machine's: a
//! Fedora user told to run `sudo pacman -S ydotool` has no next step. The
//! distro family comes from `ID` and `ID_LIKE` in `/etc/os-release`, so
//! derivatives (Manjaro, CachyOS, Ubuntu, Rocky, openSUSE Tumbleweed) get
//! their parent's command. Anything unrecognised gets a neutral hint.

/// Distro families with a package manager voxtype knows how to name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Distro {
    Arch,
    Debian,
    Fedora,
    FedoraAtomic,
    Suse,
    NixOs,
}

fn os_release_value(os_release: &str, key: &str) -> Option<String> {
    os_release.lines().find_map(|line| {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            return None;
        }
        let (k, v) = line.split_once('=')?;
        if k.trim() == key {
            Some(v.trim().trim_matches(['"', '\'']).trim().to_string())
        } else {
            None
        }
    })
}

/// Whether the contents of `/etc/os-release` identify an ostree / bootc /
/// Fedora Atomic desktop image (Silverblue, Kinoite, Sericea, Onyx,
/// Sway/Budgie/COSMIC Atomic, Bluefin, Bazzite, Aurora, or any image with a
/// non-empty `OSTREE_VERSION`).
pub fn is_atomic_os_release(os_release: &str) -> bool {
    const ATOMIC_IDS: &[&str] = &["bluefin", "bazzite", "aurora"];
    const ATOMIC_VARIANTS: &[&str] = &[
        "silverblue",
        "kinoite",
        "sericea",
        "onyx",
        "sway-atomic",
        "budgie-atomic",
        "cosmic-atomic",
        "bluefin",
        "bazzite",
        "aurora",
    ];

    if let Some(id) = os_release_value(os_release, "ID") {
        let lower = id.to_lowercase();
        if ATOMIC_IDS.contains(&lower.as_str()) {
            return true;
        }
    }
    if let Some(variant) = os_release_value(os_release, "VARIANT_ID") {
        let lower = variant.to_lowercase();
        if ATOMIC_VARIANTS.contains(&lower.as_str()) {
            return true;
        }
    }
    os_release_value(os_release, "OSTREE_VERSION").is_some_and(|v| !v.is_empty())
}

/// Whether the running host is an immutable ostree/bootc system.
pub fn is_immutable() -> bool {
    std::path::Path::new("/run/ostree-booted").exists()
        || std::fs::read_to_string("/etc/os-release")
            .ok()
            .is_some_and(|text| is_atomic_os_release(&text))
}

impl Distro {
    /// The family named by `ID`, `ID_LIKE`, or atomic/ostree markers in the
    /// contents of `/etc/os-release`, or `None` when none is recognised.
    pub fn from_os_release(os_release: &str) -> Option<Self> {
        if is_atomic_os_release(os_release) {
            return Some(Self::FedoraAtomic);
        }

        let ids: Vec<String> = os_release
            .lines()
            .filter_map(|l| {
                l.strip_prefix("ID=")
                    .or_else(|| l.strip_prefix("ID_LIKE="))
                    .map(|v| v.trim().trim_matches(['"', '\'']).to_lowercase())
            })
            .flat_map(|v| v.split_whitespace().map(str::to_string).collect::<Vec<_>>())
            .collect();
        let has = |id: &str| ids.iter().any(|i| i == id);
        if has("arch") {
            Some(Self::Arch)
        } else if has("debian") || has("ubuntu") {
            Some(Self::Debian)
        } else if has("fedora") || has("rhel") {
            Some(Self::Fedora)
        } else if has("suse") || has("opensuse") {
            Some(Self::Suse)
        } else if has("nixos") {
            Some(Self::NixOs)
        } else {
            None
        }
    }

    /// Resolve the distro family from `/etc/os-release` plus whether
    /// `/run/ostree-booted` exists on the host.
    pub fn from_os_release_with_ostree(os_release: &str, ostree_booted: bool) -> Option<Self> {
        if is_atomic_os_release(os_release) {
            return Some(Self::FedoraAtomic);
        }
        match Self::from_os_release(os_release) {
            Some(Self::Fedora) if ostree_booted => Some(Self::FedoraAtomic),
            other => other,
        }
    }

    /// This machine's family, from `/etc/os-release` and `/run/ostree-booted`.
    pub fn current() -> Option<Self> {
        let ostree_booted = std::path::Path::new("/run/ostree-booted").exists();
        std::fs::read_to_string("/etc/os-release")
            .ok()
            .and_then(|text| Self::from_os_release_with_ostree(&text, ostree_booted))
    }
}

/// One package's name in each family, for packages that are not called the
/// same everywhere. `other` names it in the neutral hint and on NixOS.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Package<'a> {
    pub arch: &'a str,
    pub debian: &'a str,
    pub fedora: &'a str,
    pub suse: &'a str,
    pub other: &'a str,
}

impl<'a> Package<'a> {
    /// A package with the same name in every family.
    pub const fn same(name: &'a str) -> Self {
        Self {
            arch: name,
            debian: name,
            fedora: name,
            suse: name,
            other: name,
        }
    }
}

/// The command that installs `package` on `distro`, or a neutral
/// "install X with your package manager" when the distro is unknown.
pub fn install_command(distro: Option<Distro>, package: &Package) -> String {
    match distro {
        Some(Distro::Arch) => format!("sudo pacman -S {}", package.arch),
        Some(Distro::Debian) => format!("sudo apt install {}", package.debian),
        Some(Distro::Fedora) => format!("sudo dnf install {}", package.fedora),
        Some(Distro::FedoraAtomic) => format!("rpm-ostree install {}", package.fedora),
        Some(Distro::Suse) => format!("sudo zypper install {}", package.suse),
        Some(Distro::NixOs) => format!("add {} to environment.systemPackages", package.other),
        None => format!("install {} with your package manager", package.other),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FEDORA: &str = "NAME=\"Fedora Linux\"\nID=fedora\nVERSION_ID=44\n";
    const SILVERBLUE: &str =
        "NAME=\"Fedora Linux\"\nID=fedora\nVERSION_ID=41\nVARIANT_ID=silverblue\n";
    const KINOITE: &str = "NAME=\"Fedora Linux\"\nID=fedora\nVARIANT_ID=\"kinoite\"\n";
    const BLUEFIN: &str = "NAME=\"Bluefin\"\nID=bluefin\nID_LIKE=\"fedora\"\nVARIANT_ID=silverblue\nOSTREE_VERSION='41.20250101.0'\n";
    const BAZZITE_NO_ID_LIKE: &str = "NAME=\"Bazzite\"\nID=bazzite\nVERSION_ID=41\n";
    const AURORA: &str = "NAME=\"Aurora\"\nID=aurora\nID_LIKE=\"fedora\"\n";
    const OSTREE_ONLY: &str = "NAME=\"Custom Atomic\"\nID=fedora\nOSTREE_VERSION=42.1\n";
    const ROCKY: &str = "ID=\"rocky\"\nID_LIKE=\"rhel centos fedora\"\n";
    const CACHY: &str = "NAME=\"CachyOS Linux\"\nID=cachyos\nID_LIKE=arch\n";
    const UBUNTU: &str = "ID=ubuntu\nID_LIKE=debian\n";
    const TUMBLEWEED: &str = "ID=\"opensuse-tumbleweed\"\nID_LIKE=\"opensuse suse\"\n";
    const NIXOS: &str = "ID=nixos\n";
    const GENTOO: &str = "ID=gentoo\n";

    #[test]
    fn families_come_from_id_and_id_like() {
        assert_eq!(Distro::from_os_release(FEDORA), Some(Distro::Fedora));
        assert_eq!(Distro::from_os_release(ROCKY), Some(Distro::Fedora));
        assert_eq!(Distro::from_os_release(CACHY), Some(Distro::Arch));
        assert_eq!(Distro::from_os_release(UBUNTU), Some(Distro::Debian));
        assert_eq!(Distro::from_os_release(TUMBLEWEED), Some(Distro::Suse));
        assert_eq!(Distro::from_os_release(NIXOS), Some(Distro::NixOs));
        assert_eq!(Distro::from_os_release(GENTOO), None);
        assert_eq!(Distro::from_os_release(""), None);
    }

    #[test]
    fn atomic_distros_detected_from_os_release_and_ostree() {
        assert!(is_atomic_os_release(SILVERBLUE));
        assert!(is_atomic_os_release(KINOITE));
        assert!(is_atomic_os_release(BLUEFIN));
        assert!(is_atomic_os_release(BAZZITE_NO_ID_LIKE));
        assert!(is_atomic_os_release(AURORA));
        assert!(is_atomic_os_release(OSTREE_ONLY));
        assert!(!is_atomic_os_release(FEDORA));
        assert!(!is_atomic_os_release("ID=fedora\nOSTREE_VERSION=\"\"\n"));

        assert_eq!(
            Distro::from_os_release(SILVERBLUE),
            Some(Distro::FedoraAtomic)
        );
        assert_eq!(Distro::from_os_release(KINOITE), Some(Distro::FedoraAtomic));
        assert_eq!(Distro::from_os_release(BLUEFIN), Some(Distro::FedoraAtomic));
        assert_eq!(
            Distro::from_os_release(BAZZITE_NO_ID_LIKE),
            Some(Distro::FedoraAtomic)
        );
        assert_eq!(Distro::from_os_release(AURORA), Some(Distro::FedoraAtomic));
        assert_eq!(
            Distro::from_os_release(OSTREE_ONLY),
            Some(Distro::FedoraAtomic)
        );

        // Plain Fedora stays Fedora without ostree, and upgrades to FedoraAtomic with ostree.
        assert_eq!(
            Distro::from_os_release_with_ostree(FEDORA, false),
            Some(Distro::Fedora)
        );
        assert_eq!(
            Distro::from_os_release_with_ostree(FEDORA, true),
            Some(Distro::FedoraAtomic)
        );
        // Non-Fedora ostree systems stay their distro family.
        assert_eq!(
            Distro::from_os_release_with_ostree(CACHY, true),
            Some(Distro::Arch)
        );
    }

    #[test]
    fn each_family_gets_its_own_package_manager() {
        let ydotool = Package::same("ydotool");
        let cases = [
            (Some(Distro::Arch), "sudo pacman -S ydotool"),
            (Some(Distro::Debian), "sudo apt install ydotool"),
            (Some(Distro::Fedora), "sudo dnf install ydotool"),
            (Some(Distro::FedoraAtomic), "rpm-ostree install ydotool"),
            (Some(Distro::Suse), "sudo zypper install ydotool"),
            (
                Some(Distro::NixOs),
                "add ydotool to environment.systemPackages",
            ),
            (None, "install ydotool with your package manager"),
        ];
        for (distro, expected) in cases {
            assert_eq!(install_command(distro, &ydotool), expected);
        }
    }

    #[test]
    fn package_names_follow_the_family() {
        let libnotify = Package {
            arch: "libnotify",
            debian: "libnotify-bin",
            fedora: "libnotify",
            suse: "libnotify-tools",
            other: "libnotify",
        };
        assert_eq!(
            install_command(Some(Distro::Debian), &libnotify),
            "sudo apt install libnotify-bin"
        );
        assert_eq!(
            install_command(Some(Distro::FedoraAtomic), &libnotify),
            "rpm-ostree install libnotify"
        );
        assert_eq!(
            install_command(Some(Distro::Suse), &libnotify),
            "sudo zypper install libnotify-tools"
        );
    }
}
