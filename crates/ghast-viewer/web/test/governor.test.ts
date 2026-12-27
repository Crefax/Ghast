/** Resolution by the cost of a frame (render/governor.ts) and the reload after a lost context (render/device.ts). */
import { describe, expect, it, vi } from 'vitest';
import { mayReload, reloadWhenLost } from '../src/render/device.js';
import { Governor } from '../src/render/governor.js';

/** Runs `seconds` of frames; `gpu(scale)` is what one costs. Returns how often particles had to go. */
function run(g: Governor, clock: { now: number }, seconds: number, every: number, gpu: (scale: number) => number, js = 3): number {
  let less = 0;
  for (const end = clock.now + seconds * 1000; clock.now < end; clock.now += every) if (g.step(clock.now, gpu(g.scale), js, true)) less++;
  return less;
}

describe('governor', () => {
  it('leaves a cheap picture alone on a display that shows 30 or 24 frames a second', () => {
    for (const every of [1000 / 30, 1000 / 24]) {
      const g = new Governor();
      expect(run(g, { now: 1000 }, 60, every, () => 6)).toBe(0);
      expect(g.scale).toBe(1);
    }
  });

  it('lowers the resolution until the frame is cheap enough, and stays there', () => {
    const g = new Governor(), clock = { now: 1000 }, seen = new Set<number>();
    run(g, clock, 20, 16, s => 30 * s * s);
    const settled = g.scale;
    expect(30 * settled * settled).toBeLessThanOrEqual(20);
    for (let i = 0; i < 30; i++) { run(g, clock, 2, 16, s => 30 * s * s); seen.add(g.scale); }
    expect([...seen]).toEqual([settled]); // no going up and down
    run(g, clock, 60, 16, s => 5 * s * s); // the crowd is gone
    expect(g.scale).toBe(1);
  });

  it('asks for fewer particles only when the lowest resolution is still far too slow', () => {
    const g = new Governor(), clock = { now: 1000 };
    expect(run(g, clock, 10, 100, () => 90)).toBe(0);
    expect(g.scale).toBe(0.5);
    expect(run(g, clock, 12, 100, () => 90)).toBeGreaterThan(0);
    // the script is the slow part: the resolution stays, it would not help
    const script = new Governor();
    run(script, clock, 30, 100, () => 5, 80);
    expect(script.scale).toBe(1);
  });

  it('does not judge while the world streams in', () => {
    const g = new Governor();
    for (let t = 1000; t < 20_000; t += 50) g.step(t, 80, 80, false);
    expect(g.scale).toBe(1);
  });
});

describe('a lost context', () => {
  it('reloads the page, but not over and over', () => {
    const kept = new Map<string, string>();
    const store = { getItem: (k: string) => kept.get(k) ?? null, setItem: (k: string, v: string) => { kept.set(k, v); } };
    expect(mayReload(1_000_000, () => store)).toBe(true);
    expect(mayReload(1_010_000, () => store)).toBe(false);
    expect(mayReload(1_100_000, () => store)).toBe(true);
    expect(mayReload(1, () => ({ getItem: () => { throw new Error('private'); }, setItem: () => undefined }))).toBe(false);
  });

  it('happens a minute later where the browser gives no storage at all', () => {
    vi.useFakeTimers();
    const blocked = { get sessionStorage(): Storage { throw new Error('SecurityError'); } };
    Object.defineProperty(globalThis, 'sessionStorage', { configurable: true, get: () => blocked.sessionStorage });
    vi.stubGlobal('document', { hidden: false, addEventListener: () => undefined });
    let lose: (e: object) => void = () => undefined, loads = 0;
    const said: string[] = [], canvas = { addEventListener: (_: string, f: typeof lose) => { lose = f; } } as unknown as HTMLCanvasElement;
    reloadWhenLost(canvas, () => undefined, (t) => said.push(t), () => { loads++; });
    lose({ preventDefault: () => undefined });
    expect([said.length, loads]).toEqual([1, 0]);
    vi.advanceTimersByTime(60_000);
    expect(loads).toBe(1);
    Reflect.deleteProperty(globalThis, 'sessionStorage');
    vi.unstubAllGlobals(); vi.useRealTimers();
  });
});
