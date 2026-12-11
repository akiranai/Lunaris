// "Read before you update": the words of the news card. Pure. Everything that came from a feed is plain text
// already (the backend stripped the markup); the page still puts it in with textContent only.

const MONTHS = ['Jan', 'Feb', 'Mar', 'Apr', 'May', 'Jun', 'Jul', 'Aug', 'Sep', 'Oct', 'Nov', 'Dec'];

export const HEADING = 'Read before you update';
export const INTRO = 'News from the Arch Linux and CachyOS sites that matters before a system update. Lunaris only reads it; nothing is changed.';
export const LOADING = 'Reading the news…';
export const NEEDS_CHIP = 'Needs you to do something';
export const NONE_NEW = 'No news since then.';
export const COULD_NOT = 'Could not read the news.';
export const SNAPSHOTS_LINK = 'Open Snapshots';
export const CHECK_AGAIN = 'Check again';
export const OPEN_IN_BROWSER = 'Open in browser';
export const NO_DATE = 'Date not given';

/** "8 Dec 2026" (the reader's own time zone), or "Date not given". */
export function dateText(dateS) {
  if (dateS == null) return NO_DATE;
  const d = new Date(dateS * 1000);
  return `${d.getDate()} ${MONTHS[d.getMonth()]} ${d.getFullYear()}`;
}

/** One item as the card shows it. `link` is only offered when there is one. */
export function itemView(it) {
  return {
    title: it.title,
    meta: `${dateText(it.date_s)} · ${it.source}`,
    excerpt: it.excerpt,
    needs: !!it.needs_action,
    link: it.link ?? null,
  };
}

/**
 * The line above the list. "No news since then." is said only when every source was read (now, or earlier and kept):
 * with a source never read there is no all-clear, only what is known about the ones that were read (the failure
 * line says which could not be read).
 */
export function summaryLine(view) {
  const n = view?.items?.length ?? 0;
  const unread = view?.unread_sources ?? [];
  const read = view?.read_sources ?? [];
  if (n === 0) {
    if (unread.length === 0) return NONE_NEW;
    if (read.length === 0) return '';
    return `Nothing new from ${read.map((r) => r.replace(/ news$/, '')).join(' or ')} since then.`;
  }
  const need = view.items.filter((i) => i.needs_action).length;
  const items = `${n} news item${n === 1 ? '' : 's'}`;
  if (need === 0) return `${items}; none of them asks you to do anything.`;
  return `${items}; ${need} ${need === 1 ? 'needs' : 'need'} you to do something.`;
}

/** Items that need action come first, each group keeping the backend's (newest first) order. */
export function ordered(items) {
  return [...items.filter((i) => i.needs_action), ...items.filter((i) => !i.needs_action)];
}
