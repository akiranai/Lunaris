// Pure words for the "Game sessions" list on the History page.

const MONTHS = ['Jan', 'Feb', 'Mar', 'Apr', 'May', 'Jun', 'Jul', 'Aug', 'Sep', 'Oct', 'Nov', 'Dec'];

export const NO_SESSIONS = 'No game sessions yet. When a game runs fullscreen for five minutes or more, Lunaris keeps a short note of it here.';

export function summaryText(list) {
  const n = Array.isArray(list) ? list.length : 0;
  return n === 0 ? 'Game sessions' : `Game sessions (${n})`;
}

function when(startS) {
  const d = new Date(startS * 1000);
  const mm = String(d.getMinutes()).padStart(2, '0');
  return `${d.getDate()} ${MONTHS[d.getMonth()]}, ${String(d.getHours()).padStart(2, '0')}:${mm}`;
}

function length(s) {
  const m = Math.round(s / 60);
  return m >= 60 ? `${Math.floor(m / 60)} h ${String(m % 60).padStart(2, '0')} min` : `${m} min`;
}

const deg = (v) => (v == null ? null : `${Math.round(v)} °C`);

const rate = (v) => `${Math.round(v)}`;

export const LOW_LABEL = 'Low (slowest 1 % of samples)';

/** The frame rate of a session in plain words (empty when none was recorded). */
export function fpsDetail(r) {
  if (r.fps_avg == null) return '';
  return r.fps_low1 == null ? `${rate(r.fps_avg)} frames per second on average` : `${rate(r.fps_avg)} frames per second on average, ${LOW_LABEL} ${rate(r.fps_low1)}`;
}

/** One row: name, when, how long, and the numbers that were seen (what is missing is left out). */
export function rowView(r) {
  const temps = [];
  if (r.cpu_peak != null) temps.push(`processor ${deg(r.cpu_avg ?? r.cpu_peak)} avg, ${deg(r.cpu_peak)} peak`);
  if (r.gpu_peak != null) temps.push(`graphics card ${deg(r.gpu_avg ?? r.gpu_peak)} avg, ${deg(r.gpu_peak)} peak`);
  const more = [];
  const fps = fpsDetail(r);
  if (fps) more.push(fps);
  if (r.mem_peak_kb != null) more.push(`memory peak ${(r.mem_peak_kb / 1048576).toFixed(1)} GB`);
  if (r.vram_free_min_mb != null) more.push(`least free video memory ${(r.vram_free_min_mb / 1024).toFixed(1)} GB`);
  return { name: r.name, when: when(r.start_s), length: length(r.duration_s), details: [...temps, ...more].join(' · ') };
}

// ---- The Games page (version 5) ----

export const NO_GAMES = 'No game sessions recorded yet. When a game runs fullscreen for five minutes or more, Lunaris keeps a short note of it here, for a year.';
/** The line under the page's title: `canSee` is false on a desktop where Lunaris cannot see a fullscreen game. */
export function gamesNote(canSee) {
  if (canSee === false) {
    return 'Lunaris cannot see fullscreen games on this desktop yet; it can on Hyprland. So no game sessions are noted here, and an alert can appear while you play. What still works: the alerts, the temperatures on History, and "Ready to play?" on the Overview.';
  }
  return 'Lunaris notes a game while it is fullscreen. Messages that can wait are held until you stop playing. What cannot wait is still told at once: a part that is too hot, a drive or memory that is nearly full, a failing drive, and an almost empty laptop battery. Temperatures are the processor\'s and the graphics card\'s, as the sensors report them.';
}
export const HOT_HELP = 'A game is flagged when its last three sessions each averaged hotter than usual for that game, and together at least 5 °C hotter than the middle of its earlier sessions (it needs six earlier sessions). Its own earlier sessions are the yardstick, so a heavier game is not flagged just for being heavy.';

const DAY = 86400;

/** Hours as plain words: minutes under an hour, one decimal under ten hours, whole hours after. */
export function hoursText(h) {
  if (!(h > 0)) return '0 min';
  if (h < 1) return `${Math.max(1, Math.round(h * 60))} min`;
  return h < 10 ? `${h.toFixed(1)} h` : `${Math.round(h)} h`;
}

