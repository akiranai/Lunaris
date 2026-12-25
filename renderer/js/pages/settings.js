import { showFailed } from '../lib/readfail.js';
import { call } from '../api.js';
import { longDate } from '../lib/format.js';
import { keepRows } from '../lib/keeprows.js';
import { focusLost, keepSpot, nextAfter, toHeading } from '../lib/focus.js';
import { miniRuleCheck } from '../lib/minirule.js';
import { pageArg } from '../lib/pagearg.js';
import { confirm } from '../lib/dialog.js';
import { setSavedReduceMotion } from '../lib/motion.js';
import { askQuit } from '../lib/quit.js';
import { QUIT_SENTENCE, startNote, closeSwitch } from '../lib/quitmodel.js';
import { SETTINGS_SECTIONS } from '../lib/settings-sections.js';
import { SKY_STYLES, skyStyle } from '../lib/sky-model.js';
import { SETTINGS_ON, shortNames } from '../lib/askmodel.js';
import { backToAutomatic, chosen, heatRows, inUse, readHeat, WRONG_ORDER, typedPair } from '../lib/heatlevels.js';
import { QUIET_SENTENCE, quietNote, readTime } from '../lib/quietmodel.js';

// Every value from the backend (folder names, log text) is inserted with textContent only.

const ALERTS = [
  { key: 'disk', name: 'Drive space', unit: '% full', test: 'disk', tip: 'Warns when a drive is getting full.' },
  { key: 'memory', name: 'Memory', unit: '% used', test: 'memory', tip: 'Warns when the computer is running out of memory.' },
  { key: 'cpu_temp', name: 'Processor heat', unit: '°C', heat: true, test: 'heat', tip: 'Warns when the processor stays hot.' },
  { key: 'gpu_temp', name: 'Graphics card heat', unit: '°C', heat: true, tip: 'Warns when the graphics card stays hot.' },
  { key: 'drive_temp', name: 'Drive heat', unit: '°C', heat: true, tip: 'Warns when a drive stays hot.' },
];

let cfg = null;
let info = { builtin_protected: [], version: '' };
// Claude's remembered answers (version 7): how many are kept; the row shows only when some are.
let askKept = { remembered: 0, note: null };
// The computer runs on a battery of its own: only then is there a switch for its warning.
let laptop = false;
let tray = null; // false: this desktop certainly has no tray for the icon
let root = null;
let saveTimer = null;

function h(tag, cls, text) {
  const n = document.createElement(tag);
  if (cls) n.className = cls;
  if (text != null) n.textContent = text;
  return n;
}

function button(label, cls, onClick) {
  const b = h('button', cls, label);
  b.type = 'button';
  b.addEventListener('click', onClick);
  return b;
}

/** A switch (a checkbox styled as one) with a visible label. */
function toggle(label, checked, onChange) {
  const wrap = h('label', 'switch');
  const box = h('input');
  box.type = 'checkbox';
  box.checked = checked;
  box.addEventListener('change', () => onChange(box.checked));
  wrap.append(box, h('span', 'switch-track'), h('span', 'switch-label', label));
  return wrap;
}

function savedTick() {
  const t = root?.querySelector('#saved-tick');
  if (!t) return;
  t.classList.add('show');
  clearTimeout(saveTimer);
  saveTimer = setTimeout(() => t.classList.remove('show'), 1600);
}

// Levels typed in the wrong order: not saved, and kept in their fields until they are right.
const typedLevels = new Map();

let lastError = '';
function showError(msg) {
  lastError = msg ?? '';
  const e = root?.querySelector('#settings-error');
  if (e) { e.textContent = msg ?? ''; e.hidden = !msg; }
}

/** Sends the whole configuration; on a refusal shows the plain reason and goes back to what was saved. */
async function save(next, { rerender = false } = {}) {
  try {
    cfg = await call('set_config', { config: next });
    showError('');
    savedTick();
    if (rerender) render();
  } catch (err) {
    showError(String(err?.message ?? err));
    render();
  }
}

