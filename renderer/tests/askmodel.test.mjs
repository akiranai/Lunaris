import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { join, dirname } from 'node:path';
import { fileURLToPath } from 'node:url';
import { stepParts, opinionLabel, rememberedNote, outcomeText, canSend, STATES, STEPS_NOTE, restLine, otherLabel, sureText, joinedText, CONSENT, waitText, SETTINGS_ON, PHASES, runSend, shortNames, newOwnLines, testedNote } from '../js/lib/askmodel.js';

const root = join(dirname(fileURLToPath(import.meta.url)), '..');
const askJs = readFileSync(join(root, 'js/pages/logs-ask.js'), 'utf8');
const checkJs = readFileSync(join(root, 'js/pages/logs-check.js'), 'utf8');
const mockJs = readFileSync(join(root, 'js/mock.js'), 'utf8');

test('steps split into text and code at single backticks only', () => {
  assert.deepEqual(stepParts('Run `journalctl -b` then reboot'), [{ text: 'Run ' }, { code: 'journalctl -b' }, { text: ' then reboot' }]);
  assert.deepEqual(stepParts('a ` b'), [{ text: 'a ` b' }]);
  assert.deepEqual(stepParts('`ls`'), [{ code: 'ls' }]);
  assert.deepEqual(stepParts('one `a` two `b` three ` four'), [{ text: 'one ' }, { code: 'a' }, { text: ' two ' }, { code: 'b' }, { text: ' three ` four' }]);
  // An empty pair is text, never an empty Copy button.
  assert.deepEqual(stepParts('x `` y'), [{ text: 'x `` y' }]);
  assert.deepEqual(stepParts(''), []);
  assert.deepEqual(stepParts(null), []);
});

test('Send is possible only for the version on screen, not busy, with something ticked', () => {
  const ok = { busy: false, version: 3, shownVersion: 3, ticked: 2 };
  assert.equal(canSend(ok), true);
  assert.equal(canSend({ ...ok, busy: true }), false);
  assert.equal(canSend({ ...ok, shownVersion: 2 }), false);
  assert.equal(canSend({ ...ok, version: null }), false);
  assert.equal(canSend({ ...ok, ticked: 0 }), false);
  assert.equal(canSend({}), false);
});

test('the opinion label and the remembered note give the date', () => {
  const dec10 = new Date(2026, 11, 10, 12, 0, 0).getTime() / 1000;
  const dec11 = new Date(2026, 11, 11, 9, 0, 0).getTime() / 1000;
  assert.equal(opinionLabel(dec10, dec11), "Claude's opinion (from 10 Dec)");
  assert.equal(opinionLabel(dec10, dec10 + 3600), "Claude's opinion (today)");
  assert.equal(rememberedNote(dec10), 'Claude was asked about a message like this on 10 Dec.');
  assert.equal(opinionLabel(Number.NaN, dec11), "Claude's opinion");
});

test('every outcome has a plain sentence, and only the backend\'s fixed sentence or the fallback is shown', () => {
  for (const s of ['answered', 'unreadable', 'missing', 'not_signed_in', 'offline', 'timed_out', 'cancelled', 'unsafe', 'not_sent', 'new_own', 'failed']) {
    assert.ok(STATES.includes(s), s);
    const t = outcomeText(s, null);
    assert.ok(t.length > 5 && t.endsWith('.'), `${s}: ${t}`);
    assert.ok(!/[!]/.test(t));
  }
  assert.equal(outcomeText('offline', 'Claude could not be reached: check the internet connection, then try again.'), 'Claude could not be reached: check the internet connection, then try again.');
  assert.equal(outcomeText('cancelled'), 'Stopped. Nothing was kept.');
  assert.equal(outcomeText('something-new', ''), outcomeText('failed', ''));
  // An odd message (too long, or with control characters) falls back to the fixed sentence.
  assert.equal(outcomeText('failed', 'x'.repeat(500)), outcomeText('failed'));
  assert.equal(outcomeText('failed', 'bad\u0007text'), outcomeText('failed'));
});

