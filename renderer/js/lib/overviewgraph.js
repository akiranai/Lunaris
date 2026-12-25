// The pure parts of the Overview's "Last 5 minutes" graph: what its labels say,
// where the pointer is in time, and the plain-words read-out. No DOM here.

const SPAN_MS = 300000; // the chart's width
const REACH_MS = 6000; // how near a reading must be to the pointer (they come every 1 to 5 s)
export const EMPTY_TEXT = 'Collecting the first readings…';

/** Two readings make a line. */
export const hasLine = (len) => len >= 2;

/** Which reading the pointer is over, or -1 where there is none. `frac` is 0..1 across the width, which ends at `now`. */
export function indexAt(history, frac, now) {
  const t = now - (1 - Math.min(1, Math.max(0, frac))) * SPAN_MS;
  let best = -1;
  history.forEach((p, i) => {
    if (best < 0 || Math.abs(p.t_ms - t) < Math.abs(history[best].t_ms - t)) best = i;
  });
  return best >= 0 && Math.abs(history[best].t_ms - t) <= REACH_MS ? best : -1;
}

/** The share of the width where a reading taken at `t_ms` sits. */
export const fracOf = (t_ms, now) => 1 - (now - t_ms) / SPAN_MS;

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