const edit = (fn, opts) => { const next = structuredClone(cfg); fn(next); return save(next, opts); };

/** The line under a heat level: where it comes from, and the way back from one's own. The returned function brings it up to date in place. */
function heatLine(a) {
  const line = h('p', 'muted set-note heat-line');
  return () => {
    const row = heatRows()?.[a.key];
    line.replaceChildren(h('span', null, row?.text ?? ''));
    if (row && !row.automatic) {
      const back = button('Back to automatic', 'btn set-small', async () => {
        typedLevels.delete(a.key);
        await edit((c) => { c.alerts[a.key] = backToAutomatic(c.alerts[a.key], row); });
        await readHeat(call);
        render();
      });
      back.setAttribute('aria-label', `${a.name}: back to automatic`);
      line.append(back);
    }
    line.title = row?.automatic ? 'Also tells you when it gets hot without more work to do. The same mild heat is told every four hours at most.' : '';
    line.hidden = !row?.text;
    return line;
  };
}

function alertsPanel() {
  const p = h('section', 'panel set-panel');
  p.dataset.section = 'alerts';
  p.append(h('h3', null, 'Alerts'), h('p', 'muted set-note', 'Lunaris tells you when something needs attention. "Worth a look" is a gentle heads-up; "Not good" is urgent.'));
  const grid = h('div', 'alert-grid');
  grid.append(h('span'), h('span'), h('span', 'muted set-head', 'Worth a look at'), h('span', 'muted set-head', 'Not good at'), h('span'));
  for (const a of ALERTS) {
    const t = cfg.alerts[a.key];
    // Heat: the levels in use, which follow the part unless the owner set their own.
    const row = heatRows()?.[a.key];
    const name = h('span', 'alert-name', a.name);
    name.title = a.tip;
    const on = toggle(`${a.name} alerts`, t.enabled, (v) => edit((c) => { c.alerts[a.key].enabled = v; }));
    on.classList.add('switch-bare');
    const field = (prop) => {
      const wrap = h('span', 'num-field');
      const i = h('input', 'log-input num');
      i.type = 'number';
      i.step = 'any';
      i.value = typedLevels.get(a.key)?.[prop] ?? (row ?? t)[prop];
      i.setAttribute('aria-label', `${a.name}: ${prop === 'notice' ? 'worth a look at' : 'not good at'}`);
      i.addEventListener('change', () => {
        const v = Number(i.value);
        if (i.value.trim() === '' || !Number.isFinite(v)) { showError('Please type a number.'); render(); return; }
        const { typed, wrong } = typedPair(inUse(cfg.alerts[a.key], heatRows()?.[a.key]), typedLevels.get(a.key), prop, v);
        order.hidden = !wrong;
        if (wrong) {
          typedLevels.set(a.key, typed);
          root.querySelector('#saved-tick')?.classList.remove('show');
          return;
        }
        typedLevels.delete(a.key);
        edit((c) => {
          for (const [p2, value] of Object.entries(typed)) {
            if (a.heat) c.alerts[a.key] = chosen(c.alerts[a.key], p2, value); else c.alerts[a.key][p2] = value;
          }
        }).then(() => a.heat && readHeat(call).then(() => say?.()));
      });
      wrap.append(i, h('span', 'muted unit', a.unit));
      return wrap;
    };
    const order = h('p', 'set-note order-line', WRONG_ORDER);
    order.setAttribute('role', 'alert');
    order.hidden = !typedLevels.has(a.key);
    const test = a.test ? button('Test', 'btn set-small', () => call('test_alert', { kind: a.test }).catch((e) => showError(String(e)))) : h('span');
    if (a.test) test.title = `Plays the ${a.name.toLowerCase()} alert sound and shows a sample message.`;
    const say = a.heat && row ? heatLine(a) : null;
    grid.append(name, on, field('notice'), field('alarm'), test, order);
    if (say) grid.append(say());
  }
  // The drive-health alert has no number to set: it speaks when a drive's verdict gets worse.
  const hn = h('span', 'alert-name', 'Drive health');
  hn.title = 'Tells you when a drive\u2019s health gets worse.';
  const hnote = h('span', 'muted set-note', 'Tells you when a drive gets worse.');
  hnote.style.gridColumn = '2 / 5';
  const htest = button('Test', 'btn set-small', () => call('test_alert', { kind: 'health' }).catch((e) => showError(String(e))));
  htest.title = 'Plays the drive health alert sound and shows a sample message.';
  grid.append(hn, hnote, htest);
  p.append(grid);
  p.append(toggle('Tell me when a program crashes', cfg.alerts.crash_enabled, (v) => edit((c) => { c.alerts.crash_enabled = v; })));
  if (laptop) {
    const line = h('div');
    line.append(toggle('Tell me when the laptop battery is low (at 15% and at 5%)', cfg.alerts.battery_enabled, (v) => edit((c) => { c.alerts.battery_enabled = v; })));
    p.append(line);
  }
  return p;
}

