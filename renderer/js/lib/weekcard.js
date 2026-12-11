// The Overview's weekly summary card: the plain pieces of text, from the backend's `week_summary`.
// Pure; the page puts them in with textContent only.
import { whenText, dateText } from './historygraph.js';
import { bytes, temp, percent } from './format.js';

const PART = { cpu_temp: 'the processor', gpu_temp: 'the graphics card', drive_temp: 'a drive' };

/** "The weekly summary needs a day of readings; about 14 hours to go." */
export function waitText(hours) {
  const n = Math.max(1, Math.round(Number(hours) || 1));
  return `The weekly summary needs a day of readings; about ${n} hour${n === 1 ? '' : 's'} to go.`;
}

function freeText(s) {
  if (s.free_change_pct == null) return null;
  const pct = s.free_change_pct;
  if (Math.abs(pct) < 0.1) return 'about the same';
  const more = pct > 0;
  const size = s.free_change_bytes == null ? `${Math.abs(pct).toFixed(1)} points of the drive` : bytes(Math.abs(s.free_change_bytes));
  return `${size} ${more ? 'more' : 'less'}`;
}

function hoursText(h) {
  if (!(h >= 0)) return null;
  if (h < 1) return 'under an hour';
  return `${Math.round(h)} hours`;
}

/**
 * The card's items as [label, value] pairs, or the waiting sentence when it is not ready.
 * `off` is the local-time offset function (tests give a fixed one).
 */
export function weekItems(s, off) {
  if (!s) return { wait: null, items: [] };
  if (!s.ready) return { wait: waitText(s.ready_in_hours), items: [] };
  const items = [];
  items.push(['Hottest moment', s.hottest ? `${temp(s.hottest.value)} on ${PART[s.hottest.metric] ?? 'a part'}, ${whenText(s.hottest.at_s, off)}` : 'no temperature readings']);
  items.push(['Busiest hour', s.busiest_hour ? `${whenText(s.busiest_hour.start_s, off)}, ${percent(s.busiest_hour.load)} load` : 'not enough readings yet']);
  const free = freeText(s);
  items.push(['Free space on the main drive', free ?? 'no reading']);
  items.push(['Alerts', s.alerts === 0 ? 'none' : `${s.alerts}${s.alerts_capped ? ' or more' : ''}`]);
  items.push(['PC was on', hoursText(s.hours_on) ?? 'unknown']);
  return { wait: null, items };
}

export { dateText };
