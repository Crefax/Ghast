import { describe, expect, it } from 'vitest';
import { Light, Touched } from '../../src/world/light.js';
import { cellOf, type Store } from '../../src/world/store.js';
import { column, random, store, world, type Fixture } from './fixture.js';

const MIN_Y = -16, ROWS = 4, TOP = MIN_Y + ROWS * 16;

interface Lit { store: Store; light: Light; touched: Touched }

function lit(f: Fixture, sky: boolean, at: (x: number, y: number, z: number) => number, columns: Array<[number, number]>, family: 'modern' | 'legacy' = 'modern'): Lit {
  const s = store(f, MIN_Y, ROWS, sky, family, family === 'legacy' ? '1.12.2' : '26.4.1');
  const touched = new Touched(s), light = new Light(s, touched);
  for (const [cx, cz] of columns) light.add(s.load(column(cx, cz, MIN_Y, ROWS, at)));
  touched.drain(() => {});
  return { store: s, light, touched };
}

function edit(w: Lit, x: number, y: number, z: number, native: number): void {
  const s = w.store.section(x, y, z), cell = cellOf(x, y - MIN_Y, z), state = w.store.states.id(native);
  const before = w.store.set(s, cell, state);
  if (before === state) return;
  w.touched.mark(s, cell);
  w.light.change(s, cell, before, state);
}

/** Every light value of every loaded cell that differs, as text. */
function differences(a: Store, b: Store, columns: Array<[number, number]>): string[] {
  const out: string[] = [];
  for (const [cx, cz] of columns) for (let y = MIN_Y; y < TOP; y++) for (let z = cz * 16; z < cz * 16 + 16; z++) for (let x = cx * 16; x < cx * 16 + 16; x++) {
    const p = a.lightAt(x, y, z), q = b.lightAt(x, y, z);
    if (p !== q && out.length < 5) out.push(`${x},${y},${z}: ${p.toString(16)} instead of ${q.toString(16)}`);
  }
  return out;
}

const SQUARE: Array<[number, number]> = [[0, 0], [1, 0], [0, 1], [1, 1], [-1, 0], [0, -1]];

describe('light of a new world', () => {
  const f = world(), { stone, torch, water, oak_leaves: leaves, slab, glowstone } = f.id;

  it('goes down in full until something dims it', () => {
    const { store: s } = lit(f, true, (_x, y) => (y < 0 ? stone : y === 10 ? leaves : y === 4 ? water : 0), SQUARE);
    expect(s.lightAt(5, 40, 5)).toBe(0xf0);
    expect(s.lightAt(5, 11, 5)).toBe(0xf0);
    expect(s.lightAt(5, 10, 5)).toBe(0xe0);
    expect(s.lightAt(5, 9, 5)).toBe(0xd0);
    expect(s.lightAt(5, 5, 5)).toBe(0x90);
    expect(s.lightAt(5, 4, 5)).toBe(0x80);
    expect(s.lightAt(5, -1, 5)).toBe(0);
  });

  it('is dark without a sky', () => {
    const { store: s } = lit(f, false, (x, y, z) => (x === 3 && y === 3 && z === 3 ? torch : 0), SQUARE);
    expect(s.lightAt(3, 3, 3)).toBe(14);
    expect(s.lightAt(6, 5, 2)).toBe(14 - 6);
    expect(s.lightAt(3, 3, -5)).toBe(14 - 8);
    expect(s.lightAt(3, 30, 3)).toBe(0);
  });

  it('is stopped by half blocks only on their closed sides', () => {
    // a chamber in rock: a row of lower slabs, a torch above one, another cell beside it
    const at = (x: number, y: number, z: number): number => (y === 1 && z === 4 && x >= 4 && x <= 6 ? (x === 5 ? slab : x === 4 ? torch : 0) : y === 0 && z === 4 && x === 5 ? 0 : stone);
    const { store: s } = lit(f, true, at, SQUARE);
    expect(s.lightAt(5, 1, 4)).toBe(13); // over the lower half
    expect(s.lightAt(6, 1, 4)).toBe(12);
    expect(s.lightAt(5, 0, 4)).toBe(0); // not through its floor
  });

  it('lets light into glowing solid blocks before 1.13 only', () => {
    const at = (x: number, y: number, z: number): number => (y === 1 && z === 4 && x >= 3 && x <= 6 ? (x === 3 ? glowstone : 0) : stone);
    expect(lit(f, true, at, SQUARE).store.lightAt(6, 1, 4)).toBe(12);
    const both = (x: number, y: number, z: number): number => (y === 1 && z === 4 && x >= 3 && x <= 6 ? (x === 3 ? torch : x === 4 ? glowstone : 0) : stone);
    expect(lit(f, true, both, SQUARE, 'legacy').store.lightAt(3, 1, 4)).toBe(14);
  });

  it('does not depend on the order the columns arrive in', () => {
    const at = terrain(f, 11);
    const a = lit(f, true, at, SQUARE), b = lit(f, true, at, [...SQUARE].reverse());
    expect(differences(a.store, b.store, SQUARE)).toEqual([]);
  });
});

