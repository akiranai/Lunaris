// Pure words for the update tile (Overview) and the Updates section (Apps): no window, no backend.

export const NEVER_INSTALLS = 'Lunaris never installs updates itself.';

/** "Last system update: 10 days ago", "yesterday"... or "unknown" when the package log cannot say. */
export function lastUpdateText(v) {
  const d = v?.days_since;
  if (d == null) return 'Last system update: unknown';
  if (d <= 0) return 'Last system update: today';
  if (d === 1) return 'Last system update: 1 day ago';
  return `Last system update: ${d} days ago`;
}

/** The short form for the Overview tile: "Updated 10 days ago". */
export function shortUpdateText(v) {
  const d = v?.days_since;
  if (d == null) return 'Last update date unknown';
  if (d <= 0) return 'Updated today';
  return d === 1 ? 'Updated 1 day ago' : `Updated ${d} days ago`;
}

/** How many updates wait, in words ("12 updates are waiting"); the not-checked and failed states say so. */
export function summaryLine(v) {
  if (!v || (v.checked_at == null && v.community_at == null)) {
    return v?.error ? `Lunaris could not check for updates: ${v.error}.` : 'Lunaris has not checked for updates yet.';
  }
  const n = v.updates.length;
  if (n === 0) return 'Everything is up to date.';
  return `${n} update${n === 1 ? ' is' : 's are'} waiting.`;
}

/** The two lines of the Overview tile: a big one and a small one. */
export function tileText(v) {
  if (!v || (v.checked_at == null && v.community_at == null)) {
    return { big: v?.error ? 'Could not check' : 'Not checked yet', extra: shortUpdateText(v) };
  }
  const n = v.updates.length;
  return { big: n === 0 ? 'Up to date' : `${n} waiting`, extra: shortUpdateText(v) };
}

/** "Checked 12 min ago" from the time of the last good check (seconds since 1970). */
export function checkedText(v, nowMs = Date.now()) {
  if (!v || v.checked_at == null) return '';
  const s = Math.max(0, Math.round(nowMs / 1000 - v.checked_at));
  if (s < 90) return 'Checked just now';
  if (s < 5400) return `Checked ${Math.round(s / 60)} min ago`;
  if (s < 129600) return `Checked ${Math.round(s / 3600)} h ago`;
  return `Checked ${Math.round(s / 86400)} days ago`;
}

export function kindText(u) {
  return u.kind === 'community' ? 'community package' : 'repository package';
}

/** The text above the command: which one to run and why. */
export function commandNote(v) {
  return v?.command === 'paru'
    ? 'Some of these are community packages, so the helper updates them along with the rest. Run this in a terminal:'
    : 'To install them, run this in a terminal:';
}