test('small sentences', () => {
  assert.equal(STEPS_NOTE, 'suggested by Claude — not checked by Lunaris');
  assert.equal(restLine([]), '');
  assert.equal(restLine(['a']), '1 more will be offered after this one.');
  assert.equal(restLine(['a', 'b']), '2 more will be offered after this one.');
  assert.equal(otherLabel(['a', 'b', 'c']), 'Ask about the other 3…');
  assert.equal(otherLabel(['a']), 'Ask about the other one…');
  assert.match(sureText('high'), /sure/);
  assert.notEqual(sureText('high'), sureText('low'));
  assert.equal(sureText('weird'), sureText('low'));
  assert.equal(joinedText([{ text: 'a', marked: false }, { text: 'b', marked: true }]), 'ab');
  assert.equal(joinedText(null), '');
});

test('the Ask Claude window code never builds markup from strings and sends from one place', () => {
  for (const bad of ['innerHTML', 'insertAdjacentHTML', 'outerHTML', 'document.write', 'eval(', 'new Function']) {
    assert.ok(!askJs.includes(bad), `logs-ask.js uses ${bad}`);
    assert.ok(!checkJs.includes(bad), `logs-check.js uses ${bad}`);
  }
  assert.equal(askJs.split("call('ask_send'").length - 1, 1, "exactly one call('ask_send'");
  assert.ok(!checkJs.includes("call('ask_send'"));
  // The text is isolated left to right, the marks are elements, Cancel has the focus.
  assert.match(askJs, /dir = 'ltr'/);
  assert.match(askJs, /'mark', 'ask-mark'/);
  assert.match(askJs, /cancel\.focus\(\)/);
  assert.ok(!/autofocus/.test(askJs));
  // Claude's steps are never run: no run, open-page or action call is reachable from the Ask Claude code.
  for (const never of ['runStep', 'fixit_open', 'startup_switch', "call('end_program'"]) assert.ok(!askJs.includes(never), never);
  // No "don't ask again".
  assert.ok(!/don.t ask again|never ask again/i.test(askJs));
});

test('the page asks only ask_status when it opens, and shows nothing of Claude while it is off', () => {
  // logs-check.js loads the status through logs-ask.js; nothing else of Claude is called on open.
  assert.match(askJs, /call\('ask_status'\)/);
  // While off, every slot answers null: the slot functions return before building anything.
  assert.match(askJs, /if \(!askOn\(\)\) return null;/);
  // The mock follows the shipped switch (see below); `?ask=off` shows the switched-off build.
  assert.match(mockJs, /const mockAskMode = /);
});

const css = readFileSync(join(root, 'css/observatory.css'), 'utf8');

test("Claude's words and the group titles are isolated left to right where they are made", () => {
  // The opinion's text, each step and each tick-box title get dir="ltr" when created ...
  for (const made of ["ltr(h('p', 'ask-what', o.what))", "ltr(h('p', 'ask-impact', o.impact))", "ltr(h('li', 'ask-step'))", "ltr(h('span', 'ask-tick-title'"]) {
    assert.ok(askJs.includes(made), `missing: ${made}`);
  }
  assert.match(askJs, /const ltr = \(n\) => \{ n\.dir = 'ltr'; return n; \};/);
  // ... and the style sheet isolates them.
  assert.match(css, /\.ask-what, \.ask-impact, \.ask-step, \.ask-tick-title, \.ask-about \{ unicode-bidi: isolate; direction: ltr; \}/);
});

