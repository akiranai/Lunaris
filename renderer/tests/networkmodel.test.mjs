import test from 'node:test';
import assert from 'node:assert/strict';
import { rowViews, totalsLine, weekBars, sinceText, NOT_COVERED, NO_SS_HELP, otherLabel } from '../js/lib/networkmodel.js';

const row = (name, received, sent, connections = 1, extra = {}) => ({ name, other: false, received, sent, connections, remotes: [], ...extra });

test('rows keep the backend order, show plain sizes and a share bar of the biggest', () => {
  const v = rowViews([row('browser', 3_000_000, 1_000_000), row('chat', 400_000, 100_000, 2)]);
  assert.equal(v.length, 2);
  assert.equal(v[0].name, 'browser');
  assert.equal(v[0].received, '2.86 MB');
  assert.equal(v[0].sent, '977 KB');
  assert.equal(v[0].share, 100);
  assert.ok(v[1].share > 5 && v[1].share < 20);
  assert.equal(v[1].connections, '2 connections');
  assert.equal(v[0].connections, '1 connection');
});

test('a program that is only open, with nothing moved yet, still shows, without a bar', () => {
  const v = rowViews([row('quiet', 0, 0, 3), row('loud', 5000, 5000)]);
  assert.equal(v[0].share, 0);
  assert.equal(v[0].barWidth, 0);
  assert.equal(rowViews([row('tiny', 1, 0), row('loud', 5000, 5000)])[0].barWidth, 2);
  assert.equal(v[0].received, '0 B');
});

test('the row for programs without a name keeps its plain label and says why', () => {
  const v = rowViews([row('Other programs (not yours)', 10, 10, 1, { other: true })]);
  assert.equal(v[0].name, otherLabel);
  assert.match(v[0].hint, /other users|not yours|another/i);
});

test('the addresses of a program are text lines, at most as many as given', () => {
  const v = rowViews([row('a', 1, 1, 2, { remotes: ['198.51.100.1:443', '203.0.113.9:80'] })]);
  assert.deepEqual(v[0].remotes, ['198.51.100.1:443', '203.0.113.9:80']);
  assert.equal(rowViews([row('b', 1, 1, 0)])[0].remotes.length, 0);
});

test('the totals line sums every row', () => {
  assert.equal(totalsLine([row('a', 1024, 2048), row('b', 1024, 0)]), 'Since you opened this page: 2.00 KB received, 2.00 KB sent.');
  assert.equal(totalsLine([]), 'Nothing has moved yet.');
});

test('since text names the time counting began', () => {
  assert.equal(sinceText(0), '');
  const from = new Date(2026, 11, 8, 17, 50).getTime() / 1000; // a Tuesday
  assert.equal(sinceText(from, from + 3600), 'Counting since 17:50');
  assert.equal(sinceText(from, from + 86400), 'Counting since Tue 8 Dec 17:50');
});

test('week bars: gaps are honest, today is partial and bars scale to the biggest day', () => {
  const day = 86400;
  const days = [
    { start_s: 0, down_bytes: 8e9, up_bytes: 1e9, covered_s: day, elapsed_s: day },
    { start_s: day, down_bytes: 0, up_bytes: 0, covered_s: 0, elapsed_s: day },
    { start_s: 2 * day, down_bytes: 2e9, up_bytes: 5e8, covered_s: day / 2, elapsed_s: day },
    { start_s: 3 * day, down_bytes: 1e9, up_bytes: 1e8, covered_s: 3600, elapsed_s: 3600 },
  ];
  const b = weekBars(days);
  assert.equal(b[0].downPct, 100);
  assert.equal(b[0].noData, false);
  assert.equal(b[1].noData, true);
  assert.equal(b[1].note, 'No readings');
  assert.equal(b[1].downPct, 0);
  assert.equal(b[2].partial, true);
  assert.match(b[2].note, /half|12 h|part/i);
  assert.equal(b[3].partial, false, 'a day still going whose readings cover all that has passed is complete so far');
  assert.ok(b[2].downPct > 20 && b[2].downPct < 30);
  assert.equal(b[0].down, '7.45 GB');
});

test('week bars: one scale for download and upload, and nothing for nothing', () => {
  const day = 86400;
  const b = weekBars([
    { start_s: 0, down_bytes: 2e9, up_bytes: 8e9, covered_s: day, elapsed_s: day },
    { start_s: day, down_bytes: 1000, up_bytes: 0, covered_s: day, elapsed_s: day },
  ]);
  assert.deepEqual([b[0].downPct, b[0].upPct], [25, 100]);
  assert.deepEqual([b[1].downPct, b[1].upPct], [1, 0], 'a little still shows; none draws nothing');
});

test('an all-empty week has no scale and says so', () => {
  const b = weekBars([{ start_s: 0, down_bytes: 0, up_bytes: 0, covered_s: 0, elapsed_s: 86400 }]);
  assert.equal(b[0].noData, true);
  assert.equal(weekBars([]).length, 0);
});

test('the note at the foot speaks of the list and of the week, each truly', () => {
  assert.match(NOT_COVERED, /^The list of programs counts only/);
  assert.match(NOT_COVERED, /The week counts everything that goes through your network adapters\./);
});

test('the not-covered note names UDP and other users', () => {
  assert.match(NOT_COVERED, /UDP|games|video calls/);
  assert.match(NOT_COVERED, /other/i);
  assert.match(NO_SS_HELP, /ss/);
});