function soundPanel() {
  const p = h('section', 'panel set-panel');
  p.dataset.section = 'sounds';
  p.append(h('h3', null, 'Sounds'));
  p.append(toggle('Play a sound with alerts', cfg.sounds_enabled, (v) => edit((c) => { c.sounds_enabled = v; })));
  const row = h('div', 'vol-row');
  const lab = h('label', null, 'Volume');
  lab.htmlFor = 'vol';
  const r = h('input');
  r.type = 'range'; r.id = 'vol'; r.min = '0'; r.max = '100'; r.step = '5';
  r.value = Math.round(cfg.sound_volume * 100);
  const val = h('span', 'muted unit', `${r.value}%`);
  r.addEventListener('input', () => { val.textContent = `${r.value}%`; });
  r.addEventListener('change', () => edit((c) => { c.sound_volume = Number(r.value) / 100; }));
  row.append(lab, r, val);
  p.append(row);
  return p;
}

function quietPanel() {
  const p = h('section', 'panel set-panel');
  p.dataset.section = 'quiet';
  p.append(h('h3', null, 'Quiet hours'));
  const quiet = cfg.quiet ?? { enabled: false, from: '23:00', to: '08:00' };
  const note = h('p', 'set-note quiet-note');
  const tell = () => {
    const text = quietNote(cfg.quiet ?? quiet);
    note.textContent = text ?? '';
    note.hidden = !text;
  };
  p.append(toggle('Keep quiet between these times', quiet.enabled, (v) => edit((c) => { c.quiet = { ...quiet, ...c.quiet, enabled: v }; }).then(tell)));
  const row = h('div', 'quiet-times');
  for (const [key, label] of [['from', 'From'], ['to', 'To']]) {
    const wrap = h('label', 'quiet-time', label);
    const i = h('input', 'log-input num');
    i.type = 'text';
    i.inputMode = 'numeric';
    i.maxLength = 5;
    i.value = quiet[key];
    i.addEventListener('change', () => {
      const t = readTime(i.value);
      if (!t) { showError('Please type a time like 23:00.'); i.value = cfg.quiet?.[key] ?? quiet[key]; return; }
      i.value = t;
      edit((c) => { c.quiet = { ...quiet, ...c.quiet, [key]: t }; }).then(tell);
    });
    wrap.append(i);
    row.append(wrap);
  }
  tell();
  p.append(row, note, h('p', 'muted set-note', QUIET_SENTENCE));
  return p;
}

function motionPanel() {
  const p = h('section', 'panel set-panel');
  p.dataset.section = 'motion';
  p.append(h('h3', null, 'Look and motion'));
  const system = typeof matchMedia === 'function' && matchMedia('(prefers-reduced-motion: reduce)').matches;
  const on = cfg.reduce_motion ?? system;
  // Applied once saved; a refused save leaves the window as it was.
  p.append(toggle('Reduce motion', on, (v) => edit((c) => { c.reduce_motion = v; }).then(() => setSavedReduceMotion(cfg?.reduce_motion ?? null))));
  p.append(h('p', 'muted set-note', 'Stops the moving sky, the sweeping dials and the page animations. Until you choose, Lunaris follows your system\'s setting.'));
  p.append(skyChooser());
  return p;
}

