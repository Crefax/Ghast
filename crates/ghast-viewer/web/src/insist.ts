/** Files that did not come are asked for again: one failed request must not cost the page its mobs until it is loaded anew. */

/** The first pause, ms; each one is twice as long as the one before, up to the last. */
const FIRST = 5000, LAST = 60_000;

/**
 * What `load` gets, however often it has to be asked. When it fails and `needed` says that nobody wants it any more, the
 * promise stays open for good. The first failure is told in the console, as `what` ('': none is).
 */
export async function insist<T>(what: string, load: () => Promise<T>, needed: () => boolean): Promise<T> {
  for (let pause = FIRST; ; pause = Math.min(LAST, pause * 2)) {
    try { return await load(); } catch (e) { if (what && pause === FIRST && needed()) console.warn(`${what} (asked for again):`, e); }
    await new Promise((r) => { setTimeout(r, pause); });
    if (!needed()) return new Promise<never>(() => { /* never */ });
  }
}
