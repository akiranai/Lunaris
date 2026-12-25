// "What's normal": the learned idle and load temperatures per part, in plain words. Pure.

export const LEARNING = 'Lunaris is still learning what is normal for this computer.';
export const NOTE = 'Idle and under load are told apart by how busy the part was (a ten-minute average), and each day counts once. When the last seven days run 6 °C or more warmer than the seven days that ended three weeks earlier, the Problems page says so.';

const deg = (v) => `${Math.round(v)} °C`;
const plural = (n, one, many) => `${n} ${n === 1 ? one : many}`;

/** The "What's normal" strip for the History page: `{ learning, lead, parts: [{ id, label, text }], note }`. */
export function normalStrip(view) {
  const need = view?.need_days ?? 14;
  const parts = Array.isArray(view?.parts) ? view.parts : [];
  if (!parts.length) {
    return { learning: true, lead: `${LEARNING} It needs ${plural(need, 'day', 'days')} of readings to say what is usual and has none yet.`, parts: [], note: NOTE };
  }
  const rows = parts.map((p) => {
    const t = p.typical;
    if (!t) {
      const more = Math.max(1, need - p.days);
      return { id: p.id, label: p.label, known: false, text: `${plural(more, 'more day', 'more days')} needed (${p.days} of ${need} so far)` };
    }
    const bits = [];
    if (t.idle != null) bits.push(`about ${deg(t.idle)} idle`);
    if (t.load != null) bits.push(`about ${deg(t.load)} under load`);
    return { id: p.id, label: p.label, known: true, text: bits.length ? bits.join(', ') : 'no idle or load days in the last four weeks' };
  });
  const learning = rows.some((r) => !r.known);
  return { learning, lead: learning ? `${LEARNING} A part needs ${plural(need, 'day', 'days')} of readings.` : 'What is normal for this computer, from the last four weeks:', parts: rows, note: NOTE };
}
