/** The world border: where it is at a tick, how clear its wall is and where that stands, the warning, the map's outline (border.ts, render/borderwall.ts). */
import { describe, expect, it, vi } from 'vitest';
import { borderAt, borderColor, sides, warning } from '../src/border.js';
import { MapPanel } from '../src/extras/map.js';
import { BorderWall, CORNER, WALLS, reachOf, strength, stripes, wallCorners } from '../src/render/borderwall.js';
import type { Frame } from '../src/render/frame.js';
import { cornerInk } from '../src/render/screenfx.js';
import { profileOf } from '../src/profile.js';
import type { BorderInfo } from '../src/shared/protocol2.js';
import { browser, nothing } from './dom.js';

const island: BorderInfo = { x: 100.5, z: -20, size: 100, warnBlocks: 5, warnTime: 15 };
/** From 100 to 40 within 60 ticks from tick 1000 on: a block a tick. */
const closing: BorderInfo = { ...island, to: 40, at: 1000, left: 3000 };

describe('where it is', () => {
  it('goes from one width to the other by the ticks, and stands before and after', () => {
    const at = (tick: number) => { const s = borderAt(closing, tick, sides()); return [s.x0, s.x1, s.z0, s.z1, s.way, s.speed]; };
    expect(at(1000)).toEqual([50.5, 150.5, -70, 30, -1, 1]);
    expect(at(1030.5)).toEqual([65.75, 135.25, -54.75, 14.75, -1, 1]);
    expect(at(1060)).toEqual([80.5, 120.5, -40, 0, 0, 0]);
    expect(at(99999)).toEqual(at(1060));
    // (the picture is a little behind the tick it was told in)
    expect(at(998)).toEqual(at(1000));
    expect(borderAt({ ...closing, to: 200 }, 1030, sides()).way).toBe(1);
    expect(borderAt(island, 5, sides())).toMatchObject({ x0: 50.5, x1: 150.5, way: 0 });
  });

  it('ends where the server lets no side be farther out, each side by itself', () => {
    const at = (b: Partial<BorderInfo>, tick = 0) => { const s = borderAt({ ...island, ...b }, tick, sides()); return [s.x0, s.x1, s.z0, s.z1]; };
    // as wide as a world without one: a square around 0, 0, wherever its centre is
    expect(at({ size: 59_999_968, max: 1000 })).toEqual([-1000, 1000, -1000, 1000]);
    // one side cut: no square
    expect(at({ size: 200, max: 120 })).toEqual([0.5, 120, -120, 80]);
    expect(at({ size: 200, max: 190 })).toEqual([0.5, 190, -120, 80]);
    expect(at({ max: 1000 })).toEqual(at({}));
    // where nothing is said it is the game's own limit
    expect(at({ x: 29_999_900, size: 1000 }).slice(0, 2)).toEqual([29_999_400, 29_999_984]);
    // one that grows stops there and is still said to grow
    const grows = { ...closing, size: 100, to: 1000, max: 200 }, s = borderAt(grows, 1030, sides());
    expect([s.x0, s.x1, s.way, s.speed]).toEqual([-174.5, 200, 1, 15]);
  });

  it('has the colours of the game', () => {
    expect(([-1, 0, 1] as const).map(borderColor)).toEqual([16724016, 2138367, 4259712]);
  });
});

