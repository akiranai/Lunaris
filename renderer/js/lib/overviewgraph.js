// The pure parts of the Overview's "Last 5 minutes" graph: what its labels say,
// where the pointer is in time, and the plain-words read-out. No DOM here.

const SLOTS = 300; // five minutes of them
export const EMPTY_TEXT = 'Collecting the first readings…';

/** Two readings make a line. */
export const hasLine = (len) => len >= 2;

/** Which reading the pointer is over (0 = oldest kept), or -1 where the graph is still blank. `frac` is 0..1 across the width. */
export function indexAt(len, frac, slots = SLOTS) {
  if (!len) return -1;
  const slot = Math.round(Math.min(1, Math.max(0, frac)) * (slots - 1));
  const i = slot - (slots - len);
  return i >= 0 && i < len ? i : -1;
}

/** The share of the width where reading `i` sits. */
export const fracOf = (len, i, slots = SLOTS) => (slots - len + i) / (slots - 1);

/** "now", "12 seconds ago", "2 min 5 s ago", "1 h 5 min ago". */
export function agoText(secs) {
  const s = Math.max(0, Math.round(secs));
  if (s < 2) return 'now';
  if (s < 60) return `${s} seconds ago`;
  if (s >= 3600) {
    const h = Math.floor(s / 3600);
    const min = Math.floor((s % 3600) / 60);
    return min ? `${h} h ${min} min ago` : `${h} h ago`;
  }
  const m = Math.floor(s / 60);
  const r = s % 60;
  return r ? `${m} min ${r} s ago` : `${m} min ago`;
}

/** What the pointer shows for reading `i`: its age and both values. */
export function readout(history, i) {
  const p = history[i];
  const last = history[history.length - 1];
  if (!p || !last) return null;
  return { ago: agoText((last.t_ms - p.t_ms) / 1000), cpu: p.cpu, gpu: p.gpu ?? null };
}

/** The newest reading of a series, for the legend. */
export const latest = (history, key) => (history.length ? history[history.length - 1][key] ?? null : null);
