// Drives: one card per physical drive with its health verdict in plain words,
// the numbers behind it, what is on it, and the batteries of the connected devices.
// Everything that comes from the backend (model names, reasons, labels) is
// inserted with textContent only.
import { showFailed } from '../lib/readfail.js';
import { call } from '../api.js';
import { bytes, duration, temp, timeOfDay } from '../lib/format.js';
import { SELFTEST_CONFIRM, SELFTEST_KINDS, addTempPoint, ago, checkQuestion, checkedNote, checksElsewhere, checksOn, diskSetKey, driveTemp, driveTempStamp, fileErrors, filesCheck, numbers, oldReadingNote, partitionsOf, readingText, selftestNotice, selftestView, stopQuestion, wearView } from '../lib/drives-model.js';
import { NO_DEVICES, batteriesTitle, batteryState, isLow, plainLevel, sortBatteries } from '../lib/batterymodel.js';
import { drawUnlisted, unlistedBox } from '../lib/batteryrows.js';
import { copyField } from '../lib/copyfield.js';
import { confirm } from '../lib/dialog.js';
import { patch } from '../lib/patch.js';
import { setText } from '../lib/keeprows.js';
import { focusLost, toHeading } from '../lib/focus.js';
import { lineChart } from '../lib/spark.js';
import { everyWhileShown } from '../lib/visibility.js';

const HEALTH_MS = 10 * 60 * 1000; // spec 6.1: refreshed every 10 minutes while open
const LIVE_MS = 10 * 1000; // temperatures and the partition list
const UNLISTED_MS = 60 * 1000; // wireless devices that do not tell their level
const SLOW_RETRY_MS = 30 * 1000; // after the quick tries, while there is still no reading
const TEMP_POINTS = 90;

const VERDICT = {
  healthy: { title: 'Healthy', color: 'var(--c3)' },
  watch: { title: 'Keep an eye on it', color: 'var(--accent)' },
  attention: { title: 'Needs attention', color: 'var(--danger)' },
  replace: { title: 'Replace soon — back up now', color: 'var(--danger)' },
  unknown: { title: 'Unknown', color: 'var(--muted)' },
};

// Temperatures seen while this window has been open, by drive id (kept between visits).
const temps = new Map();

let S = null;

function h(tag, cls, text) {
  const n = document.createElement(tag);
  if (cls) n.className = cls;
  if (text != null) n.textContent = text;
  return n;
}

/** A button of the page's own: named by its words, so that one never turns into another under the keyboard (lib/patch.js). */
function button(label, onclick, { disabled = false, why = '' } = {}) {
  const b = h('button', 'btn', label);
  b.type = 'button';
  // Not `disabled`: a switched-off button drops the keyboard, and these wait for the password window.
  b.setAttribute('aria-disabled', String(disabled));
  if (why) b.title = why;
  b.dataset.key = label;
  b.onclick = () => { if (b.getAttribute('aria-disabled') !== 'true') onclick(); };
  return b;
}

const capital = (s) => (s ? s[0].toUpperCase() + s.slice(1) : s);

function row(label, value, why) {
  const r = h('div', 'dr-row');
  r.append(h('span', 'dr-label', label), h('span', 'dr-value', value), h('span', 'dr-why muted', why));
  return r;
}

