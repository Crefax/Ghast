import { describe, expect, it } from 'vitest';
import { StateFlag, type BlockModel, type ModelRef, type StateTable } from '../../src/shared/data.js';
import { Corners } from '../../src/world/ao.js';
import { bakeModel } from '../../src/world/bake.js';
import { DX, DY, DZ, PAD_CELLS, padIndex, PY, STEP } from '../../src/world/geometry.js';
import { Light, Touched } from '../../src/world/light.js';
import { Mesher, NETHER_SHADES, type SectionMesh } from '../../src/world/mesher.js';
import { Pad } from '../../src/world/pad.js';
import { farToNear, quadCentres } from '../../src/world/sort.js';
import { readStateTable, rulesOf, States } from '../../src/world/states.js';
import type { Store } from '../../src/world/store.js';
import { BiomeColors, Tints } from '../../src/world/tint.js';
import { readVertex, sectionInRegion, type VertexView } from '../../src/world/vertex.js';
import { box, column, cube, random, store, world, type Fixture } from './fixture.js';

type At = (x: number, y: number, z: number) => number;
const GREEN = 0x40c020, BIOMES = [{ name: 'plains', temperature: 1, downfall: 1, water: 0x3050f0, grass: GREEN, foliage: 0x208030 }];

export interface Scene { store: Store; mesher: Mesher; mesh(cx?: number, sy?: number, cz?: number): SectionMesh }

export function scene(f: Fixture, at: At, { rows = 2, minY = 0, family = 'modern' as 'modern' | 'classic' | 'legacy', id = '26.4.1', sky = true, columns = 1 } = {}): Scene {
  const s = store(f, minY, rows, sky, family, id), light = new Light(s, new Touched(s));
  for (let cz = -columns; cz <= columns; cz++) for (let cx = -columns; cx <= columns; cx++) light.add(s.load(column(cx, cz, minY, rows, at)));
  const mesher = new Mesher(s.states, new Tints(s, new BiomeColors(BIOMES, new Uint8Array(0))), null), pad = new Pad(s.states);
  return { store: s, mesher, mesh(cx = 0, sy = 0, cz = 0) { pad.fill(s, s.column(cx, cz) * rows + sy); return mesher.mesh(pad); } };
}

