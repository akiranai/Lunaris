// A line to copy: shown as plain text (selectable) with a Copy button. Lunaris never writes it anywhere.
function h(tag, cls, text) {
  const n = document.createElement(tag);
  if (cls) n.className = cls;
  if (text != null) n.textContent = text;
  return n;
}

export function copyField(line) {
  const wrap = h('div', 'adv-copy');
  const code = h('code', 'adv-line', line);
  const done = h('span', 'muted adv-copied');
  const b = h('button', 'btn adv-copy-btn', 'Copy');
  b.type = 'button';
  b.addEventListener('click', async () => {
    try {
      await navigator.clipboard.writeText(line);
      done.textContent = 'Copied';
    } catch {
      // No clipboard access: select the line so it can be copied by hand.
      const r = document.createRange();
      r.selectNodeContents(code);
      const sel = getSelection();
      sel.removeAllRanges();
      sel.addRange(r);
      done.textContent = 'Selected; press Ctrl+C';
    }
  });
  wrap.append(code, b, done);
  return wrap;
}
