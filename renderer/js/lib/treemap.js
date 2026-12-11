// Squarified treemap (Bruls, Huizing, van Wijk). Pure maths, no DOM.
// layout(items[{id, size}], width, height) -> [{id, x, y, w, h}], biggest first.
// Items with size <= 0 are left out; the rectangles tile the area exactly.

// Worst aspect ratio of a row of areas laid along a side of length `side`.
function worst(row, sum, side) {
  const s2 = side * side;
  const sum2 = sum * sum;
  return Math.max((s2 * row.max) / sum2, sum2 / (s2 * row.min));
}

export function layout(items, width, height) {
  if (!(width > 0) || !(height > 0)) return [];
  const kept = (items || []).filter((it) => it && it.size > 0).sort((a, b) => b.size - a.size);
  if (!kept.length) return [];
  const total = kept.reduce((a, it) => a + it.size, 0);
  const scale = (width * height) / total;
  const nodes = kept.map((it) => ({ id: it.id, area: it.size * scale }));

  const out = [];
  let x = 0, y = 0, w = width, h = height;
  let i = 0;
  while (i < nodes.length) {
    const side = Math.min(w, h);
    // Grow the row while the worst aspect ratio keeps improving.
    let end = i;
    let sum = 0;
    const row = { min: Infinity, max: 0 };
    let best = Infinity;
    while (end < nodes.length) {
      const a = nodes[end].area;
      const next = { min: Math.min(row.min, a), max: Math.max(row.max, a) };
      const score = worst(next, sum + a, side);
      if (end > i && score > best) break;
      best = score;
      row.min = next.min;
      row.max = next.max;
      sum += a;
      end++;
    }
    // The row fills a strip across the short side.
    const thick = sum / side;
    let pos = 0;
    for (let k = i; k < end; k++) {
      const len = k === end - 1 ? side - pos : nodes[k].area / thick;
      if (w >= h) out.push({ id: nodes[k].id, x, y: y + pos, w: thick, h: len });
      else out.push({ id: nodes[k].id, x: x + pos, y, w: len, h: thick });
      pos += len;
    }
    if (w >= h) { x += thick; w -= thick; } else { y += thick; h -= thick; }
    i = end;
  }
  return out;
}
