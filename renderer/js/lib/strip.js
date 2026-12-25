// The menu as a strip of icons, in windows under 800 px (the stylesheet draws it, see "The menu as a strip" at its
// end). Two things need a script: the name of an entry beside its icon, because a strip that scrolls would cut off
// anything that sticks out of it, and the marks that say there is more above or below.

/** The windows that have the strip: the same words as in the stylesheet (a test compares them). */
export const STRIP = '(max-width: 799.98px)';

/** Where a name of height `h` goes: beside the icon (its rectangle), level with its middle, inside a window `winH` high. */
export function nameAt(icon, h, winH, gap = 12, edge = 4) {
  const top = icon.top + (icon.height - h) / 2;
  return { left: Math.round(icon.right + gap), top: Math.round(Math.max(edge, Math.min(top, winH - h - edge))) };
}

/** At which ends a list hides entries: scrolled by `top`, `view` high, `full` high in all. Half pixels do not count. */
export const moreEnds = (top, view, full) => ({ up: top > 1, down: top + view < full - 1 });

export function startStrip(nav, doc = document, win = window) {
  const narrow = win.matchMedia(STRIP);
  const list = nav.querySelector('.nav-groups');
  // The link itself keeps its name for a screen reader; this is the same word for the eye.
  const name = doc.createElement('div');
  name.className = 'nav-name';
  name.setAttribute('aria-hidden', 'true');
  name.hidden = true;
  doc.body.append(name);

  // The pointer's entry goes before the keyboard's; a name that was put away (Esc, a click) stays away until the
  // pointer or the keyboard comes to an entry anew.
  let pointed = null, focused = null;
  const show = () => {
    const a = pointed ?? focused;
    const r = narrow.matches && a ? a.getBoundingClientRect() : null;
    const view = r && list.getBoundingClientRect();
    // An icon that was scrolled out of the strip has no name beside it.
    const on = !!r && r.top + r.height / 2 > view.top && r.top + r.height / 2 < view.bottom;
    name.hidden = !on;
    if (!on) return;
    name.textContent = a.querySelector('.nav-text').textContent;
    const at = nameAt(r, name.offsetHeight, win.innerHeight);
    name.style.left = `${at.left}px`;
    name.style.top = `${at.top}px`;
  };
  const away = () => { pointed = null; focused = null; show(); };
  const marks = () => {
    const m = narrow.matches ? moreEnds(list.scrollTop, list.clientHeight, list.scrollHeight) : { up: false, down: false };
    nav.classList.toggle('more-up', m.up);
    nav.classList.toggle('more-down', m.down);
  };
  const settle = () => { marks(); show(); };
  const reveal = (a) => { if (narrow.matches) a?.scrollIntoView({ block: 'nearest' }); };

  nav.addEventListener('pointerover', (e) => {
    const a = e.pointerType === 'touch' ? null : e.target.closest('a');
    if (a !== pointed) { pointed = a; show(); }
  });
  nav.addEventListener('pointerleave', () => { pointed = null; show(); });
  nav.addEventListener('focusin', (e) => {
    const a = e.target.closest('a');
    focused = a?.matches(':focus-visible') ? a : null;
    // Not only just in view, but clear of the faded edge (the stylesheet's scroll-padding).
    if (focused) reveal(focused);
    settle();
  });
  nav.addEventListener('focusout', () => { focused = null; show(); });
  nav.addEventListener('click', away);
  doc.addEventListener('keydown', (e) => { if (e.key === 'Escape') away(); });
  list.addEventListener('scroll', settle, { passive: true });
  // The open page's icon is in view, also after a shortcut or at the start.
  doc.addEventListener('lunaris-page-mounted', () => { reveal(nav.querySelector('a.active')); settle(); });
  new win.ResizeObserver(settle).observe(list);
  settle();
}