/** "today", "yesterday", "3 days ago", "5 weeks ago", "4 months ago". */
export function agoText(t, nowS) {
  const d = Math.floor((nowS - t) / DAY);
  if (d <= 0) return 'today';
  if (d === 1) return 'yesterday';
  if (d < 14) return `${d} days ago`;
  if (d < 60) return `${Math.floor(d / 7)} weeks ago`;
  return `${Math.floor(d / 30)} months ago`;
}

const plural = (n, one, many) => `${n} ${n === 1 ? one : many}`;

/** The words of a "runs hotter" flag: the part and both figures. */
export function hotterText(h) {
  if (!h) return '';
  return `The ${h.part} has averaged ${deg(h.recent)} over its last three sessions, against a usual ${deg(h.usual)} (${h.earlier} earlier sessions).`;
}

/** The words of a "ran slower" flag. */
export function slowerText(s) {
  if (!s) return '';
  return `Last session averaged ${rate(s.last)} frames per second, against a usual ${rate(s.usual)} over the ${s.previous} before it (${Math.round(s.below_pct)}% lower).`;
}

export const SLOW_HELP = 'A game is flagged when its last session averaged at least 15% fewer frames per second than the middle of the five sessions before it that were played with the same overlay setting. It needs frame-rate recording to be on, and only sessions of 15 minutes or more with at least a minute of frame data are judged or compared.';

/** One row per game, in the order the backend sent (last played first). `bar` is the share of the busiest game's last 30 days. */
export function gameRows(list, nowS) {
  const games = Array.isArray(list) ? list : [];
  const top = Math.max(0, ...games.map((g) => g.hours_30d ?? 0));
  return games.map((g) => {
    const typical = [];
    if (g.gpu_typical != null) typical.push(`graphics ${deg(g.gpu_typical)}`);
    if (g.cpu_typical != null) typical.push(`processor ${deg(g.cpu_typical)}`);
    return {
      key: String(g.key),
      name: String(g.name),
      hours: hoursText(g.hours),
      sessions: plural(g.sessions, 'session', 'sessions'),
      last: agoText(g.last_s, nowS),
      bar: top > 0 && g.hours_30d > 0 ? Math.max(3, Math.round((g.hours_30d / top) * 100)) : 0,
      barText: g.hours_30d > 0 ? `${hoursText(g.hours_30d)} in the last 30 days` : 'Not played in the last 30 days',
      fps: g.fps_typical != null ? `about ${rate(g.fps_typical)} frames per second` : null,
      slow: g.slower ? slowerText(g.slower) : null,
      temps: typical.length ? `${typical.join(' · ')} on average` : 'no temperatures recorded',
      hot: g.hotter ? hotterText(g.hotter) : null,
    };
  });
}

/** The session list of one game: newest first as sent. */
export function sessionRows(lines) {
  return (Array.isArray(lines) ? lines : []).map((r) => {
    const v = rowView({ ...r, name: r.name });
    return { ...v, findings: r.start_findings == null ? null : r.start_findings === 0 ? 'All clear when it started' : `${plural(r.start_findings, 'thing', 'things')} in the way when it started` };
  });
}

/**
 * The peak temperatures of a game's sessions over time, as numbers for an SVG of `w` x `h`.
 * Returns `{ empty, yTicks, xTicks, series }`; each series has `id`, `label` and `points` ({ x, y, v, t }) in time order.
 */
