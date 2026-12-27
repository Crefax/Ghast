/** Files that did not come (insist.ts), and a skin among them. */
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { insist } from '../src/insist.js';
import type { Library } from '../src/render/entity/library.js';
import type { Sheets, Tex } from '../src/render/entity/sheets.js';
import { Skins } from '../src/render/entity/skinsheet.js';

let told: ReturnType<typeof vi.spyOn>;
beforeEach(() => { vi.useFakeTimers(); told = vi.spyOn(console, 'warn').mockImplementation(() => undefined); });
afterEach(() => { vi.useRealTimers(); vi.restoreAllMocks(); vi.unstubAllGlobals(); });

describe('a file that does not come', () => {
  it('is asked for again, each time a little later, and complained about once', async () => {
    const asked: number[] = [], start = Date.now();
    let got = '';
    void insist('mobs', async () => { asked.push((Date.now() - start) / 1000); if (asked.length < 8) throw new Error('no'); return 'here'; }, () => true).then((v) => { got = v; });
    await vi.advanceTimersByTimeAsync(300_000);
    expect(asked).toEqual([0, 5, 15, 35, 75, 135, 195, 255]);
    expect([got, told.mock.calls.length]).toEqual(['here', 1]);
  });

  it('is not asked for when nobody needs it any more', async () => {
    let asked = 0, needed = true, settled = false;
    void insist('mobs', async () => { asked++; throw new Error('no'); }, () => needed).finally(() => { settled = true; });
    await vi.advanceTimersByTimeAsync(1000);
    needed = false;
    await vi.advanceTimersByTimeAsync(300_000);
    expect([asked, settled]).toEqual([1, false]);
  });

  it('may be a skin: no answer is another thing than that there is none', async () => {
    const answers = [null, 503, 404], tex = { ready: false } as Tex;
    let asked = 0;
    vi.stubGlobal('fetch', async () => { const status = answers[asked++]; if (status === null) throw new TypeError('offline'); return { status, ok: false }; });
    const sheets = { keyed: (_: string, make: () => Tex) => { made ??= make(); return made; }, take: () => tex, holds: () => true } as unknown as Sheets;
    let made: Tex | undefined;
    const skins = new Skins({ indexOf: () => undefined } as unknown as Library, sheets), path = `skins/${'ab'.repeat(16)}.png`;
    expect(skins.waits(path)).toBe(true);
    await vi.advanceTimersByTimeAsync(5000);
    expect([asked, skins.waits(path)]).toEqual([2, true]);
    await vi.advanceTimersByTimeAsync(300_000);
    expect([asked, skins.waits(path)]).toEqual([3, false]);
  });
});
