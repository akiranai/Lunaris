// Clean up: a fixed catalog of known leftovers, each with its measured size and
// a "Show what would go" list. The backend decides what each row can do; this
// page only sends the token and the ticks. Names, paths and messages from the
// backend are inserted with textContent only.
import { troubleBanner } from '../lib/trouble.js';
import { call } from '../api.js';
import { bytes } from '../lib/format.js';
import { confirm } from '../lib/dialog.js';
import { keepSpot } from '../lib/focus.js';
import { selections, summarise, itemsText, promptSentence, actionLabel, isGameRow, gameGroup, carryOver, forgetDone, keptText, clickPackage, packageTicked, sayAndDetail, heldLine, resultHead, resultWhat, isList, listNoun, keyOf } from '../lib/cleanplan.js';

const SECTIONS = [
  { tier: 'leftover', title: 'Leftovers', note: 'Safe to clear. Ticked for you.' },
  { tier: 'optional', title: 'Comes back by itself (costs a re-download)', note: 'Never ticked for you. Programs fetch these again when they need them.' },
  { tier: 'choice', title: 'Only you can tell', note: 'Never ticked for you. Most of what you clear here does not come back by itself, so look through it first.' },
  { tier: 'protected', title: 'Protected', note: 'Kept safe. Lunaris never removes these.' },
];

let S = null;

function h(tag, cls, text) {
  const n = document.createElement(tag);
  if (cls) n.className = cls;
  if (text != null) n.textContent = text;
  return n;
}

function button(label, cls = 'btn') {
  const b = h('button', cls, label);
  b.type = 'button';
  return b;
}

export function unmount() {
  if (S) S.alive = false;
  S = null;
}

export async function mount(el) {
  unmount();
  const root = h('div', 'clean');
  root.append(h('h1', null, 'Clean up'));
  const intro = h('p', 'muted cl-intro', 'Only the things listed here are ever offered. Nothing happens until you press Clean selected and confirm.');
  const msg = h('div', 'cl-msg');
  msg.setAttribute('role', 'alert');
  const result = h('div', 'panel cl-result');
  result.hidden = true;
  result.setAttribute('role', 'status');
  const status = h('div', 'cl-status muted');
  status.setAttribute('role', 'status');
  const list = h('div', 'cl-list');
  const bar = h('div', 'cl-bar');
  const go = button('Clean selected');
  const summary = h('span', 'cl-summary muted');
  const again = button('Measure again', 'btn cl-again');
  bar.append(go, summary, again);
  root.append(intro, msg, result, status, list, bar);
  el.append(root);

  const me = (S = { alive: true, root, msg, result, status, list, go, summary, again, preview: null, own: new Map(), ticked: new Set(), excluded: new Set(), open: new Set(), gameAll: false, busy: false });
  go.addEventListener('click', () => start(me));
  again.addEventListener('click', () => load(me));
  // Settings that could not be read: the note shows here too (the backend also refuses to clean).
  troubleBanner().then((b) => { if (b && S === me) intro.after(b); });
  await load(me);
}

async function load(me, say = '') {
  if (me.busy) return;
  me.busy = true;
  me.msg.textContent = say;
  me.status.textContent = 'Measuring…';
  me.go.disabled = true;
  me.again.disabled = true;
  try {
    const p = await call('clean_preview');
    if (S !== me) return;
    Object.assign(me, carryOver(me.preview?.items, me, p.items));
    me.preview = p;
    me.open = new Set();
    me.gameAll = false;
    me.status.textContent = '';
    draw(me);
  } catch (e) {
    if (S !== me) return;
    me.status.textContent = '';
    me.msg.textContent = String(e);
  }
  if (S !== me) return;
  me.busy = false;
  me.again.disabled = false;
  update(me);
}

function lockIcon() {
  const s = h('span', 'lock', '🔒');
  s.setAttribute('aria-hidden', 'true');
  return s;
}

function sizeText(it) {
  if (it.size == null) return 'size unknown';
  return `${it.upper_bound ? 'up to ' : it.at_least ? 'at least ' : ''}${bytes(it.size)}`;
}

function draw(me) {
  const blocks = [];
  const all = me.preview?.items ?? [];
  const items = all.filter((i) => !isGameRow(i));
  const games = gameGroup(all, me.ticked);
  if (!all.length) blocks.push(h('p', 'muted', 'Nothing to clean up right now.'));
  for (const sec of SECTIONS) {
    const rows = items.filter((i) => i.tier === sec.tier);
    if (!rows.length) continue;
    const box = h('section', 'cl-section');
    box.append(h('h2', null, sec.title), h('p', 'cl-note muted', sec.note));
    for (const it of rows) box.append(row(me, it));
    blocks.push(box);
    if (sec.tier === 'leftover' && games.rows.length) blocks.push(gameSection(me, games));
  }
  if (games.rows.length && !items.some((i) => i.tier === 'leftover')) blocks.unshift(gameSection(me, games));
  const back = keepSpot(me.list);
  me.list.replaceChildren(...blocks);
  back();
}

