// The mini window's rules in the desktop's config: one plain sentence for Settings. Pure.

/** One plain sentence on what the desktop's config is missing for the mini window, or null when all is there (or it could not be read). */
export function miniRuleCheck(st) {
  if (!st) return null;
  const missing = [st.dials, st.moon].filter((x) => x === 'missing').length;
  const unsized = [st.dials, st.moon].filter((x) => x === 'no_size').length;
  if (!missing && !unsized) return null;
  const elsewhere = st.includes_unread ? ' Your config loads other files, which Lunaris does not read, so they may be there.' : '';
  if (missing === 2) return `Your desktop's config has no rule for the mini window yet, so it may open very large.${elsewhere}`;
  const which = (want) => (st.dials === want && st.moon === want ? 'either view' : st.dials === want ? 'the four dials' : 'the moon');
  const parts = [];
  if (unsized) parts.push(`the rule for ${which('no_size')} has no size`);
  if (missing) parts.push(`there is no rule for ${which('missing')}`);
  const s = parts.join(', and ');
  const what = missing + unsized === 2 ? 'the mini window' : 'that view';
  return `In your desktop's config ${s}, so ${what} may open very large.${elsewhere}`;
}