function card(d, sample) {
  const v = VERDICT[d.verdict] ?? VERDICT.unknown;
  const c = h('section', `panel dr-card dr-${VERDICT[d.verdict] ? d.verdict : 'unknown'}`);
  c.dataset.key = d.id;
  c.style.setProperty('--dr-color', v.color);
  const head = h('div', 'dr-head');
  head.append(h('h3', null, d.model || 'Unnamed drive'), h('span', 'muted dr-kind', [d.kind, d.device].filter(Boolean).join(' · ')));
  const verdict = h('div', 'dr-verdict', v.title);
  const reason = h('p', 'dr-reason', capital(d.reason ?? ''));
  c.append(head, verdict, reason);
  const old = oldReadingNote(d);
  if (old) c.append(h('p', 'dr-old', old));
  const counted = filesBox(d);
  if (counted) c.append(counted);
  const checks = checksOn(S.checks?.checks, d).map(checkBox);
  // The names of the damaged files stand beside what the drive counted.
  if (counted) c.append(...checks);

  const grid = h('div', 'dr-grid');
  for (const [l, val, why] of numbers(d)) grid.append(row(l, val, why));
  const t = row('Temperature now', temp(driveTemp(d, sample)), 'Since this window opened (one dot every few seconds).');
  const canvas = h('canvas', 'dr-spark');
  canvas.setAttribute('aria-label', `${d.model} temperature graph`);
  canvas.dataset.id = d.id;
  canvas.dataset.key = d.id;
  canvas.dataset.keep = '';
  t.append(canvas);
  grid.append(t);
  grid.append(row('Last checked', ago(d.updated_s), 'When the drive last gave its health figures.'));
  if (!d.plain) c.append(grid);
  const wear = wearBox(d);
  if (wear) c.append(wear);
  if (!counted) c.append(...checks);
  const box = selftestBox(d);
  if (box) c.append(box);

  const on = h('div', 'dr-on');
  on.append(h('h4', null, 'What is on it'));
  const { mounted, unmounted, unknown } = partitionsOf(d, sample);
  if (mounted.length) {
    const ul = h('ul', 'dr-parts');
    for (const p of mounted) ul.append(h('li', null, `${p.mount} — ${p.fs}, ${bytes(p.used_bytes)} of ${bytes(p.total_bytes)} used${p.drives > 1 ? ` (one volume over ${p.drives} drives)` : ''}`));
    on.append(ul);
  } else {
    const none = unmounted ? 'Nothing is mounted from this drive right now.' : 'Nothing to show for this drive.';
    on.append(h('p', 'muted', unknown ? 'Lunaris cannot tell what on this drive is mounted.' : none));
  }
  const link = h('a', 'dr-link', 'Look at it in Storage');
  link.href = '#storage';
  on.append(link);
  c.append(on);
  return c;
}

// ---- What the file systems on the drive counted; the check is a line to copy, Lunaris never runs it ----

function filesBox(d) {
  const v = fileErrors(d);
  if (!v) return null;
  const box = h('div', 'dr-files');
  box.dataset.key = 'counted';
  box.append(h('h4', null, 'Errors its file system counted'));
  for (const r of v.rows) {
    box.append(h('p', r.risen ? 'dr-st-line dr-st-bad' : 'dr-st-line', r.line));
    if (r.note) box.append(h('p', 'muted', r.note));
    if (r.command) box.append(h('p', 'muted', 'To check it, copy this into a terminal. It only reads, and may take a while:'), commandLine(r.command));
  }
  if (v.parts.length) {
    const b = button('I checked this drive', () => checked(d, v.parts, b), { why: 'Lunaris remembers this count and speaks up again if it rises.' });
    box.append(b);
  }
  const note = S.checkNotes.get(d.id);
  if (note) box.append(h('p', 'dr-st-note', note));
  return box;
}

function commandLine(line) {
  const f = copyField(line);
  f.dataset.key = line;
  f.dataset.keep = '';
  return f;
}

async function checked(d, parts, b) {
  const mine = S;
  b.setAttribute('aria-disabled', 'true');
  mine.checkNotes.delete(d.id);
  try {
    const note = checkedNote(await call('drive_checked', { parts }));
    if (note) mine.checkNotes.set(d.id, note);
  } catch (err) {
    mine.checkNotes.set(d.id, String(err));
  }
  if (S !== mine) return;
  await readHealth();
  // The button goes with the count it was about: the keyboard goes to the drive's name.
  if (S === mine && focusLost()) toHeading([...mine.cards.children].find((c) => c.dataset.key === d.id)?.querySelector('h3'));
}

// ---- The check of the files on a Btrfs drive: started and stopped here after a question, read from the system's log ----

function checkBox(v) {
  const w = filesCheck(v, { trouble: S.checks.trouble, busy: S.busy, waiting: S.waiting.get(v.id) ?? '' });
  const box = h('div', 'dr-check');
  box.dataset.key = `check-${v.id}`;
  box.append(h('h4', null, w.title), h('p', w.bad ? 'dr-st-line dr-st-bad' : 'dr-st-line', w.line));
  if (w.files.length) {
    const list = h('ul', 'dr-damaged');
    for (const f of w.files) {
      const li = h('li');
      li.append(h('span', 'dr-path', f.path));
      if (f.note) li.append(h('span', 'muted', ` (${f.note})`));
      list.append(li);
    }
    box.append(list);
  }
  for (const n of w.notes) box.append(h('p', 'muted', n));
  for (const b of w.back) {
    box.append(h('p', null, b.text));
    if (b.command) box.append(commandLine(b.command));
  }
  const b = w.start ? button(w.start.label, () => startCheck(v), w.start) : w.stop ? button(w.stop.label, () => stopCheck(v), w.stop) : null;
  if (b) {
    const row = h('div', 'dr-st-buttons');
    row.append(b);
    box.append(row);
    if (w.waiting || S.busy) box.append(h('p', 'muted dr-st-why', w.waiting || S.busy));
  }
  const note = S.notes.get(v.id);
  if (note) box.append(h('p', 'dr-st-note', note));
  return box;
}

