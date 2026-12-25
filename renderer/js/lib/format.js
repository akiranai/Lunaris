// Number formatting helpers. A missing reading always shows as "—".
const DASH = '—';
const missing = (n) => n == null || Number.isNaN(n);

function sig3(v) {
  return v < 10 ? v.toFixed(2) : v < 100 ? v.toFixed(1) : v.toFixed(0);
}

export function bytes(n) {
  if (missing(n)) return DASH;
  const units = ['B', 'KB', 'MB', 'GB', 'TB'];
  if (n < 1024) return `${Math.round(n)} B`;
  let v = n;
  let i = 0;
  while (v >= 1024 && i < units.length - 1) { v /= 1024; i++; }
  let s = sig3(v);
  if (parseFloat(s) >= 1024 && i < units.length - 1) { v /= 1024; i++; s = sig3(v); }
  return `${s} ${units[i]}`;
}

export function percent(x) {
  return missing(x) ? DASH : `${Math.round(x)}%`;
}

export function temp(c) {
  return missing(c) ? DASH : `${Math.round(c)} °C`;
}

export function watts(w) {
  if (missing(w)) return DASH;
  return `${w < 1 ? w.toFixed(2) : Math.round(w)} W`;
}

export function ghz(mhz) {
  if (missing(mhz)) return DASH;
  return mhz < 1000 ? `${Math.round(mhz)} MHz` : `${(mhz / 1000).toFixed(1)} GHz`;
}

export function rate(bps) {
  if (missing(bps)) return DASH;
  if (bps < 1024) return `${Math.round(bps)} B/s`;
  const units = ['KB', 'MB', 'GB'];
  let v = bps / 1024;
  let i = 0;
  while (v >= 1024 && i < units.length - 1) { v /= 1024; i++; }
  return `${v < 10 ? v.toFixed(1) : Math.round(v)} ${units[i]}/s`;
}

export function duration(secs) {
  if (missing(secs)) return DASH;
  if (secs < 60) return 'under a minute';
  const d = Math.floor(secs / 86400);
  const h = Math.floor((secs % 86400) / 3600);
  const m = Math.floor((secs % 3600) / 60);
  if (d > 0) return h ? `${d} d ${h} h` : `${d} d`;
  if (h > 0) return `${h} h ${m} min`;
  return `${m} min`;
}

export function count(n) {
  return missing(n) ? DASH : Math.round(n).toLocaleString('en-US');
}

// One way to write dates and times, in English whatever the system's language is: "24 December 2026", short "24 Dec", "14:17".
const MONTHS = ['January', 'February', 'March', 'April', 'May', 'June', 'July', 'August', 'September', 'October', 'November', 'December'];
const two = (n) => String(n).padStart(2, '0');

export function longDate(atS) {
  const d = new Date(atS * 1000);
  return `${d.getDate()} ${MONTHS[d.getMonth()]} ${d.getFullYear()}`;
}

export function shortDate(atS) {
  const d = new Date(atS * 1000);
  return `${d.getDate()} ${MONTHS[d.getMonth()].slice(0, 3)}`;
}

export function timeOfDay(atS, { seconds = false } = {}) {
  const d = new Date(atS * 1000);
  return `${two(d.getHours())}:${two(d.getMinutes())}${seconds ? `:${two(d.getSeconds())}` : ''}`;
}

export const dateAndTime = (atS, opts) => `${shortDate(atS)}, ${timeOfDay(atS, opts)}`;
