// The one list of things worth a look. The sidebar's count, the logo, the Overview's button and headline and
// the Problems page all show this list, read once for all of them, so they can never say different numbers.
import { restButtons } from './fanview.js';

/** What makes a card the same card when its words and numbers change: what it is about and where it leads. */
export const cardKey = (c) => JSON.stringify([c.kind, c.page, c.page_arg ?? null]);

/** Everything a card's buttons are made from; while this stays, they stay. */
export const actionsKey = (c) => JSON.stringify([c.button, !!c.help, c.extra?.button ?? null, c.hide_days, !!c.can_hide_for_good, !!c.no_hide, restButtons(c), c.about ?? []]);

/** The suggestions, with a waiting drive conversion (the owner's own unfinished job) as the first. */
export function withConversion(cards, conv) {
  const list = Array.isArray(cards) ? [...cards] : [];
  if (conv) {
    list.unshift({ kind: 'drive_conversion', text: conv.text, why: 'Your files may be in a holding folder right now. Nothing is changed unless you press a button there.', button: 'Open the conversion', page: 'tools', page_arg: 'convert', hide_days: 1, can_hide_for_good: false, no_hide: true });
  }
  return list;
}

/** The same list as the logo and the headline read it; `alarm` is an alert at its "not good" level. */
export function worthItems(list) {
  return list.map((c) => ({ id: c.kind, text: c.text, page: c.page, alarm: c.kind === 'look_alert' && c.severity >= 2 }));
}

export function createAdviceList(call) {
  let list = null;
  let asked = 0;
  const subs = new Set();
  return {
    /** `fn(list)` now (when a list is there) and after every read. Returns the function that stops it. */
    subscribe(fn) {
      subs.add(fn);
      if (list) fn(list);
      return () => subs.delete(fn);
    },
    /** Reads again and tells everyone. Throws when the list cannot be read (the last one stays). */
    async refresh() {
      const mine = ++asked;
      const cards = await call('advice_list');
      const conv = await call('convert_card').catch(() => null);
      if (mine !== asked) return;
      list = withConversion(cards, conv);
      for (const fn of [...subs]) fn(list);
    },
  };
}

let one = null;
/** The window's single list. */
export const adviceList = (call) => (one ??= createAdviceList(call));
