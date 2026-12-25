// The Network page's numbers turned into plain words. Pure: no page, no timers.
import { bytes } from './format.js';
import { clock, dayOf, whenText } from './changesmodel.js';

export const otherLabel = 'Other programs (not yours)';
export const NOT_COVERED = 'The list of programs counts only what your own programs send and receive over TCP, so many games, video calls and other users’ programs are missing from it. The week counts everything that goes through your network adapters.';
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
      barWidth: r.received + r.sent > 0 ? Math.max(2, share) : 0,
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

export function sinceText(sinceS, nowS = Date.now() / 1000) {
  if (!sinceS) return '';
  return `Counting since ${dayOf(sinceS) === dayOf(nowS) ? clock(sinceS) : whenText(sinceS)}`;
}

/** The week's bars. A day with no readings is "No readings", never a quiet day; a day with few is marked partial. */
export function weekBars(days) {
  const list = days ?? [];
  const top = Math.max(0, ...list.flatMap((d) => [d.down_bytes, d.up_bytes]));
  // 0 means no bar at all; anything that moved keeps at least a sliver.
  const pct = (noData, v) => (noData || !(v > 0) ? 0 : Math.max(1, Math.round((v / top) * 100)));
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
      downPct: pct(noData, d.down_bytes),
      upPct: pct(noData, d.up_bytes),
    };
  });
}
