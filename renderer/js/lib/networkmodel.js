// The Network page's numbers turned into plain words. Pure: no page, no timers.
import { bytes } from './format.js';

export const otherLabel = 'Other programs (not yours)';
export const NOT_COVERED = 'This page counts only what your own programs send and receive over TCP, the kind of connection browsers, downloads and most apps use. It does not see traffic that is not TCP, which includes many games and video calls, and it cannot see programs run by other users of this computer.';
export const NO_SS_HELP = 'The tool this page uses to look at connections (ss) is part of the iproute2 package. Nothing else on Lunaris is affected.';
const OTHER_HINT = 'Connections the system does not tie to one of your programs, for example another user’s.';

const plural = (n, one, many) => `${n} ${n === 1 ? one : many}`;

/** One row per program, in the order the backend sent (biggest first). */
export function rowViews(rows) {
  const list = rows ?? [];
  const top = Math.max(0, ...list.map((r) => r.received + r.sent));
  return list.map((r) => {
    const share = top > 0 ? Math.round(((r.received + r.sent) / top) * 100) : 0;
    return {
      name: r.other ? otherLabel : r.name,
      other: !!r.other,
      hint: r.other ? OTHER_HINT : '',
      received: bytes(r.received),
      sent: bytes(r.sent),
      connections: plural(r.connections, 'connection', 'connections'),
      share,
      barWidth: Math.max(2, share),
      remotes: [...(r.remotes ?? [])],
    };
  });
}

export function totalsLine(rows) {
  const list = rows ?? [];
  const recv = list.reduce((a, r) => a + r.received, 0);
  const sent = list.reduce((a, r) => a + r.sent, 0);
  if (recv + sent === 0) return 'Nothing has moved yet.';
  return `Since you opened this page: ${bytes(recv)} received, ${bytes(sent)} sent.`;
}

export function sinceText(sinceS) {
  if (!sinceS) return '';
  const d = new Date(sinceS * 1000);
  return `Counting since ${d.getHours()}:${String(d.getMinutes()).padStart(2, '0')}`;
}

/** The week's bars. A day with no readings is "No readings", never a quiet day; a day with few is marked partial. */
export function weekBars(days) {
  const list = days ?? [];
  const top = Math.max(0, ...list.map((d) => d.down_bytes));
  return list.map((d) => {
    const noData = !(d.covered_s > 0);
    const partial = !noData && d.covered_s < d.elapsed_s * 0.9;
    const hours = Math.round(d.covered_s / 3600);
    return {
      startS: d.start_s,
      noData,
      partial,
      note: noData ? 'No readings' : partial ? `Readings for about ${hours} h of this day` : '',
      down: bytes(d.down_bytes),
      up: bytes(d.up_bytes),
      downPct: noData || top <= 0 ? 0 : Math.round((d.down_bytes / top) * 100),
      upPct: noData || top <= 0 ? 0 : Math.round((d.up_bytes / top) * 100),
    };
  });
}
