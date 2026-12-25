# Lunaris

Lunaris keeps an eye on the health of your Linux PC. It sits in the tray, shows live numbers, warns you when something needs attention, and helps you tidy up safely. Everything is said in plain words, and nothing is removed, switched off or sent anywhere without you seeing exactly what will happen first.

![The Overview page: processor, graphics card, memory and main drive at a glance, with activity and temperatures below](docs/screenshots/overview.png)

The pictures on this page show the built-in demo data, not a real computer.

## At a glance

**Is this error a problem?** The Problems page sorts every warning and error from the system's log into Needs attention, Worth a look, Harmless and Not sure, and explains the ones it knows: what it means, what it can affect, and what to do. For the rest you can ask Claude, if you want to and only after seeing the exact text that would be sent.

![The Problems page with log messages sorted into Worth a look, Harmless and Not sure](docs/screenshots/logs.png)

**How are my drives?** Health in plain words (healthy, keep an eye on it, needs attention, replace soon), with wear, temperature, hours of use and the drive's own self-test. You get a message when a drive gets worse or has one more problem, and when its file system has counted damaged data, which a "healthy" drive can hide. On a Btrfs drive you can check every file, see which ones are damaged and how to get good copies back.

![The Drives page with one card per drive](docs/screenshots/drives.png)

**Where did the space go?** A map of your folders, the biggest and oldest files, and duplicates.

![The Storage page with drive bars and a folder map](docs/screenshots/storage.png)

**What can I safely clear?** Old package versions, build leftovers, thumbnails, old logs, the trash, unused Flatpak parts and game leftovers, each with its size and a "Show what would go" list. Nothing happens until you tick and confirm. Folders that hold AI models are never offered.

![The Clean up page with ticked items and their sizes](docs/screenshots/cleanup.png)

**What should I look at first?** Short suggestions drawn from all the pages: a drive that is filling up, a part that runs warmer than before, a restart that finishes an update, a service that failed. Each has a button to the page that can act, and nothing happens by itself.

![The Problems page with suggestions, each with buttons to act or to put it away](docs/screenshots/problems.png)

**What is using the PC right now?** Programs with their processor, memory, graphics memory and disk use, and a button to close the ones that are yours to close.

![The Busy now page listing programs by how busy they are](docs/screenshots/busy.png)

There is more: a week of history, a "what changed" timeline, every message Lunaris sent, quiet hours, the battery level of your laptop and wireless devices, network use per program, game sessions with temperatures and frame rates, snapshots, installed apps, settings files left by updates, waiting firmware updates, start-up entries, a guide for moving a drive to a Linux format, and a small always-on-top mini mode.

Ctrl+K finds any page or tool from the keyboard, and the window works from narrow to very wide. The same message comes at most once a day, and at once when something gets worse. On Hyprland Lunaris rests while no screen shows it.

Every page and tool is described in [docs/features.md](docs/features.md).

## Requirements

- **An Arch-based Linux system** (Arch, CachyOS, EndeavourOS and the like). Apps, updates and package clean-up speak to `pacman`; the rest works on any Linux desktop, but nothing else has been tried.
- **A system tray** in your desktop or bar (the standard "status notifier" kind) is best. Without one Lunaris still works: closing the window asks once whether to keep running or quit.
- **Fonts, for the look in the pictures:** Cormorant Garamond and Manrope installed on your system. Without them Lunaris falls back to your system's fonts and works the same.
- **To build it:** Rust 1.95 or newer plus WebKitGTK 4.1 and GTK 3. On Arch: `rust`, `webkit2gtk-4.1`, `gtk3` and `base-devel`.

Lunaris has been developed and used on one Arch-based desktop with Hyprland. Expect rough edges elsewhere, and please open an issue when you find one.

### Optional tools

