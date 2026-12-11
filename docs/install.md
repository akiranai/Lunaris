# Lunaris: install and uninstall in detail

## Install

    git clone https://github.com/akiranai/Lunaris.git
    cd Lunaris
    packaging/install.sh

This builds Lunaris and installs it for you only (nothing needs administrator rights). It adds the program, alert sounds, icons and a launcher entry. On a first install it also makes Lunaris start hidden in the tray when you log in; you can turn that off in Settings ("Start with the PC"), and a later re-install will respect your choice.

Installed files:

- `~/.local/bin/lunaris`
- `~/.local/share/lunaris/sounds/`
- `~/.local/share/icons/hicolor/` (the icons)
- `~/.local/share/applications/lunaris.desktop`
- `~/.config/autostart/lunaris.desktop` (only while "Start with the PC" is on)

## Uninstall

    packaging/uninstall.sh

It lists exactly which files it will remove, asks "y/N" (the default is No), and removes only those files. If Lunaris is running, quit it from the tray first. Your settings, the action log and the state folder are kept.

It then lists the per-game MangoHud files Lunaris wrote (in `~/.config/MangoHud/`, only regular files with a single name whose first line is Lunaris's marker, and only when that folder is a real folder) and asks again, default No. While they stay, those games keep the overlay and keep writing frame-rate logs (up to about 40 MB per play session) that nothing reads or cleans any more. Your own `MangoHud.conf` and any file without the marker are never listed or touched. The state folder is named at the end, with what it holds, so you can delete it yourself.
