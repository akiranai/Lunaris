import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';

const css = readFileSync(new URL('../css/observatory.css', import.meta.url), 'utf8');

// ---- a small cascade over the real stylesheet ----
// Rules at the top level and inside @media and @supports blocks (each @media block is one possible
// window); other at-rules are left out. Selectors of tags, ids, classes and the descendant and
// child combinators; a selector with a pseudo-class, a pseudo-element, an attribute or a sibling
// combinator is state- or part-dependent and is left out (none of them positions the elements
// checked here).

function parseRules(text) {
  const src = text.replace(/\/\*[\s\S]*?\*\//g, '');
  const rules = [];
  let order = 0;
  const block = (from, media) => {
    let j = from;
    while (j < src.length) {
      const open = src.indexOf('{', j), close = src.indexOf('}', j);
      if (close !== -1 && (open === -1 || close < open)) return close + 1;
      if (open === -1) return src.length;
      const head = src.slice(j, open).trim();
      if (head.startsWith('@')) {
        if (head.startsWith('@media')) j = block(open + 1, head);
        else if (head.startsWith('@supports')) j = block(open + 1, media);
        else {
          // A whole @keyframes / @font-face block is skipped.
          let depth = 1, k = open + 1;
          while (depth && k < src.length) { if (src[k] === '{') depth++; else if (src[k] === '}') depth--; k++; }
          j = k;
        }
        continue;
      }
      const end = src.indexOf('}', open);
      const decls = {};
      for (const d of src.slice(open + 1, end).split(';')) {
        const c = d.indexOf(':');
        if (c > 0) decls[d.slice(0, c).trim()] = d.slice(c + 1).replace('!important', '').trim();
      }
      for (const sel of head.split(',')) rules.push({ sel: sel.trim(), decls, media, order: order++ });
      j = end + 1;
    }
    return j;
  };
  block(0, null);
  return rules;
}

/** `sel` as compounds, left to right, each with the combinator before it; null when unsupported. */
function parseSelector(sel) {
  if (/[:[\]*~+]/.test(sel)) return null;
  const parts = sel.replace(/\s*>\s*/g, ' > ').split(/\s+/).filter(Boolean);
  const out = [];
  let comb = ' ';
  for (const p of parts) {
    if (p === '>') { comb = '>'; continue; }
    const m = p.match(/^([a-z][a-z0-9]*)?((?:[#.][\w-]+)*)$/i);
    if (!m) return null;
    out.push({ tag: m[1]?.toLowerCase() ?? null, ids: [...m[2].matchAll(/#([\w-]+)/g)].map((x) => x[1]), cls: [...m[2].matchAll(/\.([\w-]+)/g)].map((x) => x[1]), comb });
    comb = ' ';
  }
  return out;
}

const fits = (c, el) => (!c.tag || c.tag === el.tag) && c.ids.every((x) => x === el.id) && c.cls.every((x) => el.cls.includes(x));

/** Whether `chain[i]` (chain: the root first) matches the parsed selector. */
function matches(parsed, chain, i) {
  const go = (k, at) => {
    if (!fits(parsed[k], chain[at])) return false;
    if (k === 0) return true;
    if (parsed[k].comb === '>') return at > 0 && go(k - 1, at - 1);
    for (let up = at - 1; up >= 0; up--) if (go(k - 1, up)) return true;
    return false;
  };
  return go(parsed.length - 1, i);
}

const specificity = (p) => p.reduce((s, c) => s + c.ids.length * 10000 + c.cls.length * 100 + (c.tag ? 1 : 0), 0);
const RULES = parseRules(css).map((r) => ({ ...r, parsed: parseSelector(r.sel) })).filter((r) => r.parsed);
const MEDIA = [null, ...new Set(RULES.map((r) => r.media).filter(Boolean))];

/** The cascaded value of `prop` for `chain[i]`, with the top-level rules and those of `media`. */
function computed(chain, i, prop, media) {
  let best = null;
  for (const r of RULES) {
    if (r.media && r.media !== media) continue;
    if (!(prop in r.decls) || !matches(r.parsed, chain, i)) continue;
    const s = specificity(r.parsed);
    if (!best || s > best.s || (s === best.s && r.order > best.order)) best = { s, order: r.order, v: r.decls[prop] };
  }
  return best?.v ?? null;
}

const el = (tag, cls = [], id = null) => ({ tag, cls, id });
const SHELL = [el('html'), el('body'), el('div', ['shell']), el('main', [], 'page')];

/** The index of the containing block of an absolutely placed chain's last element (its nearest positioned ancestor); -1: the window. */
function containingBlock(chain, media) {
  for (let i = chain.length - 2; i >= 0; i--) if ((computed(chain, i, 'position', media) ?? 'static') !== 'static') return i;
  return -1;
}

test('the cascade helper reads the real stylesheet', () => {
  assert.ok(RULES.length > 300, `${RULES.length} rules`);
  assert.equal(computed(SHELL, 3, 'overflow', null), 'auto');
  assert.equal(computed([...SHELL, el('label', ['switch']), el('input')], 5, 'position', null), 'absolute');
});

test("a switch's hidden checkbox and a bare switch's hidden label are placed inside the page area, in every window", () => {
  // The visually hidden parts of a switch are absolutely placed with no offsets. When their
  // containing block was the shell they sat below the window and made the whole window scroll on
  // Settings and Startup even with every card in view. Their containing block must be the page
  // area (#page, the scroller) or something inside it.
  const pageAt = SHELL.length - 1;
  const cases = {
    'settings checkbox': [...SHELL, el('section', ['panel', 'set-panel']), el('div', ['sky-choose']), el('label', ['switch']), el('input')],
    'settings bare label': [...SHELL, el('section', ['panel', 'set-panel']), el('label', ['switch', 'switch-bare']), el('span', ['switch-label'])],
    'startup checkbox': [...SHELL, el('section', ['panel']), el('div'), el('label', ['switch', 'switch-bare']), el('input')],
    'startup bare label': [...SHELL, el('section', ['panel']), el('div'), el('label', ['switch', 'switch-bare']), el('span', ['switch-label'])],
  };
  for (const media of MEDIA) {
    for (const [name, chain] of Object.entries(cases)) {
      assert.equal(computed(chain, chain.length - 1, 'position', media), 'absolute', `${name} is absolutely placed (${media ?? 'any window'})`);
      const cb = containingBlock(chain, media);
      assert.ok(cb >= pageAt, `${name}: its containing block is ${cb < 0 ? 'the window' : `${chain[cb].tag}.${chain[cb].cls.join('.')}`}, outside the page area (${media ?? 'any window'})`);
    }
    // And the page area itself is a containing block, for anything absolutely placed on a page.
    assert.notEqual(computed(SHELL, pageAt, 'position', media) ?? 'static', 'static', `#page is positioned (${media ?? 'any window'})`);
  }
  // The builders still make these shapes.
  const settings = readFileSync(new URL('../js/pages/settings.js', import.meta.url), 'utf8');
  assert.match(settings, /const wrap = h\('label', 'switch'\);[\s\S]{0,120}h\('input'\)/);
  assert.match(readFileSync(new URL('../js/pages/startup.js', import.meta.url), 'utf8'), /h\('label', 'switch switch-bare'\)/);
});

test('only the page area scrolls, in every window: the shell is exactly the window high', () => {
  for (const media of MEDIA) {
    const at = media ?? 'any window';
    assert.equal(computed(SHELL, 2, 'height', media), '100vh', at);
    assert.equal(computed(SHELL, 1, 'height', media), '100%', at);
    assert.equal(computed(SHELL, 0, 'height', media), '100%', at);
    // The menu is beside the page and never above it, and the page is what scrolls.
    assert.equal(computed(SHELL, 2, 'flex-direction', media) ?? 'row', 'row', at);
    assert.equal(computed(SHELL, 3, 'overflow', media), 'auto', at);
  }
});

test('below 800 pixels the menu is a strip of icons; its names stay in the links for a screen reader', () => {
  const STRIP = '@media (max-width: 799.98px)';
  const nav = [...SHELL.slice(0, 3), el('nav', ['sidebar'])];
  const link = [...nav, el('div', ['nav-groups']), el('div', ['nav-group']), el('a')];
  assert.equal(computed(nav, 3, 'width', STRIP), '56px');
  // "display: none" would take the name away from a screen reader as well.
  const name = [...link, el('span', ['nav-text'])];
  assert.equal(computed(name, 7, 'position', STRIP), 'absolute');
  assert.notEqual(computed(name, 7, 'display', STRIP), 'none');
  assert.equal(computed(link, 6, 'position', STRIP), 'relative', 'the hidden name stays inside its link and makes nothing scroll');
  assert.equal(computed([...nav, el('div', ['side-uptime'])], 4, 'display', STRIP), 'none');
  // A window with less height scrolls the icons.
  assert.equal(computed([...nav, el('div', ['nav-groups'])], 4, 'overflow-y', STRIP), 'auto');
});

test('the Overview: no fan tile gets narrower than its number, and the headline is never cut, in every window', () => {
  for (const media of MEDIA) {
    const at = media ?? 'any window';
    const ov = [...SHELL, el('div', ['ov', 'is-long'])];
    for (const steps of [[], ['fit-1', 'fit-2', 'fit-3', 'fit-4'], ['fit-1', 'fit-2', 'fit-3', 'fit-4', 'fit-5']]) {
      const grid = [...ov, el('div', ['ov-right', ...steps]), el('section', ['panel', 'ov-fans']), el('div', ['ov-fan-grid'])];
      assert.match(computed(grid, grid.length - 1, 'grid-template-columns', media), /minmax\((max\()?var\(--fan\)/, `${at}, ${steps.length} steps`);
    }
    const sub = [...ov, el('header', ['ov-head']), el('p', ['ov-sub'])];
    assert.notEqual(computed(sub, sub.length - 1, 'white-space', media), 'nowrap', at);
  }
  // Too many readings for one screen: the page may grow, and nothing in the column is cut.
  const ONE = '@media (min-width: 1100px) and (min-height: 700px)';
  assert.equal(computed([...SHELL, el('div', ['ov', 'is-long'])], SHELL.length, 'height', ONE), 'auto');
});

// ---- very wide windows ----

const WIDE = '@media (min-width: 2200px)';
const VERY_WIDE = '@media (min-width: 2800px)';

test('a very wide window: the lists run in columns instead of one row across the screen', () => {
  const cols = (cls, media) => computed([...SHELL, el('div', [cls])], SHELL.length, 'grid-template-columns', media) ?? '';
  for (const [cls, media] of [['adv-grid', WIDE], ['chg-body', WIDE], ['games-body', WIDE], ['ap-top', WIDE], ['dx-list', WIDE], ['st-mount-list', WIDE], ['net', VERY_WIDE], ['busy-tables', VERY_WIDE], ['big-rows', VERY_WIDE], ['dup-groups', VERY_WIDE]]) {
    assert.match(cols(cls, media), /^repeat\((2|auto-fi(ll|t)), minmax\(/, `.${cls} has columns (${media})`);
    // Smaller windows keep the one list they had.
    assert.equal(cols(cls, null), '', `.${cls} has no columns in a smaller window`);
  }
});

test('Busy now: the second list appears at the width where the stylesheet puts two side by side', () => {
  const busy = readFileSync(new URL('../js/pages/busy.js', import.meta.url), 'utf8');
  const q = busy.match(/matchMedia\('([^']+)'\)/)?.[1];
  assert.equal(`@media ${q}`, VERY_WIDE);
});

test('Busy now: a narrow window draws the rows as a grid, and a screen reader still finds a table', () => {
  const tr = [...SHELL, el('table', ['busy-table']), el('tbody', ['busy-row']), el('tr')];
  assert.match(css, /\.busy-table tr:not\(\[hidden\]\) \{ display: grid;/);
  assert.equal(computed(tr, tr.length - 1, 'display', null), null, 'a real table row in a larger window');
  // An element drawn as a grid loses the meaning of a table row, so the page says the roles itself.
  const busy = readFileSync(new URL('../js/pages/busy.js', import.meta.url), 'utf8');
  for (const r of ['table', 'rowgroup', 'row', 'columnheader', 'cell']) assert.match(busy, new RegExp(`role\\('${r}', `), r);
});

test('Busy now: a program name is one piece; its small labels go under it when there is no room beside it', () => {
  const who = [...SHELL, el('table', ['busy-table']), el('tbody', ['busy-row']), el('tr'), el('td', ['c-name']), el('div', ['busy-who'])];
  assert.equal(computed(who, who.length - 1, 'display', null), 'flex');
  assert.equal(computed(who, who.length - 1, 'flex-wrap', null), 'wrap');
  assert.match(readFileSync(new URL('../js/pages/busy.js', import.meta.url), 'utf8'), /tags\.append\(parts, chip\);[\s\S]{0,80}who\.append\(nm, tags\)/);
});
