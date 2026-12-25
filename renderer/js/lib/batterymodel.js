// Batteries in plain words, for every place that shows them (the Overview's tile, History, the battery dialog and
// Drives), and the dialog's chart geometry. Pure.

export const DAY = 86400;
const DAYS = ['Sun', 'Mon', 'Tue', 'Wed', 'Thu', 'Fri', 'Sat'];
const MONTHS = ['Jan', 'Feb', 'Mar', 'Apr', 'May', 'Jun', 'Jul', 'Aug', 'Sep', 'Oct', 'Nov', 'Dec'];

export const NO_DEVICES = 'No connected device tells this computer its battery level right now. Many wireless devices never do; one that does is listed here by itself.';
export const UNLISTED_HEAD = 'Connected, but it does not say';
/** Under this percentage a battery is shown as low. */
const LOW_PCT = 20;
// A device without a percentage says one of these, the emptiest first.
const WORDS = ['Critical', 'Low', 'Normal', 'High', 'Full'];
const TILE_LINES = 3;
export const HOW = 'Lunaris notes the level when it changes by 2 points, or every half hour, and keeps 90 days. A charge is a rise of 20 points or more. These are guesses from past readings, not measurements of what is left.';

const plural = (n, one, many) => `${n} ${n === 1 ? one : many}`;
const clock = (d) => `${d.getHours()}:${String(d.getMinutes()).padStart(2, '0')}`;

// A reading (`percent`, `status`) and a row of the battery log (`level`, `charging`) are read alike.
const pctOf = (b) => b.percent ?? b.level ?? null;
const isCharging = (b) => b.charging ?? String(b.status ?? '').toLowerCase() === 'charging';

/** The name shown: the computer's own battery is called what it is. */
export function batteryName(b) {
  if (b.kind !== 'computer') return b.label;
  return b.label === 'Battery' ? 'This computer' : `This computer (${b.label})`;
}

/** "67%", or the word a device gives instead ("Normal"). */
export function plainLevel(b) {
  const p = pctOf(b);
  return p != null ? `${p}%` : b.level_word ?? 'level unknown';
}

/** The same, saying also when it is charging. */
export const levelText = (b) => `${plainLevel(b)}${isCharging(b) ? ' · charging' : ''}`;

export function isLow(b) {
  const p = pctOf(b);
  return p != null ? p < LOW_PCT : b.level_word === 'Low' || b.level_word === 'Critical';
}

/** The charging words for a battery; '' when the state is not known. */
export function batteryState(status) {
  if (status === 'Charging') return 'Charging';
  if (status === 'Full') return 'Full';
  if (status == null || status === '' || status === 'Unknown') return '';
  return 'Not charging';
}

/**
 * What needs attention first: the computer itself, then the lowest percentage, then the devices with only a word,
 * then those that say nothing, and last the ones that are gone. A new list.
 */
export function sortBatteries(list) {
  const rank = (b) => {
    const p = pctOf(b);
    const group = b.kind === 'computer' ? 0 : b.present === false ? 4 : p != null ? 1 : b.level_word ? 2 : 3;
    return [group, p ?? WORDS.indexOf(b.level_word)];
  };
  return list
    .map((b) => ({ b, r: rank(b) }))
    .sort((x, y) => x.r[0] - y.r[0] || x.r[1] - y.r[1] || x.b.label.localeCompare(y.b.label))
    .map((x) => x.b);
}

// "HyperX Cloud III S Wireless" is "HyperX Cloud III S" where there is little room.
const shortName = (label) => label.replace(/\bwireless\b/gi, '').replace(/\s+/g, ' ').trim() || label;

/** The tile's last, quiet line as `{ name, text }` (the name may be cut to fit), or null when there is none. */
function lastLine(more, silent) {
  if (more > 0) return { name: '', text: `and ${more + silent.length} more${silent.length ? `, ${silent.length} with no level` : ''}` };
  if (silent.length === 1) return { name: shortName(silent[0].label), text: ': no level' };
  return silent.length ? { name: '', text: `${silent.length} more do not say their level` } : null;
}

/**
 * The Overview's tile: at most three devices, and one last line for the rest and for the ones that are connected
 * but do not say their level (`silent`, the rows of `battery_unlisted`). One device alone gets its short name.
 */
export function tileModel(batteries, silent) {
  const list = sortBatteries(batteries ?? []);
  const one = list.length === 1;
  return {
    cap: !one ? 'Device batteries' : list[0].kind === 'computer' ? 'Battery' : 'Device battery',
    lines: list.slice(0, TILE_LINES).map((b) => ({ name: one && b.kind !== 'computer' ? b.model ?? b.label : batteryName(b), title: batteryName(b), text: levelText(b), percent: pctOf(b), low: isLow(b) })),
    last: lastLine(list.length - TILE_LINES, silent ?? []),
  };
}

/** Why there is no chart for this device, or null when there is one. */
export function noChartText(row) {
  if (row.chart) return null;
  if (row.kind === 'computer' || row.kind === 'ups') return 'Lunaris keeps a charge history only for wireless devices, so there is no chart for this one.';
  if (row.level_word) return 'It only gives a rough word instead of a percentage, so there is no chart.';
  return 'There are no readings to draw yet.';
}

