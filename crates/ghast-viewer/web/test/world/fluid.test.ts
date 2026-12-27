import { describe, expect, it } from 'vitest';
import { Light, Touched } from '../../src/world/light.js';
import { Mesher } from '../../src/world/mesher.js';
import { Pad } from '../../src/world/pad.js';
import { BiomeColors, Tints } from '../../src/world/tint.js';
import { readVertex, type VertexView } from '../../src/world/vertex.js';
import { column, store, world } from './fixture.js';

const STILL = 20, FLOW = 21, OVERLAY = 22;
const VERSIONS = [['26.4.1', 'modern'], ['1.16.5', 'classic'], ['1.8.9', 'legacy']] as const;
type Version = typeof VERSIONS[number];

const f = world(), { stone, glass, water, wet_slab: wet, slab } = f.id;
/** Water of an amount 1..8. */
const amount = (n: number): number => water + 8 - n;

/** The fluid quads of the cell (5, 6, 7) over a stone floor; `cells` by "x,y,z". */
function cell(cells: Record<string, number>, [id, family]: Version, sky = true): VertexView[][] {
  const s = store(f, 0, 2, sky, family, id), light = new Light(s, new Touched(s));
  for (let cz = -1; cz <= 1; cz++) for (let cx = -1; cx <= 1; cx++) light.add(s.load(column(cx, cz, 0, 2, (x, y, z) => cells[`${x},${y},${z}`] ?? (y < 6 ? stone : 0))));
  const mesher = new Mesher(s.states, new Tints(s, new BiomeColors([{ name: 'plains', temperature: 0, downfall: 0, water: 0x3050f0 }], new Uint8Array(0))), null), pad = new Pad(s.states);
  pad.fill(s, s.column(0, 0) * 2);
  const words = mesher.mesh(pad).passes[2];
  return Array.from({ length: words.length / 16 }, (_, q) => [0, 1, 2, 3].map(v => readVertex(words, q * 4 + v)))
    .filter(q => q.every(v => v.x >= 5 && v.x <= 6 && v.y >= 6 && v.y <= 7 && v.z >= 7 && v.z <= 8));
}
/** Heights of the surface in the cell at the corners (x, z) 00, 10, 01, 11. */
function heights(quads: VertexView[][]): number[] {
  const top = quads.find(q => new Set(q.map(v => `${v.x},${v.z}`)).size === 4 && q.every(v => v.y > 6.05))!;
  return [[5, 7], [6, 7], [5, 8], [6, 8]].map(([x, z]) => top.find(v => v.x === x && v.z === z)!.y - 6);
}
const close = (got: number[], want: number[]): void => { expect(got).toHaveLength(want.length); got.forEach((v, i) => expect(Math.abs(v - (want[i] - 0.001))).toBeLessThan(0.0011)); };
/** Sides standing at x = 5 or 6, or z = 7 or 8, by their name. */
const side = (quads: VertexView[][], d: 'west' | 'east' | 'north' | 'south'): VertexView[][] => quads.filter(q => q.every(v => Math.abs((d === 'west' ? v.x - 5 : d === 'east' ? v.x - 6 : d === 'north' ? v.z - 7 : v.z - 8)) < 0.01));