export const BG_MOTION_LABEL = 'Keep the sky moving when Lunaris is in the background';
export const BG_MOTION_NOTE = 'When this is off, the sky holds still while you work in another window and carries on when you come back. That saves a little processor: a moving sky takes about 6% of one processor core on a large screen, a still one under 2%. When Lunaris is hidden or minimised the sky never moves.';

/** Tells the window's sky what was saved (it changes at once, no restart). */
const tellSky = () => document.dispatchEvent(new CustomEvent('lunaris-sky', { detail: { style: cfg?.sky_style, followTime: cfg?.sky_follows_time ?? true, backgroundMotion: cfg?.sky_background_motion ?? true } }));

/** Sky: four styles, each with a small still picture of it, "Follow the time of day" and "Keep the sky moving when Lunaris is in the background". */
function skyChooser() {
  const box = h('div', 'sky-choose');
  const title = h('h4', 'sky-choose-title', 'Sky');
  title.id = 'sky-choose-title';
  const row = h('div', 'sky-choices');
  row.setAttribute('role', 'radiogroup');
  row.setAttribute('aria-labelledby', 'sky-choose-title');
  const current = skyStyle(cfg.sky_style).id;
  const note = h('p', 'muted set-note sky-note', skyStyle(current).note);
  const buttons = SKY_STYLES.map((st) => {
    const b = h('button', 'sky-choice');
    b.type = 'button';
    b.setAttribute('role', 'radio');
    b.setAttribute('aria-checked', String(st.id === current));
    b.tabIndex = st.id === current ? 0 : -1;
    b.dataset.sky = st.id;
    const pic = h('span', `sky-swatch sky-swatch-${st.id}`);
    pic.setAttribute('aria-hidden', 'true');
    b.append(pic, h('span', 'sky-choice-label', st.label));
    b.addEventListener('click', () => pick(st.id));
    return b;
  });
  function mark(id) {
    for (const b of buttons) {
      const on = b.dataset.sky === id;
      b.setAttribute('aria-checked', String(on));
      b.tabIndex = on ? 0 : -1;
    }
    note.textContent = skyStyle(id).note;
  }
  function pick(id) {
    if (skyStyle(cfg.sky_style).id === id) return;
    mark(id);
    edit((c) => { c.sky_style = id; }).then(() => { mark(skyStyle(cfg?.sky_style).id); tellSky(); });
  }
  // Arrow keys move between the four, as in any group of radio buttons.
  row.addEventListener('keydown', (e) => {
    const i = buttons.indexOf(document.activeElement);
    if (i < 0 || !['ArrowRight', 'ArrowDown', 'ArrowLeft', 'ArrowUp'].includes(e.key)) return;
    e.preventDefault();
    const j = (i + (e.key === 'ArrowRight' || e.key === 'ArrowDown' ? 1 : -1) + buttons.length) % buttons.length;
    buttons[j].focus();
    pick(buttons[j].dataset.sky);
  });
  row.append(...buttons);
  const follow = toggle('Follow the time of day', cfg.sky_follows_time ?? true, (v) => edit((c) => { c.sky_follows_time = v; }).then(tellSky));
  const moving = toggle(BG_MOTION_LABEL, cfg.sky_background_motion ?? true, (v) => edit((c) => { c.sky_background_motion = v; }).then(tellSky));
  box.append(title, row, note, follow, h('p', 'muted set-note', 'A rose dawn, a lighter day, an amber dusk and deep night, by your own clock. A warning colour in the sky still wins.'),
    moving, h('p', 'muted set-note', BG_MOTION_NOTE));
  return box;
}

function startPanel() {
  const p = h('section', 'panel set-panel');
  p.dataset.section = 'start';
  p.append(h('h3', null, 'Start with the PC'));
  const holder = h('div');
  p.append(holder, h('p', 'muted set-note start-note', startNote(tray, cfg.close_keeps_running)));
  call('get_autostart').then((on) => {
    holder.append(toggle('Start Lunaris when I sign in', !!on, async (v) => {
      try { await call('set_autostart', { on: v }); showError(''); savedTick(); } catch (e) { showError(String(e)); }
    }));
  }).catch(() => holder.append(h('span', 'muted', 'Not available right now.')));
  p.append(startLineRow());
  return p;
}

