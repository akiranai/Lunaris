// Thin layer over window.__TAURI__; falls back to mock data in a plain browser.
const tauri = window.__TAURI__;

export const isMock = !tauri;

let mockPromise;
const mock = () => (mockPromise ??= import('./mock.js'));

export async function call(cmd, args = {}) {
  if (tauri) return tauri.core.invoke(cmd, args);
  return (await mock()).call(cmd, args);
}

export async function listen(event, fn) {
  if (tauri) return tauri.event.listen(event, (e) => fn(e.payload));
  return (await mock()).listen(event, fn);
}
