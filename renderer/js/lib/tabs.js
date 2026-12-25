// A page with tabs (Problems, History): the title, the row of tabs and one panel for each. The router owns the
// address and the tab is part of it, so a tab, a card's button and a saved line all open a place the same way.
// A part is built the first time its tab is opened and stays until the page is left: going to another tab and back
// reads nothing again. A part has `mount(panel)` and `unmount()`, and may have `shown()`, `hidden()` and `follow()`
// (the address names something in the part that is open already).
import { TABS, pageFromHash, tabOf } from './route.js';

/** The arrow keys pass over a tab on the way to another: a part that was never opened starts only after this rest. */
export const KEY_REST_MS = 350;

/** The tab a key goes to from tab `i` of `n`, round at both ends; -1 for a key that is not for the tabs. */
export function tabKey(key, i, n) {
  if (key === 'ArrowRight') return (i + 1) % n;
  if (key === 'ArrowLeft') return (i - 1 + n) % n;
  if (key === 'Home') return 0;
  if (key === 'End') return n - 1;
  return -1;
}

/** Whether `el` is on a tab that is not the open one: its timers rest then. */
export const tabHidden = (el) => !!el?.closest?.('.tab-panel[hidden]');

/** The place an address opens, in the words of the sidebar and the tabs: "Problems, From the logs". */
export function placeName(hash) {
  const page = pageFromHash(hash);
  const name = document.querySelector(`.sidebar a[data-page="${page}"] .nav-text`)?.textContent.trim() ?? 'its page';
  const tab = TABS[page]?.find((t) => t.id === tabOf(hash));
  return tab ? `${name}, ${tab.title}` : name;
}

function h(tag, cls, text) {
  const n = document.createElement(tag);
  if (cls) n.className = cls;
  if (text != null) n.textContent = text;
  return n;
}

/** `parts` is `{ [tab id]: part }`, for the tabs of `page` in route.js. */
export function tabbedPage(page, title, parts) {
  const list = TABS[page];
  let S = null;

  /** The owner chose a tab: the address follows (no step of Back for it) and the router brings it here. */
  function choose(id, byKeys = false) {
    const to = `#${page}?tab=${id}`;
    if (location.hash === to) return;
    S.byKeys = byKeys;
    history.replaceState(history.state, '', to);
    document.dispatchEvent(new Event('lunaris-address'));
    if (S) S.byKeys = false;
  }

  function build(el) {
    const root = h('div', `tabbed ${page}`);
    const row = h('div', 'tabs page-tabs');
    row.setAttribute('role', 'tablist');
    row.setAttribute('aria-label', title);
    const me = { el, root, row, tabs: {}, panels: {}, open: null, built: new Set(), scroll: new Map(), rest: null, byKeys: false };
    for (const t of list) {
      const b = h('button', 'tab');
      b.type = 'button';
      b.id = `tab-${t.id}`;
      b.setAttribute('role', 'tab');
      b.setAttribute('aria-controls', `panel-${t.id}`);
      const n = h('span', 'tab-count num');
      n.hidden = true;
      b.append(h('span', null, t.title), n);
      b.addEventListener('click', () => choose(t.id));
      const p = h('div', 'tab-panel');
      p.id = `panel-${t.id}`;
      p.setAttribute('role', 'tabpanel');
      p.setAttribute('aria-labelledby', b.id);
      p.hidden = true;
      me.tabs[t.id] = b;
      me.panels[t.id] = p;
      row.append(b);
    }
    row.addEventListener('keydown', (e) => {
      if (e.ctrlKey || e.altKey || e.metaKey) return;
      const to = tabKey(e.key, list.findIndex((t) => t.id === me.open), list.length);
      if (to < 0) return;
      e.preventDefault();
      choose(list[to].id, true);
      me.tabs[list[to].id].focus();
    });
    root.append(h('h1', null, title), row, ...list.map((t) => me.panels[t.id]));
    el.append(root);
    return me;
  }

  async function start(me, id) {
    me.built.add(id);
    try {
      await parts[id].mount(me.panels[id]);
    } catch (e) {
      console.error(e);
      if (S === me) me.panels[id].textContent = `Could not open ${list.find((t) => t.id === id).title}.`;
    }
  }

  function open(id) {
    const me = S;
    const was = me.open;
    if (was === id) {
      if (me.built.has(id)) parts[id].follow?.();
      return null;
    }
    clearTimeout(me.rest);
    if (was) {
      me.scroll.set(was, me.el.scrollTop);
      if (me.built.has(was)) parts[was].hidden?.();
    }
    // A button inside the tab that goes away had the keyboard: its place is now the new tab.
    const held = was && me.panels[was].contains(document.activeElement);
    me.open = id;
    for (const t of list) {
      const on = t.id === id;
      me.tabs[t.id].classList.toggle('on', on);
      me.tabs[t.id].setAttribute('aria-selected', String(on));
      me.tabs[t.id].tabIndex = on ? 0 : -1;
      me.panels[t.id].hidden = !on;
      me.panels[t.id].classList.toggle('tab-in', on && !!was);
    }
    if (held) me.tabs[id].focus({ preventScroll: true });
    if (was) me.el.scrollTop = me.scroll.get(id) ?? 0;
    if (me.built.has(id)) {
      parts[id].shown?.();
      parts[id].follow?.();
      return null;
    }
    if (!me.byKeys) return start(me, id);
    me.rest = setTimeout(() => { if (S === me) start(me, id); }, KEY_REST_MS);
    return null;
  }

  const api = {
    async mount(el) {
      api.unmount();
      S = build(el);
      await open(tabOf(location.hash));
    },
    /** The address changed and is still this page's. */
    follow() { if (S) open(tabOf(location.hash)); },
    unmount() {
      if (!S) return;
      clearTimeout(S.rest);
      for (const id of S.built) parts[id].unmount();
      S = null;
    },
    /** The small number beside a tab's name; none for 0. */
    count(id, n) {
      const el = S?.tabs[id].querySelector('.tab-count');
      if (!el) return;
      const text = n > 99 ? '99+' : String(n);
      if (el.textContent !== text) el.textContent = text;
      el.hidden = !n;
    },
  };
  return api;
}
