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

const NAMES = { repo: 'System packages', community: 'Community packages', flatpak: 'Flatpak apps' };
const nothingChecked = (v) => !v || (v.checked_at == null && v.community_at == null && !(v.kinds ?? []).some((k) => k.at != null));
const waiting = (v) => v.updates.length + (v.shared_parts ?? 0);

/** What could not be vouched for, one sentence per kind, without its full stop. */
function gaps(v, nowMs) {
  return (v.kinds ?? []).filter((k) => k.state !== 'fresh').map((k) => {
    const name = NAMES[k.kind];
    if (k.state === 'never') return `${name} not checked yet`;
    if (k.state === 'failed') return `${name} could not be checked`;
    if (k.state === 'changed') return `${name} changed since the last check`;
    if (k.state === 'no_tool') return `${name} cannot be checked without paru or yay`;
    const days = Math.max(1, Math.floor((nowMs / 1000 - k.at) / 86400));
    return `${name} not checked for ${days} day${days === 1 ? '' : 's'}`;
  });
}

/** What pacman's settings hold back is never looked at; '' when nothing is. */
function heldNames(v) {
  const held = v?.held ?? [];
  return held.length > 5 ? `${held.slice(0, 5).join(', ')} and ${held.length - 5} more` : held.join(', ');
}

/** The reason the system check failed, when the summary does not already say it. */
export function errorLine(v, nowMs = Date.now()) {
  return v?.error && !summaryLine(v, nowMs).includes(v.error) ? v.error : null;
}

/** "System packages and Flatpak apps are up to date." for the kinds looked at lately; '' for none. */
function upToDate(v) {
  const names = (v.kinds ?? []).filter((k) => k.state === 'fresh').map((k, i) => (i === 0 || k.kind === 'flatpak' ? NAMES[k.kind] : NAMES[k.kind].toLowerCase()));
  if (names.length === 0) return '';
  const last = names.pop();
  return `${names.length ? `${names.join(', ')} and ` : ''}${last} are up to date.`;
}

/**
 * How many updates wait, in words ("12 updates are waiting"). "Everything is up to date" only when every
 * kind this PC has was looked at lately; otherwise the kinds that were not are named.
 */
export function summaryLine(v, nowMs = Date.now()) {
  if (nothingChecked(v)) {
    return v?.error ? `Lunaris could not check for updates: ${v.error}.` : 'Lunaris has not checked for updates yet.';
  }
  const n = waiting(v);
  const missing = gaps(v, nowMs).map((g) => `${g}.`);
  const held = heldNames(v) ? [`Held back in pacman's settings, so not checked: ${heldNames(v)}.`] : [];
  if (n > 0) return [`${n} update${n === 1 ? ' is' : 's are'} waiting.`, ...missing, ...held].join(' ');
  if (held.length) return [missing.length ? 'Nothing waits in what was checked.' : 'Everything else is up to date.', ...missing, ...held].join(' ');
  if (missing.length === 0) return 'Everything is up to date.';
  return [upToDate(v), ...missing].filter(Boolean).join(' ');
}

/** The two lines of the Overview tile: a big one and a small one. */
export function tileText(v, nowMs = Date.now()) {
  if (nothingChecked(v)) {
    return { big: v?.error ? 'Could not check' : 'Not checked yet', extra: shortUpdateText(v) };
  }
  const n = waiting(v);
  if (n > 0) return { big: `${n} waiting`, extra: shortUpdateText(v) };
  const [gap] = gaps(v, nowMs);
  const held = heldNames(v);
  if (!gap) return held ? { big: 'Rest up to date', extra: `Held back: ${held}` } : { big: 'Up to date', extra: shortUpdateText(v) };
  const system = !held && (v.kinds ?? []).some((k) => k.kind === 'repo' && k.state === 'fresh');
  return { big: system ? 'System up to date' : 'Not all checked', extra: gap };
}

function ago(at, nowMs) {
  const s = Math.max(0, Math.round(nowMs / 1000 - at));
  if (s < 90) return 'just now';
  if (s < 5400) return `${Math.round(s / 60)} min ago`;
  if (s < 129600) return `${Math.round(s / 3600)} h ago`;
  return `${Math.round(s / 86400)} days ago`;
}

