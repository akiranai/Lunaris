import { test } from 'node:test';
import assert from 'node:assert/strict';
import { READ_FAILED, TRY_AGAIN, showFailed } from '../js/lib/readfail.js';

// Just enough of a page: elements with children, a keyboard, and the two lookups the helper uses.
const doc = { body: null, activeElement: null };
class El {
  constructor(tag) { this.tagName = tag.toUpperCase(); this.children = []; this.parentElement = null; this.attrs = {}; this.dataset = {}; this.className = ''; this.textContent = ''; }
  get isConnected() { let n = this; while (n.parentElement) n = n.parentElement; return n === doc.body; }
  setAttribute(k, v) { this.attrs[k] = v; }
  getAttribute(k) { return this.attrs[k] ?? null; }
  removeAttribute(k) { delete this.attrs[k]; }
  append(...els) { for (const e of els) { e.parentElement = this; this.children.push(e); } }
  replaceChildren(...els) { for (const c of this.children) c.parentElement = null; if (!this.isConnected || !this.children.some((c) => c.holds(doc.activeElement))) { /* the keyboard is elsewhere */ } else doc.activeElement = doc.body; this.children = []; this.append(...els); }
  holds(x) { return this === x || this.children.some((c) => c.holds(x)); }
  all() { return [this, ...this.children.flatMap((c) => c.all())]; }
  querySelector(sel) { return this.all().slice(1).find((n) => (sel.includes('read-failed') ? n.className === 'read-failed' : n.tagName === 'BUTTON')) ?? null; }
  matches() { return this.tagName === 'BUTTON'; }
  focus() { doc.activeElement = this; }
}
doc.body = new El('body');
doc.createElement = (tag) => new El(tag);
globalThis.document = doc;

test('a failed read says so, never "nothing here", and offers to try again', async () => {
  const box = new El('div');
  doc.body.append(box);
  let tries = 0;
  showFailed(box, async () => { tries += 1; showFailed(box, async () => {}); });
  const [words, again] = box.children[0].children;
  assert.equal(words.textContent, READ_FAILED);
  assert.equal(again.textContent, TRY_AGAIN);
  assert.equal(READ_FAILED, 'Could not read this just now.');
  // Trying again and failing again leaves the same button, and the keyboard on it.
  again.focus();
  await again.onclick();
  assert.equal(tries, 1);
  assert.equal(box.children[0].children[1], again);
  assert.equal(doc.activeElement, again);
  assert.equal(again.getAttribute('aria-disabled'), null);
});

test('after a try that works the keyboard goes to what was read', async () => {
  const box = new El('div');
  doc.body.append(box);
  const row = new El('button');
  showFailed(box, async () => box.replaceChildren(row));
  const again = box.children[0].children[1];
  again.focus();
  await again.onclick();
  assert.equal(doc.activeElement, row);
});
