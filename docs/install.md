# Lunaris: install and uninstall in detail

## Requirements

- **An Arch-based Linux system** (Arch, CachyOS, EndeavourOS and the like). Apps, updates and package clean-up speak to `pacman`; the rest works on any Linux desktop, but nothing else has been tried.
- **A system tray** in your desktop or bar (the standard "status notifier" kind) is best. Without one Lunaris still works: closing the window asks once whether to keep running or quit.
- **Fonts, for the look in the pictures:** Cormorant Garamond and Manrope installed on your system. Without them Lunaris falls back to your system's fonts and works the same.
- **To build it:** Rust 1.95 or newer plus WebKitGTK 4.1 and GTK 3. On Arch: `rust`, `webkit2gtk-4.1`, `gtk3` and `base-devel`.

Lunaris has been developed and used on one Arch-based desktop with Hyprland. Expect rough edges elsewhere, and please open an issue when you find one.

### Optional tools

Lunaris works without any of these, and says so on the page that needs one: `pacman-contrib` (`checkupdates`, for update checks), `ss` from iproute2 (Network), udisks2 (drive health, self-tests, mount and unmount), btrfs-progs (starting and stopping a check of the files on a Btrfs drive; the results are read from the system's log), `hyprctl` (game sessions; it stays off without Hyprland) and MangoHud (the in-game overlay and frame-rate history; Lunaris only writes its per-game settings file and reads its finished logs, it never starts MangoHud), UPower (the batteries of Bluetooth headsets, speakers and phones) and HeadsetControl (the battery of many wireless headsets that use their own USB dongle; Lunaris only asks how full it is), and gvfs or trash-cli (either one empties the trash). Two fonts give it its look and are not bundled: **Cormorant Garamond** (headings) and **Manrope** (everything else). Without them a fallback font is used; `packaging/install.sh` prints a note when either is missing.

## Install

There are two ways. Use one of them, not both: with both, your launcher starts the copy in your home folder.

**For you only**, in your home folder (nothing needs administrator rights):

    git clone https://github.com/akiranai/Lunaris.git
    cd Lunaris
    packaging/install.sh

It first looks for what the build needs (Rust 1.95 or newer with cargo, a C compiler, pkg-config, WebKitGTK 4.1 and GTK 3) and names everything that is missing in one message, with the command for Arch-based systems. Then it builds Lunaris and adds the program, alert sounds, icons and a launcher entry. On a first install it also makes Lunaris start hidden in the tray when you log in; you can turn that off in Settings ("Start with the PC"), and a later re-install will respect your choice. It says so when no tray is running on your desktop.

Installed files:

- `~/.local/bin/lunaris`
- `~/.local/share/lunaris/sounds/`
- `~/.local/share/icons/hicolor/` (the icons)
- `~/.local/share/applications/lunaris.desktop`
- `~/.config/autostart/lunaris.desktop` (only while "Start with the PC" is on)

**As a package**, on Arch-based systems:

    cd packaging && makepkg -si

This builds the version that `packaging/PKGBUILD` names, once it is released at https://github.com/akiranai/Lunaris/releases (before that, use `install.sh`), and installs it for everyone on the PC, under `/usr`. A package does not touch anyone's home folder, so Lunaris starts with the PC only after you switch that on in Settings. If you used `install.sh` before, run `packaging/uninstall.sh` first; your settings and history are kept, and "Start with the PC" has to be switched on again.

## Uninstall

A package is removed like any other (`sudo pacman -R lunaris`). For the copy in your home folder:

    packaging/uninstall.sh

It lists exactly which files it will remove, asks "y/N" (the default is No), and removes only those files. If Lunaris is running, quit it first (Settings, or the tray menu). Your settings, the action log and the state folder are kept.

It then lists the per-game MangoHud files Lunaris wrote (in `~/.config/MangoHud/`, only regular files with a single name whose first line is Lunaris's marker, and only when that folder is a real folder) and asks again, default No. While they stay, those games keep the overlay and keep writing frame-rate logs (up to about 40 MB per play session) that nothing reads or cleans any more. Your own `MangoHud.conf` and any file without the marker are never listed or touched. The state folder is named at the end, with what it holds, so you can delete it yourself.

## Troubleshooting

- **A headset shows no battery although HeadsetControl is installed.** Switch the headset on, then unplug its dongle and plug it in again: the tool's permission rules apply only from then on. Some dongles (HyperX Cloud III S Wireless) also need one extra Linux setting; HeadsetControl's README has a note about it.
- **Motion looks like 60 frames a second on a faster screen.** On NVIDIA, WebKitGTK (the engine Lunaris draws with) cannot read the screen's refresh signal and paces itself with a fixed 60 Hz timer (`webkit://gpu` in a WebKitGTK browser shows "VBlank type: Timer, 60Hz"); no setting changes it. Everything that moves in Lunaris (the sky, page turns, rolling numbers, scrolling) is interpolated by the compositor on every frame rather than stepped by a timer, so it should be an even 60. Lunaris already asks the engine not to hold itself near 60 frames a second, so it will follow a 144 Hz screen once WebKitGTK can. Turning off WebKit's DMA-BUF renderer (`WEBKIT_DISABLE_DMABUF_RENDERER=1`) gives about 100 frames a second but costs about a third of a processor core, so it is not recommended.
- **The sky holds still.** It never moves while Lunaris is hidden or minimised, with Reduce motion, or in the Still sky. On Hyprland it also stands still, and readings are taken as seldom as when Lunaris is closed to the tray, while no screen shows the window: it is on another workspace, or behind a full-screen window. It keeps moving while the window shows, focused or not, unless "Keep the sky moving when Lunaris is in the background" is off (Settings, Look and motion): then it holds still while you work in another window and carries on when you come back. A moving sky takes about 6% of one processor core on a large screen, a still one under 2%.
- **I can see what is behind Lunaris.** That is the Glass sky: the window is one pane of dark glass, and your desktop shines through. It looks best where the desktop blurs what is behind a window. On Hyprland, give Lunaris `opacity = "1.0 override 1.0 override"` and `xray = true` in a window rule: words stay bright, and the glass shows your wallpaper and not the window behind. If you would rather not see through it, pick another sky (Settings, Look and motion).

## Develop

    cd src-tauri && cargo run                 # start the app
    cd src-tauri && cargo run -- --hidden     # tray only
    cd src-tauri && cargo test
    cd src-tauri && cargo clippy --all-targets -- -D warnings
    node --test renderer/tests/*.test.mjs
    packaging/test-install.sh                 # install/uninstall checks in a temporary home

The renderer also opens in a plain browser (serve the `renderer/` folder); it then uses `renderer/js/mock.js` instead of the backend.
