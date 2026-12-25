// How full a drive is, counted in one way for every page, as `df` counts: free is what the owner can use, and the
// percentage is of what files can use at all. The backend's sentences go by the same rule (`Drive` in sample/disks.rs).
import { bytes } from './format.js';

/** Bytes free for the owner's files. */
export const freeBytes = (d) => d.avail_bytes ?? Math.max(0, d.total_bytes - d.used_bytes);

/** How full, 0 to 100; null for a drive without a size. */
export function usedPct(d) {
  const room = d.used_bytes + freeBytes(d);
  return room > 0 ? (d.used_bytes / room) * 100 : null;
}

/** Why used and free are less than the whole, when the gap is big enough to notice (over 1 %); else ''. */
export function keptBackNote(d) {
  const kept = d.total_bytes - d.used_bytes - freeBytes(d);
  return kept > d.total_bytes / 100 ? `The file system keeps ${bytes(kept)} back for itself, so used and free do not add up to the whole.` : '';
}
