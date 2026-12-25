// History, "What changed": a vertical, day-grouped list of what happened to this PC in the last 30 days. Filter chips per
// kind (kept for the session), "Something feels off since..." (a date and time, or a day heading) narrows it to
// the three days before with one line per kind. A click on an event opens the page it is about. Event texts are
// built in the backend from names of programs, packages and units, and still go in with textContent only.
// The list is asked for once when the tab opens and every five minutes while it is on screen; each day shows
// at most 12 rows until "Show all", so thirty busy days stay light.
import { call } from '../api.js';
import { everyWhileShown } from '../lib/visibility.js';
import { tabHidden, placeName } from '../lib/tabs.js';
import { keepRows, setText } from '../lib/keeprows.js';
import {
  KINDS, DAY, LOADING, EMPTY, FAILED, NOTE, kindInfo, cleanKept, isOn, toggleKind, counts, visible, groupByDay, targetHash, feelsOff,
  parseLocalInput, toLocalInput, endOfDay, coverageText, clock,
} from '../lib/changesmodel.js';

const REFRESH_MS = 5 * 60_000;
const SPANS = [{ days: 7, label: '7 days' }, { days: 14, label: '14 days' }, { days: 30, label: '30 days' }];
// Kept while the window is open (the page is rebuilt on every visit).
const KEEP = { kept: null, days: 14, pick: null, open: new Set() };
let S = null;

function h(tag, cls, text) {
  const n = document.createElement(tag);
  if (cls) n.className = cls;
  if (text != null) n.textContent = text;
  return n;
}

export function unmount() {
  if (S) { S.alive = false; S.timer?.stop(); }
  S = null;
}

export async function mount(el) {
  unmount();
  KEEP.kept = cleanKept(KEEP.kept);
  const root = h('div', 'chg');
  const spans = h('div', 'chip-row chg-spans');
  const note = h('p', 'muted chg-note', NOTE);
  const chips = h('div', 'chip-row chg-chips');
  const feel = h('div', 'chg-feel');
  const feelPanel = h('section', 'panel chg-feel-panel');
  feelPanel.hidden = true;
  const cover = h('p', 'muted chg-cover');
  cover.hidden = true;
  const state = h('p', 'panel chg-state');
  const body = h('div', 'chg-body');
  // How far back the list knows things stands above it: "Something feels off since" is only as good as that.
  // Where it comes from stands below.
  root.append(spans, chips, feel, feelPanel, cover, state, body, note);
  el.append(root);
  const me = (S = { alive: true, at: 0, root, spans, chips, feel, feelPanel, cover, state, body, events: null, since: 0, failed: false, chipsKey: '', panelKey: '', coverKey: '', input: null });
  buildFeel(me);
  buildSpans(me);
  draw(me);
  me.timer = everyWhileShown(() => { if (!tabHidden(root)) load(me); }, REFRESH_MS);
  await load(me);
}

/** Back on this tab: read again only when a refresh was left out meanwhile. */
export function shown() {
  if (S && Date.now() - S.at > REFRESH_MS) load(S);
}

async function load(me) {
  let t = null;
  try {
    t = await call('changes_timeline', { days: 30 });
  } catch (e) {
    console.error(e);
  }
  if (S !== me) return;
  if (t && Array.isArray(t.events)) {
    me.at = Date.now();
    me.events = t.events;
    me.since = t.noting_since || 0;
    me.failed = false;
  } else if (me.events == null) {
    me.failed = true;
  }
  draw(me);
}

function buildSpans(me) {
  for (const s of SPANS) {
    const b = h('button', 'pick', s.label);
    b.type = 'button';
    b.dataset.days = String(s.days);
    b.addEventListener('click', () => { KEEP.days = s.days; draw(me); });
    me.spans.append(b);
  }
}

function buildFeel(me) {
  const lab = h('label', 'chg-feel-lab', 'Something feels off since…');
  const input = document.createElement('input');
  input.type = 'datetime-local';
  input.className = 'chg-input';
  input.setAttribute('aria-label', 'Something feels off since this day and time');
  lab.append(input);
  const go = h('button', 'btn', 'Show the 3 days before');
  go.type = 'button';
  const hint = h('span', 'muted chg-feel-hint', 'or click a day heading below');
  me.input = input;
  go.addEventListener('click', () => {
    const t = parseLocalInput(input.value);
    if (t == null) { input.focus(); return; }
    KEEP.pick = t;
    draw(me);
  });
  me.feel.append(lab, go, hint);
}

