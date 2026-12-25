// The pure parts of the drive conversion page: the stepper, progress words, which buttons need a question
// first, how the commands are laid out, and what changed between two looks (so the page only touches the
// parts of the screen that changed). Nothing here touches the page or the backend.
import { bytes } from './format.js';

export const STEPS = [
  { n: 1, label: 'Choose' },
  { n: 2, label: 'Open' },
  { n: 3, label: 'Measure' },
  { n: 4, label: 'Place' },
  { n: 5, label: 'Copy' },
  { n: 6, label: 'Check' },
  { n: 7, label: 'Erase' },
  { n: 8, label: 'Copy back' },
  { n: 9, label: 'Finish' },
];

export const INTRO = 'Windows formats (NTFS, exFAT, FAT32) lose file permissions and are slow for Linux games. This guide moves a drive’s files into a holding folder on another drive, checks the copy byte by byte, shows you the commands to make the drive a Linux format yourself, then moves the files back and checks again. This guide never formats, erases or unmounts anything itself, and never deletes your files. Try it first on a USB stick.';

/** The nine steps with where the job is: done, now, or still to come. */
export function stepper(step, ended = false) {
  const at = Number.isFinite(step) ? step : 1;
  return STEPS.map((s) => ({ ...s, status: s.n < at ? 'done' : s.n === at ? (ended ? 'stopped' : 'now') : 'todo' }));
}

/** Where a conversion under way stands, for its card on Extra tools; '' when there is none. */
export function underWay(card) {
  const s = STEPS.find((x) => x.n === card?.step);
  return s ? `A conversion is under way. Step ${s.n} of ${STEPS.length}: ${s.label}.` : '';
}

/** 0..1 for the bar: by bytes when known, else by files; null when nothing is known yet. */
export function fraction(p) {
  if (!p) return null;
  if (p.bytes_total > 0) return Math.min(1, p.bytes_done / p.bytes_total);
  if (p.files_total > 0) return Math.min(1, p.files_done / p.files_total);
  return null;
}

const PHASE = { reading: 'Reading the drive', copying: 'Copying', checking: 'Checking', rechecking: 'Checking the drive and the copy once more (folders)' };

/** One line under the bar: what is happening, how far, and the file being worked on. */
export function progressLine(p) {
  if (!p) return '';
  const files = p.files_total > 0 ? `${p.files_done.toLocaleString('en-US')} of ${p.files_total.toLocaleString('en-US')} files` : `${p.files_done.toLocaleString('en-US')} files`;
  const size = p.bytes_total > 0 ? `${bytes(p.bytes_done)} of ${bytes(p.bytes_total)}` : p.bytes_done > 0 ? bytes(p.bytes_done) : '';
  return [PHASE[p.phase] ?? 'Working', [files, size].filter(Boolean).join(', ')].filter(Boolean).join(': ');
}

/** The question asked before a button does anything that cannot be taken back lightly; null when none is needed. */
export function confirmFor(id, v) {
  switch (id) {
    case 'cancel':
      return { title: 'Stop now?', body: 'What is already copied stays where it is, and the drive is not changed. Lunaris will say clearly that the copy is not complete. You can start again later.', label: 'Stop', danger: false };
    case 'abandon':
      return { title: 'Stop this conversion here?', body: 'Nothing is deleted or erased by Lunaris. A holding folder that exists stays where it is, and the page tells you where.', label: 'Stop here', danger: false };
    case 'stop_helper':
      return { title: 'Stop using the helper?', body: 'The drive was erased. The holding copy is now the only complete copy of your files. Lunaris will leave everything exactly where it is, delete nothing, and stop helping; you will copy the rest back yourself. The page above tells you where the holding copy is.', label: 'Stop using the helper', danger: true };
    case 'back_start':
      return { title: 'Copy the files back onto the new drive?', body: 'The holding copy is only read. Lunaris will check every file afterwards before it offers to move the holding copy to the trash.', label: 'Copy back', danger: false };
    case 'check_reformat':
      return null;
    case 'forget':
      return null;
    default:
      return null;
  }
}

/** The commands in the order they are run, each with what it does. Plain text only: the page never runs them. */
export function commandList(plan) {
  if (!plan) return [];
  const rows = [
    { key: 'check', title: 'Look at the drive first', cmd: plan.check, expect: plan.expect ?? [], note: plan.expect_note || '' },
    { key: 'unmount', title: 'Unmount it', cmd: plan.unmount, note: 'This guide never does that for you. It prints nothing when it worked; “not mounted” is fine too. At any other answer, stop.' },
    { key: 'make', title: `Erase it and make ${plan.fs}`, cmd: plan.make, note: plan.label_note || '', danger: true },
    { key: 'read_id', title: 'Look at the result', cmd: plan.read_id, note: 'Then press the button below so Lunaris can see the new drive.' },
  ];
  return rows.filter((r) => r.cmd && r.cmd.text).map((r, i) => ({ ...r, n: i + 1, text: r.cmd.text, what: r.cmd.what }));
}

/** Items needing a tick, with the argument the backend expects (`links:<ticket>`; the ticket is bound to the exact list). */
export function ticks(measure) {
  return (measure?.skipped ?? []).filter((s) => s.needs_tick && !s.blocking).map((s) => ({ ...s, arg: `${s.cat}:${s.ticket}` }));
}

/** Folders that could not be read to the end: they block the erase step and cannot be ticked away. */
export function blockers(measure) {
  return (measure?.skipped ?? []).filter((s) => s.blocking);
}

/** Whether every kind that needs a tick has one. */
export function allTicked(measure) {
  return ticks(measure).every((t) => t.accepted);
}

/** Everything except the progress: when this text is the same, the screen need not be rebuilt. */
export function signature(v) {
  if (!v) return '';
  const { progress, ...rest } = v;
  return JSON.stringify(rest);
}

/** How often to look again: quickly while work runs, slowly at rest, never when nothing is going on. */
export function pollMs(v) {
  if (!v || !v.has_job) return 0;
  if (v.running) return 500;
  if (['done', 'cancelled', 'abandoned'].includes(v.state)) return 0;
  return 4000;
}

/** The sentence about the drive's price in room: how long a list of names to show before "and N more". */
export function more(list, shown) {
  return list.length > shown ? list.length - shown : 0;
}

export function sizeLine(v) {
  return [v.label ? `“${v.label}”` : '', v.drive, v.fs_type, bytes(v.size_bytes)].filter(Boolean).join(' · ');
}
