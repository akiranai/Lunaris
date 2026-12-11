// The order of events when the owner presses "Close this program", with everything outside injected so it is
// tested without a window: ask (naming exactly the parts shown), look at the program again, and only if its
// parts are exactly the ones that were named, end it with that fresh listing's token. If they changed meanwhile,
// nothing is ended: the question is asked again with the new list.

/**
 * `relist(prog)` gives the program's row from a fresh listing, or null when it is gone. `confirm(prog, force, changed, previousRow)`
 * is the dialog (true = the red button), `send(id, force)` the backend call. Returns `{ result, prog }` where result is
 * 'cancelled', 'gone', 'changed' (it kept changing), 'not_allowed', or the backend's own answer.
 */
export async function endFlow({ prog, force, relist, confirm, send, maxRounds = 3 }) {
  let cur = prog;
  let changed = false;
  let prev = null;
  for (let i = 0; i < maxRounds; i++) {
    if (!(await confirm(cur, force, changed, prev))) return { result: 'cancelled', prog: cur };
    const fresh = await relist(cur);
    if (!fresh) return { result: 'gone', prog: cur };
    if (fresh.fingerprint !== cur.fingerprint || fresh.name !== cur.name) {
      prev = cur;
      cur = fresh;
      changed = true;
      continue;
    }
    if (fresh.critical || fresh.service || fresh.own || !fresh.mine || !fresh.id) return { result: 'not_allowed', prog: fresh };
    return { result: await send(fresh.id, force), prog: fresh };
  }
  return { result: 'changed', prog: cur };
}
