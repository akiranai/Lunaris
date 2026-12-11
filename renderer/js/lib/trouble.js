// The "your settings file could not be read" banner. Shown on Settings (with
// the button that clears it, after the owner has looked at the protected list
// right there), on Storage and on Clean up (text and a link to Settings).
import { call } from '../api.js';

function h(tag, cls, text) {
  const n = document.createElement(tag);
  if (cls) n.className = cls;
  if (text != null) n.textContent = text;
  return n;
}

/** The banner element, or null when the settings are fine. */
export async function troubleBanner({ withButton = false } = {}) {
  let info = null;
  try { info = await call('get_settings_info'); } catch { return null; }
  if (!info?.settings_trouble) return null;
  const box = h('div', 'banner warn');
  box.setAttribute('role', 'alert');
  box.append(h('span', 'banner-text', info.settings_trouble));
  const b = h('button', 'btn', withButton ? 'Settings are fine' : 'Open Settings');
  b.type = 'button';
  b.addEventListener('click', async () => {
    if (!withButton) { location.hash = '#settings'; return; }
    b.disabled = true;
    try { await call('settings_are_fine'); box.remove(); } catch { b.disabled = false; }
  });
  box.append(b);
  return box;
}

/** A message that stays until it is dismissed (the quit notice). */
export function noticeBanner(text) {
  const box = h('div', 'banner notice');
  box.setAttribute('role', 'alert');
  box.append(h('span', 'banner-text', text));
  const b = h('button', 'btn', 'OK');
  b.type = 'button';
  b.addEventListener('click', () => box.remove());
  box.append(b);
  return box;
}
