// Applies a theme from the backend by setting CSS variables on the root element.
// Everything is validated here too: colours must be plain hex.
//
// The stylesheet's own values are the Lunaris look. The backend always sends a theme, and with
// no shell palette it is its built-in one (the older look): a colour equal to that built-in
// value is no choice of the shell and is left alone, so the stylesheet's value shows. A colour
// the shell really changed still wins. Fonts are not taken from the shell: the typography is fixed.

const HEX = /^#(?:[0-9a-fA-F]{3}|[0-9a-fA-F]{6})$/;
const FONT = /^[\p{L}\p{N} _.+-]{1,60}$/u;

export const isColour = (v) => typeof v === 'string' && HEX.test(v);
export const isFont = (v) => typeof v === 'string' && FONT.test(v.trim());

/** The backend's built-in theme (src-tauri/src/theme.rs `builtin()`): what it sends when the shell chose nothing. */
export const BUILTIN = {
  bg: '#060818', bg_glow: '#141d44', panel: '#0c1230', text: '#f5ede4', muted: '#9985bd', accent: '#e2b96a',
  series: ['#e2b96a', '#b0adff', '#7fdcb0', '#d4899a', '#8fd0ff', '#6abfbf'],
};

const chosen = (v, builtin) => isColour(v) && v.toLowerCase() !== String(builtin).toLowerCase();

const COLOURS = [['--bg', 'bg'], ['--bg-glow', 'bg_glow'], ['--panel', 'panel'], ['--text', 'text'], ['--muted', 'muted'], ['--accent', 'accent']];
/** Every variable a theme can set. */
const NAMES = [...COLOURS.map(([name]) => name), ...[1, 2, 3, 4, 5, 6].map((i) => `--c${i}`), ...[1, 2, 3, 4].map((i) => `--c${i}-text`)];

/** The [variable, value] pairs that are safe to set; anything invalid or left at the built-in value is left out. */
export function themeVars(t) {
  const out = [];
  if (!t || typeof t !== 'object') return out;
  for (const [name, key] of COLOURS) if (chosen(t[key], BUILTIN[key])) out.push([name, t[key]]);
  if (Array.isArray(t.series)) {
    t.series.slice(0, 6).forEach((v, i) => {
      if (!chosen(v, BUILTIN.series[i])) return;
      out.push([`--c${i + 1}`, v]);
      // The four part colours have a lighter tint for text; it follows the new colour.
      if (i < 4) out.push([`--c${i + 1}-text`, `color-mix(in srgb, ${v} 80%, #ffffff)`]);
    });
  }
  return out;
}

/** Sets the theme's colours; one the shell no longer changes is the stylesheet's own again. */
export function applyTheme(t, root = document.documentElement) {
  if (!t || typeof t !== 'object') return;
  const now = new Map(themeVars(t));
  for (const name of NAMES) {
    if (now.has(name)) root.style.setProperty(name, now.get(name));
    else root.style.removeProperty(name);
  }
}
