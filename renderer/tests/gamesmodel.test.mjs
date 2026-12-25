import test from 'node:test';
import assert from 'node:assert/strict';
import { rowView, summaryText, NO_SESSIONS } from '../js/lib/gamesmodel.js';

test('the summary counts sessions', () => {
  assert.equal(summaryText([]), 'Game sessions');
  assert.equal(summaryText(null), 'Game sessions');
  assert.equal(summaryText([{}, {}]), 'Game sessions (2)');
  assert.match(NO_SESSIONS, /five minutes/);
});

test('a row has the length and the numbers that were seen', () => {
  const r = rowView({ name: 'Example Racer', start_s: 1_800_000_000, duration_s: 7800, cpu_avg: 61.2, cpu_peak: 74, gpu_avg: 70, gpu_peak: 86.4, mem_peak_kb: 19_000_000, vram_free_min_mb: 1228 });
  assert.equal(r.name, 'Example Racer');
  assert.equal(r.length, '2 h 10 min');
  assert.equal(r.details, 'processor 61 °C avg, 74 °C peak · graphics card 70 °C avg, 86 °C peak · memory peak 18.1 GB · least free video memory 1.2 GB');
  assert.match(r.when, /^\d{1,2} [A-Z][a-z]{2}, \d{1,2}:\d{2}$/);
});

test('missing numbers are left out, not shown as zero', () => {
  const r = rowView({ name: 'X', start_s: 1_800_000_000, duration_s: 400 });
  assert.equal(r.details, '');
  assert.equal(r.length, '7 min');
});

import { gameRows, sessionRows, chartModel, seriesPath, hoursText, agoText, hotterText, NO_GAMES } from '../js/lib/gamesmodel.js';

const NOW = 1_800_000_000;
const DAY = 86400;

test('hours and "how long ago" in plain words', () => {
  assert.deepEqual([0, 0.25, 0.99, 1, 9.96, 10.4, 123.6].map(hoursText), ['0 min', '15 min', '59 min', '1.0 h', '10.0 h', '10 h', '124 h']);
  assert.equal(hoursText(null), '0 min');
  assert.deepEqual([0, 3600, DAY + 5, 5 * DAY, 20 * DAY, 100 * DAY].map((s) => agoText(NOW - s, NOW)), ['today', 'today', 'yesterday', '5 days ago', '2 weeks ago', '3 months ago']);
  assert.equal(agoText(NOW + 500, NOW), 'today', 'a clock a little ahead is today');
});

test('the games table: bar is the share of the busiest game, a flag shows both figures, missing numbers are words', () => {
  const rows = gameRows([
    { key: 'steam:1', name: 'Example Racer', sessions: 8, hours: 20.5, hours_30d: 10, last_s: NOW - 3600, cpu_typical: 55.2, gpu_typical: 68.7, hotter: { part: 'graphics card', recent: 77.2, usual: 69.5, earlier: 7 } },
    { key: 'title:b', name: 'B', sessions: 1, hours: 0.5, hours_30d: 0, last_s: NOW - 90 * DAY, cpu_typical: null, gpu_typical: null, hotter: null },
    { key: 'steam:3', name: 'C', sessions: 2, hours: 5, hours_30d: 2.5, last_s: NOW - 2 * DAY },
  ], NOW);
  assert.deepEqual(rows.map((r) => r.bar), [100, 0, 25]);
  assert.equal(rows[0].sessions, '8 sessions');
  assert.equal(rows[1].sessions, '1 session');
  assert.equal(rows[0].temps, 'graphics 69 °C · processor 55 °C on average');
  assert.equal(rows[1].temps, 'no temperatures recorded');
  assert.equal(rows[1].barText, 'Not played in the last 30 days');
  assert.equal(rows[0].hot, 'The graphics card has averaged 77 °C over its last three sessions, against a usual 70 °C (7 earlier sessions).');
  assert.equal(rows[2].hot, null);
  assert.deepEqual(gameRows(null, NOW), []);
  assert.equal(hotterText(null), '');
  assert.match(NO_GAMES, /No game sessions recorded yet/);
});

test('titles stay text: a title with markup comes out as the same text, never parsed here', () => {
  const rows = gameRows([{ key: 'title:x', name: '<img src=x onerror=alert(1)>', sessions: 1, hours: 1, hours_30d: 1, last_s: NOW }], NOW);
  assert.equal(rows[0].name, '<img src=x onerror=alert(1)>');
});