Lunaris works without any of these, and says so on the page that needs one: `pacman-contrib` (`checkupdates`, for update checks), `ss` from iproute2 (Network), udisks2 (drive health, self-tests, mount and unmount), btrfs-progs (starting and stopping a check of the files on a Btrfs drive; the results are read from the system's log), `hyprctl` (game sessions; it stays off without Hyprland) and MangoHud (the in-game overlay and frame-rate history; Lunaris only writes its per-game settings file and reads its finished logs, it never starts MangoHud), UPower (the batteries of Bluetooth headsets, speakers and phones) and HeadsetControl (the battery of many wireless headsets that use their own USB dongle; Lunaris only asks how full it is), and gvfs or trash-cli (either one empties the trash). Two fonts give it its look and are not bundled: **Cormorant Garamond** (headings) and **Manrope** (everything else). Without them a fallback font is used; `packaging/install.sh` prints a note when either is missing.

## Install

    git clone https://github.com/akiranai/Lunaris.git
    cd Lunaris
    packaging/install.sh

This first names anything the build still needs, then builds Lunaris and installs it for you only (nothing needs administrator rights). It adds the program, alert sounds, icons and a launcher entry. On a first install it also makes Lunaris start hidden in the tray when you log in; you can turn that off in Settings ("Start with the PC"), and a later re-install will respect your choice.

To remove it again, run `packaging/uninstall.sh`: it lists exactly which files it will remove and asks first. Your settings and history are kept. The full list of installed files is in [docs/install.md](docs/install.md).

## Safety rules

- Lunaris never runs as root, and refuses to start that way.
- It shows exactly what it will remove and asks before it does anything.
- Files go to the trash where possible, so you can get them back.
- A password is asked for only when you request an action that needs it, through the system's own prompt, and only for fixed system tools.
- Folders that hold AI models are protected and are never offered for removal. So are AI model files of 100 MB or more, in any folder.

## Your data

- Everything Lunaris keeps stays on this PC: settings in `~/.config/lunaris/`, the rest in `~/.local/state/lunaris/`, private to you and limited in size.
- It fetches the Arch Linux and CachyOS news feeds when you open the Apps page. Nothing about you is sent.
- It looks for updates about every six hours: package lists from the mirrors and Flatpak shops your system already uses, compared on this PC. Only when you press "Check now" does `paru` or `yay` also ask the AUR about your community packages, by name. For packages built from the latest source, it also contacts the sites they come from, such as github.com.
- **Ask Claude** is the only thing that sends text from your logs anywhere: to Anthropic, through the Claude Code program on your PC, only when you press Send, and only the exact text the preview showed you, with your name, home folder, PC name and addresses stripped out. Without Claude Code installed, nothing can be sent.

The full account, including what Lunaris cannot check about Claude Code, is in [docs/privacy.md](docs/privacy.md).

## Troubleshooting

- **A headset shows no battery although HeadsetControl is installed.** Switch the headset on, then unplug its dongle and plug it in again: the tool's permission rules apply only from then on. Some dongles (HyperX Cloud III S Wireless) also need one extra Linux setting; HeadsetControl's README has a note about it.
- **Motion looks like 60 frames a second on a faster screen.** On NVIDIA, WebKitGTK (the engine Lunaris draws with) cannot read the screen's refresh signal and paces itself with a fixed 60 Hz timer (`webkit://gpu` in a WebKitGTK browser shows "VBlank type: Timer, 60Hz"); no setting changes it. Everything that moves in Lunaris (the sky, page turns, rolling numbers, scrolling) is interpolated by the compositor on every frame rather than stepped by a timer, so it should be an even 60. Lunaris already asks the engine not to hold itself near 60 frames a second, so it will follow a 144 Hz screen once WebKitGTK can. Turning off WebKit's DMA-BUF renderer (`WEBKIT_DISABLE_DMABUF_RENDERER=1`) gives about 100 frames a second but costs about a third of a processor core, so it is not recommended.
- **The sky holds still.** It never moves while Lunaris is hidden or minimised, with Reduce motion, or in the Still sky. On Hyprland it also stands still, and readings are taken as seldom as when Lunaris is closed to the tray, while no screen shows the window: it is on another workspace, or behind a full-screen window. It keeps moving while the window shows, focused or not, unless "Keep the sky moving when Lunaris is in the background" is off (Settings, Look and motion): then it holds still while you work in another window and carries on when you come back. A moving sky takes about 6% of one processor core on a large screen, a still one under 2%.

## Develop

    cd src-tauri && cargo run                 # start the app
    cd src-tauri && cargo run -- --hidden     # tray only
    cd src-tauri && cargo test
    cd src-tauri && cargo clippy --all-targets -- -D warnings
    node --test renderer/tests/*.test.mjs
    packaging/test-install.sh                 # install/uninstall checks in a temporary home

The renderer also opens in a plain browser (serve the `renderer/` folder); it then uses `renderer/js/mock.js` instead of the backend.

## Licence

MIT. See `LICENSE`.
