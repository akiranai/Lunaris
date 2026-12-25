// Problems: what is worth a look and what the logs say, on one page with three tabs. Each tab is a part of its own
// (advice.js, logs.js with logs-check.js and logs-ask.js); this page only puts them side by side. The log check
// reads a lot, so it starts when its tab is opened and not before.
import { call } from '../api.js';
import { adviceList } from '../lib/advicelist.js';
import { tabbedPage } from '../lib/tabs.js';
import * as look from './advice.js';
import { fromLogs, fullLog } from './logs.js';

const page = tabbedPage('problems', 'Problems', { look, logs: fromLogs, raw: fullLog });
let off = null;

export async function mount(el) {
  unmount();
  const ready = page.mount(el);
  // The same list as the sidebar's count.
  off = adviceList(call).subscribe((cards) => page.count('look', cards.length));
  await ready;
}

export const follow = page.follow;

export function unmount() {
  off?.();
  off = null;
  page.unmount();
}