async function askAbout(v, title, lines, actionLabel, name) {
  const mine = S;
  const body = h('div');
  body.append(...lines.map((t, i) => h('p', i === lines.length - 1 ? 'muted' : null, t)));
  const ok = await confirm({ title, bodyHtml: body, actionLabel });
  if (ok && S === mine) await change(v, name, { id: v.id });
}

const placeName = (v) => (v.place === '/' ? 'your main drive' : v.place);
const startCheck = (v) => askAbout(v, `Check the files on ${placeName(v)}?`, checkQuestion(v), 'Start the check', 'files_check_start');
const stopCheck = (v) => askAbout(v, `Stop the check of ${placeName(v)}?`, stopQuestion(), 'Stop the check', 'files_check_stop');

/** File systems that lie on none of the drives above (the disk service did not name their drive, or did not answer). */
function elsewhere(drives) {
  const left = checksElsewhere(S.checks?.checks, drives);
  if (!left.length) return [];
  const c = h('section', 'panel dr-card dr-elsewhere');
  c.dataset.key = 'elsewhere';
  c.append(...left.map(checkBox));
  return [c];
}

async function readChecks() {
  const mine = S;
  if (!mine) return;
  try {
    const r = await call('files_checks');
    if (S !== mine) return;
    const before = (v) => mine.checks?.checks.find((o) => o.id === v.id);
    const over = (v) => { const old = before(v); return old && (old.last?.began !== v.last?.began || old.last?.end !== v.last?.end); };
    const ended = r.checks.filter(over);
    // One has begun, or Lunaris has looked at what one found: the note on the drive's errors says something else now.
    const turned = r.checks.some((v) => { const old = before(v); return old && (!!old.running !== !!v.running || old.unlooked !== v.unlooked); });
    mine.checks = r;
    // A check has just ended: what was said when it began is old, and the drive's own words may be too.
    for (const v of ended) mine.notes.delete(v.id);
    if (ended.length || turned) await readHealth();
  } catch (err) {
    console.error(err);
  }
}

// ---- How the drive wears: from its own counters, and from Lunaris's record once that is long enough ----

function wearBox(d) {
  const w = wearView(d, S.report?.wear?.find((x) => x.id === d.id));
  if (!w) return null;
  const box = h('div', 'dr-wear');
  box.dataset.key = 'wear';
  box.append(h('p', null, w.lines.join(' ')));
  if (w.months.length) {
    const row = h('div', 'dr-months');
    row.setAttribute('role', 'list');
    for (const m of w.months) {
      const cell = h('div', 'dr-month');
      cell.setAttribute('role', 'listitem');
      cell.setAttribute('aria-label', m.title);
      cell.title = m.title;
      const rail = h('div', 'dr-mbar');
      if (m.share > 0) {
        const bar = h('i');
        bar.style.height = `${Math.round(m.share * 100)}%`;
        rail.append(bar);
      }
      cell.append(rail, h('span', 'dr-mvalue', m.value), h('span', 'muted', m.label));
      row.append(cell);
    }
    box.append(row);
  }
  return box;
}

// ---- Self-test: the system asks for the password in its own window; Lunaris only asks the drive service ----

function selftestBox(d) {
  const v = selftestView(d.selftest, S.prog.get(d.id), S.busy, S.waiting.get(d.id) ?? '');
  if (!v) return null; // the drive cannot run one: no buttons
  const box = h('div', 'dr-selftest');
  box.dataset.key = 'selftest';
  box.append(h('h4', null, 'Self-test'));
  box.append(h('p', v.failed ? 'dr-st-line dr-st-bad' : 'dr-st-line', v.line));
  if (v.pct != null) {
    const bar = h('div', 'bar dr-st-bar');
    const fill = h('i');
    fill.style.width = `${Math.min(100, Math.max(0, v.pct))}%`;
    bar.append(fill);
    box.append(bar);
  }
  const row = h('div', 'dr-st-buttons');
  for (const b of v.start) row.append(button(b.label, () => startTest(d, b.kind), b));
  if (v.stop) row.append(button(v.stop.label, () => stopTest(d), v.stop));
  box.append(row);
  // Why the buttons are off, in words next to them (a tooltip alone is easy to miss).
  const why = v.waiting || S.busy;
  if (why && (v.start.length || v.stop)) box.append(h('p', 'muted dr-st-why', why));
  const note = S.notes.get(d.id);
  if (note) box.append(h('p', 'dr-st-note', note));
  return box;
}