export function chartModel(lines, w = 640, h = 200, pad = { l: 44, r: 14, t: 12, b: 28 }) {
  const list = (Array.isArray(lines) ? lines : []).filter((r) => r.start_s > 0).slice().sort((a, b) => a.start_s - b.start_s);
  const defs = [['gpu', 'Graphics card', 'gpu_peak'], ['cpu', 'Processor', 'cpu_peak']];
  const vals = list.flatMap((r) => defs.map(([, , k]) => r[k]).filter((v) => v != null));
  if (!list.length || !vals.length) return { empty: true, yTicks: [], xTicks: [], series: [] };
  const lo = Math.max(0, Math.floor((Math.min(...vals) - 5) / 10) * 10);
  const hi = Math.max(lo + 10, Math.ceil((Math.max(...vals) + 2) / 10) * 10);
  const t0 = list[0].start_s;
  const t1 = list[list.length - 1].start_s;
  const span = Math.max(t1 - t0, DAY);
  const x = (t) => (list.length === 1 ? pad.l + (w - pad.l - pad.r) / 2 : pad.l + ((t - t0) / span) * (w - pad.l - pad.r));
  const y = (v) => pad.t + (1 - (v - lo) / (hi - lo)) * (h - pad.t - pad.b);
  const step = (hi - lo) / 10 > 2 ? 20 : 10;
  const yTicks = [];
  for (let v = Math.ceil(lo / step) * step; v <= hi; v += step) yTicks.push({ y: y(v), label: `${v}°` });
  const n = Math.min(4, list.length);
  const xTicks = [];
  for (let i = 0; i < n; i++) {
    const t = n === 1 ? t0 : t0 + (span * i) / (n - 1);
    xTicks.push({ x: x(t), t: Math.round(t) });
  }
  const series = defs.map(([id, label, k]) => ({
    id,
    label,
    points: list.filter((r) => r[k] != null).map((r) => ({ x: x(r.start_s), y: y(r[k]), v: r[k], t: r.start_s })),
  })).filter((s) => s.points.length);
  return { empty: false, yTicks, xTicks, series };
}

/** SVG path text through a series' points. */
export function seriesPath(points) {
  if (points.length === 1) return `M${points[0].x.toFixed(1)} ${points[0].y.toFixed(1)}h0.01`;
  return points.map((p, i) => `${i ? 'L' : 'M'}${p.x.toFixed(1)} ${p.y.toFixed(1)}`).join('');
}

/** Short date for the chart's axis, like "3 Dec". */
export function shortDate(t) {
  const d = new Date(t * 1000);
  return `${d.getDate()} ${MONTHS[d.getMonth()]}`;
}

// ---- The in-game overlay (version 5, stage 3) ----

export const OVERLAY_MODES = [
  ['off', 'Off'],
  ['small', 'Small', 'frame rate'],
  ['full', 'Full', 'frame rate, frame-time graph, temperatures'],
];
/** `installed`: whether MangoHud was found; undefined when that could not be looked up. */
export function overlayIntro(installed) {
  const has = installed ? 'which is installed on this PC' : 'a separate program';
  const missing = installed === false ? ' Lunaris did not find it on this PC: until it is installed, the choices here have no effect.' : '';
  return `Lunaris does not draw over games. It uses MangoHud, ${has}.${missing} ${OVERLAY_RULES}`;
}
const OVERLAY_RULES = "For each game you choose what MangoHud shows, and Lunaris writes one small settings file for that game, after showing you exactly what it will say. Your own MangoHud.conf is never touched. MangoHud uses this file instead of your MangoHud.conf for this game. Lunaris copied your current settings into it; later changes to MangoHud.conf won't reach this game until you press Refresh.";
export const RECORD_LABEL = 'Record frame rate for the history';
export const RECORD_HELP = 'MangoHud logs the frame rate while you play. Lunaris reads the log after the session has ended (never during it), keeps the average, the low figure (the slowest 1 % of samples, taken every 50 ms) and the 99th-percentile frame time, and deletes the log. Frame rate is measured for the first 4 hours of a session. This works with the overlay off too: nothing is then shown on screen.';
export const REFRESH_LABEL = 'Refresh from my MangoHud settings';
export const EDITED_NOTE = 'You changed this file; this will replace your changes.';