const WHERE = { desktop: 'in your desktop\'s start-up lines', autostart: 'in an autostart folder', service: 'as a user service' };

/** One copy-only line with a Copy button. */
function lineRow(cap, line) {
  const wrap = h('div', 'adv-copy');
  wrap.append(h('div', 'muted ul-cap', cap));
  const row = h('div', 'ul-row');
  const code = h('div', 'ul-code', line);
  const copy = button('Copy', 'btn adv-copy-btn', async () => {
    try { await navigator.clipboard.writeText(line); copy.textContent = 'Copied'; } catch { copy.textContent = 'Select the line and press Ctrl+C'; }
  });
  row.append(code, copy);
  wrap.append(row);
  return wrap;
}

/** Whether this desktop has a start-up line for Lunaris, and the line to add when it has not. Read-only. */
function startLineRow() {
  const box = h('div', 'start-line');
  const status = h('p', 'set-note');
  const lines = h('div', 'mini-rule');
  const again = button('Check again', 'btn', () => look());
  box.append(status, lines, again);
  async function look() {
    again.disabled = true;
    try {
      const r = await call('start_line_check');
      if (r.found) {
        status.textContent = `A start-up line for Lunaris was found ${WHERE[r.kind] ?? 'on this PC'} (${r.place}).`;
        lines.replaceChildren();
      } else {
        status.textContent = 'No start-up line for Lunaris was found, so it will not start when the PC does. To change that, add this line to your desktop\'s config yourself. Lunaris only shows it and never edits that file.';
        const rows = r.format === 'lua' ? [['Lua config', r.lua]] : r.format === 'conf' ? [['Classic config', r.conf]] : [['Lua config', r.lua], ['Classic config', r.conf]];
        lines.replaceChildren(...rows.filter(([, l]) => l).map(([cap, l]) => lineRow(cap, l)));
        if (r.includes_unread) lines.append(h('p', 'muted set-note', 'Your config loads other files; Lunaris reads only the main one.'));
      }
    } catch { status.textContent = 'Lunaris could not check right now.'; lines.replaceChildren(); }
    again.disabled = false;
  }
  look();
  return box;
}

/** The window-rule line to copy: the format of the desktop's own config, or both when it was not found. */
function quitPanel() {
  const p = h('section', 'panel set-panel');
  p.dataset.section = 'quit';
  p.append(h('h3', null, 'Quit'));
  const s = closeSwitch(tray, cfg.close_keeps_running);
  if (s) {
    p.append(toggle(s.label, s.on, async (v) => {
      try { await call('set_close_keeps', { keep: v }); cfg.close_keeps_running = v; showError(''); savedTick(); root.querySelector('.start-note').textContent = startNote(tray, v); } catch (e) { showError(String(e)); }
    }), h('p', 'muted set-note', s.note));
  }
  p.append(h('p', 'muted set-note', QUIT_SENTENCE), button('Quit Lunaris…', 'btn', () => askQuit()));
  return p;
}

