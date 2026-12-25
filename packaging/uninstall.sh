#!/usr/bin/env bash
# Removes the files install.sh created. Your settings and action log are kept. It also offers to remove the
# per-game MangoHud files Lunaris wrote (they carry Lunaris's marker line); your own MangoHud.conf is never touched.
set -euo pipefail

if [ "$(id -u)" -eq 0 ]; then
  echo "Please run this as your normal user, not as root." >&2
  exit 1
fi
: "${HOME:?HOME is not set}"

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
config_base="${XDG_CONFIG_HOME:-$HOME/.config}"
case "$config_base" in /*) ;; *) config_base="$HOME/.config" ;; esac
state_base="${XDG_STATE_HOME:-$HOME/.local/state}"
case "$state_base" in /*) ;; *) state_base="$HOME/.local/state" ;; esac

target="$HOME/.local/bin/lunaris"
share_dir="$HOME/.local/share/lunaris"
icons_dir="$HOME/.local/share/icons/hicolor"

files=("$target")
for f in "$here"/sounds/*.wav; do files+=("$share_dir/sounds/$(basename "$f")"); done
files+=(
  "$icons_dir/scalable/apps/lunaris.svg"
  "$icons_dir/32x32/apps/lunaris.png"
  "$icons_dir/64x64/apps/lunaris.png"
  "$icons_dir/128x128/apps/lunaris.png"
  "$icons_dir/256x256/apps/lunaris.png"
  "$icons_dir/512x512/apps/lunaris.png"
  "$HOME/.local/share/applications/lunaris.desktop"
)
# The start-up entry belongs to the copy it starts: one that starts an installed package's program stays.
auto="$config_base/autostart/lunaris.desktop"
packaged="${LUNARIS_PACKAGED:-/usr/bin/lunaris}"
if ! { [ -e "$packaged" ] && grep -qE "^Exec=$packaged( |\$)" "$auto" 2>/dev/null; }; then files+=("$auto"); fi

for pid in $(pgrep -u "$(id -u)" -x lunaris 2>/dev/null || true); do
  exe="$(readlink "/proc/$pid/exe" 2>/dev/null || true)"
  if [ "${exe% (deleted)}" = "$target" ]; then
    echo "Lunaris is still running. Please quit it first (Settings, or the tray icon), then run this again."
    exit 1
  fi
done

echo "These files will be removed (only the ones that exist):"
for f in "${files[@]}"; do
  [ -e "$f" ] || [ -L "$f" ] && echo "  $f"
done
echo "These empty folders will be removed if nothing else is in them:"
echo "  $share_dir/sounds"
echo "  $share_dir"
echo
read -r -p "Remove them? [y/N] " answer || answer=""
case "$answer" in
  y | Y | yes | YES) ;;
  *) echo "Nothing was removed."; exit 0 ;;
esac

for f in "${files[@]}"; do
  rm -f -- "$f"
done
rmdir -- "$share_dir/sounds" 2>/dev/null || true
rmdir -- "$share_dir" 2>/dev/null || true

if [ -f "$HOME/.local/share/icons/hicolor/icon-theme.cache" ] && command -v gtk-update-icon-cache >/dev/null 2>&1; then
  gtk-update-icon-cache -f -t "$HOME/.local/share/icons/hicolor" >/dev/null 2>&1 || true
fi
if command -v update-desktop-database >/dev/null 2>&1; then
  update-desktop-database "$HOME/.local/share/applications" >/dev/null 2>&1 || true
fi

echo "Lunaris was removed."

# Per-game MangoHud files that Lunaris wrote: regular files directly in the MangoHud folder (which, like the
# config folder above it, must be a real folder, not a link), with one name, whose first line is Lunaris's
# marker. MangoHud.conf and every file without the marker are yours and are never listed or touched.
marker="# Written by Lunaris"
mh_dir="$config_base/MangoHud"
marked=()
if [ -d "$config_base" ] && [ ! -L "$config_base" ] && [ -d "$mh_dir" ] && [ ! -L "$mh_dir" ]; then
  while IFS= read -r -d '' f; do
    first="$(head -n 1 -- "$f" 2>/dev/null | head -c 200 || true)"
    case "$first" in "$marker"*) marked+=("$f") ;; esac
  done < <(find "$mh_dir" -maxdepth 1 -type f -name '*.conf' ! -name 'MangoHud.conf' -links 1 -print0 2>/dev/null | LC_ALL=C sort -z)
fi
if [ "${#marked[@]}" -gt 0 ]; then
  echo
  echo "Lunaris also wrote these per-game MangoHud files (each starts with the line \"$marker\"):"
  for f in "${marked[@]}"; do echo "  $f"; done
  echo "While they stay, those games keep showing the overlay and keep writing frame-rate logs"
  echo "(up to about 40 MB per play session) into Lunaris's state folder, which nothing reads or cleans any more."
  echo "Your own MangoHud.conf and any file without that first line are not touched."
  read -r -p "Remove these ${#marked[@]} file(s)? [y/N] " again || again=""
  case "$again" in
    y | Y | yes | YES)
      for f in "${marked[@]}"; do rm -f -- "$f"; done
      echo "Removed ${#marked[@]} per-game MangoHud file(s)."
      ;;
    *) echo "The per-game MangoHud files were kept." ;;
  esac
fi

echo "Kept, in case you want them:"
echo "  Settings:   $config_base/lunaris"
echo "  Action log: $state_base/lunaris/actions.log"
echo "  State folder: $state_base/lunaris"
echo "    It holds game titles and sessions, device names, app, service and crash program names, the notes of past"
echo "    drive conversions (including where a holding copy was left), and the game frame-rate logs (mangologs/)."
echo "    Delete the whole folder yourself if you want all of it gone."