describe('the wall', () => {
  const s = borderAt(island, 0, sides());
  const walls = (cam: { x: number; y: number; z: number }, reach: number, of = s, family: 'classic' | 'modern' = 'modern') => {
    const out = new Float32Array(WALLS), n = wallCorners(out, of, cam, reach, family), list = [];
    for (let i = 0; i < n; i += 6 * CORNER) {
      const c = Array.from({ length: 6 }, (_, k) => [...out.subarray(i + k * CORNER, i + (k + 1) * CORNER)]), r = (k: number): [number, number] => [Math.min(...c.map(p => p[k])), Math.max(...c.map(p => p[k]))];
      list.push({ x: r(0), y: r(1), z: r(2), u: r(3), v: r(4) });
    }
    return list;
  };

  it('is the clearer the nearer, clear outside, and gone where the view ends', () => {
    expect(strength(s, 60.5, -20, 100)).toBeCloseTo(0.9 ** 4);
    expect(strength(s, 40, -20, 100)).toBe(1);
    expect([strength(s, 100.5, -20, 50), strength(s, 100.5, 130.5, 100), strength(s, -50, -20, 100)]).toEqual([0, 0, 0]);
    // from outside, or around the bot, an island's is seen from farther
    expect([reachOf('fp', 80), reachOf('tp', 80), reachOf('free', 80), reachOf('free', 800)]).toEqual([80, 512, 512, 800]);
  });

  it('is only there on the sides that are near', () => {
    expect(walls({ x: 60, y: 64, z: -20 }, 20)).toHaveLength(1);
    expect(walls({ x: 60, y: 64, z: 25 }, 20)).toHaveLength(2);
    expect(walls({ x: 100, y: 64, z: -20 }, 512)).toHaveLength(4);
    const [west] = walls({ x: 60, y: 64, z: -20 }, 20);
    expect(west.x[0]).toBeCloseTo(50.51 - 60);
    expect(west.z).toEqual([-20, 20]);
    expect(west.y).toEqual([-1024, 1024]);
    // two blocks to a pattern, which stays where it is when the camera moves
    expect(west.u[1] - west.u[0]).toBe(20);
    const pattern = (z: number, y: number): number[] => { const [w] = walls({ x: 60, y, z }, 20), m = (v: number) => ((v % 1) + 1) % 1; return [m(w.u[0] - (w.z[0] + z) / 2), m(w.v[0] + (w.y[1] + y) / 2)]; };
    for (const [z, y] of [[-20, 64], [-19.25, 64.5], [-3.5, 71.25]]) for (const v of pattern(z, y)) expect(Math.min(v, 1 - v)).toBeCloseTo(0, 4);
  });

  it('knows how far its own ends are, also where the view cuts it off', () => {
    const out = new Float32Array(WALLS), n = wallCorners(out, s, { x: 60, y: 64, z: 25 }, 20, 'modern'), ends = [];
    for (let i = 0; i < n; i += CORNER) ends.push([out[i + 5], out[i + 6]].map(v => Math.abs(v).toFixed(2)).join());
    // the south side, x 40 to 80 (from the corner at 50.5 on), and the west side, z 5 to 45 (to the corner at 30)
    expect(ends.slice(0, 2)).toEqual(['0.00,99.98', '29.49,70.49']);
    expect(ends.slice(6, 8)).toEqual(['74.99,24.99', '99.98,0.00']);
  });

  it('is calm only for a camera that is not in the bot\'s head', () => {
    const calm: number[] = [], gl = new Proxy(nothing(), { get: (t, k) => (k === 'getUniformLocation' ? (_p: unknown, name: string) => name : k === 'uniform1i' ? (at: string, v: number) => { if (at === 'u_calm') calm.push(v); } : t[k]) });
    const wall = new BorderWall(gl, () => island, () => 80);
    for (const mode of ['fp', 'tp', 'free']) wall.draw({ tick: 0, partial: 0, mode, self: {}, serverNow: 0, cam: { x: 60, y: 64, z: -20 }, env: { look: { profile: profileOf('1.8.9') } } } as unknown as Frame);
    expect(calm).toEqual([0, 1, 1]);
  });

  it('reached from 0 to 256 up to 1.16.5', () => {
    expect(walls({ x: 60, y: 64, z: -20 }, 20, s, 'classic')[0].y).toEqual([-64, 192]);
  });

  it('is closed at the corners of the smallest one', () => {
    const one = borderAt({ ...island, size: 1 }, 0, sides()), all = walls({ x: 100.5, y: 64, z: -20 }, 128, one);
    expect(all).toHaveLength(4);
    for (const w of all) expect(Math.max(w.x[1] - w.x[0], w.z[1] - w.z[0])).toBeCloseTo(0.98);
    expect(walls({ x: 100.5, y: 64, z: -20 }, 128, borderAt({ ...island, size: 0 }, 0, sides()))).toEqual([]);
  });

  it('is closed where the server\'s limit makes it a narrow strip', () => {
    // x 119.99 to 120, z -120 to 80
    const strip = borderAt({ ...island, x: 219.99, size: 200, max: 120 }, 0, sides()), all = walls({ x: 110, y: 64, z: 70 }, 128, strip);
    expect(all).toHaveLength(3);
    for (const w of all) for (const v of [w.x[0] + 110, w.x[1] + 110]) { expect(v).toBeGreaterThan(119.989); expect(v).toBeLessThan(120.001); }
    expect(walls({ x: 110, y: 64, z: 70 }, 512, strip)).toHaveLength(4);
  });

  it('stands as exactly at ten million as at 0', () => {
    const far = borderAt({ ...island, x: 10_000_100.5, z: -10_000_020 }, 0, sides());
    const here = walls({ x: 60.3, y: 64, z: -20.7 }, 20), there = walls({ x: 10_000_060.3, y: 64, z: -10_000_020.7 }, 20, far);
    here.forEach((w, i) => { for (const k of ['x', 'z', 'u'] as const) w[k].forEach((v, j) => expect(there[i][k][j]).toBeCloseTo(v, 5)); });
  });

  it('has stripes of its own without the version\'s picture', () => {
    expect(new Set(stripes().filter((_, i) => i % 4 === 3))).toEqual(new Set([190, 60]));
  });

  it('costs no call to the GPU without a border and far from one', () => {
    const calls: string[] = [], gl = new Proxy(nothing(), { get: (t, k) => { calls.push(String(k)); return t[k]; } });
    let border: BorderInfo | null = null;
    const wall = new BorderWall(gl, () => border, () => 40), f = { tick: 0, partial: 0, mode: 'fp', self: {}, serverNow: 0, cam: { x: 100, y: 64, z: -20 }, env: { look: { profile: profileOf('26.4.1') } } } as unknown as Frame;
    calls.length = 0;
    wall.draw(f);
    border = island;
    wall.draw(f);
    expect(calls).toEqual([]);
    f.cam.x = 60;
    wall.draw(f);
    expect(calls).toContain('drawArrays');
  });
});

