// Where words stand in the window, for the painted lake: there it is dimmed (js/lake/lake-model.js quietAt), and where
// nothing is written it is seen as it is painted. Measured on the open page: the menu's entries, the page's head as far
// as its words reach, and the page's cards down to the last line. A page that scrolls has words all the way down, and
// as soon as it is scrolled, up to the window's upper edge too.

/** A block taller than this (px, at the ordinary text size) is no line of the page's head any more: the cards begin. */
const HEAD_LINE = 84;
/** What stands in the head on a dark plate of its own (observatory.css, the rules under [data-sky="lake"]): the scene stays open behind it. */
const PLATED = '.ov-pill, .ov-mini, .net-since, .ap-head > .btn';
/** Room below the last line of a page, px. */
const FOOT = 26;
/** Scrolled further than this (px) a page has words where its head was. */
const SCROLLED = 4;
const MENU_SOFT = 40;

/**
 * The spots for the lake, from what was measured (all in px of the window, each may be null): `menu` { right, bottom },
 * `head` { left, right, bottom } the words of the page's head, `body` { left, top, right, bottom } the place of its cards.
 */
export function readingSpots({ menu = null, head = null, body = null }) {
  const out = [];
  // The menu has a dark ground of its own; its dimming ends inside it, so that none of it lies on the page beside it.
  if (menu) out.push({ left: 0, top: 0, right: menu.right - MENU_SOFT, bottom: menu.bottom, part: 0.7, soft: MENU_SOFT });
  if (head) out.push({ left: head.left, top: 0, right: head.right, bottom: head.bottom });
  if (body) out.push(body);
  return out;
}

/** The boxes of the words and small pictures in `el` that are on screen; `not`: what to leave out with all that is in it. */
function* lines(el, not = null) {
  const doc = el.ownerDocument;
  const walk = doc.createTreeWalker(el, NodeFilter.SHOW_TEXT | NodeFilter.SHOW_ELEMENT, (n) => (not && n.nodeType === 1 && n.matches(not) ? NodeFilter.FILTER_REJECT : NodeFilter.FILTER_ACCEPT));
  const range = doc.createRange();
  for (let n = walk.currentNode; n; n = walk.nextNode()) {
    let r = null;
    if (n.nodeType === 3) { if (n.data.trim()) { range.selectNodeContents(n); r = range.getBoundingClientRect(); } }
    else if (/^(svg|img|canvas|input|select|textarea)$/i.test(n.tagName)) r = n.getBoundingClientRect();
    if (r && r.width > 0 && r.height > 0) yield r;
  }
}

/** What stands one under the other on the page. A wrapper that has no box of its own (`display: contents`) is looked into. */
function* blocksOf(root) {
  for (const el of root?.children ?? []) {
    const r = el.getBoundingClientRect();
    if (r.height > 0) yield { el, r };
    else yield* blocksOf(el);
  }
}

const scrolled = (page) => page.scrollTop > SCROLLED;

/** Measures the open page and the menu. */
export function measureReading(page, sidebar, text = 1) {
  const p = page.getBoundingClientRect();
  const last = sidebar && [...sidebar.querySelectorAll('.nav-groups a')].at(-1)?.getBoundingClientRect();
  const menu = last?.height > 0 ? { right: sidebar.getBoundingClientRect().right, bottom: last.bottom } : null;
  const blocks = [...blocksOf(page.firstElementChild)];
  if (!blocks.length || p.width <= 0) return { menu };
  const up = page.scrollTop; // the head is measured as if the page stood at its top
  const first = blocks.findIndex((b) => b.r.height > HEAD_LINE * text);
  const heads = first < 0 ? blocks : blocks.slice(0, first), rest = first < 0 ? [] : blocks.slice(first);
  let head = null;
  for (const b of heads) {
    for (const r of lines(b.el, PLATED)) {
      head = { left: Math.min(head?.left ?? r.left, r.left), right: Math.max(head?.right ?? 0, r.right), bottom: Math.max(head?.bottom ?? 0, r.bottom + up) };
    }
  }
  if (!rest.length) return { menu, head };
  // From the menu's edge on: between the two a bright strip would stand. At the right the scene is left open beside the cards.
  const left = p.left, right = Math.max(...rest.map((b) => b.r.right)), top = scrolled(page) ? p.top : Math.min(...rest.map((b) => b.r.top)) + up;
  let bottom = p.bottom;
  if (page.scrollHeight <= page.clientHeight + 2) {
    bottom = top;
    for (const b of rest) for (const r of lines(b.el)) bottom = Math.max(bottom, r.bottom);
    bottom = Math.min(p.bottom, bottom + FOOT);
  }
  return { menu, head, body: { left, top, right, bottom } };
}

/**
 * Tells `onSpots` where words stand: now, whenever the page, what is on it or the window's size has changed and come to
 * rest, and when a page leaves its top or comes back to it (not while it is scrolled further).
 */
export function watchReading({ page, sidebar, onSpots, onMenu = () => {}, textSize = () => 1 }) {
  let timer = null, seen = [], further = false;
  const look = () => {
    clearTimeout(timer);
    timer = null;
    further = scrolled(page);
    const m = measureReading(page, sidebar, textSize());
    onMenu(m.menu);
    if (m.head || m.body) onSpots(readingSpots(m)); // a page that is only just being built says nothing yet
  };
  const soon = () => { clearTimeout(timer); timer = setTimeout(look, 90); };
  const sizes = new ResizeObserver(soon);
  const watch = () => {
    for (const el of seen) sizes.unobserve(el);
    const root = page.firstElementChild;
    seen = root ? [root, ...root.children] : [];
    for (const el of seen) sizes.observe(el);
    soon();
  };
  new MutationObserver(watch).observe(page, { childList: true });
  document.addEventListener('lunaris-page-mounted', watch);
  page.addEventListener('scroll', () => { if (scrolled(page) !== further) look(); }, { passive: true });
  sizes.observe(page);
  watch();
  return { look };
}
