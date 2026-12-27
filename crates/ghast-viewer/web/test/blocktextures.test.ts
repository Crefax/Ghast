/** How block textures are shared out to texture arrays and what an animation shows (render/blocktextures.ts), and the light colours (render/lightmap.ts). */
import { describe, expect, it } from 'vitest';
import { frameAt, plan } from '../src/render/blocktextures.js';
import { plainLight } from '../src/render/lightmap.js';
import type { Env } from '../src/render/env.js';

type Texture = Parameters<typeof plan>[0][number];
const still = (size = 16): Texture => ({ size }), moving = (size = 16): Texture => ({ size, frames: [[0, 2], [1, 2]] });

describe('pages', () => {
  it('have one size each and the animated textures first', () => {
    const list = [still(), moving(32), still(32), moving(), still(), still(64), moving()], { pages, shift, numbers } = plan(list, 2048);
    expect(shift).toBe(11);
    expect(pages).toEqual([{ size: 16, layers: 4, animated: 2 }, { size: 32, layers: 2, animated: 1 }, { size: 64, layers: 1, animated: 0 }]);
    expect([...numbers]).toEqual([2, 1 << 11, (1 << 11) + 1, 0, 3, 2 << 11, 1]);
  });

  it('are several per size where a GPU has few layers', () => {
    const list = [...Array.from({ length: 1276 }, () => still()), ...Array.from({ length: 47 }, () => still(32)), still(64), ...Array.from({ length: 54 }, () => moving())];
    for (const [layers, pages] of [[256, 8], [300, 8], [512, 5], [2048, 3], [16384, 3]]) {
      const p = plan(list, layers);
      expect(p.pages.length).toBe(pages);
      expect(Math.max(...p.pages.map(q => q.layers))).toBeLessThanOrEqual(layers);
      expect(new Set(p.numbers).size).toBe(list.length);
      expect(Math.max(...p.numbers)).toBeLessThan(8192); // the bits a vertex has for it
      list.forEach((t, i) => expect(p.pages[p.numbers[i] >> p.shift].size).toBe(t.size));
    }
    expect(() => plan(Array.from({ length: 9000 }, () => still()), 256)).toThrow(/do not fit/);
  });
});

describe('animations', () => {
  it('play their frames in a loop, each for its time', () => {
    const t = { frames: [[3, 2], [0, 1], [3, 1]] as Array<[number, number]> };
    expect(Array.from({ length: 9 }, (_, tick) => frameAt(t, tick).frame)).toEqual([3, 3, 0, 3, 3, 3, 0, 3, 3]);
    expect(frameAt(t, 1).mix).toBe(0);
    expect(frameAt(t, -1).frame).toBe(3);
    expect(frameAt(t, 4_000_000_002).frame).toBe(0);
  });

  it('blend into the next frame when they say so', () => {
    const t = { frames: [[0, 4], [1, 4]] as Array<[number, number]>, interpolate: true as const };
    expect([0, 1, 3, 4, 7].map(tick => frameAt(t, tick))).toEqual([
      { frame: 0, next: 1, mix: 0 }, { frame: 0, next: 1, mix: 0.25 }, { frame: 0, next: 1, mix: 0.75 }, { frame: 1, next: 0, mix: 0 }, { frame: 1, next: 0, mix: 0.75 },
    ]);
  });
});

describe('light colours', () => {
  const colors = (daylight: number, gamma: number): ((sky: number, block: number) => number[]) => {
    const out = new Uint8Array(1024);
    plainLight(out, { env: { daylight, gamma } as Env, tick: 0 });
    return (sky, block) => [...out.subarray((sky * 16 + block) * 4, (sky * 16 + block) * 4 + 4)];
  };

  it('are white under the open sky by day, warm at a torch, never black', () => {
    const day = colors(1, 0);
    expect(day(15, 0)).toEqual([255, 255, 255, 255]);
    const [r, g, b] = day(0, 14);
    expect(r).toBeGreaterThan(g); expect(g).toBeGreaterThan(b);
    expect(day(0, 0)).toEqual([11, 11, 11, 255]);
  });

  it('grow with either level, less at night, and lift the dark with the brightness setting', () => {
    const night = colors(0.2, 0), day = colors(1, 0), bright = colors(0.2, 1);
    for (let l = 1; l < 16; l++) { expect(day(l, 0)[0]).toBeGreaterThanOrEqual(day(l - 1, 0)[0]); expect(day(0, l)[1]).toBeGreaterThanOrEqual(day(0, l - 1)[1]); }
    expect(night(15, 0)[0]).toBeLessThan(day(15, 0)[0] / 2);
    expect(bright(4, 0)[0]).toBeGreaterThan(night(4, 0)[0]);
  });
});
