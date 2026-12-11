// The page argument: what follows a `?` in the address, like `#apps?unused` or
// `#history?metric=cpu_temp`. A name alone is a flag; `name=value` has a value.
// Pages read it with `pageArg()`; the router uses `pageName()` so an argument never hides a page.

export function pageName(hash = location.hash) {
  return String(hash).replace(/^#/, '').split('?')[0];
}

export function pageArg(hash = location.hash) {
  const q = String(hash).split('?').slice(1).join('?');
  const map = new Map();
  for (const part of q.split('&')) {
    if (!part) continue;
    const at = part.indexOf('=');
    const key = at < 0 ? part : part.slice(0, at);
    let val = at < 0 ? '' : part.slice(at + 1);
    try { val = decodeURIComponent(val); } catch { /* keep it as written */ }
    if (key) map.set(key, val);
  }
  return { has: (k) => map.has(k), get: (k) => (map.has(k) ? map.get(k) : null) };
}

/** The address for a page with an optional argument (the backend sends it ready-made, like `unused`). */
export function hashFor(page, arg) {
  return arg ? `#${page}?${arg}` : `#${page}`;
}
