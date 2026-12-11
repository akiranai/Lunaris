import { test } from 'node:test';
import assert from 'node:assert/strict';
import { menuItems, moveFocus, placeMenu, isMenuKey } from '../js/lib/ctxmenu.js';

const ids = (d) => menuItems(d).map((i) => i.id);

test('nothing applies: no menu at all', () => {
  assert.deepEqual(menuItems({}), []);
  assert.deepEqual(menuItems({ copyText: '   ' }), []);
});

test('selected text or a value can be copied', () => {
  assert.deepEqual(menuItems({ copyText: '54 °C' }), [{ id: 'copy', label: 'Copy' }]);
  assert.deepEqual(ids({ copyText: 'x', editable: true }), ['copy', 'paste']);
});

test('text fields offer paste; read-only ones do not', () => {
  assert.deepEqual(ids({ editable: true }), ['paste']);
  assert.deepEqual(ids({ editable: true, readOnly: true }), []);
});

test('a folder the page knows can be opened in the file manager', () => {
  assert.deepEqual(menuItems({ folder: true }), [{ id: 'folder', label: 'Open in file manager' }]);
});

test('a sidebar entry opens its page, unless it is already open', () => {
  assert.deepEqual(menuItems({ page: 'drives', pageTitle: 'Drives', activePage: 'overview' }), [{ id: 'page', label: 'Open Drives' }]);
  assert.deepEqual(ids({ page: 'drives', pageTitle: 'Drives', activePage: 'drives' }), []);
});

test('the Overview can reload its readings; items keep a fixed order', () => {
  assert.deepEqual(ids({ overview: true }), ['reload']);
  assert.deepEqual(ids({ overview: true, copyText: '22%', folder: true }), ['copy', 'folder', 'reload']);
  assert.equal(menuItems({ overview: true })[0].label, 'Reload readings');
});

test('arrow keys wrap, Home and End jump', () => {
  assert.equal(moveFocus(0, 3, 'ArrowDown'), 1);
  assert.equal(moveFocus(2, 3, 'ArrowDown'), 0);
  assert.equal(moveFocus(0, 3, 'ArrowUp'), 2);
  assert.equal(moveFocus(-1, 3, 'ArrowDown'), 0);
  assert.equal(moveFocus(1, 3, 'Home'), 0);
  assert.equal(moveFocus(1, 3, 'End'), 2);
  assert.equal(moveFocus(1, 3, 'x'), 1);
  assert.equal(moveFocus(0, 0, 'ArrowDown'), -1);
});

test('the menu stays inside the window', () => {
  assert.deepEqual(placeMenu(100, 100, 200, 120, 1000, 800), { left: 100, top: 100 });
  assert.deepEqual(placeMenu(950, 750, 200, 120, 1000, 800), { left: 750, top: 630 });
  assert.deepEqual(placeMenu(-20, -5, 200, 120, 1000, 800), { left: 8, top: 8 });
});

test('Shift+F10 and the Menu key open the menu', () => {
  assert.ok(isMenuKey({ key: 'F10', shift: true }));
  assert.ok(isMenuKey({ key: 'ContextMenu' }));
  assert.ok(!isMenuKey({ key: 'F10' }));
  assert.ok(!isMenuKey({ key: 'ContextMenu', ctrl: true }));
});
