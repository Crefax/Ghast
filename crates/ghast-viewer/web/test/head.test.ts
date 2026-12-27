/** The block over the eyes and powder snow around the camera (render/head.ts). */
import { describe, expect, it } from 'vitest';
import { Covers, Head, type Site } from '../src/render/head.js';
import { StateFlag, type BlocksFile, type Family, type StateTable } from '../src/shared/data.js';

/** One state per block, its texture named like it. */
const NAMES = ['air', 'stone', 'glass', 'oak_leaves', 'powder_snow', 'oak_slab', 'beacon', 'spruce_grate', 'glazed_terracotta', 'leaves2'];
const FULL = new Set(['stone', 'glass', 'oak_leaves', 'beacon', 'spruce_grate', 'glazed_terracotta', 'leaves2']);
const covers = (family: Family = 'modern'): Covers => {
  const n = NAMES.length, zero = (): Uint16Array => new Uint16Array(n), visual = Uint16Array.from(NAMES, (_, i) => i);
  const blocks = {
    blocks: NAMES.map((name, i) => ({ name, first: i, count: 1 })), textures: NAMES.map(name => ({ name: `block/${name}` })),
    visuals: NAMES.map((_, i) => [i]), refs: NAMES.map((_, i) => ({ model: i })), models: NAMES.map((_, i) => ({ particle: i, elements: [] })),
  } as unknown as BlocksFile;
  const table: StateTable = { count: n, visual, own: zero(), cover: zero(), groups: zero(), outline: zero(), flags: Uint16Array.from(NAMES, name => (name === 'air' ? StateFlag.Air : FULL.has(name) ? StateFlag.FullCollision : 0)), light: new Uint8Array(n), fluid: new Uint8Array(n) };
  return new Covers(blocks, table, family);
};

/** A world by its blocks' names, and what was asked of it. */
const world = (at: (x: number, y: number, z: number) => string) => {
  const asked: number[][] = [];
  const site: Site = { box: { outlineOf: (x, y, z) => (at(x, y, z) === 'air' ? [] : [0]) }, link: { ask: async (p) => { asked.push([...p]); return { states: Uint32Array.from({ length: p.length / 3 }, (_, i) => NAMES.indexOf(at(p[i * 3], p[i * 3 + 1], p[i * 3 + 2]))) }; } } };
  return { asked, site };
};
const answered = (): Promise<void> => new Promise(r => { setTimeout(r); });

describe('what a block does to eyes in it', () => {
  it('full blocks cover them, those one sees through do not', () => {
    const at = (c: Covers) => NAMES.filter((_, i) => c.textureOf(i));
    expect(at(covers())).toEqual(['stone', 'beacon', 'glazed_terracotta']);
    expect(at(covers('legacy'))).toEqual(['stone', 'glazed_terracotta']);
    expect([covers().textureOf(1), covers().textureOf(99), covers().isSnow(4), covers().isSnow(1)]).toEqual(['block/stone', '', true, false]);
  });
});

describe('Head', () => {
  it('has the block beside the eyes, as far as the version looks', async () => {
    const w = world(x => (x < 0 ? 'stone' : 'air')), eyes = { x: 0.1, y: 1.62, z: 0.5 };
    const seen = async (family: Family) => { const h = new Head(); h.use(covers(family), w.site); h.update(1, eyes, eyes, family); await answered(); return h.texture; };
    expect([await seen('classic'), await seen('modern')]).toEqual(['block/stone', '']);
    expect(w.asked).toEqual([[0, 1, 0, -1, 1, 0]]); // each place once, and nothing where there is only air
  });

  it('asks again when the eyes are somewhere else or after a while, and not without need', async () => {
    let name = 'stone';
    const w = world((_x, y) => (y >= 1 && y < 3 ? name : 'air')), h = new Head(), at = async (tick: number, y: number) => { const p = { x: 0.5, y, z: 0.5 }; h.update(tick, p, p, 'modern'); h.update(tick, p, p, 'modern'); await answered(); return h.texture; };
    h.use(covers(), w.site);
    expect([await at(1, 1.5), await at(2, 1.5), w.asked.length]).toEqual(['block/stone', 'block/stone', 1]);
    expect([await at(3, 2.5), w.asked.length]).toEqual(['block/stone', 2]);
    name = 'glass';
    expect([await at(5, 2.5), await at(13, 2.5), w.asked.length]).toEqual(['block/stone', '', 3]);
    name = 'stone';
    expect([await at(23, 2.5), await at(24, 5.5), w.asked.length]).toEqual(['block/stone', '', 4]);
  });

  it('knows powder snow around the camera, without eyes too, and forgets it with the version', async () => {
    const w = world(() => 'powder_snow'), h = new Head(), p = { x: 0, y: 0, z: 0 };
    h.use(covers(), w.site);
    h.update(1, p, null, 'modern');
    await answered();
    expect([h.snow, h.texture]).toEqual([true, '']);
    h.use(null, null);
    expect(h.snow).toBe(false);
  });
});
