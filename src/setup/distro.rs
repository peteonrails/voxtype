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
    Suse,
    NixOs,
}

impl Distro {
    /// The family named by `ID` or `ID_LIKE` in the contents of
    /// `/etc/os-release`, or `None` when neither is recognised.
    pub fn from_os_release(os_release: &str) -> Option<Self> {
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

    /// This machine's family, from `/etc/os-release`.
    pub fn current() -> Option<Self> {
        std::fs::read_to_string("/etc/os-release")
            .ok()
            .and_then(|text| Self::from_os_release(&text))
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
        Some(Distro::Suse) => format!("sudo zypper install {}", package.suse),
        Some(Distro::NixOs) => format!("add {} to environment.systemPackages", package.other),
        None => format!("install {} with your package manager", package.other),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FEDORA: &str = "NAME=\"Fedora Linux\"\nID=fedora\nVERSION_ID=44\n";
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
    fn each_family_gets_its_own_package_manager() {
        let ydotool = Package::same("ydotool");
        let cases = [
            (Some(Distro::Arch), "sudo pacman -S ydotool"),
            (Some(Distro::Debian), "sudo apt install ydotool"),
            (Some(Distro::Fedora), "sudo dnf install ydotool"),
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
            install_command(Some(Distro::Suse), &libnotify),
            "sudo zypper install libnotify-tools"
        );
    }
}
