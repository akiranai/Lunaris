// Plain words for the start-up time strip. Numbers come from the backend in milliseconds.

/** "6 s", "1 min 56 s", "850 ms"; one decimal below ten seconds when `fine`. */
export function dur(ms, fine = false) {
  if (ms == null || !Number.isFinite(ms) || ms < 0) return '—';
  if (ms < 1000) return `${Math.round(ms)} ms`;
  if (fine && ms < 10_000) return `${(ms / 1000).toFixed(1)} s`;
  const total = Math.round(ms / 1000);
  const m = Math.floor(total / 60);
  const s = total % 60;
  if (m === 0) return `${s} s`;
  return s === 0 ? `${m} min` : `${m} min ${s} s`;
}

/** The stages shown under the total, in the order the machine goes through them. */
export function stages(boot) {
  if (!boot) return [];
  const out = [];
  const add = (label, ms) => { if (ms != null) out.push({ label, ms }); };
  add('Board start', boot.firmware_ms);
  add('Boot menu', boot.loader_ms);
  add('System core', boot.kernel_ms);
  add(boot.password_wait_likely ? 'Wait at the disk-password screen' : 'Early start-up', boot.early_ms);
  add('Programs and services', boot.userspace_ms);
  return out;
}

/** Sentences under the headline; the password wait is called out when it is likely. */
export function sentences(boot) {
  if (!boot) return [];
  const out = [];
  if (boot.password_wait_likely && boot.early_ms != null) {
    out.push(`About ${dur(boot.early_ms)} of this is the wait at the disk-password screen.`);
    if (boot.userspace_ms != null) out.push(`The start itself takes about ${dur(boot.userspace_ms)}.`);
  }
  return out;
}

/** What one row added to the start, or nothing when the system does not know. */
export function costText(ms) {
  return ms == null ? '' : `added ${dur(ms, true)}`;
}
