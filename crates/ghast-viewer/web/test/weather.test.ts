/** Rain and snow around the camera (weather.ts), the clouds' faces (clouds.ts) and the stars (sky.ts). */
import { describe, expect, it } from 'vitest';
import { celestial, stars } from '../src/render/sky.js';
import { cloudFaces } from '../src/render/clouds.js';
import { QUAD, weatherQuads, type Climates, type Falling } from '../src/render/weather.js';
import { OVERWORLD, WorldLook } from '../src/render/world-look.js';
import { mat4 } from '../src/math.js';
import { profileOf } from '../src/profile.js';

const PLAINS = 1, DESERT = 2, ICE = 12;
const climates: Climates = { precipitation: (biome) => (biome === PLAINS ? 'rain' : biome === ICE ? 'snow' : null) };
const column = (biome: number, top = 64) => ({ top: new Int16Array(256).fill(top), biomes: new Uint16Array(256).fill(biome) });
const white = new Uint8Array(1024).fill(255);

function fall(over: Partial<Falling>, radius = 10) {
  const rain = new Float32Array(441 * QUAD), snow = new Float32Array(441 * QUAD);
  const n = weatherQuads(rain, snow, {
    columns: new Map(), climates, camera: { x: 0.5, y: 65, z: 0.5 }, time: 0, rain: 1, light: () => 0xf0, tones: white, era: 'modern', ...over,
  }, radius);
  return { rain: rain.subarray(0, n.rain), snow: snow.subarray(0, n.snow) };
}
/** One number of a quad's vertex: 0..2 place, 3 and 4 texture, 5..7 colour, 8 alpha. */
const at = (data: Float32Array, quad: number, vertex: number, k: number): number => data[quad * QUAD + (vertex * QUAD) / 4 + k];

describe('weather', () => {
  it('snows where it is cold, also high up, and not at all in a desert', () => {
    const biome = (name: string, id: number, temperature: number, downfall: number) => ({ name, id, temperature, downfall, water: 0, ...(downfall ? {} : { precipitation: false as const }) });
    const own = [biome('plains', PLAINS, 0.8, 0.4), biome('desert', DESERT, 2, 0), biome('taiga', 3, 0.2, 0.3), biome('ice_plains', ICE, 0, 0.5)];
    for (const version of ['1.8.9', '1.16.5']) {
      const look = new WorldLook(profileOf(version), OVERWORLD, own);
      expect([PLAINS, ICE, DESERT, 3].map(id => look.precipitation(id, 0, 64, 0)), version).toEqual(['rain', 'snow', null, 'rain']);
      expect(look.precipitation(3, 0, 120, 0), version).toBe('snow');
    }
  });

  it('puts one quad on every block column in reach, whatever chunk it is in, and asks for each chunk once', () => {
    const cols = new Map([['-1,-1', column(PLAINS)], ['0,-1', column(ICE)], ['-1,0', column(DESERT)]]); // (0, 0) is not loaded
    const asked: string[] = [];
    const { rain, snow } = fall({ columns: { get: (k) => { asked.push(k); return cols.get(k); } } });
    expect(asked.sort()).toEqual(['-1,-1', '-1,0', '0,-1', '0,0']);
    expect([rain.length / QUAD, snow.length / QUAD]).toEqual([10 * 10, 11 * 10]);
    // each quad stands on the ground, or 10 blocks under the camera, and reaches 10 over it
    for (let q = 0; q < 100; q++) expect([0, 1, 2, 3].map(v => at(rain, q, v, 1))).toEqual([-1, -1, 10, 10]);
  });

  it('is fainter with the distance, and with less rain', () => {
    const cols = new Map([['0,0', column(PLAINS)]]), here = { columns: cols, camera: { x: 0.5, y: 65, z: 0.5 } };
    const alphas = (r: Float32Array): number[] => Array.from({ length: r.length / QUAD }, (_, q) => at(r, q, 0, 8));
    const a = alphas(fall(here).rain), half = alphas(fall({ ...here, rain: 0.5 }).rain);
    expect(Math.max(...a)).toBeCloseTo(0.995);
    expect(Math.min(...a)).toBeCloseTo(0.5);
    half.forEach((v, i) => expect(v).toBeCloseTo(a[i] / 2));
    // before 26 the corners of the square have none
    expect(alphas(fall({ ...here, era: 'older' }).rain).length).toBe(a.length - 1);
  });

  it('falls: a point of the texture is lower a tick later; snow is slower', () => {
    const cols = new Map([['0,0', column(PLAINS)], ['-1,0', column(ICE)]]);
    for (const era of ['upward', 'older', 'classic', 'modern'] as const) {
      const [a, b] = [1000, 1001].map(time => fall({ columns: cols, era, time }));
      // texture per block up the quad, and how much more of it is at the bottom a tick later
      const drop = (d: 'rain' | 'snow', q: number): number => {
        const up = (at(a[d], q, 2, 4) - at(a[d], q, 1, 4)) / (at(a[d], q, 2, 1) - at(a[d], q, 1, 1));
        return (at(b[d], q, 0, 4) - at(a[d], q, 0, 4)) / up;
      };
      const down = Array.from({ length: 30 }, (_, q) => drop('rain', q)).filter(v => Math.abs(v) < 1);
      expect(down.length, era).toBeGreaterThan(20);
      for (const v of down) { expect(v).toBeGreaterThan(0.37); expect(v).toBeLessThan(0.51); }
      expect(Math.abs(drop('snow', 0))).toBeLessThan(0.05);
    }
  });

  it('has the light of its place; snow a little more', () => {
    const cols = new Map([['0,0', column(PLAINS)], ['-1,0', column(ICE)]]), tones = Uint8Array.from({ length: 1024 }, (_, i) => (i & 3 ? 0 : (i >> 6) * 16));
    const { rain, snow } = fall({ columns: cols, tones, light: () => 0x40 });
    expect(at(rain, 0, 0, 5)).toBeCloseTo((4 * 16) / 255);
    expect(at(snow, 0, 0, 5)).toBeCloseTo((6 * 16) / 255);
  });
});

