#!/usr/bin/env bash
# Checks install.sh / uninstall.sh against a throw-away home folder. Touches nothing real.
set -euo pipefail
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
tmp="$(mktemp -d)"
trap 'rm -rf -- "$tmp"' EXIT
export HOME="$tmp/home"
unset XDG_CONFIG_HOME XDG_STATE_HOME
mkdir -p "$HOME"
printf '#!/bin/sh\nexit 0\n' > "$tmp/lunaris-stub"
export LUNARIS_SKIP_BUILD=1 LUNARIS_BIN="$tmp/lunaris-stub" LUNARIS_PACKAGED="$tmp/usr-bin-lunaris"

fail() { echo "FAIL: $*" >&2; exit 1; }

# The real session is never asked whether it has a tray: this one answers, with what is in the file.
mkdir -p "$tmp/answers"
export DBUS_SESSION_BUS_ADDRESS="unix:path=$tmp/no-bus"
echo "b true" > "$tmp/tray"
printf '#!/bin/sh\ncat "%s"\n' "$tmp/tray" > "$tmp/answers/busctl"
chmod +x "$tmp/answers/busctl"
export PATH="$tmp/answers:$PATH"

# What is needed to build is looked for before anything is built or written. A PATH of its own, with the ordinary
# tools and only the build tools a case puts there.
base="$tmp/base"
mkdir -p "$base"
for t in bash sh id dirname basename sed cut sort head cat grep install mv mkdir chmod readlink pgrep env; do ln -s "$(command -v "$t")" "$base/$t"; done
fake() { printf '#!/bin/sh\n%s\n' "$2" > "$tools/$1"; chmod +x "$tools/$1"; }
all_tools() {
  tools="$tmp/tools"
  rm -rf -- "$tools" && mkdir -p "$tools"
  fake cargo "echo \"cargo \$*\" >> \"$tmp/cargo.log\""
  fake rustc 'echo "rustc 1.99.0 (0123456789 2026-01-01)"'
  fake cc 'exit 0'
  fake pkg-config 'exit 0'
}
build() { : > "$tmp/cargo.log"; LUNARIS_SKIP_BUILD=0 PATH="$tools:$base" bash "$here/install.sh" 2>&1; }
refused() { if out="$(build)"; then echo "$out"; fail "$1: it went on"; fi; [ ! -s "$tmp/cargo.log" ] || fail "$1: it built"; [ -z "$(ls -A "$HOME")" ] || fail "$1: it wrote to the home folder"; }
has() { grep -qF -- "$1" <<<"$out" || { echo "$out"; fail "not said: $1"; }; }
hasnt() { if grep -qF -- "$1" <<<"$out"; then echo "$out"; fail "said without a reason: $1"; fi; }