async function startTest(d, kind) {
  const mine = S;
  const k = SELFTEST_KINDS.find((x) => x.kind === kind);
  const body = h('div');
  body.append(h('p', null, SELFTEST_CONFIRM), h('p', 'muted', 'Your system will ask for your password in its own window. Lunaris never sees it.'));
  const ok = await confirm({ title: `Start ${k.title} on ${d.model || 'this drive'}?`, bodyHtml: body, actionLabel: 'Start the test' });
  if (!ok || S !== mine) return;
  await change(d, 'selftest_start', { id: d.id, kind });
}

async function stopTest(d) {
  await change(d, 'selftest_stop', { id: d.id });
}

// One request at a time on this page; the request waits until the owner answers the system's window.
async function change(d, name, args) {
  const mine = S;
  if (!mine || mine.waiting.size) return;
  mine.waiting.set(d.id, 'Waiting for the password window…');
  mine.notes.delete(d.id);
  render();
  let out;
  try {
    out = await call(name, args);
  } catch (err) {
    out = { state: 'failed', text: String(err) };
  }
  if (S !== mine) return;
  mine.waiting.delete(d.id);
  await readChecks();
  if (S !== mine) return;
  mine.notes.set(d.id, selftestNotice(out));
  await readStatus();
  if (S === mine) await readHealth();
}

/** The progress poll: only does work in the backend while a test is known to run. */
async function readStatus() {
  const mine = S;
  if (!mine) return;
  try {
    const r = await call('selftest_status');
    if (S !== mine) return;
    const was = [...mine.prog.values()].some((p) => p.running);
    mine.busy = r.busy ?? null;
    mine.prog = new Map((r.drives ?? []).map((x) => [x.id, x.state]));
    // A test that has just ended: read the health again so the verdict follows.
    if (was && ![...mine.prog.values()].some((p) => p.running)) readHealth();
  } catch (err) {
    console.error(err);
  }
}

function batteryRow(b) {
  const r = h('div', 'dr-batt');
  r.dataset.key = b.label;
  const low = isLow(b);
  // A device that gives only a word gets no bar: an empty one would read as 0%.
  const bar = h('div', b.percent == null ? null : 'bar');
  if (b.percent != null) {
    const fill = h('i');
    fill.style.width = `${Math.min(100, Math.max(0, b.percent))}%`;
    if (low) fill.style.background = 'var(--danger)';
    bar.append(fill);
  }
  r.append(h('span', 'dr-bname', b.label), bar, h('span', `dr-bpct${low ? ' is-low' : ''}`, plainLevel(b)), h('span', 'muted', batteryState(b.status, b.own)));
  return r;
}

function drawTemps(root) {
  for (const c of root.querySelectorAll('canvas.dr-spark')) {
    const pts = temps.get(c.dataset.id)?.points ?? [];
    if (pts.length < 2) continue;
    // Scale 20..80 °C onto the chart's 0..100.
    lineChart(c, [{ points: pts.map((x) => (x == null ? null : ((x - 20) / 60) * 100)), color: 'var(--c5)' }]);
  }
}

function noteTemps(drives, sample) {
  for (const d of drives ?? []) {
    const t = driveTemp(d, sample);
    if (t == null) continue;
    addTempPoint(temps, d.id, t, driveTempStamp(d, sample), TEMP_POINTS);
  }
}

function renderBatteries(el, sample) {
  if (!sample) return;
  const list = sortBatteries((sample.batteries ?? []).filter((b) => b.label));
  setText(S.battHead, batteriesTitle(list));
  // A row keeps its element while its level changes, so selected text in it stays.
  if (!list.length) {
    patch(el, [h('p', 'muted dr-nobatt', NO_DEVICES)]);
  } else {
    const box = h('div', 'dr-batts');
    for (const b of list) box.append(batteryRow(b));
    patch(el, [box]);
  }
  // A device came or went: it may have moved to or from the rows of those that do not say.
  const names = JSON.stringify(list.map((b) => b.label));
  if (names !== S.battNames) {
    S.battNames = names;
    readUnlisted();
  }
}

async function readUnlisted() {
  const mine = S;
  try {
    const rows = await call('battery_unlisted');
    if (mine && S === mine) drawUnlisted(mine.unlisted, rows);
  } catch (err) {
    console.error(err);
  }
}

const RETRY_MS = 3000;
const RETRIES = 5;

