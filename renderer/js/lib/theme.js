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

/** The [variable, value] pairs that are safe to set; anything invalid or left at the built-in value is left out. */
export function themeVars(t) {
  const out = [];
  if (!t || typeof t !== 'object') return out;
  const colours = [['--bg', 'bg'], ['--bg-glow', 'bg_glow'], ['--panel', 'panel'], ['--text', 'text'], ['--muted', 'muted'], ['--accent', 'accent']];
  for (const [name, key] of colours) if (chosen(t[key], BUILTIN[key])) out.push([name, t[key]]);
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

export function applyTheme(t, root = document.documentElement) {
  for (const [name, value] of themeVars(t)) root.style.setProperty(name, value);
}