describe('clouds', () => {
  it('have an underside and a top on every cell and sides where the next is empty, also across the edge of the texture', () => {
    const full = new Uint8Array(65536);
    for (const [x, z] of [[0, 0], [255, 0], [31, 5], [32, 5]]) full[x + 256 * z] = 1;
    const { vertices, first } = cloudFaces(full);
    expect(vertices.length / 4).toBe(4 * 2 + 4 * 3);
    const tile = (x: number, z: number): number[] => [...first.subarray((x + 8 * z) * 4, (x + 8 * z) * 4 + 4)];
    const [from, sides, tops, end] = tile(0, 0);
    expect([sides - from, tops - sides, end - tops]).toEqual([2, 6, 2]);
    expect(tile(7, 0)[3]).toBe(vertices.length / 4 - 0);
    const side = (v: number): number => v >> 13;
    expect(new Set([...vertices.subarray(from * 4, sides * 4)].map(side))).toEqual(new Set([0]));
    expect(new Set([...vertices.subarray(tops * 4, end * 4)].map(side))).toEqual(new Set([1]));
    // cell 31 goes up to the tile's edge
    expect(Math.max(...[...vertices.subarray(from * 4, end * 4)].map(v => v & 63))).toBe(32);
  });
});

describe('sky', () => {
  it('has the stars of the game: about half of 1500 tries, a hundred blocks away', () => {
    const s = stars();
    expect(s.length % 18).toBe(0);
    expect(s.length / 18).toBeGreaterThan(740);
    expect(s.length / 18).toBeLessThan(830);
    for (let i = 0; i < s.length; i += 3) expect(Math.abs(Math.hypot(s[i], s[i + 1], s[i + 2]) - 100)).toBeLessThan(0.01);
  });

  it('turns towards the west', () => {
    const up = (a: number): number[] => { const m = celestial(mat4(), a, -Math.PI / 2, 30, 100); return [m[12], m[13], m[14]].map(v => Math.round(v) + 0); };
    expect([up(0), up(Math.PI / 2), up(Math.PI)]).toEqual([[0, 100, 0], [-100, 0, 0], [0, -100, 0]]);
  });
});