/** "Checked 12 min ago"; with more than one kind, how old each result is. */
export function checkedText(v, nowMs = Date.now()) {
  if (!v) return '';
  if ((v.kinds ?? []).length > 1) {
    return v.kinds.filter((k) => k.at != null).map((k) => `${NAMES[k.kind]} checked ${ago(k.at, nowMs)}`).join(' · ');
  }
  return v.checked_at == null ? '' : `Checked ${ago(v.checked_at, nowMs)}`;
}

/** The "Check now" button's hint: what it looks at on this PC. */
export function checkTitle(v) {
  const names = (v?.kinds ?? []).filter((k) => k.state !== 'no_tool').map((k) => (k.kind === 'flatpak' ? NAMES.flatpak : NAMES[k.kind].toLowerCase()));
  if (names.length === 0) return 'Checks for updates.';
  const last = names.pop();
  return `Checks ${names.length ? `${names.join(', ')} and ` : ''}${last}.`;
}

export function kindText(u) {
  if (u.kind === 'flatpak') return 'Flatpak app';
  return u.kind === 'community' ? 'community package' : 'repository package';
}

/** "1 → 2"; a Flatpak app only tells the new version, and not always that. */
export function versionText(u) {
  return u.kind === 'flatpak' ? u.new || 'new version' : `${u.old} → ${u.new}`;
}

/** Flatpak's runtimes and the like, in plain words; '' when none wait. */
export function sharedText(v) {
  return v?.shared_parts ? `Shared parts for apps: ${v.shared_parts}` : '';
}

/** The text above the command: which one to run and why. */
export function commandNote(v) {
  return v?.helper && v.command.startsWith(v.helper)
    ? 'Some of these are community packages, so the helper updates them along with the rest. Run this in a terminal:'
    : 'To install them, run this in a terminal:';
}

// ---- Version 12: settings files left by updates, firmware ----

export function leftSummary(v) {
  const n = v.files.length;
  const first = n === 0 ? 'No settings files are waiting.' : `${n} settings file${n === 1 ? ' is' : 's are'} waiting.`;
  return v.unread ? `${first} Folders only the administrator can read were not looked into.` : first;
}

const MONTHS = ['January', 'February', 'March', 'April', 'May', 'June', 'July', 'August', 'September', 'October', 'November', 'December'];

/** "20 December", with the year when it is not this one. */
export function dayMonth(atS, nowMs = Date.now()) {
  const d = new Date(atS * 1000);
  const year = d.getFullYear() === new Date(nowMs).getFullYear() ? '' : ` ${d.getFullYear()}`;
  return `${d.getDate()} ${MONTHS[d.getMonth()]}${year}`;
}

/** One line. "No firmware updates" only when fwupd answered from a list it has. */
export function firmwareSummary(v, nowMs = Date.now()) {
  if (v.state === 'no_list') return 'No firmware list has been downloaded yet, so it is not known whether updates are waiting.';
  if (v.state !== 'ok') return 'Not known whether firmware updates are waiting.';
  const n = v.items.length;
  const first = n === 0 ? 'No firmware updates' : `${n} firmware update${n === 1 ? ' is' : 's are'} waiting`;
  return v.list_at == null ? `${first}.` : `${first}, list from ${dayMonth(v.list_at, nowMs)}.`;
}

export const needsRefresh = (v) => v.state === 'no_list' || v.old === true;

/** The same signs as the terminal's comparison: + is the file in use. */
export function diffWords(kind) {
  return kind === 'saved'
    ? 'Lines marked + are only in the file in use. Lines marked - are only in the one set aside.'
    : 'Lines marked + are only in yours. Lines marked - are only in the new version.';
}

/**
 * The words around the pacdiff command, as its script works: `before` the command (what running it does), what each
 * `keys` does, and `after` them what it does with files of other kinds.
 */
export function commandWords(files) {
  const after = [];
  if (files.some((f) => f.kind === 'saved')) after.push('For a file whose settings file is gone, it only asks whether to delete it.');
  if (files.some((f) => /\.pacsave\.\d+$/.test(f.path))) after.push('It skips a file whose name ends in a number.');
  return {
    before: 'Lunaris changes none of them. To go through them yourself, run this in a terminal. It asks for your password, and removes a file that is the same as yours without asking.',
    keys: [
      ['V', 'Shows what differs, the same way as here'],
      ['S', 'Leaves both files as they are'],
      ['O', 'Replaces yours with the waiting one; a copy of yours is kept, with .bak added to its name'],
      ['R', 'Removes the waiting file'],
      ['M', 'Better not: it keeps no copy and can leave conflict marks in your file'],
      ['Q', 'Stops'],
    ],
    after,
  };
}
