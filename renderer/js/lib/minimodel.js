// The mini window's numbers: four dials and the worst state, from one reading and the alert limits
// of Settings. Pure; the window draws them.
import { levelFor } from './motion.js';
import { percent, temp } from './format.js';
import { usedPct } from './space.js';

const RANK = { calm: 0, warn: 1, alarm: 2 };
export const worst = (levels) => levels.reduce((a, b) => (RANK[b] > RANK[a] ? b : a), 'calm');

const mainGpu = (s) => s.gpus?.find((g) => g.kind === 'discrete') ?? s.gpus?.[0] ?? null;
const mainDrive = (s) => s.drives?.find((d) => d.mount === '/') ?? null;
const pct = (used, total) => (total ? (used / total) * 100 : null);

/** The four dials in the Overview's order: processor, graphics card, memory, main drive. */
export function miniDials(s, limits = {}) {
  const g = mainGpu(s);
  const d = mainDrive(s);
  const memPct = pct(s.mem?.used_kb, s.mem?.total_kb);
  const drivePct = d ? usedPct(d) : null;
  return [
    { id: 'cpu', name: 'Processor', color: 'var(--c1)', value: s.cpu?.load_pct ?? 0, label: percent(s.cpu?.load_pct), level: levelFor(s.cpu?.temp_c, limits.cpu_temp) },
    { id: 'gpu', name: 'Graphics', color: 'var(--c2)', value: g?.load_pct ?? 0, label: g ? percent(g.load_pct) : '—', level: levelFor(g?.temp_c, limits.gpu_temp) },
    { id: 'mem', name: 'Memory', color: 'var(--c3)', value: memPct ?? 0, label: percent(memPct), level: levelFor(memPct, limits.memory) },
    { id: 'drive', name: 'Drive', color: 'var(--c4)', value: drivePct ?? 0, label: d ? percent(drivePct) : '—', level: levelFor(drivePct, limits.disk) },
  ];
}

/** The worst state over everything that has an alert limit, drive heat included. */
export function worstState(s, limits = {}) {
  const levels = miniDials(s, limits).map((x) => x.level);
  const hottestDrive = Math.max(...(s.drives ?? []).map((d) => d.temp_c).filter((t) => Number.isFinite(t)), -Infinity);
  if (Number.isFinite(hottestDrive)) levels.push(levelFor(hottestDrive, limits.drive_temp));
  return worst(levels);
}

// ---- the moon view (Version 6): one moon instead of four dials ----

/** What the mini window can show; four dials until the owner switches. */
export const MINI_VIEWS = ['dials', 'moon'];
export const miniView = (v) => (MINI_VIEWS.includes(v) ? v : 'dials');

const r2 = (v) => String(Math.round(v * 100) / 100);

/**
 * The lit part of a moon of radius `r` at (`cx`, `cy`) for `pct` (0–100) lit, as an SVG path, lit
 * from the right like the sky's crescent. The limb is a half circle down the right side; the
 * terminator comes back up as half an ellipse `r·|1 − 2f|` wide, bowing right for a crescent and
 * left past half, so the lit area is exactly f of the disc. Nothing at 0, a straight edge at 50,
 * the whole disc at 100.
 */
export function moonPath(pct, cx, cy, r) {
  const f = Math.min(1, Math.max(0, Number(pct) || 0) / 100);
  const top = `${r2(cx)} ${r2(cy - r)}`, bottom = `${r2(cx)} ${r2(cy + r)}`, R = r2(r);
  if (f <= 0) return '';
  if (f >= 1) return `M ${top} A ${R} ${R} 0 1 1 ${bottom} A ${R} ${R} 0 1 1 ${top} Z`;
  const limb = `M ${top} A ${R} ${R} 0 0 1 ${bottom}`;
  if (f === 0.5) return `${limb} L ${top} Z`;
  return `${limb} A ${r2(r * Math.abs(1 - 2 * f))} ${R} 0 0 ${f < 0.5 ? 0 : 1} ${top} Z`;
}

/** Every part that reports a temperature, by its plain name. */
function partTemps(s) {
  const out = [];
  if (Number.isFinite(s.cpu?.temp_c)) out.push(['Processor', s.cpu.temp_c]);
  for (const g of s.gpus ?? []) if (Number.isFinite(g?.temp_c)) out.push(['Graphics card', g.temp_c]);
  for (const t of s.mem?.stick_temps_c ?? []) if (Number.isFinite(t)) out.push(['Memory', t]);
  for (const d of s.drives ?? []) if (Number.isFinite(d?.temp_c)) out.push(['Drive', d.temp_c]);
  return out;
}

/**
 * The moon: lit as far as the processor is busy, its rim in the colour of the worst state of any
 * part (the same as the dials' edge), and the hottest part's temperature and name under it.
 */
export function moonView(s, limits = {}) {
  // An unknown load is never shown as 0: `load` is null and the moon is drawn as a dim rim only.
  const raw = s.cpu?.load_pct;
  const load = Number.isFinite(raw) ? Math.min(100, Math.max(0, raw)) : null;
  const hot = partTemps(s).reduce((a, b) => (!a || b[1] > a[1] ? b : a), null);
  const tempText = hot ? temp(hot[1]) : '—';
  const part = hot ? hot[0] : 'No temperature';
  const busy = load == null ? 'Processor load not available.' : `Processor ${percent(load)} busy.`;
  const label = `${busy} ${hot ? `Hottest: ${part}, ${tempText}.` : 'No temperature is known.'}`;
  return { load, state: worstState(s, limits), temp: tempText, part, label };
}
