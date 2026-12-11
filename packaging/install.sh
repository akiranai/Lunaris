#!/usr/bin/env bash
# Installs Lunaris for the current user. No sudo, nothing outside your home folder.
#   LUNARIS_SKIP_BUILD=1   do not run cargo; use an existing binary
#   LUNARIS_BIN=<path>     the binary to install (default: src-tauri/target/release/lunaris)
set -euo pipefail

if [ "$(id -u)" -eq 0 ]; then
  echo "Please run this as your normal user, not as root." >&2
  exit 1
fi
: "${HOME:?HOME is not set}"

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
repo="$(dirname "$here")"

bin_dir="$HOME/.local/bin"
share_dir="$HOME/.local/share/lunaris"
apps_dir="$HOME/.local/share/applications"
icons_dir="$HOME/.local/share/icons/hicolor"
config_base="${XDG_CONFIG_HOME:-$HOME/.config}"
case "$config_base" in /*) ;; *) config_base="$HOME/.config" ;; esac
config_dir="$config_base/lunaris"
autostart_dir="$config_base/autostart"
target="$bin_dir/lunaris"
state_base="${XDG_STATE_HOME:-$HOME/.local/state}"
case "$state_base" in /*) ;; *) state_base="$HOME/.local/state" ;; esac
state_dir="$state_base/lunaris"

# The same quoting the app uses when it writes its own start-with-the-PC entry.
exec_word() {
  local s="$1" reserved=$' \t"\'\\><~|&;$*?#()`%' out='"' c i
  if [[ "$s" != *[$reserved]* ]]; then printf '%s' "$s"; return; fi
  for ((i = 0; i < ${#s}; i++)); do
    c="${s:i:1}"
    case "$c" in
      '\') out+='\\\\' ;;
      '"' | '`' | '$') out+="\\\\$c" ;;
      '%') out+='%%' ;;
      *) out+="$c" ;;
    esac
  done
  printf '%s"' "$out"
}

running_from_target() {
  local pid exe
  for pid in $(pgrep -u "$(id -u)" -x lunaris 2>/dev/null || true); do
    exe="$(readlink "/proc/$pid/exe" 2>/dev/null || true)"
    [ "${exe% (deleted)}" = "$target" ] && return 0
  done
  return 1
}

if [ "${LUNARIS_SKIP_BUILD:-0}" != "1" ]; then
  echo "Building Lunaris (this can take a few minutes)..."
  (cd "$repo/src-tauri" && cargo build --release)
fi

src_bin="${LUNARIS_BIN:-$repo/src-tauri/target/release/lunaris}"
if [ ! -f "$src_bin" ]; then
  echo "Could not find the built program at: $src_bin" >&2
  exit 1
fi

# A first install: nothing of Lunaris is there yet (no settings, no program, no
# saved state). Otherwise the owner may have turned the autostart entry off.
first_install=0
if [ ! -e "$config_dir" ] && [ ! -e "$target" ] && [ ! -e "$state_dir" ]; then first_install=1; fi

# Program: written under a temporary name, then moved over, so a running copy is not disturbed.
install -d -m755 "$bin_dir"
tmp_bin="$bin_dir/.lunaris.new.$$"
install -m755 "$src_bin" "$tmp_bin"
mv -f -- "$tmp_bin" "$target"
if running_from_target; then
  echo "Lunaris is running right now. The new version is in place; quit it from the tray and start it again to use it."
fi

for f in "$here"/sounds/*.wav; do
  install -Dm644 "$f" "$share_dir/sounds/$(basename "$f")"
done
install -Dm644 "$here/icons/lunaris.svg" "$icons_dir/scalable/apps/lunaris.svg"
install -Dm644 "$here/icons/lunaris.png" "$icons_dir/256x256/apps/lunaris.png"
for px in 32 64 128 512; do
  install -Dm644 "$here/icons/lunaris-$px.png" "$icons_dir/${px}x${px}/apps/lunaris.png"
done
# Launchers that look icons up through the icon cache only see a new icon once the cache is
# rebuilt; a stale cache hides it. Only refresh a cache that already exists: never create one.
if [ -f "$icons_dir/icon-theme.cache" ] && command -v gtk-update-icon-cache >/dev/null 2>&1; then
  gtk-update-icon-cache -f -t "$icons_dir" >/dev/null 2>&1 || true
fi

# Launcher entry: the template has a placeholder; Exec needs the absolute path.
exec_line="Exec=$(exec_word "$target")"
install -d -m755 "$apps_dir"
tmp_desktop="$apps_dir/.lunaris.desktop.new.$$"
while IFS= read -r line || [ -n "$line" ]; do
  if [ "$line" = "Exec=@EXEC@" ]; then printf '%s\n' "$exec_line"; else printf '%s\n' "$line"; fi
done < "$here/lunaris.desktop" > "$tmp_desktop"
chmod 644 "$tmp_desktop"
mv -f -- "$tmp_desktop" "$apps_dir/lunaris.desktop"

# Start with the PC: only on a first install; afterwards the Settings switch owns it.
autostart_note="left alone (the Settings switch \"Start with the PC\" owns it)"
if [ "$first_install" -eq 1 ]; then
  install -d -m755 "$autostart_dir"
  tmp_auto="$autostart_dir/.lunaris.desktop.new.$$"
  while IFS= read -r line || [ -n "$line" ]; do
    if [[ "$line" == Exec=* ]]; then printf '%s\n' "$exec_line --hidden"; else printf '%s\n' "$line"; fi
  done < "$here/lunaris-autostart.desktop" > "$tmp_auto"
  chmod 644 "$tmp_auto"
  mv -f -- "$tmp_auto" "$autostart_dir/lunaris.desktop"
  autostart_note="created, so Lunaris starts hidden in the tray when you log in (turn it off in Settings)"
fi

if command -v update-desktop-database >/dev/null 2>&1; then
  update-desktop-database "$apps_dir" >/dev/null 2>&1 || true
fi

cat <<MSG

Lunaris is installed.
  Program:        $target
  Alert sounds:   $share_dir/sounds/
  Icons:          $icons_dir/scalable/apps/lunaris.svg and $icons_dir/<size>/apps/lunaris.png (32 to 512)
  Launcher entry: $apps_dir/lunaris.desktop
  Start with PC:  $autostart_dir/lunaris.desktop - $autostart_note
Start it from your launcher, or run: $target
MSG

# The look uses two fonts that are not bundled: one plain line when either is missing (nothing is downloaded).
if command -v fc-list >/dev/null 2>&1; then
  # Family names only. Matched from a here-string, not `printf | grep -q`: with a real (long) list grep -q
  # stops at the first match, printf then dies of a broken pipe, and under pipefail the found font
  # counted as missing.
  fonts="$(fc-list : family 2>/dev/null || true)"
  missing=""
  grep -qi 'cormorant' <<<"$fonts" || missing="Cormorant Garamond"
  grep -qi 'manrope' <<<"$fonts" || missing="${missing:+$missing and }Manrope"
  case "$missing" in
    "") ;;
    *" and "*) echo "Note: the fonts $missing are not installed, so Lunaris shows its look in a fallback font. Everything still works." ;;
    *) echo "Note: the font $missing is not installed, so Lunaris shows its look in a fallback font. Everything still works." ;;
  esac
fi
