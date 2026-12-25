// What the Overview says about a graphics card: one with all its readings, one that is asleep, and one that
// does not tell everything. Pure.
import { percent, temp, watts, ghz, bytes } from './format.js';
import { gbPair, shortGpu } from './overviewmodel.js';

const DASH = '—';
const UNKNOWN = 'Not reported';
const mbBytes = (mb) => (mb == null ? null : mb * 1048576);

/** The card the dial, the graph and the tray speak of: the separate one, else the first. */
export const mainGpu = (x) => x?.gpus?.find((g) => g.kind === 'discrete') ?? x?.gpus?.[0] ?? null;

export const gpuKind = (g) => ({ discrete: 'Separate card', integrated: 'Built into the processor' })[g.kind] ?? '';

/** An Intel chip with nothing to draw reports a clock of 0. */
const clock = (g) => (g.clock_mhz === 0 ? 'At rest' : ghz(g.clock_mhz));

/** The load in the graph's legend. */
export function gpuLoad(g) {
  if (g?.asleep) return 'asleep';
  return g?.missing && g.load_pct == null ? 'not reported' : percent(g?.load_pct);
}

/** The Overview's dial and the two figures under it. */
export function gpuTile(g) {
  const title = 'Every graphics card, in detail';
  if (!g) return { model: 'None found', temp_c: null, value: 0, label: DASH, stats: [['Power', DASH], ['Video memory', DASH]], title };
  const model = [shortGpu(g.name), g.temp_c == null ? null : temp(g.temp_c)].filter(Boolean).join(' · ');
  const tile = { model, temp_c: g.temp_c, value: g.load_pct ?? 0, label: percent(g.load_pct), title };
  if (g.asleep) return { ...tile, label: 'Asleep', stats: [['Why', 'Not in use'], ['Wakes', 'When used']] };
  if (g.missing && g.load_pct == null) {
    const told = [['Power', g.watts, watts(g.watts)], ['Clock', g.clock_mhz, clock(g)]].find(([, v]) => v != null);
    return { ...tile, stats: [['Load', UNKNOWN], told ? [told[0], told[2]] : ['Temperature', g.temp_c == null ? UNKNOWN : temp(g.temp_c)]] };
  }
  return { ...tile, stats: [['Power', watts(g.watts)], ['Video memory', gbPair(g.vram_used_mb, g.vram_total_mb)]] };
}

/** The card's rows in the dialog. What a card of its kind never tells has no row: `gpuNote` says it once. */
export function gpuRows(g) {
  if (g.asleep) return [];
  const rows = [
    ['Load', g.load_pct, percent(g.load_pct)],
    ['Temperature', g.temp_c, temp(g.temp_c)],
    ['Power use', g.watts, watts(g.watts)],
    ['Clock speed', g.clock_mhz, clock(g)],
    ['Video memory', g.vram_total_mb, g.vram_total_mb == null ? DASH : `${bytes(mbBytes(g.vram_used_mb))} of ${bytes(mbBytes(g.vram_total_mb))}`],
    ['Voltage', g.volts, g.volts == null ? DASH : `${g.volts.toFixed(3)} V`],
  ];
  return rows.filter(([, v]) => !g.missing || v != null).map(([k, , text]) => [k, text]);
}

/** The sentence under the rows; '' when there is nothing to add. */
export const gpuNote = (g) => (g.asleep ? 'Asleep to save power. It wakes by itself when a program needs it, and Lunaris does not wake it.' : g.missing ?? '');