function draw(me) {
  if (S !== me) return;
  const now = Math.floor(Date.now() / 1000);
  const all = me.events ?? [];
  // span buttons
  for (const b of me.spans.children) {
    const on = Number(b.dataset.days) === KEEP.days;
    if (b.classList.contains('on') !== on) { b.classList.toggle('on', on); b.setAttribute('aria-pressed', String(on)); }
  }
  const fromS = now - KEEP.days * DAY;
  const inSpan = all.filter((e) => e.t >= fromS);
  // kind chips: counts of what the span holds
  const c = counts(inSpan);
  const ck = JSON.stringify([KEEP.kept, KEEP.days, KINDS.map((k) => c.get(k.id) ?? 0)]);
  if (ck !== me.chipsKey) {
    me.chipsKey = ck;
    const held = me.chips.contains(document.activeElement) ? document.activeElement.dataset.kind : null;
    me.chips.replaceChildren(...KINDS.map((k) => {
      const n = c.get(k.id) ?? 0;
      const b = h('button', `pick chg-kind${isOn(KEEP.kept, k.id) ? ' on' : ''}`, n ? `${k.label} ${n}` : k.label);
      b.type = 'button';
      b.dataset.kind = k.id;
      b.setAttribute('aria-pressed', String(isOn(KEEP.kept, k.id)));
      b.addEventListener('click', () => { KEEP.kept = toggleKind(KEEP.kept, k.id); draw(me); });
      return b;
    }));
    if (held) me.chips.querySelector(`[data-kind="${held}"]`)?.focus();
  }
  // "feels off" panel
  const range = KEEP.pick == null ? null : feelsOff(all, KEEP.pick);
  const pk = JSON.stringify([KEEP.pick, range?.lines, range?.total]);
  if (pk !== me.panelKey) {
    me.panelKey = pk;
    me.feelPanel.hidden = !range;
    me.feelPanel.replaceChildren();
    if (range) {
      const clear = h('button', 'btn', 'Show everything again');
      clear.type = 'button';
      clear.addEventListener('click', () => { KEEP.pick = null; draw(me); me.input?.focus(); });
      const top = h('div', 'chg-feel-top');
      top.append(h('h2', null, range.head), clear);
      const list = h('ul', 'chg-sum');
      if (range.lines.length) {
        for (const l of range.lines) {
          const li = h('li');
          li.append(h('span', `ov-chip tone-${kindInfo(l.kind).tone}`, kindInfo(l.kind).label), h('span', null, l.text));
          list.append(li);
        }
      }
      me.feelPanel.append(top, range.lines.length ? list : h('p', 'muted', 'Nothing that Lunaris knows of changed in those three days. The cause is probably not one of the things listed here.'));
    }
  }
  if (KEEP.pick != null && me.input && me.input.value === '') me.input.value = toLocalInput(KEEP.pick);
  // coverage note
  const cov = coverageText(me.since, KEEP.pick != null ? KEEP.pick - 3 * DAY : fromS);
  if (cov !== me.coverKey) { me.coverKey = cov; me.cover.textContent = cov; me.cover.hidden = !cov; }
  // the list
  const shown = visible(all, KEEP.kept, KEEP.pick != null ? { from: KEEP.pick - 3 * DAY, to: KEEP.pick } : { from: fromS, to: now });
  drawBody(me, shown, now);
}

function drawBody(me, shown, now) {
  const words = me.events == null ? (me.failed ? FAILED : LOADING) : shown.length ? '' : EMPTY;
  me.state.hidden = !words;
  setText(me.state, words);
  // A day is the same day when something new is in it: only its heading and the new rows are drawn.
  keepRows(me.body, groupByDay(shown, now, KEEP.open).map((d) => [String(d.day), () => daySection(me, d), (sec) => fillDay(me, sec, d)]));
}

function daySection(me, d) {
  const sec = h('section', 'chg-day');
  const head = h('button', 'chg-day-head');
  head.type = 'button';
  head.title = 'Something feels off since this day: show the 3 days before it';
  head.append(h('span', 'chg-day-name'), h('span', 'muted chg-day-n'));
  head.addEventListener('click', () => {
    KEEP.pick = endOfDay(d.day);
    if (me.input) me.input.value = toLocalInput(KEEP.pick);
    draw(me);
  });
  sec.append(head, h('div', 'chg-rows'));
  fillDay(me, sec, d);
  return sec;
}

/** The heading and the rows of a day as they are now. */
function fillDay(me, sec, d) {
  const [head, list] = sec.children;
  setText(head.firstChild, d.label);
  setText(head.lastChild, `${d.total} ${d.total === 1 ? 'change' : 'changes'}`);
  // What happened does not change afterwards, so an entry's words are what it is known by.
  const rows = d.rows.map((e) => [JSON.stringify(e), () => row(e)]);
  if (d.more > 0) {
    const words = `Show all ${d.total} (${d.more} more)`;
    rows.push(['more', () => {
      const more = h('button', 'btn chg-more', words);
      more.type = 'button';
      more.addEventListener('click', () => {
        const at = list.children.length - 1;
        KEEP.open.add(d.day);
        draw(me);
        list.children[at]?.focus(); // the button is gone: the keyboard goes on at the first row it showed
      });
      return more;
    }, (b) => setText(b, words)]);
  }
  keepRows(list, rows);
}

function row(e) {
  const k = kindInfo(e.kind);
  const b = h('button', 'chg-row');
  b.type = 'button';
  // The page by the name the sidebar gives it, not by its code.
  b.setAttribute('aria-label', `${clock(e.t)} ${k.label}: ${e.title}. Open ${placeName(targetHash(e))}.`);
  const text = h('span', 'chg-text');
  text.append(h('span', 'chg-title', e.title));
  if (e.detail) text.append(h('span', 'muted chg-detail', e.detail));
  b.append(h('span', 'chg-time', clock(e.t)), h('span', `ov-chip tone-${k.tone} chg-chip`, k.label), text, h('span', 'chg-go', '›'));
  b.addEventListener('click', () => { location.hash = targetHash(e); });
  return b;
}