/** "Game leftovers": Steam's shader caches and Proton folders, per game, with the same tick-and-confirm flow. */
function gameSection(me, g) {
  const box = h('section', 'cl-section cl-games');
  box.append(h('h2', null, 'Game leftovers'));
  const bits = [`${g.rows.length} ${g.rows.length === 1 ? 'folder' : 'folders'}`, `${g.atLeast ? 'at least ' : ''}${bytes(g.total)} in all`];
  if (g.ticked > 0) bits.push(`${bytes(g.ticked)} ticked`);
  box.append(h('p', 'cl-note muted', `Shader caches and Windows-compatibility folders that Steam keeps for each game. ${bits.join(' · ')}. Shader caches are removed for good (the game builds them again). Proton folders go to the trash, are never ticked for you, and may hold settings or saves; one that looks like it does says so.`));
  for (const it of me.gameAll ? g.rows : g.shown) box.append(row(me, it));
  if (g.rest.length) {
    const more = button(me.gameAll ? 'Show fewer' : `Show ${g.rest.length} more`, 'btn btn-tiny cl-games-more');
    more.addEventListener('click', () => { me.gameAll = !me.gameAll; draw(me); update(me); me.list.querySelector('.cl-games-more')?.focus(); });
    box.append(more);
  }
  return box;
}

function row(me, it) {
  const r = h('div', 'cl-row panel');
  r.dataset.id = it.id;
  const head = h('div', 'cl-head');
  let main;
  if (it.tier === 'protected') {
    head.append(lockIcon());
    main = h('div', 'cl-main');
  } else {
    const box = h('input');
    box.type = 'checkbox';
    box.id = `cl-${it.id}`;
    box.checked = me.ticked.has(it.id) && !it.disabled_reason;
    box.disabled = !!it.disabled_reason || me.busy;
    box.addEventListener('change', () => {
      if (box.checked) me.ticked.add(it.id); else me.ticked.delete(it.id);
      me.own.set(it.id, box.checked);
      update(me);
    });
    head.append(box);
    main = h('label', 'cl-main');
    main.htmlFor = box.id;
  }
  main.append(h('span', 'cl-label', it.label), h('span', 'cl-explain muted', it.explain));
  if (heldLine(it) && it.size !== 0 && !it.disabled_reason) main.append(h('span', 'cl-explain muted', heldLine(it)));
  if (keptText(it)) main.append(h('span', 'cl-explain muted', keptText(it)));
  if (it.disabled_reason) main.append(h('span', 'cl-why', it.disabled_reason));
  head.append(main);
  if (it.tier !== 'protected') head.append(h('span', 'cl-size num', sizeText(it)));
  r.append(head);
  const kept = it.kept ?? [];
  if (it.details.length || kept.length) {
    const more = button('Show what would go', 'btn btn-tiny cl-more');
    const detail = h('ul', 'cl-detail');
    detail.hidden = !me.open.has(it.id);
    more.setAttribute('aria-expanded', String(!detail.hidden));
    more.addEventListener('click', () => {
      detail.hidden = !detail.hidden;
      if (detail.hidden) me.open.delete(it.id); else me.open.add(it.id);
      more.setAttribute('aria-expanded', String(!detail.hidden));
      more.textContent = detail.hidden ? 'Show what would go' : 'Hide the list';
    });
    if (!detail.hidden) more.textContent = 'Hide the list';
    for (const d of it.details) detail.append(detailRow(me, it, d));
    for (const k of kept) detail.append(keptRow(k));
    r.append(more, detail);
  }
  return r;
}

function detailRow(me, it, d) {
  const li = h('li', 'cl-d');
  if (isList(it)) {
    const lab = h('label', 'cl-dname');
    const box = h('input');
    box.type = 'checkbox';
    box.dataset.pkg = keyOf(d);
    box.checked = packageTicked(it, me.ticked, me.excluded, keyOf(d));
    box.disabled = !!it.disabled_reason || me.busy;
    box.addEventListener('change', () => {
      const next = clickPackage(it, me.ticked, me.excluded, keyOf(d), box.checked);
      me.ticked = next.ticked;
      me.excluded = next.excluded;
      me.own.set(it.id, me.ticked.has(it.id));
      update(me);
    });
    const name = h('span', null, d.name);
    if (d.note) name.append(h('span', 'cl-dnote muted', d.note));
    lab.append(box, name);
    li.append(lab);
  } else {
    li.append(h('span', 'cl-dname', d.name));
  }
  if (d.size) li.append(h('span', 'cl-dsize num muted', bytes(d.size)));
  return li;
}

/** A package or part that stays, with the reason. */
function keptRow(k) {
  const li = h('li', 'cl-d cl-kept');
  const name = h('span', 'cl-dname');
  name.append(lockIcon(), h('span', null, k.name));
  li.append(name, h('span', 'muted', `Kept: ${k.reason}`));
  return li;
}