/** What the overlay part of a game's page shows, from the backend's view and the owner's pick. */
export function overlayModel(v, sel) {
  const stored = { mode: v.mode, record: v.record };
  const changed = sel.mode !== stored.mode || sel.record !== stored.record;
  const removing = v.state === 'ours' && sel.mode === 'off' && !sel.record;
  return {
    editable: v.state === 'none' || v.state === 'ours' || v.state === 'folder_link',
    openFolder: v.state === 'foreign',
    note: v.note || '',
    changed,
    previewLabel: v.state === 'folder_link' ? 'Show what to copy by hand…' : removing ? 'Show what will be removed…' : 'Show what will be written…',
    canRefresh: v.state === 'ours' && (sel.mode !== 'off' || sel.record) && !changed,
    refreshLabel: REFRESH_LABEL,
    editedNote: v.state === 'ours' && v.changed ? EDITED_NOTE : '',
    nameHint: v.conf_name ? v.name_hint || '' : '',
    configNote: v.config_file_note || '',
    where: v.conf_name ? `${v.conf_name} in ${v.path.replace(/\/[^/]*$/, '')}` : '',
    launch: v.everywhere ? { everywhere: true, text: v.everywhere } : { everywhere: false, line: v.launch, where: v.launch_where, gamescope: v.gamescope_note },
  };
}

/** The title and button of the preview dialog for what the backend would do. */
export function previewWords(p) {
  if (p.action === 'remove') return { title: 'Remove this file?', action: 'Remove the file' };
  if (p.action === 'write') return { title: 'Write this file?', action: 'Write the file' };
  if (p.action === 'by_hand') return { title: 'Copy this by hand', action: null };
  return { title: 'Nothing to change', action: null };
}

/** The average frame rate of each session over time, like `chartModel` with one line. */
export function fpsChartModel(lines, w = 640, h = 200, pad = { l: 44, r: 14, t: 12, b: 28 }) {
  const list = (Array.isArray(lines) ? lines : []).filter((r) => r.start_s > 0 && r.fps_avg != null).slice().sort((a, b) => a.start_s - b.start_s);
  if (!list.length) return { empty: true, yTicks: [], xTicks: [], points: [] };
  const vals = list.map((r) => r.fps_avg);
  const lo = Math.max(0, Math.floor((Math.min(...vals) - 5) / 10) * 10);
  const hi = Math.max(lo + 10, Math.ceil((Math.max(...vals) + 2) / 10) * 10);
  const t0 = list[0].start_s;
  const t1 = list[list.length - 1].start_s;
  const span = Math.max(t1 - t0, DAY);
  const x = (t) => (list.length === 1 ? pad.l + (w - pad.l - pad.r) / 2 : pad.l + ((t - t0) / span) * (w - pad.l - pad.r));
  const y = (v) => pad.t + (1 - (v - lo) / (hi - lo)) * (h - pad.t - pad.b);
  const step = (hi - lo) > 80 ? 40 : (hi - lo) > 40 ? 20 : 10;
  const yTicks = [];
  for (let v = Math.ceil(lo / step) * step; v <= hi; v += step) yTicks.push({ y: y(v), label: String(v) });
  const n = Math.min(4, list.length);
  const xTicks = [];
  for (let i = 0; i < n; i++) {
    const t = n === 1 ? t0 : t0 + (span * i) / (n - 1);
    xTicks.push({ x: x(t), t: Math.round(t) });
  }
  return { empty: false, yTicks, xTicks, points: list.map((r) => ({ x: x(r.start_s), y: y(r.fps_avg), v: r.fps_avg, t: r.start_s })) };
}

/** The row of the game a link or a click named: by its key, or by an older key it is also stored under. */
export function findGame(games, pick) {
  if (!pick || !Array.isArray(games)) return null;
  return games.find((g) => g.key === pick) ?? games.find((g) => Array.isArray(g.aliases) && g.aliases.includes(pick)) ?? null;
}

/**
 * What a new list does to the game that is open: 'same' (its own row did not change: nothing is redrawn, so
 * unsaved choices in its overlay panel survive), 'changed' (redraw its figures, keep the overlay panel) or 'gone'.
 */
export function openGameChange(oldList, newList, pick) {
  const was = findGame(oldList, pick);
  const now = findGame(newList, pick);
  if (!now) return 'gone';
  return was && JSON.stringify(was) === JSON.stringify(now) ? 'same' : 'changed';
}
