//! Why a row has no remove button. Decided by rule, never by asking: the reasons
//! are checked in a fixed order and the first one that applies is shown.

use std::collections::BTreeSet;

pub const LUNARIS_ITSELF: &str = "Lunaris itself. Remove it the way you installed it";
pub const CLOSE_FIRST: &str = "Close it first";
pub const NEEDED_BY_OTHERS: &str = "Other installed software needs this";
pub const BASE_SYSTEM: &str = "Part of the base system";
pub const DESKTOP_IN_USE: &str = "The desktop is using this right now";
pub const SYSTEM_NEEDS: &str = "The system needs this to start and run";
pub const MANAGED_BY_STEAM: &str = "Managed by Steam — remove it there";

/// Packages the system needs, by exact name.
pub const SYSTEM_NAMES: &[&str] = &[
    "linux", "linux-lts", "linux-zen", "linux-hardened", "linux-headers", "linux-lts-headers", "linux-zen-headers", "linux-hardened-headers", "linux-api-headers",
    "amd-ucode", "intel-ucode", "grub", "efibootmgr", "pacman", "pacman-contrib", "pacman-mirrorlist", "cachyos-keyring", "cachyos-settings", "cachyos-hooks",
    "cachyos-rate-mirrors", "chwd", "glibc", "bash", "zsh", "sudo", "coreutils", "util-linux", "filesystem", "hyprland", "mesa", "nvidia", "nvidia-dkms",
    "nvidia-utils", "lib32-nvidia-utils", "vulkan-icd-loader", "networkmanager", "iwd", "wpa_supplicant", "pipewire", "pipewire-pulse", "wireplumber", "snapper",
    "snap-pac", "btrfs-progs", "cryptsetup", "webkit2gtk-4.1", "gtk3", "dbus", "dbus-broker", "sof-firmware",
    "cachyos-v3-mirrorlist", "cachyos-v4-mirrorlist", "cachyos-snapper-support", "libva-nvidia-driver",
    // Anything that provides the password-prompt agent of the desktop.
    "polkit-gnome", "polkit-kde-agent", "lxqt-policykit", "mate-polkit", "hyprpolkitagent",
];

/// Packages the system needs, by the start of the name: the name itself or the name and a dash
/// (`systemd`, `systemd-libs`, never `systemdgenie`); an entry that ends in a dash is a plain prefix.
pub const SYSTEM_PREFIXES: &[&str] = &[
    "linux-cachyos", "linux-firmware", "limine", "systemd", "archlinux-keyring", "cachyos-mirrorlist", "polkit", "greetd", "hyprland-", "xdg-desktop-portal",
    "quickshell", "nvidia-open", "mkinitcpio", "dracut", "webkit2gtk",
];

/// "The system needs this" by name: the exact names and the prefixes above.
pub fn system_needs(pkg: &str) -> bool {
    SYSTEM_NAMES.contains(&pkg) || SYSTEM_PREFIXES.iter().any(|p| if p.ends_with('-') { pkg.starts_with(p) } else { pkg == *p || pkg.strip_prefix(p).is_some_and(|rest| rest.starts_with('-')) })
}

/// The package rules, in order: something installed needs it, the base set,
/// the running desktop, the fixed list. (Lunaris itself and "running now" come
/// first; see `lock_reason`.) Only ever asked about packages.
pub fn protected_reason(pkg: &str, required_by: &[String], base: &BTreeSet<String>, desktop_pkgs: &BTreeSet<String>) -> Option<&'static str> {
    if !required_by.is_empty() {
        Some(NEEDED_BY_OTHERS)
    } else if base.contains(pkg) {
        Some(BASE_SYSTEM)
    } else if desktop_pkgs.contains(pkg) {
        Some(DESKTOP_IN_USE)
    } else if system_needs(pkg) {
        Some(SYSTEM_NEEDS)
    } else {
        None
    }
}

