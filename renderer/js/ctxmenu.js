// The app's own right-click menu: the browser's default menu (Back, Reload, Inspect…) never shows.
// It offers only what makes sense where it was opened (see lib/ctxmenu.js) and nothing that removes
// or changes data. Opened with the right button, Shift+F10 or the Menu key; Esc, a click elsewhere,
// scrolling or leaving the page closes it.
import { menuItems, moveFocus, placeMenu, isMenuKey } from './lib/ctxmenu.js';

// Elements whose text is a value worth copying: readings, code, paths and commands.
const VALUE = [
  'code', 'pre', 'kbd', 'samp', '.num', '[data-copy]',
  '.ov-stat-value', '.ov-big', '.ov-small', '.ov-hstat-value', '.ov-leg-now', '.ov-fan-rpm', '.ov-tval',
  '.ov-volt-v', '.ov-model', '.dial-num', '.dr-value', '.prot-path', '.log-cmd', '.ul-code', '.side-uptime-val',
].join(', ');
const TEXT_INPUT = /^(text|search|url|email|number|password|tel)$/;

let menu = null; // { el, items, buttons, back, host, dialog }
let keyOpenedAt = 0;

function textField(t) {
  if (t instanceof HTMLTextAreaElement) return t;
  if (t instanceof HTMLInputElement && TEXT_INPUT.test(t.type || 'text')) return t;
  return null;
}

function selectedText(target) {
  const field = textField(target);
  if (field && field.type !== 'password' && field.selectionStart != null && field.selectionEnd > field.selectionStart) {
    return field.value.slice(field.selectionStart, field.selectionEnd);
  }
  const sel = window.getSelection();
  const text = sel ? sel.toString() : '';
  return text.trim() ? text : '';
}

// What is under the pointer, in the terms menuItems() understands, plus how to act on it.
function describe(target) {
  const el = target instanceof Element ? target : target?.parentElement;
  if (!el) return { d: {}, act: {} };
  const d = {};
  const act = {};
  const field = textField(el) || (el.isContentEditable ? el : null);
  const sel = selectedText(el);
  if (sel) d.copyText = sel;
  else if (!field) {
    const v = el.closest(VALUE);
    if (v) d.copyText = v.textContent.replace(/\s+/g, ' ').trim();
  }
  if (field) {
    d.editable = true;
    d.readOnly = !!(field.readOnly || field.disabled);
    act.field = field;
  }
  // A folder card that already has its own "Open in file manager" button.
  const card = el.closest('.st-card');
  const openBtn = card && [...card.querySelectorAll('button')].find((b) => b.textContent.trim() === 'Open in file manager' && !b.disabled);
  if (openBtn) { d.folder = true; act.folderBtn = openBtn; }
  const link = el.closest('.sidebar a[data-page]');
  if (link) {
    d.page = link.dataset.page;
    d.pageTitle = link.querySelector('.nav-text')?.textContent.trim() || '';
    d.activePage = document.querySelector('.sidebar a.active')?.dataset.page || '';
  }
  const ov = document.querySelector('#page > .ov');
  if (ov && ov.contains(el) && !el.closest('dialog')) { d.overview = true; act.ov = ov; }
  // The mini window: its two views.
  if (document.body.classList.contains('mini')) d.miniView = document.getElementById('mini')?.dataset.view || 'dials';
  return { d, act };
}

async function copy(text) {
  try { await navigator.clipboard.writeText(text); return; } catch { /* fall back below */ }
  const ta = document.createElement('textarea');
  ta.value = text;
  ta.setAttribute('readonly', '');
  ta.className = 'sr-only';
  (document.querySelector('dialog[open]') || document.body).append(ta);
  ta.select();
  try { document.execCommand('copy'); } catch { /* nothing more to try */ }
  ta.remove();
}

async function paste(field) {
  field.focus();
  let text = null;
  try { text = await navigator.clipboard.readText(); } catch { /* not allowed here */ }
  if (text == null) { try { document.execCommand('paste'); } catch { /* nothing more to try */ } return; }
  if (field.isContentEditable) { document.execCommand('insertText', false, text); return; }
  const a = field.selectionStart ?? field.value.length;
  const b = field.selectionEnd ?? a;
  field.setRangeText(text, a, b, 'end');
  field.dispatchEvent(new Event('input', { bubbles: true }));
}

function run(id, d, act) {
  if (id === 'copy') copy(d.copyText);
  else if (id === 'paste') paste(act.field);
  else if (id === 'folder') act.folderBtn.click();
  else if (id === 'page') { if (location.hash !== `#${d.page}`) location.hash = `#${d.page}`; }
  else if (id === 'reload') act.ov.dispatchEvent(new Event('lunaris-reload'));
  else if (id === 'mini-moon' || id === 'mini-dials') document.dispatchEvent(new CustomEvent('lunaris-mini-view', { detail: id.slice(5) }));
}

export function closeMenu(restore = true) {
  if (!menu) return;
  const { el, back, dialog, onDialogClose } = menu;
  menu = null;
  dialog?.removeEventListener('close', onDialogClose);
  if (el.matches?.(':popover-open')) el.hidePopover();
  el.remove();
  if (restore && back && back.isConnected) back.focus({ preventScroll: true });
}

