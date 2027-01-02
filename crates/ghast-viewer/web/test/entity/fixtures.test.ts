/** Blocks that are models, as they come and go (fixtures.ts). */
import { describe, expect, it } from 'vitest';
import { Fixtures } from '../../src/render/entity/fixtures.js';
import type { WorldInfo } from '../../src/shared/protocol2.js';

const none = undefined as never, BELL = 1;

describe('living blocks', () => {
  it('a bell that is struck rings, and one whose column went leaves nothing behind', () => {
    const entityBlocks = new Map<string, Uint32Array>(), site = { info: { minY: -64, height: 384 } as WorldInfo, entityBlocks, tiles: new Map(), tilesVersion: 0, ask: () => Promise.resolve(null) };
    const f = new Fixtures(none, { info: () => ({ entity: 'bell' }) } as never, none, () => null, none, none, none, site, 26, none, () => []);
    // (too far away to be drawn)
    const look = (): void => f.draw({ x: 0, y: 0, z: 0, yaw: 0, pitch: 0 }, 0, new Float32Array(24), () => true);
    /** Everything it has by a key. */
    const held = (): number => Object.values(f).reduce((n: number, v) => n + (v instanceof Map ? v.size : 0), 0);
    let ringing: { at: number } | null = null;
    for (let cx = 100; cx < 150; cx++) {
      const x = cx * 16 + 3, y = -64 + 2 * 16 + 5, z = 7;
      entityBlocks.set(`${cx},2,0`, Uint32Array.of(5 << 8 | 7 << 4 | 3, BELL));
      look();
      f.event(x, y, z, 1, 2);
      ringing = (f as unknown as { sections: Map<string, { blocks: Array<{ life: { at: number } }> }> }).sections.get(`${cx},2,0`)!.blocks[0].life;
      expect(ringing.at).toBe(0);
      entityBlocks.clear();
      look();
    }
    expect(held()).toBe(0);
  });
});

describe('chests up to 1.12.2, where only their neighbours say what is a double one', () => {
  const CHEST = 54 << 4 | 2, TRAPPED = 146 << 4 | 2, ENDER = 130 << 4 | 2;
  function scene() {
    const entityBlocks = new Map<string, Uint32Array>(), site = { info: { minY: 0, height: 256 } as WorldInfo, entityBlocks, tiles: new Map(), tilesVersion: 0, ask: () => Promise.resolve(null) };
    const facts = { legacy: true, info: () => ({ entity: 'chest' }), name: (s: number) => ({ 54: 'chest', 146: 'trapped_chest' })[s >> 4] ?? 'ender_chest', facing: (s: number) => s & 7 };
    const drawn: string[] = [], made = { n: 0, open: 0 }, batch = { matrices: new Float32Array(1 << 12), room: () => 0, at: () => 0, plain: () => {}, putBlocks: (type: string) => { drawn.push(type); } };
    const specials = { chest: (c: { at(m: unknown): number; putBlocks(...a: unknown[]): void }, m: unknown, _material: string, type: string, open: number) => { made.n++; made.open = open; c.putBlocks(type, c.at(m), 0, 0); } };
    const f = new Fixtures(batch as never, facts as never, specials as never, () => null, none, none, none, site, 8, none, () => []);
    /** A section with these chests: x, z in the world and the state. */
    const put = (cx: number, ...chests: Array<[x: number, z: number, state?: number]>): void => { entityBlocks.set(`${cx},0,0`, Uint32Array.from(chests.flatMap(([x, z, s = CHEST]) => [x & 15 | z << 4 | 5 << 8, s]))); };
    const look = (): string => { drawn.length = 0; f.draw({ x: 8, y: 5, z: 8, yaw: 0, pitch: 0 }, 0, new Float32Array(24), () => true); return drawn.sort().join(); };
    return { f, put, look, made, entityBlocks, site };
  }

  it('become a pair and single ones again as the one beside them comes and goes', () => {
    for (const [dx, dz] of [[1, 0], [-1, 0], [0, 1], [0, -1]] as const) {
      const { put, look } = scene(), a: [number, number] = [5, 5], b: [number, number] = [5 + dx, 5 + dz];
      put(0, a);
      expect(look()).toBe('single');
      put(0, a, b);
      expect([look(), look()]).toEqual(['double', 'double']);
      put(0, a);
      expect(look()).toBe('single');
      put(0, a, b);
      look();
      put(0, b);
      expect(look()).toBe('single');
    }
  });

  it('are a pair across the border of two sections, whichever comes first', () => {
    for (const first of [0, 1]) {
      const { put, look, entityBlocks } = scene(), load = (cx: number): void => put(cx, cx ? [16, 5] : [15, 5]);
      load(first);
      expect(look()).toBe('single');
      load(1 - first);
      expect(look()).toBe('double');
      entityBlocks.delete(`${1 - first},0,0`);
      expect(look()).toBe('single');
    }
  });

  it('are no pair with another kind, and are not worked out again for nothing', () => {
    const { put, look, made, site } = scene();
    put(0, [5, 5], [6, 5, TRAPPED], [5, 6, ENDER], [6, 6, ENDER], [10, 5], [11, 5]);
    expect(look()).toBe('double,single,single,single,single');
    const { n } = made;
    look();
    // (a change elsewhere, and one of a block entity)
    put(1, [20, 5]);
    site.tilesVersion++;
    look();
    expect(made.n).toBe(n + 1);
  });

  it('open together', () => {
    // (the server opens one half, whichever was clicked; the half at 5 draws both)
    for (const x of [5, 6]) {
      const { f, put, look, made } = scene(), lids = new Map([[`${x},5,5`, { x, y: 5, z: 5, viewers: 1 }]]);
      put(0, [5, 5], [6, 5]);
      expect([look(), made.open]).toEqual(['double', 0]);
      f.tick(lids);
      f.tick(lids);
      expect(look()).toBe('double');
      expect(made.open).toBeGreaterThan(0);
    }
  });
});
