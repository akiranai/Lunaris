// Problems, "Worth a look": plain cards about things Lunaris noticed. It never acts, never notifies.
// Each card says what was noticed, why it matters, and offers the page that can act,
// "Not now" (hidden for 30 days) and "Don't suggest this" (hidden for good).
// Everything from the backend goes in with textContent only.
import { call } from '../api.js';
import { adviceList, cardKey, actionsKey } from '../lib/advicelist.js';
import { addressFor } from '../lib/route.js';
import { keepRows, setText } from '../lib/keeprows.js';
import { copyField } from '../lib/copyfield.js';
import { confirm } from '../lib/dialog.js';
import { restButtons } from '../lib/fanview.js';
import { nextAfter } from '../lib/focus.js';
import { openFix, closeFix, fixWords } from './advice-fix.js';

let S = null;

function h(tag, cls, text) {
  const n = document.createElement(tag);
  if (cls) n.className = cls;
  if (text != null) n.textContent = text;
  return n;
}

export function unmount() {
  if (S) { S.alive = false; S.off?.(); closeFix(); }
  S = null;
}

/** Another tab is open now: a guide does not stay over it. */
export const hidden = closeFix;

/** What stands on a card now, by card: its parts, and what its buttons and its line to copy were made from. */
const shown = new WeakMap();

function cardEl(c, me) {
  const card = h('article', 'panel adv-card');
  card.dataset.kind = c.kind;
  const at = { body: h('div', 'adv-body'), text: h('p', 'adv-text'), why: h('p', 'adv-why muted'), copy: null, line: null, extra: h('p', 'adv-text adv-extra'), row: h('div', 'adv-actions'), actions: null };
  at.body.append(at.text, at.why, at.extra);
  card.append(at.body, at.row);
  shown.set(card, at);
  fillCard(card, c, me);
  return card;
}

/** Brings a card up to date in place: its words as they are now, its buttons only when they are other ones. */
function fillCard(card, c, me) {
  const at = shown.get(card);
  setText(at.text, c.text);
  setText(at.why, c.why);
  if (at.line !== (c.copy ?? null)) {
    at.copy?.remove();
    at.copy = c.copy ? copyField(c.copy) : null;
    if (at.copy) at.why.after(at.copy);
    at.line = c.copy ?? null;
  }
  setText(at.extra, c.extra?.text ?? '');
  at.extra.hidden = !c.extra;
  const key = actionsKey(c);
  if (key !== at.actions) {
    const held = at.row.contains(document.activeElement) ? document.activeElement.textContent : null;
    at.row.replaceChildren(...actionButtons(c, me));
    at.actions = key;
    if (held != null) ([...at.row.children].find((b) => b.textContent === held) ?? at.row.firstChild).focus();
  }
  const go = at.row.querySelector('.adv-go');
  if (go) go.href = addressFor(c.page, c.page_arg);
  if (c.extra) at.row.querySelector('.adv-go-extra').href = addressFor(c.extra.page, c.extra.page_arg);
}

function actionButtons(c, me) {
  // The guide of a fan's card opens the same page as its first step.
  const out = c.help && c.kind === 'fan_stopped' ? [] : [h('a', 'btn adv-open adv-go', c.button)];
  if (c.help) {
    const fix = h('button', 'btn adv-open adv-fix', fixWords(c.kind));
    fix.type = 'button';
    fix.title = 'A guided fix: what Lunaris saw and the steps, each one a click. Nothing runs by itself.';
    fix.addEventListener('click', () => openFix(c.kind));
    out.push(fix);
  }
  if (c.extra) out.push(h('a', 'btn adv-open adv-go-extra', c.extra.button));
  const days = c.hide_days === 1 ? 'a day' : `${c.hide_days} days`;
  const notNow = c.can_hide_for_good ? `Hides this suggestion for ${days}.` : `Hides this for ${days}. It comes back at once if it gets worse.`;
  // A fan that is meant to rest, or was unplugged, can be left alone for good: the others stay watched.
  const buttons = restButtons(c).map((f) => [f.label, true, f.tip, f]);
  // A waiting drive conversion is not a suggestion that can be hidden: it is the owner's own unfinished job.
  if (!c.no_hide) buttons.push(['Not now', false, notNow]);
  // Suggestions about something that can hurt can only be hidden for a day.
  if (c.can_hide_for_good) buttons.push(["Don't suggest this", true, 'Hides this kind of suggestion until you bring it back in Settings.']);
  for (const [label, forGood, tip, fan = null] of buttons) {
    const b = h('button', 'btn adv-hide', label);
    b.type = 'button';
    b.title = tip;
    b.addEventListener('click', async () => {
      if (fan && !await confirm({ title: fan.title, bodyHtml: fan.question, actionLabel: 'It may rest' })) return;
      b.disabled = true;
      const card = b.closest('.adv-card');
      const at = [...me.grid.children].indexOf(card);
      try {
        await call('advice_hide', { kind: c.kind, forGood, fan: fan?.id ?? null, about: c.about ?? null });
        await load(me);
        b.disabled = false; // the card may still be there: its buttons are only built again when they are other ones
        // The card went: the keyboard goes to the next one, else to the page's heading.
        if (!card.isConnected) nextAfter(me.grid, at, me.grid.closest('#page')?.querySelector('h1'));
      } catch (e) {
        b.disabled = false;
        me.error.textContent = String(e);
        me.error.hidden = false;
      }
    });
    out.push(b);
  }
  return out;
}

function draw(me, cards) {
  // The list is read often; nothing is touched while it says the same.
  const key = JSON.stringify(cards);
  me.error.hidden = true;
  if (key === me.key) return;
  me.key = key;
  // A card stays the same card while its numbers change: it keeps the keyboard and selected text.
  keepRows(me.grid, cards.map((c) => [cardKey(c), () => cardEl(c, me), (el) => fillCard(el, c, me)]));
  me.empty.hidden = cards.length > 0;
  setText(me.sub, cards.length === 0 ? '' : `${cards.length} thing${cards.length === 1 ? '' : 's'} worth a look. Nothing here changes by itself.`);
}

async function load(me) {
  try {
    await adviceList(call).refresh();
  } catch (e) {
    if (!me.alive) return;
    me.error.textContent = 'The suggestions could not be read just now.';
    me.error.hidden = false;
  }
}

export async function mount(el) {
  unmount();
  const root = h('div', 'advice');
  const sub = h('p', 'muted adv-sub');
  const error = h('p', 'adv-error');
  error.setAttribute('role', 'alert');
  error.hidden = true;
  const grid = h('div', 'adv-grid');
  const empty = h('div', 'adv-empty');
  empty.append(h('p', 'adv-empty-main', 'Nothing needs your attention.'), h('p', 'adv-empty-sub muted', 'Lunaris keeps looking. If it notices something, it will be listed here.'));
  const logs = h('a', 'btn adv-open adv-empty-logs', 'Check the logs');
  logs.href = addressFor('problems', 'tab=logs');
  empty.append(logs);
  empty.hidden = true;
  root.append(sub, error, grid, empty);
  el.append(root);
  const me = { alive: true, grid, empty, sub, error, key: null, off: null };
  S = me;
  // The list the sidebar's count shows; it is read again every half minute while the window shows.
  me.off = adviceList(call).subscribe((cards) => draw(me, cards));
  await load(me);
}