function miniPanel() {
  const p = h('section', 'panel set-panel');
  p.dataset.section = 'mini';
  p.append(h('h3', null, 'Mini mode'));
  p.append(h('p', 'muted set-note', `A small window with the four dials, or one moon (right-click it to choose). Open it from ${tray === false ? '' : 'the tray menu, '}the button on the Overview, or Ctrl+M. It never opens by itself.`));
  p.append(button('Open the small window', 'btn', () => call('toggle_mini').catch((e) => showError(String(e)))));
  // What the desktop's config already has, next to the button (filled in below).
  const check = h('p', 'set-note mini-rule-check');
  check.hidden = true;
  p.append(check);
  p.append(h('p', 'muted set-note', 'To keep it floating above other windows at its own size without taking the keyboard, add these two lines to your desktop\'s config yourself, one for each view. Lunaris only shows them and never edits that file.'));
  p.append(h('p', 'muted set-note', 'Without these lines your desktop decides the mini window\'s size, and it may open very large.'));
  const holder = h('div', 'mini-rule');
  p.append(holder);
  call('mini_rule').then((r) => {
    const rows = r.format === 'lua' ? [['Lua config', r.lua]] : r.format === 'conf' ? [['Classic config', r.conf]] : [['Lua config', r.lua], ['Classic config', r.conf]];
    holder.replaceChildren(...rows.map(([cap, line]) => lineRow(cap, line)));
    const text = miniRuleCheck(r.status);
    check.textContent = text ?? '';
    check.hidden = !text;
  }).catch(() => holder.append(h('span', 'muted', 'Not available right now.')));
  return p;
}

const HEADSETS_LABEL = 'Ask wireless headsets for their battery (with HeadsetControl)';

/** Only when the tool is there: without it the switch would do nothing. */
function headsetPanel() {
  const p = h('section', 'panel set-panel');
  p.dataset.section = 'headsets';
  p.append(h('h3', null, 'Wireless headsets'));
  p.append(toggle(HEADSETS_LABEL, cfg.ask_headsets ?? true, (v) => edit((c) => { c.ask_headsets = v; })));
  p.append(h('p', 'muted set-note', 'Every five minutes. Lunaris only asks how full the battery is; it changes nothing on the headset.'));
  return p;
}

async function pickFolder() {
  const dlg = window.__TAURI__?.dialog;
  if (dlg) {
    const r = await dlg.open({ directory: true, multiple: false, title: 'Choose a folder to protect' });
    return typeof r === 'string' ? r : null;
  }
  return call('mock_pick_folder');
}

function protectedPanel() {
  const p = h('section', 'panel set-panel');
  p.dataset.section = 'protected';
  p.append(h('h3', null, 'Protected folders'), h('p', 'muted set-note', 'Lunaris will never offer to remove anything inside these folders. AI model files of 100 MB or more (names ending in .safetensors, .gguf, .ggml, .ckpt, .pt, .pth or .onnx) are protected everywhere, whatever folder they are in.'));
  p.id = 'protected-panel';
  if (info.settings_trouble) {
    // Pressed only after looking at the list right below.
    p.append(button('Settings are fine', 'btn', async () => {
      try {
        await call('settings_are_fine');
        info.settings_trouble = null;
        render();
      } catch (e) { showError(String(e)); }
    }));
  }
  const list = h('ul', 'prot-list');
  for (const path of info.builtin_protected) {
    const li = h('li', 'prot-row');
    const lock = h('span', 'lock', '🔒');
    lock.setAttribute('aria-hidden', 'true');
    li.append(lock, h('span', 'prot-path', path), h('span', 'muted unit', 'built in'));
    li.title = 'Built-in folders (downloaded AI models) are always protected.';
    list.append(li);
  }
  for (const path of cfg.protected_paths) {
    const li = h('li', 'prot-row');
    li.append(h('span', 'lock'), h('span', 'prot-path', path), button('Remove', 'btn set-small', () => edit((c) => { c.protected_paths = c.protected_paths.filter((x) => x !== path); }, { rerender: true })));
    list.append(li);
  }
  p.append(list);
  p.append(button('Add a folder…', 'btn', async () => {
    try {
      const chosen = await pickFolder();
      if (!chosen || cfg.protected_paths.includes(chosen)) return;
      await edit((c) => { c.protected_paths.push(chosen); }, { rerender: true });
    } catch (e) { showError(String(e)); }
  }));
  return p;
}

const keyText = (k) => {
  const [source, ...rest] = String(k).split('\u001f');
  return rest.length ? `${source}: ${rest.join(' ')}` : String(k);
};

