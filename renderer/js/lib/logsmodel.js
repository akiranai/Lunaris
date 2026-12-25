// What the Logs page says about what it found, and about what it could not look at. Pure: no page, no timers.
import { count } from './format.js';

const was = (range) => range === 'previous_boot';
const time = (range) => (was(range) ? 'in that session' : 'in this time');
const unread = (s, scope) => (s.failed_unread ?? []).includes(scope);

/** Nothing could be read at all (no earlier session, for one): the note says it, and there are no parts to show. */
export const onlyNote = (s) => !!s.note && !s.crashes_known && unread(s, 'system') && unread(s, 'user');

const CUT = 'That session logged more failures than are read here; only the newest are included.';

export const crashesEmpty = (range, s) => (s.past_cut ? `The newest failures of that session name no crash. ${CUT}` : s.crashes_known ? `No crash was recorded ${time(range)}.` : 'Not known: the list of crashes could not be read.');

/** The half of the services that could not be asked, if it is only one half. */
function halfUnread(s) {
  if (unread(s, 'system') === unread(s, 'user')) return '';
  return unread(s, 'user') ? 'Your own services could not be checked.' : "The system's services could not be checked.";
}

export function servicesEmpty(range, s) {
  const half = halfUnread(s);
  if (s.past_cut) return `The newest failures of that session name no service. ${CUT}`;
  if (was(range)) return unread(s, 'system') ? 'Not known: the log of that session could not be read for this.' : 'The log of that session names no service that failed.';
  if (half) return `${unread(s, 'user') ? 'No system service is' : 'None of your own services is'} marked as failed now. ${half}`;
  return unread(s, 'system') ? 'Not known: the services could not be checked just now.' : 'No service is marked as failed now.';
}

/** The line under a list of failed services; empty when there is nothing to add. */
export function servicesNote(range, s) {
  if (!s.failed.length) return '';
  if (was(range)) return s.past_cut ? CUT : '';
  return ['This is how things are now, whatever time is chosen above.', halfUnread(s)].filter(Boolean).join(' ');
}

const HOW = {
  start: 'did not start',
  error: 'stopped with an error',
  slow: 'took too long and was ended',
  limit: 'was started too often in a short time and was held back',
  memory: 'was ended because it ran out of memory',
  hung: 'stopped answering and was ended',
  resources: 'could not get what it needed to run',
};

/** "example.service · system service", and for an earlier session what happened to it. */
export function serviceLine(f) {
  const parts = [f.name, f.scope === 'user' ? 'your own services' : 'system service'];
  if (f.past) {
    const many = f.past.count > 1;
    const again = f.past.again ? `; it was started again ${many ? 'after the last one' : 'afterwards'}` : '';
    parts.push(`${HOW[f.past.how] ?? HOW.error}${many ? ` ${count(f.past.count)} times` : ''}${again}`);
  }
  return parts.join(' · ');
}

export function errorsEmpty(range, s) {
  if (s.note) return 'Not known: the log could not be read.';
  if (s.ignored > 0) return `Nothing except ${s.ignored === 1 ? 'one message' : `${count(s.ignored)} messages`} you chose to ignore.`;
  return `No errors were logged ${time(range)}.`;
}

/** The raw log without a line in it. */
export const rawEmpty = (r) => r.note ?? 'Nothing matches these filters in this time.';