/** Rock with holes, slabs, water, leaves and lights in it. */
function terrain(f: Fixture, seed: number): (x: number, y: number, z: number) => number {
  const r = random(seed), size = 64, cells = new Uint16Array(size * size * 64);
  const { stone, torch, water, oak_leaves: leaves, slab, glowstone, glass, wet_slab: wetSlab } = f.id;
  for (let i = 0; i < cells.length; i++) {
    const y = Math.floor(i / (size * size)) + MIN_Y, k = r(100);
    cells[i] = y > 24 ? 0 : k < 45 ? stone : k < 49 ? slab : k < 52 ? slab + 1 : k < 55 ? water : k < 58 ? leaves : k < 59 ? torch : k < 60 ? glowstone : k < 62 ? glass : k < 64 ? wetSlab + r(2) : 0;
  }
  return (x, y, z) => (y >= TOP ? 0 : cells[(x + 16) + size * ((z + 16) + size * (y - MIN_Y))]);
}

describe('light after edits', () => {
  const f = world(), kinds = Object.values(f.id).filter(n => n !== f.id.chest).concat(f.id.slab + 1, f.id.wet_slab + 1, f.id.water + 3);
  for (const [name, sky, family] of [['with a sky', true, 'modern'], ['without a sky', false, 'modern'], ['before 1.13', true, 'legacy']] as const) {
    it(`equals the light of a world built that way (${name})`, () => {
      const at = terrain(f, 5), r = random(77), w = lit(f, sky, at, SQUARE, family), changed = new Map<string, number>();
      for (let round = 0; round < 12; round++) {
        for (let i = 0; i < 60; i++) {
          const [cx, cz] = SQUARE[r(SQUARE.length)], x = cx * 16 + r(16), y = MIN_Y + r(ROWS * 16), z = cz * 16 + r(16);
          // most edits open or close something
          const n = r(3) ? (r(2) ? 0 : f.id.stone) : kinds[r(kinds.length)];
          edit(w, x, y, z, n);
          changed.set(`${x},${y},${z}`, n);
        }
        const fresh = lit(f, sky, (x, y, z) => changed.get(`${x},${y},${z}`) ?? at(x, y, z), SQUARE, family);
        expect(differences(w.store, fresh.store, SQUARE)).toEqual([]);
      }
    });
  }

  it('is taken back when a column is replaced', () => {
    const at = terrain(f, 8), w = lit(f, true, at, SQUARE), other = terrain(f, 9);
    const slot = w.store.column(0, 0);
    w.light.withdraw(slot);
    w.light.add(w.store.load(column(0, 0, MIN_Y, ROWS, other)));
    const fresh = lit(f, true, (x, y, z) => (x >> 4 === 0 && z >> 4 === 0 ? other : at)(x, y, z), SQUARE);
    expect(differences(w.store, fresh.store, SQUARE)).toEqual([]);
  });

  it('names exactly the sections that show a changed cell', () => {
    const at = terrain(f, 21), w = lit(f, true, at, SQUARE), r = random(3);
    for (let i = 0; i < 150; i++) {
      const [cx, cz] = SQUARE[r(SQUARE.length)], x = cx * 16 + r(16), y = MIN_Y + r(ROWS * 16), z = cz * 16 + r(16);
      const before = w.store.light.map(l => l.slice());
      edit(w, x, y, z, r(2) ? 0 : kinds[r(kinds.length)]);
      const named = new Set<number>(), expected = new Set<number>();
      w.touched.drain(s => named.add(s));
      const near = (bx: number, by: number, bz: number): void => {
        for (let dy = -1; dy <= 1; dy++) for (let dz = -1; dz <= 1; dz++) for (let dx = -1; dx <= 1; dx++) {
          const s = w.store.section(bx + dx, by + dy, bz + dz);
          if (s >= 0) expected.add(s);
        }
      };
      let moved = false;
      for (let s = 0; s < before.length; s++) for (let c = 0; c < 4096; c++) if (before[s][c] !== w.store.light[s][c]) {
        const slot = Math.floor(s / ROWS);
        near(w.store.cx[slot] * 16 + (c & 15), MIN_Y + s % ROWS * 16 + (c >> 8), w.store.cz[slot] * 16 + (c >> 4 & 15));
        moved = true;
      }
      // the block itself counts too; cells that went dark and came back may name a section more
      if (moved || named.size) near(x, y, z);
      for (const s of expected) expect(named.has(s)).toBe(true);
      expect(named.size - expected.size).toBeLessThanOrEqual(8);
    }
  });
});