test('a session row adds what the check found when it started', () => {
  const [a, b, c] = sessionRows([
    { name: 'X', start_s: NOW, duration_s: 3600, start_findings: 0 },
    { name: 'X', start_s: NOW, duration_s: 3600, start_findings: 2 },
    { name: 'X', start_s: NOW, duration_s: 3600 },
  ]);
  assert.equal(a.findings, 'All clear when it started');
  assert.equal(b.findings, '2 things in the way when it started');
  assert.equal(c.findings, null);
});

test('the chart: temperatures of sessions over time, drawn only for readings that exist', () => {
  const lines = [
    { start_s: NOW - 20 * DAY, gpu_peak: 70, cpu_peak: 60 },
    { start_s: NOW - 10 * DAY, gpu_peak: 82, cpu_peak: null },
    { start_s: NOW, gpu_peak: 90, cpu_peak: 66 },
  ];
  const m = chartModel(lines, 640, 200);
  assert.equal(m.empty, false);
  assert.deepEqual(m.series.map((s) => [s.id, s.points.length]), [['gpu', 3], ['cpu', 2]]);
  const g = m.series[0].points;
  assert.ok(g[0].x < g[1].x && g[1].x < g[2].x, 'time runs left to right');
  assert.ok(g[2].y < g[0].y, 'hotter is higher up');
  assert.ok(g.every((p) => p.x >= 44 && p.x <= 626 && p.y >= 12 && p.y <= 172));
  assert.equal(m.xTicks.length, 3);
  assert.match(m.yTicks[0].label, /°$/);
  assert.match(seriesPath(g), /^M[\d.]+ [\d.]+L/);
  assert.match(seriesPath([g[0]]), /h0\.01$/);
});

test('one session is centred and nothing measured is an empty chart', () => {
  const one = chartModel([{ start_s: NOW, gpu_peak: 70 }], 640, 200);
  assert.equal(one.series[0].points[0].x, 44 + (640 - 44 - 14) / 2);
  assert.equal(chartModel([{ start_s: NOW }], 640, 200).empty, true);
  assert.equal(chartModel([], 640, 200).empty, true);
  assert.equal(chartModel(null).empty, true);
});

// ---- the overlay and the frame rate (stage 3) ----
import { fpsDetail, slowerText, overlayModel, previewWords, fpsChartModel, OVERLAY_MODES, overlayIntro, gamesNote, RECORD_HELP, LOW_LABEL } from '../js/lib/gamesmodel.js';

test('a session with frame data says the rate and the slowest 1 %, and one without says nothing', () => {
  assert.equal(fpsDetail({ fps_avg: 71.6, fps_low1: 48.2 }), '72 frames per second on average, Low (slowest 1 % of samples) 48');
  assert.equal(fpsDetail({ fps_avg: 60 }), '60 frames per second on average');
  assert.equal(fpsDetail({ fps_avg: null }), '');
  const r = rowView({ name: 'X', start_s: NOW, duration_s: 900, fps_avg: 71.6, fps_low1: 48.2 });
  assert.match(r.details, /^72 frames per second on average, Low \(slowest 1 % of samples\) 48/);
  assert.equal(rowView({ name: 'X', start_s: NOW, duration_s: 900 }).details, '');
});

test('the games list shows the typical frame rate and the slower flag when there is one', () => {
  const [a, b] = gameRows([
    { key: 'a', name: 'A', sessions: 8, hours: 1, hours_30d: 1, last_s: NOW, fps_typical: 70.4, slower: { last: 52.4, usual: 71, previous: 5, below_pct: 26.2 } },
    { key: 'b', name: 'B', sessions: 1, hours: 1, hours_30d: 1, last_s: NOW },
  ], NOW);
  assert.equal(a.fps, 'about 70 frames per second');
  assert.match(a.slow, /52 frames per second, against a usual 71 over the 5 before it \(26% lower\)/);
  assert.deepEqual([b.fps, b.slow], [null, null]);
  assert.equal(slowerText(null), '');
});

const view = (o) => ({ key: 'steam:1', mode: 'off', record: false, state: 'none', conf_name: 'wine-Racer.conf', path: '~/.config/MangoHud/wine-Racer.conf', everywhere: null, launch: 'mangohud %command%', launch_where: 'In Steam: ...', gamescope_note: 'gs', note: '', ...o });