const quadsOf = (words: Uint32Array): VertexView[][] => Array.from({ length: words.length / 16 }, (_, q) => [0, 1, 2, 3].map(v => readVertex(words, q * 4 + v)));
const all = (m: SectionMesh): VertexView[][] => m.passes.flatMap(quadsOf);
/** Direction a quad looks in, from its corners. */
function facing(q: VertexView[]): number {
  const a = [q[1].x - q[0].x, q[1].y - q[0].y, q[1].z - q[0].z], b = [q[2].x - q[0].x, q[2].y - q[0].y, q[2].z - q[0].z];
  const n = [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
  return [0, 1, 2, 3, 4, 5].sort((p, r) => n[0] * (DX[r] - DX[p]) + n[1] * (DY[r] - DY[p]) + n[2] * (DZ[r] - DZ[p]))[0];
}

describe('baked models', () => {
  const bake = (m: BlockModel, ref: Partial<ModelRef> = {}) => bakeModel(m, { model: 0, ...ref });
  const numbered: BlockModel = { elements: [box([0, 0, 0], [16, 16, 16], 0)] };
  (['down', 'up', 'north', 'south', 'west', 'east'] as const).forEach((d, i) => { numbered.elements[0].faces[d]!.tex = i; });

  it('turn faces and culling with the variant', () => {
    const where = (ref: Partial<ModelRef>) => Object.fromEntries(bake(numbered, ref).map(q => [q.texture, q.dir]));
    expect(where({})).toEqual({ 0: 0, 1: 1, 2: 2, 3: 3, 4: 4, 5: 5 });
    expect(where({ x: 90 })).toMatchObject({ 2: 0, 1: 2 }); // north looks down, up looks north
    expect(where({ y: 90 })).toMatchObject({ 2: 5, 5: 3, 1: 1 }); // north looks east
    expect(where({ z: 90 })).toMatchObject({ 1: 5, 5: 0 }); // up looks east
    for (const ref of [{ x: 90 }, { y: 270 }, { z: 180 }, { x: 270, y: 90 }] as Array<Partial<ModelRef>>) for (const q of bake(numbered, ref)) expect(q.cull).toBe(q.dir);
  });

  it('keep the texture in place with uvlock, whatever the turn', () => {
    const slab: BlockModel = { elements: [box([0, 0, 0], [16, 8, 16], 1), box([0, 8, 0], [8, 16, 16], 1)] };
    // where a texel of the unturned block's own texture lies on each side
    const placed = (q: { pos: number[][]; dir: number }, v: number): [number, number] => {
      const [x, y, z] = q.pos[v];
      return ([[x, 1 - z], [x, z], [1 - x, 1 - y], [x, 1 - y], [z, 1 - y], [1 - z, 1 - y]] as Array<[number, number]>)[q.dir];
    };
    for (const x of [undefined, 90, 180, 270] as const) for (const y of [undefined, 90, 180, 270] as const) for (const z of [undefined, 90] as const) {
      for (const q of bake(slab, { x, y, z, uvlock: true })) for (let v = 0; v < 4; v++) {
        const [u, w] = placed(q, v);
        expect(q.uv[v][0]).toBeCloseTo(u, 6);
        expect(q.uv[v][1]).toBeCloseTo(w, 6);
      }
    }
  });

  it('turn elements about any axis, several in order, and stretch them when asked', () => {
    const plane = (angles: [number, number, number], rescale?: true): BlockModel => ({ elements: [{ from: [0, 0, 8], to: [16, 16, 8], rot: { origin: [8, 8, 8], angles, ...(rescale ? { rescale } : {}) }, faces: { south: { uv: [0, 0, 16, 16], tex: 0 } } }] });
    const [cross] = bake(plane([0, 45, 0], true));
    expect(Math.min(...cross.pos.map(p => p[0]))).toBeCloseTo(0, 6);
    expect(Math.max(...cross.pos.map(p => p[2]))).toBeCloseTo(1, 6);
    const [plain] = bake(plane([0, 45, 0]));
    expect(Math.max(...plain.pos.map(p => p[0]))).toBeCloseTo(0.5 + Math.SQRT1_2 / 2, 6);
    // about x first: south looks down (right-handed), then about y the quad only spins in its plane
    const [both] = bake(plane([90, 90, 0]));
    expect(both.dir).toBe(0);
    expect(both.uv[both.pos.findIndex(p => p[0] < 0.1 && p[2] < 0.1)]).toEqual(bake(plane([90, 0, 0]))[0].uv[bake(plane([90, 0, 0]))[0].pos.findIndex(p => p[0] > 0.9 && p[2] < 0.1)]);
  });

  it('rotate and mirror the texture on a face', () => {
    const m: BlockModel = { elements: [{ from: [0, 0, 0], to: [16, 16, 16], faces: { up: { uv: [0, 0, 16, 16], tex: 0, rot: 90 }, north: { uv: [16, 0, 0, 16], tex: 0 } } }] };
    const [north, up] = bake(m).sort((a, b) => b.dir - a.dir);
    // clockwise by a quarter: the texture's top left corner comes to the top right (east, north)
    expect(up.uv[up.pos.findIndex(p => p[0] === 1 && p[2] === 0)]).toEqual([0, 0]);
    expect(north.uv[north.pos.findIndex(p => p[0] === 1 && p[1] === 1)]).toEqual([1, 0]);
  });

  it('shade as another direction, glow and lie flat or not', () => {
    const e = box([2, 2, 2], [14, 14, 14], 0);
    const [q] = bake({ elements: [{ ...e, shadeAs: 'north', glow: 7 }] });
    expect(q).toMatchObject({ shade: 2, glow: 7, flat: true, outer: false, partial: true });
    expect(bake({ elements: [{ ...e, shade: false }] }).every(p => p.shade === 1)).toBe(true);
    expect(bake(cube(1)).every(p => p.outer && !p.partial)).toBe(true);
  });
});

describe('the mesher', () => {
  const f = world(), { stone, dirt, glass, oak_leaves: leaves, torch, slab, grass_block: grass, short_grass: plant, glowstone, moss, chest } = f.id;
  const alone = (n: number): At => (x, y, z) => (x === 5 && y === 6 && z === 7 ? n : 0);

  it('draws the six sides of a block, looking outwards', () => {
    const m = scene(f, alone(dirt)).mesh(), q = quadsOf(m.passes[0]);
    expect(m.passes.map(p => p.length)).toEqual([6 * 16, 0, 0]);
    expect(q.map(facing).sort()).toEqual([0, 1, 2, 3, 4, 5]);
    for (const v of q.flat()) {
      expect([5, 6]).toContain(v.x); expect([6, 7]).toContain(v.y); expect([7, 8]).toContain(v.z);
      expect(v).toMatchObject({ texture: 2, block: 0, noMips: false });
    }
    expect(q.find(p => facing(p) === 1)!.map(v => v.sky)).toEqual([15, 15, 15, 15]);
    expect(q.find(p => facing(p) === 0)!.map(v => v.sky)).toEqual([14.75, 14.75, 14.75, 14.75]);
    // brightness by side: 0.5, 1, 0.8 and 0.6
    expect(q.map(p => [facing(p), p[0].r]).sort((a, b) => a[0] - b[0]).map(p => p[1])).toEqual([127, 255, 204, 204, 153, 153]);
  });

  it('numbers sections in their region and takes the Nether\'s shades', () => {
    const s = scene(f, alone(dirt));
    s.mesher.setShades(NETHER_SHADES);
    const [q] = quadsOf(s.mesh().passes[0]);
    expect(q[0].section).toBe(0);
    expect(q[0].r).toBe(229);
    expect(sectionInRegion(-1, 5, 9)).toBe(7 | 1 << 3 | 1 << 6);
  });

  it('hides what is covered: rock in rock, glass in glass, halves in halves', () => {
    const pair = (a: number, b: number): At => (x, y, z) => (y === 6 && z === 7 ? (x === 5 ? a : x === 6 ? b : 0) : 0);
    const count = (a: number, b: number): number => all(scene(f, pair(a, b)).mesh()).length;
    expect(count(dirt, stone)).toBe(10);
    expect(count(glass, glass)).toBe(10);
    expect(count(glass, stone)).toBe(11); // the stone shows through the glass
    expect(count(leaves, leaves)).toBe(12);
    expect(count(slab, slab)).toBe(10);
    expect(count(slab, slab + 1)).toBe(12);
    expect(count(slab, stone)).toBe(11);
    expect(count(torch, stone)).toBe(12);
    expect(scene(f, () => stone).mesh().passes.map(p => p.length)).toEqual([0, 0, 0]);
  });

  it('leaves the walls out where nothing is loaded and below the world', () => {
    const s = scene(f, (_x, y) => (y < 4 ? stone : 0), { columns: 0 });
    expect(all(s.mesh()).map(facing).every(d => d === 1)).toBe(true);
    expect(all(s.mesh())).toHaveLength(256);
  });

  it('puts every layer in its pass', () => {
    const passes = (n: number): number[] => scene(f, alone(n)).mesh().passes.map(p => p.length / 16);
    expect(passes(glass)).toEqual([0, 6, 0]);
    expect(passes(grass)).toEqual([6, 6, 0]);
    expect(passes(f.id.water)).toEqual([0, 0, 1 + 1 + 1 + 8]); // the surface from both sides, the bottom, four sides twice
  });

  it('makes fast leaves solid and hollow', () => {
    const s = scene(f, (x, y, z) => (y === 6 && z === 7 && (x === 5 || x === 6) ? leaves : 0));
    s.store.states.setLeaves(false);
    expect(s.mesh().passes.map(p => p.length / 16)).toEqual([10, 0, 0]);
    s.store.states.setLeaves(true);
    expect(s.mesh().passes.map(p => p.length / 16)).toEqual([0, 12, 0]);
  });

  it('tints by biome, and only the faces that ask for it', () => {
    const m = scene(f, alone(grass)).mesh(), top = (words: Uint32Array) => quadsOf(words).find(q => facing(q) === 1)![0];
    expect([top(m.passes[0]).r, top(m.passes[0]).g, top(m.passes[0]).b]).toEqual([255, 255, 255]);
    expect([top(m.passes[1]).r, top(m.passes[1]).g, top(m.passes[1]).b]).toEqual([0x40, 0xc0, 0x20]);
  });

  it('gives glowing blocks and models without smooth light one light per face', () => {
    const t = all(scene(f, alone(torch), { sky: false }).mesh());
    expect(new Set(t.flat().map(v => v.block))).toEqual(new Set([14]));
    const g = all(scene(f, alone(glowstone), { sky: false }).mesh());
    expect(new Set(g.flat().map(v => v.block))).toEqual(new Set([15]));
    // 1.8.9 lit them by the cell in front
    const old = all(scene(f, alone(glowstone), { sky: false, family: 'legacy', id: '1.8.9' }).mesh());
    expect(new Set(old.flat().map(v => v.block))).toEqual(new Set([14]));
    const e = all(scene(f, alone(moss), { sky: false }).mesh());
    expect(new Set(e.flat().map(v => v.block))).not.toContain(undefined);
  });

  it('shifts plants by position, the same way every time', () => {
    const at: At = (_x, y) => (y === 6 ? plant : 0), q = all(scene(f, at).mesh());
    const off = new Set(q.map(p => ((p[0].x + p[2].x) / 2 % 1).toFixed(3)));
    expect(off.size).toBeGreaterThan(8);
    // seed (0, 0, 0) is 0: a quarter to the low side, a fifth down
    const first = q.find(p => p.every(v => v.x < 1.3 && v.z < 1.3))!;
    expect((first[0].x + first[2].x) / 2).toBeCloseTo(0.25, 2);
    expect(Math.min(...first.map(v => v.y))).toBeCloseTo(5.8, 2);
  });

  it('chooses variants as the version does', () => {
    // stone turned by 0, 90, 180 or 270: the texture's corner on the top side tells which
    const turns = (id: string, family: 'modern' | 'classic' | 'legacy'): number[] => quadsOf(scene(f, (_x, y) => (y === 3 ? stone : 0), { family, id }).mesh().passes[0])
      .filter(q => facing(q) === 1 && q[0].z === 0).sort((a, b) => a[0].x - b[0].x).map(q => q.findIndex(v => v.u === 0 && v.v === 0));
    const a = turns('26.4.1', 'modern'), b = turns('1.16.5', 'classic'), c = turns('1.8.9', 'legacy');
    for (const t of [a, b, c]) expect(new Set(t).size).toBe(4);
    expect(a).not.toEqual(b);
    expect(b).not.toEqual(c);
    expect(turns('26.1.2', 'modern')).toEqual(a);
  });

  it('lists the blocks other renderers draw', () => {
    expect([...scene(f, alone(chest)).mesh().entities]).toEqual([5 | 7 << 4 | 6 << 8, chest]);
  });
});

/**
 * Smooth light worked out block by block from the world, as the definition has it: for a full side and one of its
 * corners the cell in front, the two beside it towards the corner and the one between those.
 */
function reference(s: Store, x: number, y: number, z: number, d: number, corner: [number, number, number], oneSide: boolean): { dark: number; sky: number; block: number } {
  const { states } = s, through = d >> 1; // 0 y, 1 z, 2 x
  const step = (axis: number): [number, number, number] => (axis === 0 ? [0, corner[1] ? 1 : -1, 0] : axis === 1 ? [0, 0, corner[2] ? 1 : -1] : [corner[0] ? 1 : -1, 0, 0]);
  const order = [[2, 1], [2, 0], [0, 1]][through]; // up and down: x, z; north and south: x, y; west and east: y, z
  const f = [x + DX[d], y + DY[d], z + DZ[d]], a = step(d === 2 ? 0 : order[0]), b = step(d === 2 ? 2 : order[1]);
  const plus = (p: number[], q: number[]): number[] => p.map((v, i) => v + q[i]);
  const dirStep = [DX[d], DY[d], DZ[d]];
  const cell = (p: number[]) => {
    const state = s.state(p[0], p[1], p[2]), l = s.lightAt(p[0], p[1], p[2]);
    return { dark: states.flags[state] & 4 ? 1 : 0, sky: states.flags[state] & 64 ? 15 : l >> 4, block: states.flags[state] & 64 ? 15 : Math.max(l & 15, states.emission[state]), open: (states.flags[state] & 8) !== 0 };
  };
  const centre = cell(f), first = plus(f, a), second = plus(f, b);
  const hidden = !cell(plus(first, dirStep)).open && !cell(plus(second, dirStep)).open;
  const standIn = plus(f, [[-1, 0, 0], [1, 0, 0], [0, 1, 0], [-1, 0, 0], [0, 1, 0], [0, -1, 0]][d]);
  const cells = [cell(first), cell(second), cell(hidden ? (oneSide ? standIn : first) : plus(first, b))];
  const bright = centre.sky > 2 || centre.block > 2 || !oneSide;
  let sky = centre.sky, block = centre.block, dark = centre.dark;
  for (const c of cells) {
    dark += c.dark;
    const none = c.sky === 0 && c.block === 0;
    sky += bright && (none || (c.sky === 0 && oneSide)) ? centre.sky : c.sky;
    block += bright && none ? centre.block : c.block;
  }
  return { dark, sky: sky / 4, block: block / 4 };
}

describe('smooth light', () => {
  const f = world(), solid = [f.id.dirt, f.id.stone, f.id.glowstone, f.id.glass, f.id.oak_leaves, f.id.moss, f.id.torch, f.id.slab];
  for (const [id, family] of [['26.4.1', 'modern'], ['1.8.9', 'legacy']] as const) {
    it(`is the mean of the four cells at every corner (${id})`, () => {
      const r = random(9), cells = Array.from({ length: 32 * 32 * 32 }, () => (r(3) ? 0 : r(2) ? f.id.dirt : solid[r(solid.length)]));
      const at: At = (x, y, z) => cells[(x & 31) + 32 * ((z & 31) + 32 * (y & 31))];
      const s = scene(f, at, { family, id });
      let checked = 0;
      for (const q of quadsOf(s.mesh().passes[0])) {
        if (q[0].texture !== 2) continue; // dirt: a plain cube
        const d = facing(q), x = Math.min(...q.map(v => v.x)) - (d === 5 ? 1 : 0), y = Math.min(...q.map(v => v.y)) - (d === 1 ? 1 : 0), z = Math.min(...q.map(v => v.z)) - (d === 3 ? 1 : 0);
        for (const v of q) {
          const e = reference(s.store, x, y, z, d, [v.x - x, v.y - y, v.z - z], family === 'modern');
          expect([v.sky, v.block]).toEqual([e.sky, e.block]);
          expect(v.r).toBe(Math.floor(Math.floor((1 - 0.2 * e.dark) * 255 + 1e-6) * [0.5, 1, 0.8, 0.8, 0.6, 0.6][d]));
          checked++;
        }
      }
      expect(checked).toBeGreaterThan(2000);
    });
  }

  it('is mixed where a face covers only a part of the side', () => {
    // a lower slab beside a wall: its low edge is at the corner cells, its upper edge half way up
    const at: At = (x, y, z) => (y < 6 || (x === 6 && y === 6) ? f.id.dirt : x === 5 && y === 6 && z === 7 ? f.id.slab : 0);
    for (const [id, family] of [['26.4.1', 'modern'], ['1.8.9', 'legacy']] as const) {
      const side = quadsOf(scene(f, at, { family, id }).mesh().passes[0]).filter(q => q[0].texture === 8).find(q => facing(q) === 2)!;
      const red = (x: number, y: number): number => side.find(v => v.x === x && v.y === y)!.r;
      const mean = (...dark: number[]): number => Math.floor(Math.floor(dark.reduce((n, d) => n + (1 - 0.2 * d) * 255, 0) / dark.length + 1e-6) * 0.8);
      // west of the face the floor is dark at the low corner and nothing at the high one
      expect(red(5, 6)).toBe(mean(2));
      expect(red(5, 6.5)).toBe(mean(2, 0));
      // towards the wall: floor, wall and, where nothing else stands in for it, the hidden cell between them
      const low = family === 'legacy' ? 3 : 2;
      expect(red(6, 6)).toBe(mean(low));
      expect(red(6, 6.5)).toBe(mean(low, 1));
    }
  });

  it('lets a slab without light take that of the cell below, before 1.13', () => {
    // two slabs on each other in rock, a torch beside the lower one: slabs keep no light but show their neighbours'
    const old = world(), { slab: half } = old.id;
    for (const s of [half, half + 1]) { old.table.flags[s] |= StateFlag.NeighbourLight; old.table.light[s] = 15; }
    const at: At = (x, y, z) => (x === 5 && z === 7 && (y === 5 || y === 6) ? half : x === 4 && y === 5 && z === 7 ? old.id.torch : old.id.stone);
    const seen = (id: string): number[] => {
      const { store: s } = scene(old, at, { family: 'legacy', id }), pad = new Pad(s.states);
      pad.fill(s, s.column(0, 0) * 2);
      return [5, 6].map(y => pad.cell[padIndex(5, y, 7)] & 63);
    };
    expect(seen('1.8.9')).toEqual([14, 14]);
    // 1.12.2 asks the block that is drawn, not the cell
    expect(seen('1.12.2')).toEqual([14, 0]);
    const corners = new Corners(rulesOf('1.12.2', 'legacy')), cell = new Uint32Array(PAD_CELLS), i = padIndex(5, 6, 7);
    cell[i + STEP[2] - PY] = 5;
    // light only below the cell in front: other blocks see it at their low corners
    corners.compute(cell, i, 2, true, false);
    expect([...corners.sum].map(s => s & 63)).toEqual([0, 10, 10, 0]);
    corners.compute(cell, i, 2, true, true);
    expect([...corners.sum].map(s => s & 63)).toEqual([20, 20, 20, 20]);
  });

  it('can be switched off', () => {
    const s = scene(f, (x, y) => (y < 6 || (x === 6 && y === 6) ? f.id.dirt : 0));
    s.mesher.options.smooth = false;
    expect(new Set(all(s.mesh()).flat().map(v => v.r))).toEqual(new Set([255, 153]));
  });
});

describe('blended quads', () => {
  const f = world();
  it('are sorted from far to near, unless they share a plane', () => {
    const m = scene(f, (x, y, z) => (y === 4 && z === 4 && (x === 2 || x === 9) ? f.id.water : 0)).mesh();
    const c = quadCentres(m.passes[2])!, order = farToNear(c, 20, 4.5, 4.5);
    const far = [...order].map(q => Math.hypot(c[q * 3] - 20, c[q * 3 + 1] - 4.5, c[q * 3 + 2] - 4.5));
    expect(far).toEqual([...far].sort((a, b) => b - a));
    expect([...order].sort((a, b) => a - b)).toEqual([...order.keys()]);
    const flat = scene(f, (_x, y) => (y === 4 ? f.id.water : y < 4 ? f.id.stone : 0)).mesh();
    expect(flat.passes[2].length / 16).toBe(512);
    expect(quadCentres(flat.passes[2])).toBeNull();
  });
});

describe('the state table', () => {
  it('is read from the file as it is laid out', () => {
    const n = 3, file = new ArrayBuffer(16 + n * 14), v = new DataView(file);
    [0x54535647, 1, n, 0].forEach((x, i) => v.setUint32(i * 4, x, true));
    for (let k = 0; k < 6; k++) for (let i = 0; i < n; i++) v.setUint16(16 + (k * n + i) * 2, k * 100 + i, true);
    for (let k = 0; k < 2; k++) for (let i = 0; i < n; i++) v.setUint8(16 + n * 12 + k * n + i, k * 100 + i);
    const t: StateTable = readStateTable(file);
    expect([t.count, t.visual[1], t.own[1], t.cover[2], t.groups[0], t.outline[1], t.flags[2], t.light[1], t.fluid[2]]).toEqual([3, 1, 101, 202, 300, 401, 502, 1, 102]);
    expect(() => readStateTable(new ArrayBuffer(16))).toThrow();
    expect(new States(world().data, world().table, '26.4.1', 'modern').count).toBe(2);
  });
});