describe('fluids', () => {
  it('lie flat between their like, with the still texture', () => {
    for (const v of VERSIONS) {
      const pond: Record<string, number> = {};
      for (let x = 3; x < 8; x++) for (let z = 5; z < 10; z++) pond[`${x},6,${z}`] = water;
      const q = cell(pond, v);
      close(heights(q), [8 / 9, 8 / 9, 8 / 9, 8 / 9]);
      expect(q).toHaveLength(2); // seen from above and from below, nothing at the sides
      expect(q[0].every(c => c.texture === STILL && c.b === 0xf0 && c.sky === 15)).toBe(true);
      expect(q[0].map(c => [c.u, c.v])).toEqual([[0, 0], [0, 1], [1, 1], [1, 0]]);
    }
  });

  it('slope by the weights of the version', () => {
    const beside = { '5,6,7': water, '6,6,7': amount(4) }, across = { '5,6,7': water, '6,6,8': water };
    const open = { modern: 80 / 9 / 12, classic: 80 / 9 / 13, legacy: 88 / 9 / 14 };
    for (const v of VERSIONS) {
      const w = v[1] === 'legacy' ? 11 : 10, low = (8 / 9 * w + 4 / 9) / (w + 3), one = open[v[1]];
      close(heights(cell(beside, v)), [one, low, one, low]);
      // 26.x does not look at the cell across a corner when both sides of it are empty
      close(heights(cell(across, v)), [one, one, one, v[1] === 'modern' ? one : (16 / 9 * w) / (2 * w + 2)]);
    }
  });

  it('do not sink beside a cobweb, but run over the edge below it', () => {
    for (const v of VERSIONS) {
      const walls = { '4,6,6': stone, '6,6,6': stone, '4,6,7': stone, '6,6,7': stone, '4,6,8': stone, '5,6,8': stone, '6,6,8': stone };
      const [top] = cell({ ...walls, '5,6,7': water, '5,6,6': f.id.cobweb, '5,5,6': water }, v);
      close(heights([top]), [8 / 9, 8 / 9, 8 / 9, 8 / 9]);
      expect(top[0].texture).toBe(FLOW);
      const [still] = cell({ ...walls, '5,6,7': water, '5,6,6': stone, '5,5,6': water }, v);
      expect(still[0].texture).toBe(STILL);
    }
  });

  it('stand full below more of it and beside a wall do not sink', () => {
    for (const v of VERSIONS) {
      const q = cell({ '5,6,7': water, '5,7,7': water }, v);
      expect(q.some(p => p.every(c => c.y > 6.9 && c.y < 6.9995))).toBe(false);
      expect(Math.max(...side(q, 'north').flat().map(c => c.y))).toBe(7);
      const walls = { '4,6,6': stone, '5,6,6': stone, '6,6,6': stone, '4,6,7': stone, '6,6,7': stone, '4,6,8': stone, '5,6,8': stone, '6,6,8': stone };
      const pit = cell({ ...walls, '5,6,7': water }, v);
      close(heights(pit), [8 / 9, 8 / 9, 8 / 9, 8 / 9]);
      expect(pit).toHaveLength(2);
    }
  });

  it('flow downhill, over edges and away from the source', () => {
    for (const v of VERSIONS) {
      // to the east: the texture's v grows eastwards
      const [top] = cell({ '4,6,7': water, '5,6,7': amount(7), '6,6,7': amount(6), '5,6,6': stone, '5,6,8': stone }, v);
      expect(top[0].texture).toBe(FLOW);
      const at = (x: number, z: number): VertexView => top.find(c => c.x === x && c.z === z)!;
      expect(at(6, 7).v - at(5, 7).v).toBeCloseTo(0.5, 2);
      expect(at(6, 7).u).toBeCloseTo(at(5, 7).u, 2);
      // a hole to the north with water in it
      const [edge] = cell({ '5,6,7': water, '4,6,7': stone, '6,6,7': stone, '5,6,8': stone, '5,5,6': water }, v);
      expect(edge[0].texture).toBe(FLOW);
      expect(edge.find(c => c.x === 5 && c.z === 7)!.v - edge.find(c => c.x === 5 && c.z === 8)!.v).toBeCloseTo(0.5, 2);
    }
  });

  it('show their sides twice, but once and with the overlay behind glass', () => {
    for (const v of VERSIONS) {
      const q = cell({ '5,6,7': water, '6,6,7': glass, '5,6,8': stone }, v);
      expect(side(q, 'west')).toHaveLength(2);
      expect(side(q, 'west')[0][0].texture).toBe(FLOW);
      expect(side(q, 'south')).toHaveLength(0);
      const east = side(q, 'east');
      expect(east).toHaveLength(v[1] === 'legacy' ? 2 : 1); // 1.8.9 had no overlay
      expect(east[0][0].texture).toBe(v[1] === 'legacy' ? FLOW : OVERLAY);
      // half the flowing texture's width, and its height by the block's
      expect(Math.max(...side(q, 'west')[0].map(c => c.u))).toBeCloseTo(0.5, 3);
      expect(Math.max(...side(q, 'west')[0].map(c => c.v))).toBeCloseTo(0.5, 3);
    }
  });

  it('fill the block around a slab and end at what closes the side', () => {
    const v = VERSIONS[0];
    // the lower slab closes the floor itself, the upper one the ceiling
    const low = cell({ '5,6,7': wet, '5,5,7': 0 }, v), high = cell({ '5,6,7': wet + 1, '5,5,7': 0 }, v);
    const floor = (q: VertexView[][]): number => q.filter(p => p.every(c => c.y < 6.01)).length;
    expect(floor(low)).toBe(0);
    expect(floor(high)).toBe(1);
    // half a wall leaves the side, a whole one takes it
    expect(side(cell({ '5,6,7': water, '6,6,7': slab }, v), 'east')).toHaveLength(2);
    expect(side(cell({ '5,6,7': water, '6,6,7': stone }, v), 'east')).toHaveLength(0);
    // a ceiling of rock does not touch the surface
    expect(cell({ '5,6,7': water, '5,7,7': stone }, v).filter(q => q.every(c => c.y > 6.05))).toHaveLength(2);
  });

  it('are lit by the brighter of the cell and the one above', () => {
    for (const v of VERSIONS) {
      const q = cell({ '5,6,7': water, '5,8,7': f.id.torch }, v, false);
      expect(q[0][0].block).toBe(13); // the cell above, next to the torch
      // the side: the same in 26.x, before that the cell in front of it and the one above
      expect(side(q, 'west')[0][0].block).toBe(v[1] === 'modern' ? 13 : 12);
    }
  });
});