test('the overlay panel: what can be changed, what needs the owner, and where the file is', () => {
  const m = overlayModel(view({}), { mode: 'small', record: false });
  assert.deepEqual([m.editable, m.openFolder, m.changed, m.previewLabel], [true, false, true, 'Show what will be written…']);
  assert.equal(m.where, 'wine-Racer.conf in ~/.config/MangoHud');
  assert.equal(overlayModel(view({}), { mode: 'off', record: false }).changed, false);
  assert.equal(overlayModel(view({ state: 'ours', mode: 'small' }), { mode: 'off', record: false }).previewLabel, 'Show what will be removed…');
  // the owner's own file: nothing but Open folder
  const own = overlayModel(view({ state: 'foreign', note: 'You already have your own MangoHud settings for this game; Lunaris leaves them alone.' }), { mode: 'off', record: false });
  assert.deepEqual([own.editable, own.openFolder], [false, true]);
  assert.match(own.note, /leaves them alone/);
  // a game whose program is not known yet
  const unk = overlayModel(view({ state: 'no_program', conf_name: null, path: null, note: 'Play it once with Lunaris running first, so Lunaris can see which program this game is.' }), { mode: 'off', record: false });
  assert.deepEqual([unk.editable, unk.openFolder, unk.where], [false, false, '']);
});

test('the launch option is shown unless MangoHud is already on everywhere', () => {
  assert.deepEqual(overlayModel(view({}), { mode: 'off', record: false }).launch, { everywhere: false, line: 'mangohud %command%', where: 'In Steam: ...', gamescope: 'gs' });
  const l = overlayModel(view({ everywhere: 'MANGOHUD=1 is set' }), { mode: 'off', record: false }).launch;
  assert.deepEqual(l, { everywhere: true, text: 'MANGOHUD=1 is set' });
});

test('the preview dialog says what it does in its button', () => {
  assert.deepEqual(previewWords({ action: 'write' }), { title: 'Write this file?', action: 'Write the file' });
  assert.deepEqual(previewWords({ action: 'remove' }), { title: 'Remove this file?', action: 'Remove the file' });
  assert.equal(previewWords({ action: 'nothing' }).action, null);
  assert.deepEqual(OVERLAY_MODES.map((m) => m[0]), ['off', 'small', 'full']);
});

test('the frame-rate chart is one line of the sessions that have it', () => {
  const lines = [
    { start_s: NOW - 3 * DAY, fps_avg: 70 }, { start_s: NOW - 2 * DAY, fps_avg: null }, { start_s: NOW - DAY, fps_avg: 52 }, { start_s: NOW, fps_avg: 66 },
  ];
  const m = fpsChartModel(lines, 600, 200);
  assert.equal(m.empty, false);
  assert.deepEqual(m.points.map((p) => p.v), [70, 52, 66]);
  assert.ok(m.points[1].y > m.points[0].y, 'a lower rate is lower on the chart');
  assert.ok(m.points.every((p, i, a) => !i || p.x > a[i - 1].x));
  assert.equal(fpsChartModel([{ start_s: NOW, fps_avg: null }]).empty, true);
  assert.equal(fpsChartModel(null).empty, true);
  assert.equal(fpsChartModel([{ start_s: NOW, fps_avg: 60 }], 600, 200).points.length, 1);
});