function ignoredPanel() {
  const p = h('section', 'panel set-panel');
  p.dataset.section = 'ignored';
  p.append(h('h3', null, 'Ignored log messages'));
  if (!cfg.ignored_log_keys.length) {
    p.append(h('p', 'muted set-note', 'Nothing is ignored. Messages you choose to ignore on the Problems page appear here.'));
    p.append(...rememberedRows());
    return p;
  }
  const list = h('ul', 'prot-list');
  for (const key of cfg.ignored_log_keys) {
    const li = h('li', 'prot-row');
    li.append(h('span', 'prot-path ign', keyText(key)), button('Stop ignoring', 'btn set-small', async () => {
      try {
        await call('logs_unignore', { key });
        cfg = await call('get_config');
        savedTick();
        render();
      } catch (e) { showError(String(e)); }
    }));
    list.append(li);
  }
  p.append(list);
  p.append(...rememberedRows());
  return p;
}

/** Claude's remembered answers: how many, and "Forget all of Claude's answers…" (no button when none). */
function rememberedRows() {
  const rows = [];
  // While Ask Claude is on, one quiet line says what it does; while it is off, why (there is no button for it anywhere).
  if (askKept.available === true) rows.push(h('p', 'muted set-note', SETTINGS_ON));
  else if (askKept.available === false && askKept.reason) rows.push(h('p', 'muted set-note', askKept.reason));
  if (askKept.note) rows.push(h('p', 'muted set-note', askKept.note));
  rows.push(...allowedRows());
  const n = askKept.remembered;
  if (!n) return rows;
  rows.push(h('p', 'muted set-note', `Lunaris remembers ${n} of Claude's ${n === 1 ? 'answer' : 'answers'}.`));
  rows.push(button("Forget all of Claude's answers…", 'btn set-small', async () => {
    const yes = await confirm({
      title: "Forget all of Claude's answers?",
      bodyHtml: `Lunaris will delete the ${n} ${n === 1 ? 'answer' : 'answers'} it remembers from Claude. Messages stay as they are; only Claude's opinions about them go. You can ask Claude again later.`,
      actionLabel: 'Forget all',
      danger: true,
    });
    if (!yes) return;
    try {
      await call('ask_forget_all');
      askKept = await call('ask_status');
      savedTick();
      render();
    } catch (e) { showError(String(e)); }
  }));
  return rows;
}

/** The add-ons of Claude Code's own the owner allowed beside a question, each with a way to take it back. */
function allowedRows() {
  const names = askKept.allowed?.addons ?? [];
  if (!names.length) return [];
  const list = h('ul', 'prot-list');
  shortNames(names).forEach((short, i) => {
    const li = h('li', 'prot-row');
    li.append(h('span', 'prot-path', short), button('Stop allowing', 'btn set-small', async () => {
      let trouble = '';
      try { await call('ask_stop_allowing', { name: names[i] }); } catch (e) { trouble = String(e); }
      try { askKept = await call('ask_status'); } catch { /* the list stays as it was */ }
      if (!trouble) savedTick();
      render();
      if (trouble) showError(trouble);
    }));
    list.append(li);
  });
  return [h('p', 'muted set-note', 'You allowed these add-ons of Claude Code. Lunaris cannot see what they do.'), list];
}

/** Advice the owner hid, each with a way to bring it back. */
function hiddenPanel() {
  const p = h('section', 'panel set-panel');
  p.dataset.section = 'hidden';
  p.id = 'hidden-advice-panel';
  p.append(h('h3', null, 'Hidden suggestions'));
  const holder = h('div');
  p.append(holder);
  const ul = h('ul', 'hid-list');
  async function draw() {
    let rows;
    try { rows = await call('advice_hidden'); } catch { showFailed(holder, draw); return; }
    if (!Array.isArray(rows) || rows.length === 0) {
      holder.replaceChildren(h('p', 'muted set-note', 'Nothing is hidden.'));
      return;
    }
    const row = (r) => {
      const li = h('li', 'hid-row');
      const until = r.until > 1e15 ? 'hidden for good' : `hidden until ${longDate(r.until)}`;
      li.append(h('span', 'hid-name', r.label), h('span', 'muted unit', until));
      li.append(button('Show again', 'btn set-small', async () => {
        const at = [...ul.children].indexOf(li);
        try { await call('advice_show_again', { kind: r.kind }); showError(''); } catch (e) { showError(String(e)); }
        await draw();
        if (!li.isConnected) nextAfter(ul, at, p.querySelector('h3'));
      }));
      return li;
    };
    keepRows(ul, rows.map((r) => [r.kind, () => row(r)]));
    if (ul.parentElement !== holder) holder.replaceChildren(ul);
  }
  draw();
  return p;
}

