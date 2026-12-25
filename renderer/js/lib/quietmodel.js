// Quiet hours on the Settings page: the sentence under them, and reading a typed time.

export const QUIET_SENTENCE = 'During them only "Not good" messages and news of a failing drive appear, without a sound; the rest waits, and one short summary follows.';

/** "8:05" or "8.05" as "08:05"; null when it is not a time of day. */
export function readTime(text) {
  const m = /^\s*(\d{1,2})[:.](\d{2})\s*$/.exec(String(text));
  if (!m || Number(m[1]) > 23 || Number(m[2]) > 59) return null;
  return `${m[1].padStart(2, '0')}:${m[2]}`;
}

/** What has to be said about these two times, or null. */
export function quietNote(quiet) {
  return quiet.enabled && quiet.from === quiet.to ? 'From and To are the same time, so there are no quiet hours.' : null;
}