function unknownCard(others) {
  const c = h('section', 'panel dr-card dr-unknown');
  c.dataset.key = 'unknown';
  c.append(h('h3', null, 'Your drives'), h('div', 'dr-verdict', 'Unknown'), h('p', 'dr-reason', `No health figures could be read, so nothing ${others ? 'more ' : ''}can be said about them.`));
  c.style.setProperty('--dr-color', VERDICT.unknown.color);
  return c;
}

function render() {
  if (!S) return;
  const { cards, status, batts, report, sample } = S;
  const state = report?.state;
  if (report == null || state === 'reading') {
    setText(status, readingText(S.tries, RETRIES));
    cards.replaceChildren();
  } else if (state === 'unavailable') {
    setText(status, 'Unknown: the system’s disk service did not answer. Lunaris will try again.');
    patch(cards, [...report.drives.map((d) => card(d, sample)), unknownCard(report.drives.length > 0), ...elsewhere(report.drives)]);
  } else if (!report.drives.length) {
    setText(status, 'No drives were reported by the system.');
    patch(cards, elsewhere([]));
  } else {
    const n = report.drives.length;
    const when = timeOfDay(S.at / 1000);
    setText(status, state === 'stale'
      ? `${n} drive${n === 1 ? '' : 's'}. The latest try did not finish, so this is the reading from ${duration(report.age_s ?? 0)} ago.`
      : `${n} drive${n === 1 ? '' : 's'}, the one needing most attention first. Checked ${when}.`);
    patch(cards, [...report.drives.map((d) => card(d, sample)), ...elsewhere(report.drives)]);
  }
  renderBatteries(batts, sample);
  drawTemps(cards);
}

async function readHealth(tries = 0) {
  if (!S) return;
  const mine = S;
  clearTimeout(mine.retry);
  try {
    const r = await call('drives_health');
    if (S !== mine) return;
    S.report = r;
    S.at = Date.now();
    noteTemps(r.drives, S.sample);
    // The first reading is still under way: ask again in a few seconds, not in ten minutes.
    S.tries = r.state === 'reading' ? tries + 1 : 0;
    if (r.state === 'reading' && tries < RETRIES) mine.retry = setTimeout(() => readHealth(tries + 1), RETRY_MS);
  } catch (err) {
    if (S !== mine) return;
    S.report = { state: 'unavailable', drives: [] };
    console.error(err);
  }
  render();
}

// After the quick tries: keep asking slowly until a reading arrives.
function slowRetry() {
  if (S && (S.report == null || S.report.state === 'reading') && S.tries > RETRIES) readHealth(RETRIES);
}

async function readLive() {
  if (!S) return;
  const mine = S;
  try {
    const s = await call('get_latest');
    if (S !== mine || !s) return;
    const was = diskSetKey(S.sample);
    S.sample = s;
    // A drive came, went or changed: the old cards may be another drive's now.
    if (was != null && diskSetKey(s) !== was) {
      S.report = null;
      render();
      readHealth();
    }
    noteTemps(S.report?.drives, s);
  } catch (err) {
    console.error(err);
    if (S === mine && !mine.sample) showFailed(mine.batts, readLive);
  }
  // Every ten seconds: who holds the password gate, and the progress of a running test (nothing is read
  // in the backend unless a test is known to be running).
  await readStatus();
  if (S === mine) await readChecks();
  if (S === mine) render();
}

export function unmount() {
  if (!S) return;
  S.timers.forEach((t) => t.stop());
  clearTimeout(S.retry);
  S = null;
}

export async function mount(el) {
  unmount();
  const root = h('div', 'drives');
  root.append(h('h1', null, 'Drives'));
  const status = h('p', 'muted dr-status');
  const cards = h('div', 'dr-cards');
  const wrap = h('section', 'dr-battwrap');
  const batts = h('div');
  const unlisted = unlistedBox();
  const panel = h('div', 'panel');
  panel.append(batts, unlisted);
  const battHead = h('h2', null, 'Device batteries');
  wrap.append(battHead, panel);
  root.append(status, cards, wrap);
  el.replaceChildren(root);
  S = { status, cards, battHead, batts, unlisted, battNames: null, report: null, sample: null, at: 0, tries: 0, timers: [], prog: new Map(), busy: null, waiting: new Map(), notes: new Map(), checkNotes: new Map(), checks: null };
  render();
  S.timers.push(everyWhileShown(() => readHealth(), HEALTH_MS), everyWhileShown(readLive, LIVE_MS), everyWhileShown(slowRetry, SLOW_RETRY_MS), everyWhileShown(readUnlisted, UNLISTED_MS));
  await Promise.all([readHealth(), readLive()]);
}