/// The whole order for one row: Lunaris itself, running now, then the package rules.
pub fn lock_reason(is_lunaris: bool, running: bool, package_rule: Option<&'static str>) -> Option<String> {
    if is_lunaris {
        Some(LUNARIS_ITSELF.to_string())
    } else if running {
        Some(CLOSE_FIRST.to_string())
    } else {
        package_rule.map(str::to_string)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(v: &[&str]) -> BTreeSet<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn every_rule_in_order() {
        let none = BTreeSet::new();
        let by = vec!["example-editor".to_string()];
        // each rule alone
        assert_eq!(protected_reason("example-lib", &by, &none, &none), Some(NEEDED_BY_OTHERS));
        assert_eq!(protected_reason("example-base", &[], &set(&["example-base"]), &none), Some(BASE_SYSTEM));
        assert_eq!(protected_reason("example-wm", &[], &none, &set(&["example-wm"])), Some(DESKTOP_IN_USE));
        assert_eq!(protected_reason("sudo", &[], &none, &none), Some(SYSTEM_NEEDS));
        assert_eq!(protected_reason("example-editor", &[], &none, &none), None);
        // all at once: the first reason in the list wins
        assert_eq!(protected_reason("sudo", &by, &set(&["sudo"]), &set(&["sudo"])), Some(NEEDED_BY_OTHERS));
        assert_eq!(protected_reason("sudo", &[], &set(&["sudo"]), &set(&["sudo"])), Some(BASE_SYSTEM));
        assert_eq!(protected_reason("sudo", &[], &none, &set(&["sudo"])), Some(DESKTOP_IN_USE));
        // Lunaris and "running now" come before everything
        assert_eq!(lock_reason(true, true, Some(SYSTEM_NEEDS)).as_deref(), Some(LUNARIS_ITSELF));
        assert_eq!(lock_reason(false, true, Some(SYSTEM_NEEDS)).as_deref(), Some(CLOSE_FIRST));
        assert_eq!(lock_reason(false, false, Some(SYSTEM_NEEDS)).as_deref(), Some(SYSTEM_NEEDS));
        assert_eq!(lock_reason(false, false, None), None);
    }

    #[test]
    fn the_fixed_list_matches_names_and_prefixes() {
        for p in [
            "linux", "linux-lts", "linux-zen", "linux-hardened", "linux-headers", "linux-lts-headers", "linux-zen-headers", "linux-hardened-headers", "linux-cachyos", "linux-cachyos-headers",
            "linux-cachyos-lts", "linux-cachyos-nvidia-open", "linux-firmware", "linux-firmware-nvidia", "linux-api-headers", "amd-ucode", "intel-ucode", "limine", "limine-snapper-sync",
            "grub", "efibootmgr", "systemd", "systemd-libs", "systemd-sysvcompat", "pacman", "pacman-contrib", "pacman-mirrorlist", "archlinux-keyring", "cachyos-keyring",
            "cachyos-mirrorlist", "cachyos-settings", "cachyos-hooks", "cachyos-rate-mirrors", "chwd", "glibc", "bash", "zsh", "sudo", "coreutils", "util-linux",
            "filesystem", "polkit", "polkit-gnome", "greetd", "greetd-tuigreet", "hyprland", "hyprland-guiutils", "xdg-desktop-portal", "xdg-desktop-portal-hyprland", "quickshell",
            "mesa", "nvidia", "nvidia-dkms", "nvidia-open", "nvidia-open-dkms", "nvidia-utils", "lib32-nvidia-utils", "vulkan-icd-loader", "networkmanager", "iwd", "wpa_supplicant",
            "pipewire", "pipewire-pulse", "wireplumber", "snapper", "snap-pac", "btrfs-progs", "cryptsetup", "mkinitcpio", "mkinitcpio-busybox", "dracut", "webkit2gtk-4.1", "gtk3",
            "dbus", "dbus-broker", "sof-firmware", "webkit2gtk", "webkit2gtk-5.0",
            "hyprpolkitagent", "cachyos-snapper-support", "libva-nvidia-driver", "cachyos-v3-mirrorlist", "cachyos-v4-mirrorlist", "polkit-gnome", "polkit-kde-agent", "lxqt-policykit", "mate-polkit",
        ] {
            assert!(system_needs(p), "{p} should be on the list");
        }
        for p in [
            "linux-wallpaperengine-git", "nvidia-settings", "cachyos-hello", "cachyos-wallpapers", "cachyos-kernel-manager", "cachyos-packageinstaller", "example-editor", "firefox",
            "linuxlogo", "linux-steam-integration", "mesa-demos", "lib32-mesa", "bashtop", "gtk4", "nvtop", "sudoku", "kitty", "hyprlock", "hyprpaper", "limitless",
            "pipewire-jack", "dbus-python", "systemdgenie", "polkitqt", "polkitdoc", "greetdx", "limineish", "quickshellx", "dracutx", "webkit2gtkfoo", "sof-firmware-extra", "nvidia-openxx",
            "mkinitcpiox", "xdg-desktop-portalx", "linux-firmwarex", "cachyos-v3-mirrorlistx", "libva-nvidia-driverx", "hyprpolkitagentx", "libva-utils",
        ] {
            assert!(!system_needs(p), "{p} should not be on the list");
        }
        assert!(!system_needs("linux-wallpaperengine-git") && !system_needs("nvidia-settings") && !system_needs("cachyos-hello"));
    }
}