function update(me) {
  if (!me.preview) return;
  const sum = summarise(me.preview.items, me.ticked, me.excluded);
  me.go.disabled = me.busy || me.starting || sum.count === 0;
  const bits = [];
  if (sum.count) bits.push(itemsText(sum.count));
  if (sum.prompts) bits.push(`${sum.prompts} password ${sum.prompts === 1 ? 'prompt' : 'prompts'}`);
  me.summary.textContent = bits.join(' · ');
  // Checkboxes follow the busy state.
  for (const c of me.list.querySelectorAll('.cl-head > input[type=checkbox]')) {
    const it = me.preview.items.find((i) => i.id === c.closest('.cl-row').dataset.id);
    c.disabled = me.busy || !!it?.disabled_reason;
    c.checked = me.ticked.has(it?.id) && !it?.disabled_reason;
  }
  for (const c of me.list.querySelectorAll('input[data-pkg]')) {
    const it = me.preview.items.find((i) => i.id === c.closest('.cl-row').dataset.id);
    c.disabled = me.busy || !!it?.disabled_reason;
    c.checked = !!it && packageTicked(it, me.ticked, me.excluded, c.dataset.pkg);
  }
}

async function start(me) {
  if (me.busy || me.starting || !me.preview) return;
  const sum = summarise(me.preview.items, me.ticked, me.excluded);
  if (!sum.count) return;
  // From the click until the dialog is answered (and then the run ends) the button stays off.
  me.starting = true;
  me.go.disabled = true;
  try {
    await confirmAndRun(me, sum);
  } finally {
    if (S === me) { me.starting = false; update(me); }
  }
}

async function confirmAndRun(me, sum) {
  me.msg.textContent = '';
  let described;
  try {
    described = await call('clean_describe', { token: me.preview.token, selections: sum.selections });
  } catch (e) {
    if (S === me) await load(me, measuredAgain(e));
    return;
  }
  if (S !== me) return;
  // The password count is the backend's own plan, not a sum made here.
  const prompts = described.reduce((a, d) => a + (d.prompts || 0), 0);
  const yes = await confirm({ title: 'Clean these up?', bodyHtml: dialogBody(me, sum, described, prompts), actionLabel: actionLabel(sum), danger: true });
  if (S !== me || !yes) return;
  me.busy = true;
  me.result.hidden = true;
  me.go.disabled = true;
  me.again.disabled = true;
  update(me);
  me.status.textContent = prompts
    ? 'Cleaning… A password window will appear. Answer it or close it; Lunaris waits for you.'
    : 'Cleaning…';
  let results = null;
  let say = '';
  try {
    results = await call('clean_execute', { token: me.preview.token, selections: sum.selections });
  } catch (e) {
    say = measuredAgain(e);
  }
  if (S !== me) return;
  me.busy = false;
  me.status.textContent = '';
  if (results) {
    showResult(me, results);
    me.own = forgetDone(me.preview.items, me.own, results);
  }
  await load(me, say);
}

/** Why nothing was cleaned, and what happened to the list. */
function measuredAgain(e) {
  return `${e} Lunaris measured the list again and kept your ticks.`;
}

function dialogBody(me, sum, described, prompts) {
  const body = h('div', 'cl-dlg');
  const ul = h('ul', 'cl-dlg-list');
  for (const s of sum.selections) {
    const it = me.preview.items.find((i) => i.id === s.id);
    const d = described.find((x) => x.id === s.id);
    const li = h('li');
    const top = h('div', 'cl-dlg-top');
    let shown = sizeText(it);
    if (isList(it) && s.exclude.length) {
      const n = it.details.length - s.exclude.length;
      shown = `${n} of ${listNoun(it, it.details.length)}`;
    }
    top.append(h('b', null, it.label), h('span', 'num muted', shown));
    li.append(top);
    for (const c of d?.commands ?? []) li.append(h('code', 'log-cmd cl-cmd', c));
    if (heldLine(it)) li.append(h('p', 'muted', heldLine(it)));
    if (it.id === 'trash') li.append(h('p', 'cl-warn', 'This empties every trash folder for good.'));
    ul.append(li);
  }
  body.append(ul);
  const sentence = promptSentence(prompts);
  if (sentence) body.append(h('p', 'cl-prompts', sentence));
  if (sum.unknown) body.append(h('p', 'muted', 'Some items have a size Lunaris could not measure.'));
  return body;
}

function showResult(me, results) {
  const card = me.result;
  const label = (id) => me.preview.items.find((i) => i.id === id)?.label ?? id;
  const ul = h('ul', 'cl-res');
  for (const r of results) {
    const li = h('li', r.ok ? 'ok' : r.skipped || (r.freed > 0) ? 'skip' : 'bad');
    li.append(h('b', null, label(r.id)), h('span', 'cl-res-what', resultWhat(r)));
    const [say, detail] = sayAndDetail(r.message);
    if (say && !(r.ok && say === 'Done.')) li.append(h('span', 'cl-res-msg muted', say));
    if (detail) li.append(h('code', 'cl-res-msg muted', detail));
    ul.append(li);
  }
  card.replaceChildren(h('h3', null, resultHead(results)), ul);
  card.hidden = false;
}
