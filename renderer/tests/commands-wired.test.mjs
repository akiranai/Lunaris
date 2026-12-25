import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync, readdirSync, statSync } from 'node:fs';
import { join, dirname } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = join(dirname(fileURLToPath(import.meta.url)), '..', '..');
const libRs = readFileSync(join(root, 'src-tauri/src/lib.rs'), 'utf8');
const commandsRs = readFileSync(join(root, 'src-tauri/src/commands.rs'), 'utf8');
const commandsV5Rs = readFileSync(join(root, 'src-tauri/src/commands_v5.rs'), 'utf8');
const commandsConvertRs = readFileSync(join(root, 'src-tauri/src/commands_convert.rs'), 'utf8');
const commandsV7Rs = readFileSync(join(root, 'src-tauri/src/commands_v7.rs'), 'utf8');
const commandsQuitRs = readFileSync(join(root, 'src-tauri/src/commands_quit.rs'), 'utf8');
const mockJs = readFileSync(join(root, 'renderer/js/mock.js'), 'utf8');

const registered = new Set([...libRs.matchAll(/commands(?:_v5|_v7|_convert|_quit)?::([a-z0-9_]+)/g)].map((m) => m[1]));


function jsFiles(dir) {
  return readdirSync(dir).flatMap((n) => {
    const p = join(dir, n);
    if (statSync(p).isDirectory()) return jsFiles(p);
    return p.endsWith('.js') && !p.endsWith('mock.js') ? [p] : [];
  });
}

// Every call('name', { ... }) in the window code: the name and the top-level keys of the literal.
function calls() {
  const out = [];
  for (const f of jsFiles(join(root, 'renderer/js'))) {
    const src = readFileSync(f, 'utf8');
    for (const m of src.matchAll(/\bcall\('([a-z0-9_]+)'/g)) {
      const keys = [];
      let i = m.index + m[0].length;
      while (src[i] === ' ') i++;
      if (src[i] === ',') {
        i++;
        while (src[i] === ' ') i++;
        if (src[i] === '{') {
          let depth = 0;
          let tok = '';
          let expectKey = true;
          let quote = null;
          for (; i < src.length; i++) {
            const c = src[i];
            if (quote) { if (c === quote && src[i - 1] !== '\\') quote = null; continue; }
            if (c === "'" || c === '"' || c === '`') { quote = c; continue; }
            if ('{[('.includes(c)) { depth++; if (depth === 1) { expectKey = true; tok = ''; } continue; }
            if (')]}'.includes(c)) {
              if (depth === 1 && expectKey && tok.trim()) keys.push(tok.trim());
              depth--;
              if (depth === 0) break;
              continue;
            }
            if (depth !== 1) continue;
            if (c === ':' && expectKey) { keys.push(tok.trim()); expectKey = false; tok = ''; continue; }
            if (c === ',') { if (expectKey && tok.trim()) keys.push(tok.trim()); expectKey = true; tok = ''; continue; }
            if (expectKey) tok += c;
          }
        }
      }
      out.push({ file: f, name: m[1], keys: keys.filter((k) => /^\w+$/.test(k)) });
    }
  }
  return out;
}

test('every command in commands.rs is in the handler list in lib.rs', () => {
  const names = [...(commandsRs + commandsV5Rs + commandsConvertRs + commandsV7Rs + commandsQuitRs).matchAll(/#\[tauri::command[^\]]*\]\s*(?:pub\s+)?(?:async\s+)?fn\s+([a-z0-9_]+)/g)].map((m) => m[1]);
  assert.ok(names.length > 40);
  for (const n of names) assert.ok(registered.has(n), `${n} is not registered in lib.rs`);
});

test('every command the window calls is registered and has a mock handler', () => {
  const used = calls();
  assert.ok(used.length > 40);
  for (const c of used) {
    if (!c.name.startsWith('mock_')) assert.ok(registered.has(c.name), `${c.name} (${c.file}) is not registered in lib.rs`);
    assert.ok(new RegExp(`handlers\\.${c.name}\\s*=`).test(mockJs), `${c.name} has no handler in mock.js`);
  }
});

test('argument keys sent to Rust are camelCase', () => {
  const snake = /rename_all\s*=\s*"snake_case"/.test(commandsRs);
  assert.ok(!snake, 'this guard assumes no command renames to snake_case');
  const withKeys = calls().filter((c) => c.keys.length);
  assert.ok(withKeys.length > 15);
  for (const c of withKeys) {
    for (const k of c.keys) assert.ok(!k.includes('_'), `${c.name} sends "${k}" (use camelCase)`);
  }
});