describe('the warning', () => {
  it('comes with the distance, or the time a moving one needs', () => {
    const still = borderAt(island, 0, sides()), moving = borderAt(closing, 1000, sides());
    expect([60, 54.5, 51.5, 50.5, 40].map(x => +warning(island, still, x, -20, true).toFixed(2))).toEqual([0, 0.2, 0.8, 1, 1]);
    // a block a tick: 15 ticks are 15 blocks, 15 seconds are more than the 60 it still has to go
    expect([warning(closing, moving, 65.5, -20, true), warning(closing, moving, 58, -20, true)]).toEqual([0, 0.5]);
    expect(warning(closing, moving, 80.5, -20, false)).toBeCloseTo(0.5);
  });

  it('counts from the side that the server\'s limit cut, and the way from the whole width', () => {
    const cut = { ...island, size: 59_999_968, max: 1000 };
    expect(warning(cut, borderAt(cut, 0, sides()), 999, 0, true)).toBeCloseTo(0.8);
    // from 10000 to 9940: 60 to go, as without the limit
    const c = { ...closing, x: 0, z: 0, size: 10_000, to: 9940, max: 1000 };
    expect(warning(c, borderAt(c, 1000, sides()), 970, 0, false)).toBeCloseTo(0.5);
  });

  it('makes the corners red', () => {
    expect(cornerInk(0.4, 0, 'modern')).toEqual([0.4, 0.4]);
    expect(cornerInk(0.4, 0.5, 'modern')).toEqual([0.2, 0.7]);
    expect(cornerInk(0.4, 0.5, 'legacy')).toEqual([0, 0.5]);
  });
});

it('the map has its outline, also when it is far larger than the map', () => {
  vi.useFakeTimers();
  browser();
  const map = new MapPanel({ link: { info: { biomes: [] } as never, heights: new Map(), ask: async () => null }, book: () => ({}) as never, people: () => [], resized: () => undefined });
  const rects: number[][] = [], ink = new Proxy({ canvas: { width: 200, height: 200 }, strokeRect: (...r: number[]) => { rects.push(r); } } as Record<PropertyKey, unknown>, { get: (t, k) => t[k] ?? nothing(), set: () => true });
  (map.corner as unknown as { getContext: () => unknown }).getContext = () => ink;
  const at = (border: BorderInfo | null, now: number) => { rects.length = 0; map.update({ now, bot: { x: 100.5, y: 64, z: -20, yaw: 0, pitch: 0 }, cam: null, view: 8, below: 0, border: border && borderAt(border, 0, sides()) }); return rects.map(r => r.join()); };
  // two pixels a block, a dark line below the coloured one
  expect(at({ ...island, size: 40 }, 1000)).toEqual(['60,60,80,80', '60,60,80,80']);
  expect(at({ ...island, size: 4e7 }, 2000)[0]).toBe('-8,-8,216,216');
  expect(at(null, 3000)).toEqual([]);
  vi.useRealTimers(); vi.unstubAllGlobals();
});