/** The device the dialog shows: the wanted one, else the first of a sorted list that is here and has a chart. */
export function pickDevice(rows, wanted) {
  const pick = rows.find((r) => r.key === wanted) ?? rows.find((r) => r.present && r.chart) ?? rows.find((r) => r.present) ?? rows[0];
  return pick?.key ?? null;
}

/** One device in a line of its own. */
export function deviceLine(row) {
  return `${batteryName(row)}: ${levelText(row)}${row.present ? '' : ' · not seen lately'}`;
}

/** The sentence about days per charge. */
export function perChargeText(h) {
  if (h.days_per_charge != null) {
    const d = h.days_per_charge;
    const text = d < 10 ? d.toFixed(1).replace(/\.0$/, '') : String(Math.round(d));
    return `A full charge lasts about ${text} days (from ${plural(h.spans, 'full cycle', 'full cycles')}: nearly full down to nearly empty).`;
  }
  return `Not enough full cycles yet to say how long a charge lasts. Lunaris needs two, each from nearly full to nearly empty; it has seen ${h.spans}.`;
}

/** When the level should reach 10%, in plain words with "about"; nothing is claimed for a thin log. */
export function projectionText(h, nowS) {
  if (!h.row.present) return 'This device has not been read for a while, so Lunaris does not guess when it will run low.';
  if (h.row.charging) return 'It is charging now.';
  const p = h.projection;
  if (!p) return 'Not enough readings of it running down yet to say when it will reach 10%.';
  const pace = p.per_day < 10 ? p.per_day.toFixed(1) : String(Math.round(p.per_day));
  const left = p.t_low_s - nowS;
  let when;
  if (left <= 3600) when = 'about now';
  else if (left < 12 * 3600) when = `in about ${plural(Math.round(left / 3600), 'hour', 'hours')}`;
  else if (left < 2 * DAY) when = `in about a day, around ${DAYS[new Date(p.t_low_s * 1000).getDay()]} ${clock(new Date(p.t_low_s * 1000))}`;
  else {
    const d = new Date(p.t_low_s * 1000);
    when = `in about ${plural(Math.round(left / DAY), 'day', 'days')}, around ${DAYS[d.getDay()]} ${d.getDate()} ${MONTHS[d.getMonth()]}`;
  }
  return `At the pace of the last days (about ${pace} points a day) it should reach 10% ${when}.`;
}

/** The charges of the last 30 days as short lines, newest first (at most 4). */
export function chargeLines(h) {
  const list = [...(h.charges ?? [])].sort((a, b) => b.to_s - a.to_s);
  const head = list.length === 0 ? 'No charge was seen in the last 30 days.' : `Charged ${plural(list.length, 'time', 'times')} in the last 30 days.`;
  const lines = list.slice(0, 4).map((c) => {
    const d = new Date(c.to_s * 1000);
    return `${d.getDate()} ${MONTHS[d.getMonth()]}: from ${c.from_pct}% to ${c.to_pct}%`;
  });
  return { head, lines };
}

/**
 * The charge line over the last 30 days for an SVG of `w` x `h`: runs of points (a run ends where two points are
 * more than a day apart, so a hole in the readings is a hole in the line), the charges as marks, and the axes.
 */
export function chartModel(hist, nowS, w = 600, hh = 180, pad = { l: 40, r: 12, t: 10, b: 24 }) {
  const t1 = nowS;
  const t0 = nowS - 30 * DAY;
  const x = (t) => pad.l + ((t - t0) / (t1 - t0)) * (w - pad.l - pad.r);
  const y = (v) => pad.t + (1 - v / 100) * (hh - pad.t - pad.b);
  const pts = (hist.points ?? []).filter((p) => p[0] >= t0 && p[0] <= t1 + 3600);
  const runs = [];
  let run = null;
  let prev = null;
  for (const p of pts) {
    if (prev != null && p[0] - prev > DAY) { run = null; }
    if (!run) { run = []; runs.push(run); }
    run.push({ x: x(p[0]), y: y(p[1]), v: p[1], t: p[0] });
    prev = p[0];
  }
  const path = (r) => (r.length === 1 ? `M${r[0].x.toFixed(1)} ${r[0].y.toFixed(1)}h0.01` : r.map((p, i) => `${i ? 'L' : 'M'}${p.x.toFixed(1)} ${p.y.toFixed(1)}`).join(''));
  const yTicks = [0, 25, 50, 75, 100].map((v) => ({ y: y(v), label: `${v}%` }));
  const xTicks = [0, 10, 20, 30].map((d) => ({ x: x(t0 + d * DAY), t: t0 + d * DAY }));
  return {
    empty: pts.length === 0,
    paths: runs.map(path),
    charges: (hist.charges ?? []).filter((c) => c.to_s >= t0).map((c) => ({ x: x(c.to_s), t: c.to_s, from: c.from_pct, to: c.to_pct })),
    low: { y: y(10) },
    yTicks,
    xTicks,
  };
}

export const shortDate = (t) => { const d = new Date(t * 1000); return `${d.getDate()} ${MONTHS[d.getMonth()]}`; };
