import test from 'node:test';
import assert from 'node:assert/strict';
import { patch } from '../js/lib/patch.js';

// Just enough of a page: elements with attributes and children, and text.
class N {
  constructor(name, attrs = {}, kids = []) {
    this.nodeType = name === '#text' ? 3 : 1;
    this.nodeName = name;
    this.attrs = { ...attrs };
    this.childNodes = [];
    this.parentNode = null;
    this.onclick = null;
    this.writes = 0;
    kids.forEach((k) => this.appendChild(typeof k === 'string' ? text(k) : k));
  }
  get nodeValue() { return this.data; }
  set nodeValue(v) { this.data = v; this.writes++; }
  getAttributeNames() { return Object.keys(this.attrs); }
  getAttribute(k) { return this.attrs[k] ?? null; }
  setAttribute(k, v) { this.attrs[k] = String(v); this.writes++; }
  removeAttribute(k) { delete this.attrs[k]; this.writes++; }
  drop(k) { const i = this.childNodes.indexOf(k); if (i >= 0) this.childNodes.splice(i, 1); k.parentNode = null; }
  appendChild(k) { return this.insertBefore(k, null); }
  insertBefore(k, at) {
    k.parentNode?.drop(k);
    const i = at ? this.childNodes.indexOf(at) : this.childNodes.length;
    this.childNodes.splice(i, 0, k);
    k.parentNode = this;
    this.writes++;
    return k;
  }
  removeChild(k) { this.drop(k); this.writes++; return k; }
  get text() { return this.nodeType === 3 ? this.data : this.childNodes.map((k) => k.text).join(''); }
  get total() { return this.writes + this.childNodes.reduce((n, k) => n + k.total, 0); }
}
const text = (s) => { const n = new N('#text'); n.data = s; return n; };
const el = (name, attrs, ...kids) => new N(name, attrs, kids);
const box = (...kids) => el('DIV', {}, ...kids);

test('patch: nothing is touched when nothing differs', () => {
  const page = () => [el('SECTION', { 'data-key': 'a', class: 'x' }, el('P', {}, 'One'), el('BUTTON', {}, 'Go'))];
  const root = box(...page());
  const before = root.total;
  patch(root, page());
  assert.equal(root.total, before);
});

test('patch: what stays keeps its element, what differs is changed in it, and a click does the new thing', () => {
  const root = box(el('P', {}, 'Checking since 14:21.'), el('BUTTON', { disabled: '' }, 'Stop'));
  const [p, b] = root.childNodes;
  const words = p.childNodes[0];
  const next = [el('P', { class: 'bad' }, 'Done.'), el('BUTTON', {}, 'Stop')];
  const click = () => {};
  next[1].onclick = click;
  patch(root, next);
  assert.ok(root.childNodes[0] === p && root.childNodes[1] === b && p.childNodes[0] === words);
  assert.deepEqual([p.text, p.attrs, b.attrs, b.onclick], ['Done.', { class: 'bad' }, {}, click]);
});

test('patch: a keyed part is found again wherever it moved, and never becomes another one', () => {
  const root = box(el('SECTION', { 'data-key': 'a' }, 'A'), el('SECTION', { 'data-key': 'b' }, 'B'));
  const [a, b] = root.childNodes;
  patch(root, [el('SECTION', { 'data-key': 'c' }, 'C'), el('SECTION', { 'data-key': 'b' }, 'B'), el('SECTION', { 'data-key': 'a' }, 'A2')]);
  assert.deepEqual(root.childNodes.map((k) => k.text), ['C', 'B', 'A2']);
  assert.ok(root.childNodes[1] === b && root.childNodes[2] === a && root.childNodes[0] !== a);
});

test('patch: a new line in between leaves the parts around it, and what is gone goes', () => {
  const root = box(el('H4', {}, 'Title'), el('P', { 'data-key': 'note' }, 'Note'), el('DETAILS', { 'data-key': 'd', open: '' }, 'Files'));
  const details = root.childNodes[2];
  patch(root, [el('H4', {}, 'Title'), el('P', { 'data-key': 'new' }, 'New'), el('P', { 'data-key': 'note' }, 'Note'), el('DETAILS', { 'data-key': 'd' }, 'Files')]);
  assert.deepEqual(root.childNodes.map((k) => k.text), ['Title', 'New', 'Note', 'Files']);
  assert.ok(root.childNodes[3] === details && details.getAttribute('open') === '', 'an open part stays open');
  patch(root, [el('H4', {}, 'Title')]);
  assert.equal(root.childNodes.length, 1);
});

test('patch: a part that looks after itself is left alone', () => {
  const root = box(el('CANVAS', { 'data-keep': '', 'data-key': 'g', width: '300' }), el('DIV', { 'data-keep': '', 'data-key': 'copy me' }, 'copy me', 'Copied'));
  const before = root.total;
  patch(root, [el('CANVAS', { 'data-keep': '', 'data-key': 'g' }), el('DIV', { 'data-keep': '', 'data-key': 'copy me' }, 'copy me')]);
  assert.equal(root.total, before);
  patch(root, [el('DIV', { 'data-keep': '', 'data-key': 'another line' }, 'another line')]);
  assert.equal(root.text, 'another line');
});