test('kept opinions show nothing while Ask Claude is off', () => {
  // askCard checks the status before anything else; the row chip and the card's "because of Claude" line ask too.
  assert.match(askJs, /export function askCard\(f, closeCard, trigger\) \{\n  if \(!askOn\(\)\) return null;/);
  assert.match(askJs, /export const askIsOn = \(\) => askOn\(\);/);
  assert.match(checkJs, /if \(f\.by === 'claude' && askIsOn\(\)\) meta\.append/);
  assert.match(checkJs, /f\.by === 'claude' && askIsOn\(\) \?/);
});

test('a reply that arrives after the dialog was closed is forgotten, not kept', () => {
  assert.match(askJs, /if \(st\.gone\) \{\n\s+if \(out\?\.state === 'answered'\) forgetAll\(out\.opinions\);/);
});

const settingsJs = readFileSync(join(root, 'js/pages/settings.js'), 'utf8');
const runRs = readFileSync(join(root, '../src-tauri/src/ask/run.rs'), 'utf8');

test('the preview says in one sentence, outside the scrolling text and beside Send, where the text goes', () => {
  for (const must of ['Anthropic', 'Claude Code program installed on this PC', "Claude Code's own built-in add-ons", 'usage statistics', 'run as they always do']) {
    assert.ok(CONSENT.includes(must), must);
  }
  // One sentence.
  assert.equal(CONSENT.split(/[.!?](\s|$)/).filter((x) => x && x.trim()).length, 1);
  assert.ok(CONSENT.endsWith('.'));
  // Drawn as text in the dialog itself, between the scrolling body and the footer (Cancel, then Send): never
  // scrolled out of view. Shown with the preview, hidden while waiting.
  assert.match(askJs, /const who = h\('p', 'ask-who', CONSENT\);/);
  assert.match(askJs, /dlg\.append\(title, body, who, foot\);/);
  assert.ok(!/st\.body\.append\([^)]*who/.test(askJs), 'the sentence must not sit inside the scrolling body');
  assert.match(askJs, /st\.foot\.replaceChildren\(st\.cancel, st\.send\);/);
  assert.match(askJs, /st\.who\.hidden = false;/);
});

test('the wait line follows the backend phases: "Checking Claude Code first…" exactly while the probe runs', () => {
  assert.deepEqual(PHASES, ['checking', 'asking']);
  // Before any phase: the version is being read.
  assert.equal(waitText(null), 'Starting Claude Code…');
  assert.equal(waitText(undefined), 'Starting Claude Code…');
  assert.equal(waitText('something-else'), 'Starting Claude Code…');
  // Only the probe phase says "Checking…", with the real worst case (10 + 90 + 10 + 90 s).
  assert.match(waitText('checking'), /^Checking Claude Code first…/);
  assert.match(waitText('checking'), /nothing of yours/);
  assert.match(waitText('checking'), /up to about three and a half minutes in all/);
  for (const p of [null, 'asking']) assert.ok(!/Checking/.test(waitText(p)), String(p));
  assert.equal(waitText('asking'), 'Waiting for Claude… (up to 90 seconds)');
  // The window starts at the version read and changes the line only on this send's own phase events.
  assert.match(askJs, /const line = h\('p', 'ask-status', waitText\(null\)\);/);
  assert.match(askJs, /listen\('ask-phase', \(ph\) => \{\n\s+if \(ph\?\.token === token && !st\.gone && st\.sending && st\.waitLine\) st\.waitLine\.textContent = waitText\(ph\.phase\);/);
  // The listener is in place before Send is called, and removed after it.
  assert.ok(askJs.indexOf("listen('ask-phase'") < askJs.indexOf("call('ask_send'"));
  assert.match(readFileSync(join(root, 'js/lib/askmodel.js'), 'utf8'), /if \(typeof unlisten === 'function'\) unlisten\(\);/);
  // Nothing cached decides it any more.
  assert.ok(!/probed/.test(askJs), 'logs-ask.js must not guess the phase from a cached status');
  // The backend reports exactly these phases.
  assert.match(runRs, /pub const PHASE_CHECKING: &str = "checking";/);
  assert.match(runRs, /pub const PHASE_ASKING: &str = "asking";/);
  // The mock sends 'checking' only when it probes.
  assert.match(mockJs, /if \(probing\) \{\n\s+mockEmit\('ask-phase', \{ token, phase: 'checking' \}\);/);
});

test('a refused reply says the text was sent and offers only a fresh preview; nothing-sent says so', () => {
  assert.match(outcomeText('unsafe'), /^Your text was sent, but /);
  assert.match(outcomeText('unsafe'), /Pressing Send again sends it again\.$/);
  assert.equal(outcomeText('not_sent'), 'Nothing was sent.');
  assert.ok(STATES.includes('not_sent'));
  assert.match(askJs, /if \(out\.state === 'unsafe'\) \{\n\s+buttons\.push\(button\('Look at the text again', 'btn', \(\) => load\(st, \(\) => call\('ask_preview'/);
  // ask_send is called from one place only (sendIt); no button calls it.
  assert.equal(askJs.split("call('ask_send'").length - 1, 1);
});

test('Settings describes Ask Claude honestly while it is on, and says why while it is off', () => {
  for (const must of ['Anthropic', 'second opinion', 'only after you read the exact text and press Send', 'Nothing is sent by itself', 'at least once a week', 'fixed test question with nothing of yours']) {
    assert.ok(SETTINGS_ON.includes(must), must);
  }
  assert.match(settingsJs, /if \(askKept\.available === true\) rows\.push\(h\('p', 'muted set-note', SETTINGS_ON\)\);/);
  assert.match(settingsJs, /else if \(askKept\.available === false && askKept\.reason\)/);
  // "Forget all of Claude's answers…" stays.
  assert.ok(settingsJs.includes("Forget all of Claude's answers…"));
});

test('the mock follows the shipped build-time switch', () => {
  const on = /pub const ASK_PROVEN: bool = (true|false);/.exec(runRs)?.[1];
  assert.ok(on, 'ASK_PROVEN not found');
  // Off as shipped: the mock is off unless `?ask=on`; on as shipped: on unless `?ask=off`.
  const def = /return v \|\| '(off|on)';/.exec(mockJs)?.[1];
  assert.equal(def, on === 'true' ? 'on' : 'off');
  // The mock's unsafe sentence is the window's.
  assert.ok(mockJs.includes(outcomeText('unsafe')));
  assert.ok(mockJs.includes(outcomeText('new_own')));
});

test('the window and the backend say the same unsafe sentences', () => {
  assert.ok(runRs.includes(outcomeText('unsafe')), 'message_for("unsafe")');
  assert.ok(runRs.includes(outcomeText('new_own')), 'NEW_OWN');
});

const modRs = readFileSync(join(root, '../src-tauri/src/ask/mod.rs'), 'utf8');

function fakeSend({ stopDuringSubscribe = false, stopDuringEnter = false, subscribeFails = false } = {}) {
  const log = [];
  let stop = false;
  const deps = {
    subscribe: async () => {
      log.push('subscribe');
      await new Promise((r) => setTimeout(r, 5));
      if (stopDuringSubscribe) stop = true; // Stop, Esc, close or leaving the page while the listener is being set up
      if (subscribeFails) throw new Error('no events');
      return () => log.push('unlisten');
    },
    stopped: () => stop,
    enter: () => { log.push('enter'); if (stopDuringEnter) stop = true; },
    send: async () => { log.push('send'); return { state: 'answered' }; },
    abandon: () => log.push('abandon'),
  };
  return { deps, log };
}

test('a stop while the phase listener is being set up means ask_send is never called', async () => {
  const a = fakeSend({ stopDuringSubscribe: true });
  assert.deepEqual(await runSend(a.deps), { sent: false });
  assert.deepEqual(a.log, ['subscribe', 'unlisten', 'abandon']);
  const b = fakeSend({ stopDuringEnter: true });
  assert.deepEqual(await runSend(b.deps), { sent: false });
  assert.ok(!b.log.includes('send'));
  assert.deepEqual(b.log.slice(-2), ['unlisten', 'abandon']);
  // Nothing stopped it: listener first, then the waiting state, then the one send, then the listener goes.
  const c = fakeSend();
  const r = await runSend(c.deps);
  assert.equal(r.sent, true);
  assert.deepEqual(r.out, { state: 'answered' });
  assert.deepEqual(c.log, ['subscribe', 'enter', 'send', 'unlisten']);
  // A listener that cannot be set up does not stop a confirmed send (the line just stays "Starting…").
  const d = fakeSend({ subscribeFails: true });
  assert.equal((await runSend(d.deps)).sent, true);
  assert.deepEqual(d.log, ['subscribe', 'enter', 'send']);
});

test('the page sends only through runSend, and Stop and close are remembered before the send starts', () => {
  assert.equal(askJs.split("call('ask_send'").length - 1, 1);
  assert.match(askJs, /send: \(\) => call\('ask_send', \{ token, version, allow \}\),/);
  assert.match(askJs, /stopped: \(\) => st\.gone \|\| st\.stopAsked,/);
  assert.match(askJs, /function stopWaiting\(st\) \{\n[^\n]*\n\s+st\.stopAsked = true;/);
  assert.match(askJs, /function closed\(st\) \{\n\s+st\.gone = true;\n\s+st\.stopAsked = true;/);
  // A stop before the send closes the token (the backend also refuses a stopped token: STOPPED_BEFORE).
  assert.match(askJs, /abandon: \(\) => \{\n\s+st\.tokens\.delete\(token\);\n\s+call\('ask_close', \{ token \}\)/);
  assert.match(modRs, /pub const STOPPED_BEFORE: &str/);
});

test('only refusals from before anything ran are titled "Nothing was sent"', () => {
  const list = /const REFUSALS = \[([\s\S]*?)\];/.exec(askJs)?.[1];
  assert.ok(list);
  const items = [...list.matchAll(/'([^']+)'/g)].map((m) => m[1]);
  assert.equal(items.length, 5);
  for (const t of items) assert.ok(modRs.includes(`"${t}"`), `not a backend refusal: ${t}`);
  assert.ok(!items.includes(outcomeText('failed')), 'a stopped background task is not a refusal');
  assert.match(askJs, /Lunaris cannot tell whether your text was sent\. Nothing was kept\./);
});

test('new add-ons are named, counted and asked about in plain words', () => {
  const t = (addons) => ({ claude: '2.1.355', own: { addons } });
  assert.deepEqual(newOwnLines(t(['cc-plugin-btw', 'cc-plugin-buddy'])), [
    'Claude Code 2.1.355 now starts with 2 more add-ons of its own: btw, buddy. Your text was not sent.',
    'Lunaris cannot see what they do. Allow them?',
  ]);
  assert.deepEqual(newOwnLines(t(['cc-plugin-btw'])), [
    'Claude Code 2.1.355 now starts with 1 more add-on of its own: btw. Your text was not sent.',
    'Lunaris cannot see what it does. Allow it?',
  ]);
});

test('no helper is offered anywhere: the backend refuses one it does not know', () => {
  const askModelJs = readFileSync(new URL('../js/lib/askmodel.js', import.meta.url), 'utf8');
  const askMock = mockJs.slice(mockJs.indexOf('const mockAskMode'), mockJs.indexOf('handlers.ask_forget_all'));
  assert.ok(askMock.length > 1000);
  for (const [name, js] of [['askmodel.js', askModelJs], ['logs-ask.js', askJs], ['the mock', askMock]]) assert.doesNotMatch(js, /helper/i, name);
  assert.doesNotMatch(settingsJs, /helpers|\(helper\)/);
});

test('a short name is used only while it tells the names apart', () => {
  assert.deepEqual(shortNames(['cc-plugin-btw', 'example']), ['btw', 'example']);
  // Two that would read the same are given in full; the others stay short.
  assert.deepEqual(shortNames(['cc-plugin-btw', 'btw']), ['cc-plugin-btw', 'btw']);
  assert.deepEqual(shortNames(['cc-plugin-buddy', 'btw', 'cc-plugin-btw']), ['buddy', 'btw', 'cc-plugin-btw']);
  assert.deepEqual(shortNames(['cc-plugin-']), ['cc-plugin-']);
  assert.deepEqual(shortNames(undefined), []);
});

test('an answer from an earlier test says so, with the day', () => {
  const at = new Date(2026, 11, 24, 9, 0, 0).getTime() / 1000;
  assert.equal(testedNote({ atS: at, earlier: false }, at), '');
  assert.equal(testedNote({ atS: at, earlier: true }, at + 60), 'Lunaris tested this today and did not test again now.');
  assert.equal(testedNote({ atS: at, earlier: true }, at + 86400), 'Lunaris tested this on 24 Dec and did not test again now.');
  assert.equal(testedNote(null, at), '');
});

test('"Allow and send" goes through the one Send, with the names the backend gave, and "Not now" has the focus', () => {
  assert.match(askJs, /button\('Allow and send', 'btn', \(\) => sendIt\(st, tested\.own\)\)/);
  assert.equal(askJs.split("call('ask_send'").length - 1, 1);
  assert.match(askJs, /const no = button\('Not now', 'btn', \(\) => st\.dlg\.close\(\)\);[\s\S]*?no\.focus\(\);/);
  // Closing the dialog, or a question that comes back after it was closed, drops the text the backend holds.
  assert.match(askJs, /function askToAllow\(st, tested\) \{\n[^\n]*\n\s+st\.tokens\.add\(st\.token\);/);
  assert.match(askJs, /if \(out\?\.state === 'new_own'\) call\('ask_close', \{ token \}\)/);
  // Where the text goes stays in view, and the text itself can be read again.
  assert.match(askJs, /The text that would be sent \(the same as before\)'\), st\.pre\);/);
  // "Try again" never sends: it forgets the test and shows a fresh preview.
  assert.match(askJs, /async function previewAndTest\(st\) \{\n\s+await call\('ask_test_again'\);\n\s+return call\('ask_preview'/);
});

test('Settings lists what was allowed, by its short name, and takes back the exact one', () => {
  assert.match(settingsJs, /const names = askKept\.allowed\?\.addons \?\? \[\];/);
  assert.match(settingsJs, /button\('Stop allowing', 'btn set-small'/);
  assert.match(settingsJs, /call\('ask_stop_allowing', \{ name: names\[i\] \}\)/);
});
