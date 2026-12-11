// The sidebar logo: the moon dial mark beside the word "Lunaris". The ring draws itself
// once when the window opens and then stays still (a halo dot, no endless glow animation). Its colour
// follows the worst current state, from the same list the Overview headline uses:
// gold when nothing waits, amber when something is worth a look, red for an alert at
// its "not good" level.
import { buildMark } from './mark.js';
import { logoState } from './motion.js';
import { everyWhileShown } from './visibility.js';

// `onItems(items)` hears the same list (the sidebar's Advice count follows it).
export function startLogo(brand, call, onItems = () => {}) {
  const mark = buildMark();
  brand.prepend(mark);
  const set = (items) => {
    onItems(Array.isArray(items) ? items : []);
    const state = logoState(items);
    if (brand.dataset.state !== state) brand.dataset.state = state;
    const title = state === 'alarm' ? 'An alert is at its "not good" level' : state === 'look' ? 'Something is worth a look' : 'All is well';
    if (brand.title !== title) brand.title = title;
  };
  set([]);
  // The Overview tells the logo whenever it reads the list itself.
  document.addEventListener('lunaris-worth', (e) => set(e.detail));
  // The Overview polls the same list itself while it is open; then this poll rests.
  const look = () => {
    if (document.body.dataset.overview) return;
    call('worth_a_look').then(set).catch(() => {});
  };
  look();
  everyWhileShown(look, 30000);
}
