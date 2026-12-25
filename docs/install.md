# Lunaris: install and uninstall in detail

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
