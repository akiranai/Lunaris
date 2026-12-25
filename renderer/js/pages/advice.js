// Advice: plain cards about things Lunaris noticed. It never acts, never notifies.
// Each card says what was noticed, why it matters, and offers the page that can act,
// "Not now" (hidden for 30 days) and "Don't suggest this" (hidden for good).
// Everything from the backend goes in with textContent only.
import { call } from '../api.js';
import { adviceList } from '../lib/advicelist.js';
import { hashFor } from '../lib/pagearg.js';
import { copyField } from '../lib/copyfield.js';
import { confirm } from '../lib/dialog.js';
import { restButtons } from '../lib/fanview.js';
import { openFix, FIX_BUTTON } from './advice-fix.js';

let S = null;

function h(tag, cls, text) {
  const n = document.createElement(tag);
  if (cls) n.className = cls;
  if (text != null) n.textContent = text;
  return n;
}

export function unmount() {
  if (S) { S.alive = false; S.off?.(); }
  S = null;
}

function cardEl(c, me) {
  const card = h('article', 'panel adv-card');
  card.dataset.kind = c.kind;
  const body = h('div', 'adv-body');
  body.append(h('p', 'adv-text', c.text), h('p', 'adv-why muted', c.why));
  if (c.copy) body.append(copyField(c.copy));
  if (c.extra) body.append(h('p', 'adv-text adv-extra', c.extra.text));
  card.append(body);
  const row = h('div', 'adv-actions');
  const open = h('a', 'btn adv-open', c.button);
  open.href = hashFor(c.page, c.page_arg);
  row.append(open);
  if (c.help) {
    const fix = h('button', 'btn adv-open adv-fix', FIX_BUTTON);
    fix.type = 'button';
    fix.title = 'A guided fix: what Lunaris saw and the steps, each one a click. Nothing runs by itself.';
    fix.addEventListener('click', () => openFix(c.kind));
    row.append(fix);
  }
  if (c.extra) {
    const more = h('a', 'btn adv-open', c.extra.button);
    more.href = hashFor(c.extra.page, c.extra.page_arg);
    row.append(more);
  }
  const days = c.hide_days === 1 ? 'a day' : `${c.hide_days} days`;
  const notNow = c.can_hide_for_good ? `Hides this suggestion for ${days}.` : `Hides this for ${days}. It comes back at once if it gets worse.`;
  // A waiting drive conversion is not a suggestion that can be hidden: it is the owner's own unfinished job.
  const buttons = c.no_hide ? [] : [['Not now', false, notNow]];
  // Suggestions about something that can hurt can only be hidden for a day.
  if (c.can_hide_for_good) buttons.push(["Don't suggest this", true, 'Hides this kind of suggestion until you bring it back in Settings.']);
  // Except a fan that is meant to stand still: the others stay watched.
  for (const f of restButtons(c)) buttons.push([f.label, true, f.tip, f]);
  for (const [label, forGood, tip, fan = null] of buttons) {
    const b = h('button', 'btn adv-hide', label);
    b.type = 'button';
    b.title = tip;
    b.addEventListener('click', async () => {
      if (fan && !await confirm({ title: fan.title, bodyHtml: fan.question, actionLabel: 'It may stand still' })) return;
      b.disabled = true;
      try {
        await call('advice_hide', { kind: c.kind, forGood, fan: fan?.id ?? null });
        await load(me);
      } catch (e) {
        b.disabled = false;
        me.error.textContent = String(e);
        me.error.hidden = false;
      }
    });
    row.append(b);
  }
  card.append(row);
  return card;
}

function draw(me, cards) {
  // The list is read often; the cards are only rebuilt when something in it changed.
  const key = JSON.stringify(cards);
  me.error.hidden = true;
  if (key === me.key) return;
  me.key = key;
  me.grid.replaceChildren(...cards.map((c) => cardEl(c, me)));
  me.empty.hidden = cards.length > 0;
  me.sub.textContent = cards.length === 0 ? '' : `${cards.length} thing${cards.length === 1 ? '' : 's'} worth a look. Nothing here changes by itself.`;
}

async function load(me) {
  try {
    await adviceList(call).refresh();
  } catch (e) {
    if (!me.alive) return;
    me.error.textContent = 'Advice could not be read just now.';
    me.error.hidden = false;
  }
}

export async function mount(el) {
  unmount();
  const root = h('div', 'advice');
  root.append(h('h1', null, 'Advice'));
  const sub = h('p', 'muted adv-sub');
  const error = h('p', 'adv-error');
  error.setAttribute('role', 'alert');
  error.hidden = true;
  const grid = h('div', 'adv-grid');
  const empty = h('div', 'adv-empty');
  empty.append(h('p', 'adv-empty-main', 'Nothing needs your attention.'), h('p', 'adv-empty-sub muted', 'Lunaris keeps looking. If it notices something, it will be listed here.'));
  empty.hidden = true;
  root.append(sub, error, grid, empty);
  el.append(root);
  const me = { alive: true, grid, empty, sub, error, key: null, off: null };
  S = me;
  // The list the sidebar's count shows; it is read again every half minute while the window shows.
  me.off = adviceList(call).subscribe((cards) => draw(me, cards));
  await load(me);
}