function aboutPanel() {
  const p = h('section', 'panel set-panel');
  p.dataset.section = 'log';
  const log = h('p', 'muted set-note');
  p.append(h('h3', null, 'Action log'), log);
  const msg = h('span', 'muted set-note');
  p.append(button('Open the action log', 'btn', async () => {
    try {
      const opened = await call('open_action_log');
      msg.textContent = opened ? '' : 'Nothing has been removed yet.';
    } catch (e) { msg.textContent = String(e); }
  }), msg);
  log.textContent = 'Everything Lunaris removes is written down here, so you can always see what happened.';
  const about = h('div', 'about');
  about.append(h('h3', null, 'About'), h('p', null, `Lunaris ${info.version}`), h('p', 'muted set-note', 'A calm look at how your PC is doing, with safe ways to tidy it.'));
  p.append(about);
  return p;
}

function render() {
  if (!root || !cfg) return;
  const wrap = h('div', 'settings');
  const head = h('div', 'set-head-row');
  const tick = h('span', 'saved-tick', '✓ Saved');
  tick.id = 'saved-tick';
  head.append(h('h1', null, 'Settings'), tick);
  const err = h('p', 'set-error');
  err.id = 'settings-error';
  err.textContent = lastError;
  err.hidden = !lastError;
  err.setAttribute('role', 'alert');
  wrap.append(head);
  if (info.settings_trouble) {
    // The protected list is on this page, below: the owner checks it, then says it is right.
    const box = h('div', 'banner warn');
    box.setAttribute('role', 'alert');
    box.append(h('span', 'banner-text', info.settings_trouble));
    box.append(button('Show the list', 'btn', () => root?.querySelector('#protected-panel')?.scrollIntoView({ block: 'center' })));
    wrap.append(box);
  }
  const cols = h('div', 'set-cols');
  cols.append(alertsPanel(), soundPanel(), quietPanel(), motionPanel(), startPanel(), quitPanel(), miniPanel(), ...(info.headset_tool ? [headsetPanel()] : []), protectedPanel(), ignoredPanel(), hiddenPanel(), aboutPanel());
  wrap.append(err, cols);
  // The whole page is built anew: the keyboard goes back to the same control. Where a removed row had the last
  // button of its kind, it goes to the heading of that list.
  const section = document.activeElement?.closest?.('[data-section]')?.dataset.section;
  const back = keepSpot(root);
  root.replaceChildren(wrap);
  back();
  if (section && focusLost()) toHeading(root.querySelector(`[data-section="${section}"] h3`));
}

export async function mount(el) {
  root = el;
  let now;
  [cfg, info, askKept, now, tray] = await Promise.all([call('get_config'), call('get_settings_info'), call('ask_status').catch(() => ({ remembered: 0, note: null })), call('get_latest').catch(() => null), call('tray_there').catch(() => null), readHeat(call)]);
  laptop = !!now?.batteries?.some((b) => b.own);
  render();
  // The search (Ctrl+K) opens a section: scroll to it and let its edge light up for a moment.
  const at = pageArg().get('at');
  const section = SETTINGS_SECTIONS.some((x) => x.id === at) ? root.querySelector(`[data-section="${at}"]`) : null;
  if (section) {
    section.scrollIntoView({ block: 'start' });
    section.classList.add('set-found');
    section.addEventListener('animationend', () => section.classList.remove('set-found'), { once: true });
  }
}

export function unmount() {
  typedLevels.clear();
  clearTimeout(saveTimer);
  root = null;
  cfg = null;
  lastError = '';
}
