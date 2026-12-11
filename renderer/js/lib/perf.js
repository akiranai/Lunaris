// A dev-only counter for the browser mock (`?mock&perf`): every 5 s it logs how many sky frames
// were drawn, how many DOM writes the page made per live sample (mutation records under #page),
// and how many CSS animations and transitions were running (document.getAnimations(), looked at
// ten times a second). It never runs in the real window. `window.__perf` keeps every report.

const EVERY_MS = 5000;
const LOOK_MS = 100;

export function startPerf({ listen, sky, page = document.getElementById('page') }) {
  const reports = [];
  let writes = 0, samples = 0, looks = 0, busy = 0, animSum = 0, animMax = 0;
  let skyLast = { ...sky.stats };
  const obs = new MutationObserver((list) => { writes += list.length; });
  obs.observe(page, { subtree: true, childList: true, attributes: true, characterData: true });
  listen('sample', () => { samples++; });
  setInterval(() => {
    const n = document.getAnimations().length;
    looks++;
    animSum += n;
    if (n > 0) busy++;
    animMax = Math.max(animMax, n);
  }, LOOK_MS);
  setInterval(() => {
    const now = sky.stats;
    const frames = {};
    for (const k of Object.keys(now)) if (k.startsWith('n')) frames[k] = now[k] - (skyLast[k] ?? 0);
    skyLast = { ...now };
    const r = {
      sky: frames,
      samples,
      writesPerSample: samples ? +(writes / samples).toFixed(1) : writes,
      animations: { mean: looks ? +(animSum / looks).toFixed(2) : 0, max: animMax, busyShare: looks ? +(busy / looks).toFixed(2) : 0 },
    };
    reports.push(r);
    console.log(`[perf] ${JSON.stringify(r)}`);
    writes = samples = looks = busy = animSum = animMax = 0;
  }, EVERY_MS);
  window.__perf = reports;
}
