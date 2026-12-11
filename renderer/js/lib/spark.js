// Small line chart on a canvas. Each series: { points: (number|null)[] on a 0..100 scale, color }.
function resolveColor(c) {
  const m = /^var\((--[\w-]+)\)$/.exec(c ?? '');
  return m ? getComputedStyle(document.documentElement).getPropertyValue(m[1]).trim() : c;
}

// `slots` fixes how many readings the full width holds (the line is then right-aligned and grows leftwards);
// `edges` also draws the lines at 0 and the top.
export function lineChart(canvas, series, { max = 100, slots: fixedSlots = 0, edges = false } = {}) {
  const dpr = window.devicePixelRatio || 1;
  const w = canvas.clientWidth;
  const h = canvas.clientHeight;
  if (!w || !h) return;
  if (canvas.width !== Math.round(w * dpr) || canvas.height !== Math.round(h * dpr)) {
    canvas.width = Math.round(w * dpr);
    canvas.height = Math.round(h * dpr);
  }
  const g = canvas.getContext('2d');
  g.setTransform(dpr, 0, 0, dpr, 0, 0);
  g.clearRect(0, 0, w, h);

  const pad = 3;
  const y = (v) => pad + (1 - Math.min(max, Math.max(0, v)) / max) * (h - 2 * pad);

  g.strokeStyle = resolveColor('var(--line)');
  g.lineWidth = 1;
  g.setLineDash([2, 4]);
  for (const f of edges ? [0, 0.25, 0.5, 0.75, 1] : [0.25, 0.5, 0.75]) {
    const gy = Math.round(pad + f * (h - 2 * pad)) + 0.5;
    g.beginPath(); g.moveTo(0, gy); g.lineTo(w, gy); g.stroke();
  }
  g.setLineDash([]);

  const slots = fixedSlots || Math.max(...series.map((s) => s.points.length), 2);
  const step = w / (slots - 1);
  g.lineWidth = 1.7;
  g.lineJoin = 'round';
  g.lineCap = 'round';
  for (const s of series) {
    g.strokeStyle = resolveColor(s.color);
    g.beginPath();
    let pen = false;
    const off = slots - s.points.length; // right-align: newest at the right edge
    s.points.forEach((v, i) => {
      if (v == null) { pen = false; return; }
      const px = (off + i) * step;
      if (pen) g.lineTo(px, y(v)); else g.moveTo(px, y(v));
      pen = true;
    });
    g.stroke();
  }
}
