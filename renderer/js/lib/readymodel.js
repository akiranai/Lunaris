// The pure parts of the "Ready to play?" dialog: the words for a result and the link of each finding.
import { pageName } from './pagearg.js';
import { addressFor } from './route.js';

const PAGE_LABELS = {
  overview: 'Open the Overview', storage: 'Open Storage', apps: 'Open Apps', startup: 'Open Startup', cleanup: 'Open Clean up',
  history: 'Open History', settings: 'Open Settings', problems: 'Open Problems', tools: 'Open Extra tools',
};

// Buttons a finding may carry. Each one runs an action that already exists elsewhere; nothing here pauses by itself.
const ACTIONS = { pause_conversion: { label: 'Pause the copy', command: 'convert_act', args: { action: 'pause', arg: '' } } };

/** What the dialog shows for a `ready_to_play` result (null means the check could not be made). */
export function readyView(r) {
  if (!r || !Array.isArray(r.findings)) return { title: 'Could not check right now.', clear: false, items: [] };
  if (!r.findings.length) return { title: 'All clear', clear: true, items: [] };
  const n = r.findings.length;
  return {
    title: n === 1 ? 'One thing could get in the way' : `${n} things could get in the way`,
    clear: false,
    items: r.findings.map((f) => {
      const href = addressFor(f.page, f.page_arg);
      return { text: String(f.text), href, label: PAGE_LABELS[pageName(href)] ?? 'Open the page', action: ACTIONS[f.action] ?? null };
    }),
  };
}