test('the intro and the recording help say what the file does to MangoHud.conf and how long frames are measured', () => {
  assert.match(overlayIntro(true), /MangoHud uses this file instead of your MangoHud\.conf for this game\. Lunaris copied your current settings into it; later changes to MangoHud\.conf won't reach this game until you press Refresh\./);
  assert.doesNotMatch(overlayIntro(true), /never touched\.$/);
  assert.match(RECORD_HELP, /frame rate is measured for the first 4 hours of a session/i);
  assert.equal(LOW_LABEL, 'Low (slowest 1 % of samples)');
});

test('MangoHud is only called installed when it was found', () => {
  assert.match(overlayIntro(true), /It uses MangoHud, which is installed on this PC\. For each game/);
  assert.match(overlayIntro(false), /did not find it on this PC: until it is installed, the choices here have no effect\. For each game/);
  assert.match(overlayIntro(undefined), /It uses MangoHud, a separate program\. For each game/);
  assert.doesNotMatch(overlayIntro(false) + overlayIntro(undefined), /installed on this PC/);
});

test('the Games page promises only what this desktop can do', () => {
  // Hyprland (and not known yet): sessions are kept; what is urgent is still told during a game.
  for (const v of [true, null, undefined]) {
    assert.match(gamesNote(v), /notes a game while it is fullscreen/);
    assert.match(gamesNote(v), /can wait are held until you stop playing\. What cannot wait is still told at once: a part that is too hot/);
    assert.doesNotMatch(gamesNote(v), /never shows/);
  }
  assert.match(gamesNote(false), /cannot see fullscreen games on this desktop yet/);
  assert.match(gamesNote(false), /an alert can appear while you play/);
  assert.match(gamesNote(false), /What still works: the alerts/);
});

test('the panel for a link folder, an odd program name, an edited file, a refresh and the config-file note', () => {
  const link = overlayModel(view({ state: 'folder_link', note: "Your MangoHud folder is a link to somewhere else; Lunaris won't write through it" }), { mode: 'small', record: false });
  assert.deepEqual([link.editable, link.openFolder, link.previewLabel], [true, false, 'Show what to copy by hand…']);
  assert.match(link.note, /won't write through it/);
  const odd = overlayModel(view({ state: 'odd_program', conf_name: null, path: null, note: "This game's program name has characters Lunaris won't put in a file name" }), { mode: 'off', record: false });
  assert.deepEqual([odd.editable, odd.where], [false, '']);
  assert.doesNotMatch(odd.note, /Play it once/);
  // the file name and the one line under it
  const ok = overlayModel(view({ name_hint: "If the overlay doesn't appear, tell Lunaris the name MangoHud shows in its log folder" }), { mode: 'off', record: false });
  assert.equal(ok.nameHint, "If the overlay doesn't appear, tell Lunaris the name MangoHud shows in its log folder");
  assert.equal(overlayModel(view({ state: 'no_program', conf_name: null, path: null }), { mode: 'off', record: false }).nameHint, '');
  // refresh is offered for a file of ours that is on, unedited or not, and not for one that is about to be removed
  const ours = view({ state: 'ours', mode: 'small' });
  assert.equal(overlayModel(ours, { mode: 'small', record: false }).canRefresh, true);
  assert.equal(overlayModel(ours, { mode: 'off', record: false }).canRefresh, false);
  assert.equal(overlayModel(view({}), { mode: 'small', record: false }).canRefresh, false, 'no file yet: nothing to refresh');
  assert.equal(overlayModel(ours, { mode: 'small', record: false }).refreshLabel, 'Refresh from my MangoHud settings');
  // an edited file is said so
  assert.equal(overlayModel(view({ state: 'ours', mode: 'small', changed: true }), { mode: 'small', record: false }).editedNote, 'You changed this file; this will replace your changes.');
  assert.equal(overlayModel(ours, { mode: 'small', record: false }).editedNote, '');
  // the config-file note rides along with the launch part
  assert.match(overlayModel(view({ config_file_note: 'MANGOHUD_CONFIGFILE is set ...' }), { mode: 'off', record: false }).configNote, /MANGOHUD_CONFIGFILE/);
  assert.deepEqual(previewWords({ action: 'by_hand' }), { title: 'Copy this by hand', action: null });
});

import { findGame, openGameChange } from '../js/lib/gamesmodel.js';

test('a link made from an older key still finds the game', () => {
  const games = [{ key: 'steam:7', aliases: ['title:example-racer'], sessions: 3 }, { key: 'title:other', aliases: [] }];
  assert.equal(findGame(games, 'steam:7').key, 'steam:7');
  assert.equal(findGame(games, 'title:example-racer').key, 'steam:7');
  assert.equal(findGame(games, 'title:none'), null);
  assert.equal(findGame(games, null), null);
  assert.equal(findGame(null, 'steam:7'), null);
  assert.equal(findGame([{ key: 'a' }], 'b'), null, 'a row without aliases is fine');
});

test('a new list redraws the open game only when its own row changed', () => {
  const a = [{ key: 'steam:7', aliases: [], sessions: 3 }, { key: 'x', sessions: 1 }];
  const sameOpen = [{ key: 'steam:7', aliases: [], sessions: 3 }, { key: 'x', sessions: 2 }];
  assert.equal(openGameChange(a, sameOpen, 'steam:7'), 'same', 'another game changed: leave the open one alone');
  assert.equal(openGameChange(a, [{ key: 'steam:7', aliases: [], sessions: 4 }], 'steam:7'), 'changed');
  assert.equal(openGameChange(a, [{ key: 'x' }], 'steam:7'), 'gone');
  assert.equal(openGameChange([], a, 'steam:7'), 'changed');
});