function openMenu(target, x, y, fromKey) {
  closeMenu(false);
  const { d, act } = describe(target);
  const items = menuItems(d);
  if (!items.length) return false;

  const el = document.createElement('div');
  el.className = 'ctx-menu';
  el.setAttribute('role', 'menu');
  el.setAttribute('aria-label', 'Actions');
  el.tabIndex = -1;
  const buttons = items.map((it) => {
    const b = document.createElement('button');
    b.type = 'button';
    b.className = 'ctx-item';
    b.setAttribute('role', it.checked == null ? 'menuitem' : 'menuitemradio');
    if (it.checked != null) b.setAttribute('aria-checked', String(it.checked));
    b.tabIndex = -1;
    b.textContent = it.label;
    b.addEventListener('click', () => { closeMenu(); run(it.id, d, act); });
    b.addEventListener('pointermove', () => { if (document.activeElement !== b) b.focus({ preventScroll: true }); });
    el.append(b);
    return b;
  });

  // Inside an open window the menu belongs to that window, so it is above it and still usable
  // (everything outside a modal window is inert). It closes with the window.
  const dialog = (target instanceof Element ? target : target?.parentElement)?.closest('dialog[open]') || null;
  const host = dialog || document.body;
  host.append(el);
  const popover = typeof el.showPopover === 'function';
  if (popover) { el.popover = 'manual'; el.showPopover(); }

  const r = el.getBoundingClientRect();
  const p = placeMenu(x, y, r.width, r.height, innerWidth, innerHeight);
  // Without the top layer a transformed window would be the menu's frame; correct for it.
  let ox = 0; let oy = 0;
  if (!popover && dialog) { const dr = dialog.getBoundingClientRect(); ox = dr.left; oy = dr.top; }
  el.style.left = `${Math.round(p.left - ox)}px`;
  el.style.top = `${Math.round(p.top - oy)}px`;

  const back = document.activeElement instanceof HTMLElement ? document.activeElement : null;
  const onDialogClose = () => closeMenu(false);
  dialog?.addEventListener('close', onDialogClose);
  menu = { el, items, buttons, back, dialog, onDialogClose };

  el.addEventListener('keydown', (e) => {
    if (e.key === 'Escape' || e.key === 'Tab') {
      // Esc closes only the menu, never the window under it.
      e.preventDefault();
      e.stopPropagation();
      closeMenu();
      return;
    }
    if (e.key === 'Enter' || e.key === ' ') {
      const b = buttons.indexOf(document.activeElement);
      if (b >= 0) { e.preventDefault(); e.stopPropagation(); buttons[b].click(); }
      return;
    }
    const i = buttons.indexOf(document.activeElement);
    const j = moveFocus(i, buttons.length, e.key);
    if (j !== i || ['ArrowDown', 'ArrowUp', 'Home', 'End'].includes(e.key)) {
      e.preventDefault();
      e.stopPropagation();
      if (j >= 0) buttons[j].focus({ preventScroll: true });
    }
  });
  (fromKey ? buttons[0] : el).focus({ preventScroll: true });
  return true;
}

// The keyboard opens the menu for the focused element, below its top-left corner.
function keyPoint(target) {
  const r = target instanceof Element && target !== document.body ? target.getBoundingClientRect() : null;
  return r ? { x: r.left + Math.min(16, r.width / 2), y: r.top + Math.min(r.height, 28) } : { x: innerWidth / 2, y: innerHeight / 3 };
}

export function startContextMenu() {
  document.addEventListener('contextmenu', (e) => {
    e.preventDefault();
    if (menu && menu.el.contains(e.target)) return;
    // Shift+F10 / the Menu key: opened by the keydown below already.
    if (e.button !== 2 && Date.now() - keyOpenedAt < 400) return;
    const fromKey = e.button !== 2 && e.clientX === 0 && e.clientY === 0;
    const pt = fromKey ? keyPoint(document.activeElement) : { x: e.clientX, y: e.clientY };
    openMenu(fromKey ? document.activeElement : e.target, pt.x, pt.y, fromKey);
  });
  document.addEventListener('keydown', (e) => {
    if (!isMenuKey({ key: e.key, shift: e.shiftKey, ctrl: e.ctrlKey, alt: e.altKey, meta: e.metaKey })) return;
    if (menu && menu.el.contains(e.target)) { e.preventDefault(); return; }
    e.preventDefault();
    keyOpenedAt = Date.now();
    const t = document.activeElement;
    const pt = keyPoint(t);
    openMenu(t, pt.x, pt.y, true);
  }, true);
  // Anything else closes it.
  document.addEventListener('pointerdown', (e) => { if (menu && !menu.el.contains(e.target)) closeMenu(false); }, true);
  window.addEventListener('blur', () => closeMenu(false));
  window.addEventListener('resize', () => closeMenu(false));
  window.addEventListener('hashchange', () => closeMenu(false));
  document.addEventListener('scroll', () => { if (menu) closeMenu(false); }, { passive: true, capture: true });
  document.addEventListener('focusin', (e) => { if (menu && !menu.el.contains(e.target)) closeMenu(false); });
}