min="$(sed -n 's/^rust-version = "\(.*\)"$/\1/p' "$here/../src-tauri/Cargo.toml")"
[ -n "$min" ] || fail "Cargo.toml names no lowest Rust version"
all_tools; rm "$tools"/*
refused "nothing there"
for w in "cargo and Rust $min or newer" "a C compiler" "pkg-config" "WebKitGTK 4.1" "GTK 3" "sudo pacman -S --needed rust base-devel webkit2gtk-4.1 gtk3"; do has "$w"; done
[ "$(grep -c pacman <<<"$out")" -eq 1 ] || fail "more than one command"
all_tools; fake pkg-config '[ "$2" != webkit2gtk-4.1 ]'
refused "no WebKitGTK"
has "WebKitGTK 4.1"; has "sudo pacman -S --needed webkit2gtk-4.1"; hasnt "GTK 3"; hasnt "C compiler"; hasnt "Rust"; hasnt "rustup"
all_tools; fake rustc 'echo "rustc 1.80.1 (0123456789 2024-08-06)"'
refused "old Rust"
has "Rust $min or newer (this PC has 1.80.1)"; has "sudo pacman -Syu --needed rust"
has "If the Rust there is older than $min, get it with rustup (https://rustup.rs) instead."
fake rustup 'exit 0'
refused "old Rust from rustup"
has "rustup update stable && rustup default stable"; hasnt "pacman"
all_tools; fake rustc 'echo "error: rustup could not choose a version of rustc to run" >&2; exit 1'; fake rustup 'exit 0'
refused "rustup without a Rust"
has "cargo and Rust $min or newer"; has "rustup update stable"
# Exactly the lowest version, and a newer one with a word after it, are enough.
for v in "$min.0" "1.101.0-nightly"; do
  all_tools; fake rustc "echo 'rustc $v (0123456789 2026-01-01)'"
  out="$(build)" || { echo "$out"; fail "Rust $v was refused"; }
  grep -qx 'cargo build --release --locked' "$tmp/cargo.log" || { cat "$tmp/cargo.log"; fail "not built with the locked versions"; }
  rm -rf -- "$HOME" && mkdir -p "$HOME"
done

# One line about the tray only when there is none; one about a package that is installed as well.
out="$(bash "$here/install.sh")"
hasnt "no tray"; hasnt "also installed as a package"
: > "$tmp/tray"; : > "$LUNARIS_PACKAGED"
out="$(bash "$here/install.sh")"
[ "$(grep -c 'no tray' <<<"$out")" -eq 1 ] || { echo "$out"; fail "no tray: not said once"; }
has "Lunaris is also installed as a package"
# The start-up entry of the package's copy is not this script's to remove; with the package gone it is of no use.
mkdir -p "$HOME/.config/autostart"
printf '[Desktop Entry]\nExec=%s --hidden\n' "$LUNARIS_PACKAGED" > "$HOME/.config/autostart/lunaris.desktop"
echo y | bash "$here/uninstall.sh" >/dev/null
[ -f "$HOME/.config/autostart/lunaris.desktop" ] || fail "the start-up entry of the package's copy was removed"
rm "$LUNARIS_PACKAGED"; echo "b true" > "$tmp/tray"
echo y | bash "$here/uninstall.sh" >/dev/null
[ ! -e "$HOME/.config/autostart/lunaris.desktop" ] || fail "a start-up entry that starts nothing was left"
rm -rf -- "$HOME" && mkdir -p "$HOME"

# The package: the same version as the program, and every file it takes is there.
pkgver="$(sed -n 's/^pkgver=//p' "$here/PKGBUILD")"
[ "$pkgver" = "$(sed -n 's/^version = "\(.*\)"$/\1/p' "$here/../src-tauri/Cargo.toml" | head -1)" ] || fail "PKGBUILD and Cargo.toml name different versions"
grep -q "\"version\": \"$pkgver\"" "$here/../src-tauri/tauri.conf.json" || fail "tauri.conf.json names another version"
[ -f "$here/../LICENSE" ] && [ -f "$here/lunaris.install" ] || fail "a file the package needs is missing"
bash -n "$here/PKGBUILD" && bash -n "$here/lunaris.install" || fail "the package files do not parse"
listing() { (cd "$HOME" && find . \( -type f -o -type l \) ! -name '*.cache' | LC_ALL=C sort); }

# Fonts note: one plain line when Cormorant or Manrope is missing, none when both are there (a fake fc-list).
mkdir -p "$tmp/fakebin"
printf '#!/bin/sh\necho "/usr/share/fonts/Example.ttf: Example Sans:style=Regular"\n' > "$tmp/fakebin/fc-list"
chmod +x "$tmp/fakebin/fc-list"
out="$(PATH="$tmp/fakebin:$PATH" bash "$here/install.sh")"
[ "$(printf '%s\n' "$out" | grep -c '^Note: the fonts Cormorant Garamond and Manrope are not installed')" -eq 1 ] || { echo "$out"; fail "missing fonts not mentioned once"; }
printf '#!/bin/sh\necho "/f/Cormorant-Garamond.ttf: Cormorant Garamond:style=SemiBold"\n' > "$tmp/fakebin/fc-list"
out="$(PATH="$tmp/fakebin:$PATH" bash "$here/install.sh")"
printf '%s\n' "$out" | grep -q '^Note: the font Manrope is not installed' || fail "only Manrope missing not named"
printf '%s\n' "$out" | grep -q 'Cormorant' && fail "an installed font was named as missing"
printf '#!/bin/sh\necho "/f/Cormorant.ttf: Cormorant Garamond:style=SemiBold"\necho "/f/Manrope.ttf: Manrope:style=Regular"\n' > "$tmp/fakebin/fc-list"
out="$(PATH="$tmp/fakebin:$PATH" bash "$here/install.sh")"
printf '%s\n' "$out" | grep -q '^Note: the font' && fail "a note was printed with both fonts present"
# A real machine: `fc-list : family` prints thousands of families, here "Cormorant" alone (no "Garamond") and
# "Manrope" among them. Both count; no note (a long list once tripped `grep -q` into a broken pipe under pipefail).
cat > "$tmp/fakebin/fc-list" <<'FAKE'
#!/bin/sh
[ "$1" = ":" ] && [ "$2" = "family" ] || { echo "fc-list was not asked for families only" >&2; exit 1; }
i=0; while [ $i -lt 6000 ]; do echo "Example Family $i"; i=$((i + 1)); done
echo "Cormorant"
echo "Manrope,Manrope ExtraBold"
i=0; while [ $i -lt 6000 ]; do echo "Other Family $i"; i=$((i + 1)); done
FAKE
out="$(PATH="$tmp/fakebin:$PATH" bash "$here/install.sh")"
printf '%s\n' "$out" | grep -q '^Note: the font' && { echo "$out" | grep '^Note'; fail "a note was printed with Cormorant and Manrope in a long family list"; }
rm -rf -- "$HOME" && mkdir -p "$HOME"

bash "$here/install.sh" >/dev/null
nsounds="$(find "$here/sounds" -name '*.wav' | wc -l)"
[ "$(listing | wc -l)" -eq $((nsounds + 9)) ] || { listing; fail "unexpected file count after install"; }
for f in .local/bin/lunaris .local/share/applications/lunaris.desktop .config/autostart/lunaris.desktop \
  .local/share/icons/hicolor/scalable/apps/lunaris.svg .local/share/icons/hicolor/32x32/apps/lunaris.png \
  .local/share/icons/hicolor/64x64/apps/lunaris.png .local/share/icons/hicolor/128x128/apps/lunaris.png \
  .local/share/icons/hicolor/256x256/apps/lunaris.png .local/share/icons/hicolor/512x512/apps/lunaris.png; do
  [ -f "$HOME/$f" ] || fail "missing $f"
done
[ -x "$HOME/.local/bin/lunaris" ] || fail "binary not executable"
grep -qx "Exec=$HOME/.local/bin/lunaris" "$HOME/.local/share/applications/lunaris.desktop" || fail "launcher Exec"
grep -qx "Exec=$HOME/.local/bin/lunaris --hidden" "$HOME/.config/autostart/lunaris.desktop" || fail "autostart Exec"
grep -q '@EXEC@' "$HOME/.local/share/applications/lunaris.desktop" && fail "placeholder left behind"

# Re-install after the owner turned autostart off (config folder now exists): must not come back.
mkdir -p "$HOME/.config/lunaris"
rm -f "$HOME/.config/autostart/lunaris.desktop"
bash "$here/install.sh" >/dev/null
[ ! -e "$HOME/.config/autostart/lunaris.desktop" ] || fail "re-install recreated autostart"

# The same when only the program is there (the app never ran, so no config or state folder)...
rm -rf -- "$HOME/.config/lunaris" "$HOME/.local/state"
rm -f "$HOME/.config/autostart/lunaris.desktop"
bash "$here/install.sh" >/dev/null
[ ! -e "$HOME/.config/autostart/lunaris.desktop" ] || fail "re-install over an installed program recreated autostart"
# ...and when only the state folder is there (program removed by hand).
rm -f "$HOME/.local/bin/lunaris" "$HOME/.config/autostart/lunaris.desktop"
mkdir -p "$HOME/.local/state/lunaris"
bash "$here/install.sh" >/dev/null
[ ! -e "$HOME/.config/autostart/lunaris.desktop" ] || fail "re-install with a state folder recreated autostart"
rm -rf -- "$HOME/.local/state"

# Config and log that must survive.
mkdir -p "$HOME/.config/lunaris" && echo '{"keep":1}' > "$HOME/.config/lunaris/config.json"
mkdir -p "$HOME/.local/state/lunaris" && echo log > "$HOME/.local/state/lunaris/actions.log"
echo "unrelated" > "$HOME/.local/share/lunaris/sounds/mine.txt"
before="$(listing)"

# Answer N: nothing changes.
echo n | bash "$here/uninstall.sh" >/dev/null
[ "$(listing)" = "$before" ] || fail "answer N changed files"
echo "" | bash "$here/uninstall.sh" >/dev/null
[ "$(listing)" = "$before" ] || fail "empty answer changed files"

# Answer y: only ours go; foreign file, config and log stay.
echo y | bash "$here/uninstall.sh" >/dev/null
expected=$'./.config/lunaris/config.json\n./.local/share/lunaris/sounds/mine.txt\n./.local/state/lunaris/actions.log'
[ "$(listing)" = "$expected" ] || { listing; fail "files left after uninstall differ"; }

# Clean case: install fresh, uninstall, folders gone.
rm -rf -- "$HOME/.config" "$HOME/.local"
bash "$here/install.sh" >/dev/null
echo y | bash "$here/uninstall.sh" >/dev/null
[ -z "$(listing)" ] || fail "files left after clean uninstall"
[ ! -d "$HOME/.local/share/lunaris" ] || fail "lunaris share folder left behind"

# MangoHud files Lunaris wrote: listed and asked about (default no); only regular, singly-named files with the
# marker are ever removed; MangoHud.conf, unmarked files, links and a linked folder are never touched.
rm -rf -- "$HOME/.config" "$HOME/.local"
bash "$here/install.sh" >/dev/null
mh="$HOME/.config/MangoHud"
mkdir -p "$mh" "$HOME/.local/state/lunaris/mangologs/g-0123456789ab" "$tmp/elsewhere"
marker='# Written by Lunaris. Lunaris may change or remove this file.'
printf '%s\nfps_only\n' "$marker" > "$mh/wine-Racer.conf"
printf '%s\nno_display\n' "$marker" > "$mh/Example Game.conf"
printf '%s\nfps\n' "$marker" > "$mh/MangoHud.conf"
printf 'fps\ngpu_stats\n' > "$mh/Mine.conf"
printf '%s\nfps\n' "$marker" > "$mh/Linked.conf"
ln "$mh/Linked.conf" "$tmp/second-name"
printf '%s\n' "$marker" > "$tmp/elsewhere/target.conf"
ln -s "$tmp/elsewhere/target.conf" "$mh/Symlink.conf"
echo log > "$HOME/.local/state/lunaris/mangologs/g-0123456789ab/log.csv"
out="$(printf 'y\n\n' | bash "$here/uninstall.sh")"
printf '%s\n' "$out" | grep -q 'wine-Racer.conf' || fail "marked file not listed"
printf '%s\n' "$out" | grep -q 'Example Game.conf' || fail "marked file with a space not listed"
printf '%s\n' "$out" | grep -E '^  .*/(Mine|MangoHud|Linked|Symlink)\.conf$' && fail "a file that is not ours was listed"
printf '%s\n' "$out" | grep -q 'were kept' || fail "default (empty answer) did not keep the files"
printf '%s\n' "$out" | grep -q 'mangologs' || fail "the state folder with the frame logs is not named"
[ -f "$mh/wine-Racer.conf" ] && [ -f "$mh/Example Game.conf" ] || fail "an empty answer removed a MangoHud file"
bash "$here/install.sh" >/dev/null
printf 'y\nn\n' | bash "$here/uninstall.sh" >/dev/null
[ -f "$mh/wine-Racer.conf" ] || fail "answer n removed a MangoHud file"
bash "$here/install.sh" >/dev/null
printf 'y\ny\n' | bash "$here/uninstall.sh" >/dev/null
[ ! -e "$mh/wine-Racer.conf" ] && [ ! -e "$mh/Example Game.conf" ] || fail "answer y left a marked file"
[ -f "$mh/MangoHud.conf" ] && [ -f "$mh/Mine.conf" ] || fail "your own MangoHud files were touched"
[ -f "$mh/Linked.conf" ] && [ -f "$tmp/second-name" ] || fail "a file with two names was removed"
[ -L "$mh/Symlink.conf" ] && [ -f "$tmp/elsewhere/target.conf" ] || fail "a link or its target was removed"
[ -f "$HOME/.local/state/lunaris/mangologs/g-0123456789ab/log.csv" ] || fail "the state folder was touched"
rm -f "$tmp/second-name"
# A MangoHud folder that is a link is not looked into at all.
rm -rf -- "$HOME/.config" "$HOME/.local"
bash "$here/install.sh" >/dev/null
mkdir -p "$tmp/dotfiles-mh" "$HOME/.config"
printf '%s\n' "$marker" > "$tmp/dotfiles-mh/wine-Linked.conf"
ln -s "$tmp/dotfiles-mh" "$HOME/.config/MangoHud"
out="$(printf 'y\ny\n' | bash "$here/uninstall.sh")"
printf '%s\n' "$out" | grep -q 'wine-Linked' && fail "a linked MangoHud folder was listed"
[ -f "$tmp/dotfiles-mh/wine-Linked.conf" ] || fail "a file behind a linked MangoHud folder was removed"
rm -rf -- "$HOME/.config" "$HOME/.local"

# Root refusal is not testable without root; the guard is the first statement of each script.
echo "install/uninstall tests passed"
