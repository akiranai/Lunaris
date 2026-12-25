// The news card above the waiting updates (on the Apps page): "Read before you update". It asks the backend when
// the page opens, which answers from a 30-minute cache or reads the two news feeds, and again on "Check again".
// Nothing polls. All feed text goes in with textContent only; "Open in browser" sends the link back to Rust,
// which opens it only if it is one of the links just shown, on one of the two news sites.
import { call } from '../api.js';
import { patch } from '../lib/patch.js';
import { HEADING, INTRO, LOADING, COULD_NOT, SNAPSHOTS_LINK, CHECK_AGAIN, OPEN_IN_BROWSER, NEEDS_CHIP, itemView, summaryLine, ordered } from '../lib/newsmodel.js';

function h(tag, cls, text) {
  const n = document.createElement(tag);
  if (cls) n.className = cls;
  if (text != null) n.textContent = text;
  return n;
}

/** Builds the card into `host` and starts the first read. Returns `{ stop }`. */
// One look at the news takes at most 12 seconds (both feeds together): keep asking a little longer than that.
const READ_RETRY_MS = 3000;
const READ_TRIES = 6; // 18 s

export function mountNews(host) {
  const me = { alive: true, busy: false, view: null, error: '', wayBack: null, openMsg: '', retries: 0 };
  const draw = () => {
    if (me.alive) patch(host, [card(me, refresh, openLink)]);
  };
  async function refresh(force) {
    if (me.busy) return;
    me.busy = true;
    me.error = '';
    draw();
    const [view, way] = await Promise.all([
      call('news_view', { force }).catch((e) => ({ error: String(e?.message ?? e) })),
      call('news_way_back').catch(() => null),
    ]);
    me.busy = false;
    if (!me.alive) return;
    if (view && Array.isArray(view.items)) me.view = view;
    else me.error = view?.error || COULD_NOT;
    // A read that was already running (the page was left and opened again): ask again shortly, without forcing.
    if (!me.view && /being read right now/.test(me.error) && me.retries++ < READ_TRIES) setTimeout(() => { if (me.alive) refresh(false); }, READ_RETRY_MS);
    if (way && typeof way.text === 'string') me.wayBack = way;
    draw();
  }
  async function openLink(link) {
    try {
      await call('news_open', { link });
      me.openMsg = '';
    } catch (e) {
      me.openMsg = String(e?.message ?? e);
    }
    draw();
  }
  draw();
  refresh(false);
  return { stop() { me.alive = false; } };
}

function card(me, refresh, openLink) {
  const box = h('section', 'panel ap-news');
  const top = h('div', 'ap-up-head');
  top.append(h('h2', null, HEADING));
  const again = h('button', 'btn btn-tiny', me.busy ? 'Reading…' : CHECK_AGAIN);
  again.type = 'button';
  again.disabled = me.busy;
  again.dataset.key = 'again';
  again.onclick = () => refresh(true);
  top.append(again);
  box.append(top, h('p', 'muted ap-news-intro', INTRO));
  const v = me.view;
  if (!v) {
    box.append(h('p', 'muted', me.busy ? LOADING : me.error || COULD_NOT));
  } else {
    box.append(h('p', 'ap-news-scope muted', v.scope));
    const sum = summaryLine(v);
    if (sum) box.append(h('p', 'ap-news-summary', sum));
    if (v.failure) box.append(h('p', 'ap-up-warn', v.failure));
    if (me.error) box.append(h('p', 'ap-up-warn', me.error));
    const list = h('div', 'ap-news-list');
    for (const it of ordered(v.items)) {
      const x = itemView(it);
      const row = h('article', `ap-news-item${x.needs ? ' needs' : ''}`);
      row.dataset.key = x.link || x.title;
      const head = h('div', 'ap-news-head');
      head.append(h('span', 'ap-news-title', x.title));
      if (x.needs) head.append(h('span', 'ov-chip tone-hot ap-news-chip', NEEDS_CHIP));
      row.append(head, h('div', 'muted ap-news-meta', x.meta));
      if (x.excerpt) row.append(h('p', 'ap-news-excerpt', x.excerpt));
      if (x.link) {
        const b = h('button', 'btn btn-tiny ap-news-open', OPEN_IN_BROWSER);
        b.type = 'button';
        b.setAttribute('aria-label', `${OPEN_IN_BROWSER}: ${x.title}`);
        b.onclick = () => openLink(x.link);
        row.append(b);
      }
      list.append(row);
    }
    if (v.items.length) box.append(list);
  }
  const way = h('p', 'ap-news-way');
  way.append(h('span', null, `Way back: ${me.wayBack?.text ?? 'Open Snapshots to see your way back.'} `));
  const link = h('a', 'ready-link', SNAPSHOTS_LINK);
  link.href = '#snapshots';
  way.append(link);
  box.append(way);
  if (me.openMsg) box.append(h('p', 'ap-up-warn', me.openMsg));
  return box;
}
