/** What the terrain keeps and lets go of (render/terrain.ts), with a GL that takes everything and draws nothing. */
import { describe, expect, it } from 'vitest';
import type { BlockTextures } from '../src/render/blocktextures.js';
import type { Device } from '../src/render/device.js';
import type { Frame } from '../src/render/frame.js';
import type { Lightmap } from '../src/render/lightmap.js';
import { Terrain } from '../src/render/terrain.js';
import { SectionList, Visibility } from '../src/render/visibility.js';
import { ALL_LINKS } from '../src/world/connectivity.js';
import { HEAD } from '../src/world/schedule.js';

/** Every property is a number and every call gives an object. */
const gl = new Proxy({}, { get: (_t, k) => (typeof k === 'string' && /^[A-Z_0-9]+$/.test(k) ? 1 : () => ({})) }) as unknown as WebGL2RenderingContext;
const nothing = new Proxy({ glsl: '' }, { get: (t, k) => (k in t ? t.glsl : () => undefined) });
const QUADS = 100, MESH = QUADS * 64;

/** A world of 5 x 5 columns with one section each at y 0: the one at `closed` is sealed off by rock around it. */
function setUp(keep: number): { terrain: Terrain; forgotten: string[]; frame(now: number, x?: number): void; mesh(cx: number, version?: number): void; has(cx: number): boolean } {
  const visibility = new Visibility(), forgotten: string[] = [];
  const terrain = new Terrain({ gl, multiDraw: null, maxLayers: 256 } as unknown as Device, nothing as unknown as BlockTextures, nothing as unknown as Lightmap, visibility, { opaqueAt: () => false }, {
    recycle: () => undefined, want: () => undefined, again: () => undefined, keep,
    forget: (list) => { for (let i = 0; i < list.length; i += 3) forgotten.push(`${list[i]},${list[i + 1]},${list[i + 2]}`); },
  });
  terrain.configure(0, 1);
  // a row of sections along x: rock at 2 and beyond lets nothing through
  for (let cx = 0; cx < 5; cx++) for (let cz = -1; cz <= 1; cz++) visibility.links(cx, cz, Uint16Array.of(cx >= 2 ? 0 : ALL_LINKS), Uint8Array.of(1));
  return {
    terrain, forgotten,
    frame(now, x = 8) {
      terrain.prepare({
        now, tick: 0, self: {}, cam: { x, y: 8, z: 8, yaw: 0, pitch: 0 }, planes: new Float32Array(24).map((_, i) => (i % 4 === 3 ? 1 : 0)), env: { air: { reach: 200 } }, visible: new SectionList(),
      } as unknown as Frame);
    },
    mesh(cx, version = 1) {
      const heads = new Int32Array(HEAD);
      heads.set([cx, 0, 0, version, 0, QUADS, 0, 0, -1, 0, 0]);
      terrain.meshes({ words: new Uint32Array(QUADS * 16).buffer, heads, count: 1 });
    },
    has: (cx) => (terrain as unknown as { arena: { mesh(cx: number, sy: number, cz: number): unknown } }).arena.mesh(cx, 0, 0) !== null,
  };
}

describe('meshes nobody can see', () => {
  it('stay while there is room, and go when there is not, but never what can be seen', () => {
    for (const [keep, gone] of [[10 * MESH, []], [3 * MESH, ['3,0,0']], [0, ['3,0,0', '4,0,0']]] as Array<[number, string[]]>) {
      const w = setUp(keep), t0 = performance.now();
      for (const cx of [0, 1, 2, 3]) w.mesh(cx);
      if (gone.length !== 1) w.mesh(4);
      w.frame(t0 + 2000);
      expect(w.forgotten).toEqual([]); // not at once
      w.frame(t0 + 13_000);
      expect(w.forgotten.sort()).toEqual(gone);
      expect([0, 1, 2].map(w.has)).toEqual([true, true, true]);
    }
  });

  it('that are let go do not come back as ghosts, only when they can be seen again', () => {
    const w = setUp(0), t0 = performance.now();
    for (const cx of [0, 3]) w.mesh(cx);
    w.frame(t0);
    w.frame(t0 + 13_000);
    expect([w.forgotten, w.has(3)]).toEqual([['3,0,0'], false]);
    w.mesh(3, 2); // under way when it was let go
    expect(w.has(3)).toBe(false);
    // the worker hears of it: it may be one it has made since, for a camera that has gone on
    expect(w.forgotten).toEqual(['3,0,0', '3,0,0']);
    w.frame(t0 + 14_000, 3 * 16 + 8); // the camera is there now
    w.mesh(3, 3);
    expect(w.has(3)).toBe(true);
  });

  it('go when they are farther away than the view distance that was chosen, although a line reaches them', () => {
    const w = setUp(0), t0 = performance.now();
    w.terrain.visibility.farthest = 0; // and a section and a half around the camera
    for (const cx of [0, 1, 2]) w.mesh(cx);
    w.frame(t0);
    w.frame(t0 + 13_000);
    expect(w.forgotten).toEqual(['2,0,0']);
    w.terrain.visibility.farthest = Infinity;
    w.mesh(2, 2);
    expect([0, 1, 2].map(w.has)).toEqual([true, true, true]);
  });

  it('stay when the graph is off: then everything is wanted', () => {
    const w = setUp(0), t0 = performance.now();
    w.terrain.visibility.graph = false;
    for (const cx of [0, 3]) w.mesh(cx);
    w.frame(t0);
    w.frame(t0 + 13_000);
    expect([w.forgotten, w.has(3)]).toEqual([[], true]);
  });
});
