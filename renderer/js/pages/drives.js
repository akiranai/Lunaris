// Drives: one card per physical drive with its health verdict in plain words,
// the numbers behind it, what is on it, and the batteries of wireless devices.
// Everything that comes from the backend (model names, reasons, labels) is
// inserted with textContent only.
import { call } from '../api.js';
import { bytes, duration, temp } from '../lib/format.js';
import { NOT_REPORTED, SELFTEST_CONFIRM, SELFTEST_KINDS, addTempPoint, ago, batteryState, driveTemp, driveTempStamp, numbers, oldReadingNote, partitionsOf, readingText, selftestNotice, selftestView } from '../lib/drives-model.js';
import { confirm } from '../lib/dialog.js';
import { lineChart } from '../lib/spark.js';
import { everyWhileShown } from '../lib/visibility.js';

const HEALTH_MS = 10 * 60 * 1000; // spec 6.1: refreshed every 10 minutes while open
const LIVE_MS = 10 * 1000; // temperatures and the partition list
const SLOW_RETRY_MS = 30 * 1000; // after the quick tries, while there is still no reading
const TEMP_POINTS = 90;

const VERDICT = {
  healthy: { title: 'Healthy', color: 'var(--c3)' },
  watch: { title: 'Keep an eye on it', color: 'var(--accent)' },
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

const capital = (s) => (s ? s[0].toUpperCase() + s.slice(1) : s);

function row(label, value, why) {
  const r = h('div', 'dr-row');
  r.append(h('span', 'dr-label', label), h('span', 'dr-value', value), h('span', 'dr-why muted', why));
  return r;
}

function card(d, sample) {
  const v = VERDICT[d.verdict] ?? VERDICT.unknown;
  const c = h('section', `panel dr-card dr-${VERDICT[d.verdict] ? d.verdict : 'unknown'}`);
  c.style.setProperty('--dr-color', v.color);
  const head = h('div', 'dr-head');
  head.append(h('h3', null, d.model || 'Unnamed drive'), h('span', 'muted dr-kind', [d.kind, d.device].filter(Boolean).join(' · ')));
  const verdict = h('div', 'dr-verdict', v.title);
  const reason = h('p', 'dr-reason', capital(d.reason ?? ''));
  c.append(head, verdict, reason);
  const old = oldReadingNote(d);
  if (old) c.append(h('p', 'dr-old', old));

  const grid = h('div', 'dr-grid');
  for (const [l, val, why] of numbers(d)) grid.append(row(l, val, why));
  const t = row('Temperature now', temp(driveTemp(d, sample)), 'Since this window opened (one dot every few seconds).');
  const canvas = h('canvas', 'dr-spark');
  canvas.setAttribute('aria-label', `${d.model} temperature graph`);
  canvas.dataset.id = d.id;
  t.append(canvas);
  grid.append(t);
  grid.append(row('Last checked', ago(d.updated_s), 'When the drive last gave its health figures.'));
  c.append(grid);
  const box = selftestBox(d);
  if (box) c.append(box);

  const on = h('div', 'dr-on');
  on.append(h('h4', null, 'What is on it'));
  const { mounted, unmounted } = partitionsOf(d, sample);
  if (mounted.length) {
    const ul = h('ul', 'dr-parts');
    for (const p of mounted) ul.append(h('li', null, `${p.mount} — ${p.fs}, ${bytes(p.used_bytes)} of ${bytes(p.total_bytes)} used`));
    on.append(ul);
  } else {
    on.append(h('p', 'muted', unmounted ? 'Nothing is mounted from this drive right now.' : 'Nothing to show for this drive.'));
  }
  const link = h('a', 'dr-link', 'Look at it in Storage');
  link.href = '#storage';
  on.append(link);
  c.append(on);
  return c;
}

// ---- Self-test: the system asks for the password in its own window; Lunaris only asks the drive service ----

function selftestBox(d) {
  const v = selftestView(d.selftest, S.prog.get(d.id), S.busy, S.waiting.get(d.id) ?? '');
  if (!v) return null; // the drive cannot run one: no buttons
  const box = h('div', 'dr-selftest');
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
  for (const b of v.start) {
    const el = h('button', 'btn', b.label);
    el.type = 'button';
    el.disabled = b.disabled;
    if (b.why) el.title = b.why;
    el.addEventListener('click', () => startTest(d, b.kind));
    row.append(el);
  }
  if (v.stop) {
    const el = h('button', 'btn', v.stop.label);
    el.type = 'button';
    el.disabled = v.stop.disabled;
    if (v.stop.why) el.title = v.stop.why;
    el.addEventListener('click', () => stopTest(d));
    row.append(el);
  }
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
  const state = batteryState(b.status);
  r.append(h('span', 'dr-bname', b.is_peripheral ? b.label : `${b.label} (this computer)`));
  const bar = h('div', 'bar');
  const fill = h('i');
  fill.style.width = `${Math.min(100, Math.max(0, b.percent ?? 0))}%`;
  if (b.percent != null && b.percent <= 15) fill.style.background = 'var(--danger)';
  bar.append(fill);
  r.append(bar, h('span', 'dr-bpct', b.percent == null ? NOT_REPORTED : `${b.percent} %`), h('span', 'muted', state));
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
  const list = (sample?.batteries ?? []).filter((b) => b.label);
  el.replaceChildren(h('h2', null, 'Batteries'));
  if (!list.length) {
    el.append(h('p', 'muted', 'No wireless devices with a battery were found.'));
    return;
  }
  const box = h('div', 'panel dr-batts');
  for (const b of list) box.append(batteryRow(b));
  el.append(box);
}

const RETRY_MS = 3000;
const RETRIES = 5;

function unknownCard() {
  const c = h('section', 'panel dr-card dr-unknown');
  c.append(h('h3', null, 'Your drives'), h('div', 'dr-verdict', 'Unknown'), h('p', 'dr-reason', 'No health figures could be read, so nothing can be said about them.'));
  c.style.setProperty('--dr-color', VERDICT.unknown.color);
  return c;
}

function render() {
  if (!S) return;
  const { cards, status, batts, report, sample } = S;
  const state = report?.state;
  if (report == null || state === 'reading') {
    status.textContent = readingText(S.tries, RETRIES);
    cards.replaceChildren();
  } else if (state === 'unavailable') {
    status.textContent = 'Unknown: the system’s disk service did not answer. Lunaris will try again.';
    cards.replaceChildren(unknownCard());
  } else if (!report.drives.length) {
    status.textContent = 'No drives were reported by the system.';
    cards.replaceChildren();
  } else {
    const n = report.drives.length;
    const when = new Date(S.at).toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' });
    status.textContent = state === 'stale'
      ? `${n} drive${n === 1 ? '' : 's'}. The latest try did not finish, so this is the reading from ${duration(report.age_s ?? 0)} ago.`
      : `${n} drive${n === 1 ? '' : 's'}, the one needing most attention first. Checked ${when}.`;
    cards.replaceChildren(...report.drives.map((d) => card(d, sample)));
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
    S.sample = s;
    noteTemps(S.report?.drives, s);
  } catch (err) {
    console.error(err);
  }
  // Every ten seconds: who holds the password gate, and the progress of a running test (nothing is read
  // in the backend unless a test is known to be running).
  await readStatus();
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
  const batts = h('div', 'dr-battwrap');
  root.append(status, cards, batts);
  el.replaceChildren(root);
  S = { status, cards, batts, report: null, sample: null, at: 0, tries: 0, timers: [], prog: new Map(), busy: null, waiting: new Map(), notes: new Map() };
  render();
  S.timers.push(everyWhileShown(() => readHealth(), HEALTH_MS), everyWhileShown(readLive, LIVE_MS), everyWhileShown(slowRetry, SLOW_RETRY_MS));
  await Promise.all([readHealth(), readLive()]);
}
