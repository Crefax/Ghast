import { describe, expect, it } from 'vitest';
import { Simplex } from '../../src/world/noise.js';
import { hashPosition, JavaRandom, seed, shiftSeed } from '../../src/world/rng.js';
import { AIR, States, Tint, VOID } from '../../src/world/states.js';
import { cellOf, FULL_SKY } from '../../src/world/store.js';
import { BiomeColors, biomesById, Tints } from '../../src/world/tint.js';
import { BiomeZoom } from '../../src/world/zoom.js';
import { column, random, store, world } from './fixture.js';

describe('the random numbers of the game', () => {
  // from java.util.Random: position, hash as two ints, nextInt of 3, 4, 7 and 16, nextLong, and nextInt(5) seeded with that
  const JAVA: Array<[number, number, number, [number, number], number, number, number, number, [number, number], number]> = [
    [0, 0, 0, [0, 0], 0, 2, 5, 11, [-1155484577, -723955400], 3],
    [1, 2, 3, [-513826451, 972575194], 1, 3, 6, 12, [-878883705, -488468722], 1],
    [-1, 64, -1, [774877016, -68893902], 1, 1, 5, 6, [1636779140, -1534482539], 3],
    [100, -60, -257, [925323960, 2094870014], 1, 1, 2, 4, [1163722046, -110808340], 2],
    [-30000000, 319, 29999999, [-318788353, 2090758668], 2, 0, 6, 1, [441500051, 1796938085], 0],
    [123456, 70, -654321, [1634551271, -1390887284], 2, 2, 5, 10, [-1476907146, 86060194], 1],
    [17, 5, -9, [-1747885116, 1700749288], 2, 3, 6, 13, [-627098059, -308930133], 3],
    [-4096, 0, 4095, [296865322, -1318172170], 1, 1, 3, 7, [2048468835, 481423885], 1],
  ];

  it('are those of Java', () => {
    const r = new JavaRandom();
    for (const [x, y, z, hash, n3, n4, n7, n16, long, n5] of JAVA) {
      hashPosition(x, y, z);
      expect([seed.hi, seed.lo]).toEqual(hash);
      shiftSeed();
      const s: [number, number] = [seed.hi, seed.lo];
      const next = (n: number): number => { r.setSeed(...s); return r.nextInt(n); };
      expect([next(3), next(4), next(7), next(16)]).toEqual([n3, n4, n7, n16]);
      r.setSeed(...s);
      r.nextLong();
      expect([seed.hi, seed.lo]).toEqual(long);
      r.setSeed(seed.hi, seed.lo);
      expect(r.nextInt(5)).toBe(n5);
    }
    r.setSeed(0, 2345);
    expect([r.nextDouble(), r.nextDouble(), r.nextInt(256)]).toEqual([0.9336903394987087, 0.5615676452116335, 13]);
  });

  it('mottle the swamp', () => {
    for (const [x, z, v] of [[0, 0, 0], [10, 20, -0.1248345571003192], [-300, 77, -0.15977803546375716], [1234, -4321, 0.3618115021281417], [-16, 16, -0.38722025255601145], [5000, 5000, -0.32563858643180776]]) {
      expect(new Simplex(2345).at(x * 0.0225, z * 0.0225)).toBeCloseTo(v, 10);
    }
  });
});

describe('columns', () => {
  const f = world(), { stone, glass, water, slab } = f.id;

  it('keep every block, at negative heights and positions too', () => {
    const s = store(f, -64, 24), r = random(1), kinds = [0, stone, glass, water + 3, slab + 1];
    const at = (x: number, y: number, z: number): number => kinds[(x * 7 + y * 13 + z * 31 >>> 0) % kinds.length];
    for (const [cx, cz] of [[-1, -1], [0, 0], [-3, 2]]) s.load(column(cx, cz, -64, 24, at));
    for (let i = 0; i < 2000; i++) {
      const x = r(16) - 16, y = r(384) - 64, z = r(16) - 16;
      expect(s.states.native[s.state(x, y, z)]).toBe(at(x, y, z));
    }
    expect(s.state(100, 0, 100, VOID)).toBe(VOID);
    expect(s.state(0, 400, 0)).toBe(AIR);
    expect(s.lightAt(0, 400, 0)).toBe(FULL_SKY);
    expect(s.lightAt(0, -100, 0)).toBe(0);
  });

  it('widen a palette past 256 states', () => {
    // air and 399 kinds of stone
    const many = (a: ArrayLike<number>): Uint16Array => Uint16Array.from({ length: 400 }, (_, i) => a[i ? stone : 0]), t = f.table;
    const table = { count: 400, visual: many(t.visual), own: many(t.own), cover: many(t.cover), groups: many(t.groups), outline: many(t.outline), flags: many(t.flags), light: Uint8Array.from(many(t.light)), fluid: Uint8Array.from(many(t.fluid)) };
    const wide = store({ ...f, table }, 0, 1);
    wide.load(column(0, 0, 0, 1, () => 0));
    for (let i = 0; i < 390; i++) wide.set(wide.section(0, 0, 0), i, wide.states.id(i));
    for (let i = 0; i < 390; i++) expect(wide.states.native[wide.state(i & 15, i >> 8, i >> 4 & 15)]).toBe(i);
    expect(wide.opaque[wide.section(0, 0, 0)]).toBe(389);
  });

  it('find room for more columns than the view asked for', () => {
    const s = store(f, 0, 2), at = (x: number, y: number): number => (y < (x >> 4 & 7) ? stone : 0), renumbered: number[] = [];
    s.onRenumber = m => renumbered.push(m.length);
    const before = s.size;
    for (let cx = -12; cx < 12; cx++) s.load(column(cx, cx * 3, 0, 2, at));
    expect(s.size).toBeGreaterThan(before);
    expect(renumbered[0]).toBe(before * before);
    expect(s.columns).toBe(24);
    for (let cx = -12; cx < 12; cx++) for (let y = 0; y < 10; y++) expect(s.states.native[s.state(cx * 16, y, cx * 48)]).toBe(at(cx * 16, y));
    // a leftover on the other side of the world makes room instead of blowing up the grid
    const gone: number[] = [];
    s.onEvict = (cx, cz) => gone.push(cx, cz);
    s.load(column(1 << 20, 0, 0, 2, at));
    expect(gone).toEqual([0, 0]);
    expect(s.size).toBeLessThanOrEqual(128);
  });

  it('link neighbouring sections both ways and let go of them', () => {
    const s = store(f, 0, 2);
    for (const [cx, cz] of [[0, 0], [1, 0], [0, 1]]) s.load(column(cx, cz, 0, 2, () => 0));
    const a = s.section(0, 16, 0), b = s.section(16, 16, 0);
    expect(s.next[a * 6 + 5]).toBe(b);
    expect(s.next[b * 6 + 4]).toBe(a);
    expect(s.next[a * 6]).toBe(s.section(0, 0, 0));
    expect(s.next[a * 6 + 1]).toBe(-1);
    s.unload(1, 0);
    expect(s.next[a * 6 + 5]).toBe(-1);
    expect(s.columns).toBe(2);
  });

  it('know where the rain stops', () => {
    const s = store(f, -16, 3), slot = s.load(column(0, 0, -16, 3, (x, y) => (y < x - 8 ? stone : y === 20 && x === 3 ? glass : 0)));
    const top = (x: number): number => s.top[slot * 256 + x];
    expect([top(0), top(3), top(8), top(12)]).toEqual([-8, 21, 0, 4]);
    s.set(s.section(3, 20, 0), cellOf(3, 36, 0), AIR);
    expect(s.updateTop(slot, 3, 20, 0)).toBe(true);
    expect(top(3)).toBe(-5);
    s.set(s.section(3, 2, 0), cellOf(3, 18, 0), s.states.id(stone));
    expect(s.updateTop(slot, 3, 2, 0)).toBe(true);
    expect(top(3)).toBe(3);
    expect(s.updateTop(slot, 3, -3, 0)).toBe(false);
  });

  it('hold block entities by position', () => {
    const s = store(f, -16, 2), data = column(0, 0, -16, 2, () => 0);
    data.tiles = [{ x: 3, y: -9, z: 4, data: { kind: 'beacon', levels: 2 } }];
    s.load(data);
    expect(s.tile(3, -9, 4)).toEqual({ kind: 'beacon', levels: 2 });
    expect(s.setTile(3, -9, 4, null)).toBe(true);
    expect(s.setTile(3, -9, 4, null)).toBe(false);
    s.setTile(15, 2, 0, { kind: 'pot', contents: 'cactus' });
    expect(s.tile(15, 2, 0)?.kind).toBe('pot');
    expect(s.setTile(100, 2, 0, { kind: 'pot', contents: 'cactus' })).toBe(false);
  });
});

describe('states', () => {
  const f = world(), states = new States(f.data, f.table, '26.4.1', 'modern');

  it('are numbered as they are met, unknown ones as one', () => {
    const a = states.id(f.id.glass);
    expect(states.id(f.id.glass)).toBe(a);
    expect(states.native[a]).toBe(f.id.glass);
    expect(states.id(1e6)).toBe(states.id(2e6));
    expect(states.id(0)).toBe(AIR);
  });

  it('read properties and colours', () => {
    expect(states.property(f.id.slab + 1, 'half')).toBe('top');
    expect(states.property(f.id.slab, 'colour')).toBeUndefined();
    expect([...states.tints[states.id(f.id.oak_leaves)]!]).toEqual([Tint.foliage]);
  });

  it('hide faces by side shapes and groups', () => {
    const id = (n: string, i = 0): number => states.id(f.id[n] + i);
    expect(states.hides(id('stone'), id('stone'), 1)).toBe(true);
    expect(states.hides(id('stone'), id('glass'), 1)).toBe(false);
    expect(states.hides(id('glass'), id('glass'), 4)).toBe(true);
    // two lower slabs hide the sides between them, a lower and an upper one do not
    expect(states.hides(id('slab'), id('slab'), 2)).toBe(true);
    expect(states.hides(id('slab'), id('slab', 1), 2)).toBe(false);
    expect(states.hides(id('stone'), id('slab'), 1)).toBe(true);
    expect(states.hides(id('stone'), id('slab'), 0)).toBe(false);
  });
});

describe('blurred biome borders', () => {
  // [overworld of 1.16.5, seed, block, cell of four blocks], from the client's own code
  const GAME: Array<[boolean, string, [number, number, number], [number, number, number]]> = [
    [false, '0', [0, 64, 0], [0, 16, -1]], [false, '0', [1, 2, 3], [0, 0, 0]], [false, '0', [-1, -60, -1], [-1, -16, -1]], [false, '0', [100, 70, -257], [24, 17, -65]],
    [false, '0', [-30000000, 319, 29999999], [-7500000, 80, 7500000]], [false, '1234567890123456789', [0, 64, 0], [0, 16, 0]], [false, '1234567890123456789', [1, 2, 3], [0, 0, 1]],
    [false, '1234567890123456789', [100, 70, -257], [25, 17, -65]], [false, '1234567890123456789', [-30000000, 319, 29999999], [-7500001, 79, 7499999]], [false, '-42', [0, 64, 0], [0, 15, -1]],
    [false, '-42', [-1, -60, -1], [-1, -15, -1]], [false, '-42', [123457, 70, -654321], [30864, 17, -163581]], [true, '0', [0, 64, 0], [-1, -1, -1]], [true, '0', [123457, 70, -654321], [30864, 0, -163581]],
    [true, '0', [6, 63, 5], [1, -1, 0]], [true, '1234567890123456789', [1, 2, 3], [0, 0, 1]], [true, '1234567890123456789', [100, 70, -257], [25, -1, -65]],
  ];

  it('are those of the game', () => {
    for (const [flat, seedText, [x, y, z], cell] of GAME) {
      const zoom = new BiomeZoom(seedText, flat);
      zoom.find(x, y, z);
      expect([zoom.x, zoom.y, zoom.z]).toEqual(cell);
    }
  });

  it('show in the store and the colours', () => {
    const f = world(), s = store(f, -16, 2);
    s.configure({ minY: -16, rows: 2, sky: true, zoomSeed: '-42' }, 2);
    for (let cz = -1; cz <= 1; cz++) for (let cx = -1; cx <= 1; cx++) {
      const cells = (sy: number): number[] => Array.from({ length: 64 }, (_, i) => (cx * 4 + (i & 3)) * 7 + (cz * 4 + (i >> 2 & 3)) * 11 + (sy * 4 + (i >> 4)) * 13 & 1);
      s.load(column(cx, cz, -16, 2, () => 0, { kind: 'cells', sections: [cells(0), cells(1)] }));
    }
    const zoom = new BiomeZoom('-42', false), t = new Tints(s, new BiomeColors([{ name: 'a', temperature: 0, downfall: 0, water: 0 }, { name: 'b', temperature: 0, downfall: 0, water: 0xff0000 }], new Uint8Array(0)));
    t.setRadius(0);
    t.begin(s.column(0, 0), 1);
    for (let i = 0; i < 300; i++) {
      const x = i % 16, y = i * 7 % 14, z = i * 5 % 16;
      zoom.find(x, y, z);
      const expected = zoom.x * 7 + zoom.z * 11 + (zoom.y + 4) * 13 & 1;
      expect(s.biomeAt(x, y + 16, z)).toBe(expected);
      expect(t.color(Tint.water, x, y, z) >> 16).toBe(expected * 255);
    }
  });

  it('do not depend on which blocks were asked for before', () => {
    // far apart in every direction, and by powers of two
    const one = new BiomeZoom('77', false), at = [0, 4, 64, 256, 512, 1024, 2048, -2032, 4096, 1 << 20, 1 << 22, 1 << 24, -(1 << 24)];
    for (const x of at) for (const y of at.slice(0, 8)) for (const z of at) {
      const other = new BiomeZoom('77', false);
      one.find(x + 1, y + 3, z + 2);
      other.find(x + 1, y + 3, z + 2);
      expect([one.x, one.y, one.z]).toEqual([other.x, other.y, other.z]);
    }
  });

  it('give every block the colour the noise gives it, also where layers are shared', () => {
    // patches of biomes with much room between their borders; the columns of one side are not there
    const biomes = [0x10, 0x55, 0xc3].map((n, i) => ({ name: `b${i}`, temperature: 0, downfall: 0, water: n << 16 | n + 9 << 8 | 0xff - n }));
    const of = (x: number, y: number, z: number): number => (x + z * 3 > 9 ? 1 : 0) + (y > 4 && z < 2 ? 1 : 0);
    for (const flat of [false, true]) for (const radius of [0, 2, 7]) for (const missing of [false, true]) {
      const f = world(), s = store(f, -16, 3), t = new Tints(s, new BiomeColors(biomes, new Uint8Array(0)));
      s.configure({ minY: -16, rows: 3, sky: true, zoomSeed: '-42', zoomFlat: flat }, 2);
      t.setRadius(radius);
      const cell = (x: number, y: number, z: number): number => of(x, flat ? 0 : Math.max(0, Math.min(11, y)), z);
      for (let cz = -1; cz <= 1; cz++) for (let cx = -1; cx <= (missing ? 0 : 1); cx++) {
        const cells = (sy: number): number[] => Array.from({ length: 64 }, (_, i) => cell(cx * 4 + (i & 3), sy * 4 + (i >> 4), cz * 4 + (i >> 2 & 3)));
        s.load(column(cx, cz, -16, 3, () => 0, { kind: 'cells', sections: [cells(0), cells(1), cells(2)] }));
      }
      // slowly: one block after the other, each from its own cell
      const zoom = new BiomeZoom('-42', flat), biomeOf = (x: number, y: number, z: number): number => {
        const own = (): number => cell(Math.min(x, missing ? 15 : 31) >> 2, y >> 2, z >> 2);
        if (missing && x > 15) return own();
        zoom.find(x, y - 16, z);
        return missing && zoom.x > 3 ? own() : cell(zoom.x, zoom.y + 4, zoom.z);
      };
      for (let sy = 0; sy < 3; sy++) {
        t.begin(s.column(0, 0), sy);
        for (let i = 0; i < 60; i++) {
          const x = i * 7 % 16, y = i * 5 % 16, z = i * 11 % 16, sum = [0, 0, 0];
          for (let dz = -radius; dz <= radius; dz++) for (let dx = -radius; dx <= radius; dx++) {
            const c = biomes[biomeOf(x + dx, sy * 16 + y, z + dz)].water;
            sum[0] += c >> 16; sum[1] += c >> 8 & 255; sum[2] += c & 255;
          }
          const [r, g, b] = sum.map(v => Math.floor(v / (2 * radius + 1) ** 2));
          expect(t.color(Tint.water, x, y, z)).toBe(r << 16 | g << 8 | b);
        }
      }
    }
  });
});

describe('biome colours', () => {
  const maps = new Uint8Array(3 * 65536 * 3).fill(0x40);
  const biomes = [{ name: 'plains', temperature: 0.8, downfall: 0.4, water: 0x0000ff, grass: 0x204060 }, { name: 'red', temperature: 2, downfall: 0, water: 0xff0000, grass: 0xff0000 },
    { name: 'dark', temperature: 0.7, downfall: 0.8, water: 0, grassModifier: 'dark_forest' as const }];

  it('come from the biome or the colour map', () => {
    const c = new BiomeColors(biomes, maps);
    expect(c.at(0, 0, 0, 0)).toBe(0x204060);
    expect(c.at(1, 0, 0, 0)).toBe(0x404040);
    expect(c.at(0, 2, 0, 0)).toBe(((0x404040 & 0xfefefe) + 0x28340a) >> 1);
  });

  it('get colder with the height before 1.13, where they come from the map', () => {
    // a map whose red is the column: (1 - temperature) * 255
    const byColumn = new Uint8Array(3 * 65536 * 3).map((_, i) => (i % 3 ? 0 : i / 3 & 255)), f = world(), s = store(f, 0, 16);
    s.load(column(0, 0, 0, 16, () => 0, { kind: 'column', ids: new Uint8Array(256) }));
    const red = (byHeight: boolean, y: number): number => {
      const t = new Tints(s, new BiomeColors([{ name: 'plains', temperature: 0.8, downfall: 0, water: 0 }], byColumn, byHeight));
      t.setRadius(0);
      t.begin(s.column(0, 0), y >> 4);
      return t.color(Tint.grass, 10, y & 15, 5) >> 16;
    };
    const at = (y: number): number => Math.floor((1 - (0.8 - (new Simplex(1234).at(10 / 8, 5 / 8) * 4 + y - 64) / 600)) * 255);
    const low = Math.floor((1 - 0.8) * 255);
    expect([red(true, 10), red(true, 64), red(true, 65), red(true, 200)]).toEqual([low, low, at(65), at(200)]);
    expect(red(false, 200)).toBe(low);
    expect(at(200)).toBeGreaterThan(100);
  });

  it('go by the registry of the server', () => {
    const own = [{ name: 'plains', temperature: 0.8, downfall: 0.4, water: 1, id: 1 }, { name: 'swamp', temperature: 0.8, downfall: 0.9, water: 2, id: 6 }];
    expect(biomesById(own).map(b => b?.name ?? null)).toEqual([null, 'plains', null, null, null, null, 'swamp']);
    const list = biomesById(own, [{ name: 'minecraft:swamp' }, null, { name: 'my:own', data: { temperature: 2, downfall: 0, effects: { water_color: '#102030', grass_color: 255, grass_color_modifier: 'dark_forest' } } }]);
    expect(list).toMatchObject([{ name: 'swamp', water: 2 }, null, { name: 'my:own', temperature: 2, water: 0x102030, grass: 255, grassModifier: 'dark_forest' }]);
  });

  it('are the mean over the square around a block', () => {
    const f = world();
    for (const radius of [0, 1, 2, 7]) for (const kind of ['column', 'cells'] as const) {
      const s = store(f, 0, 2), at = (x: number, z: number): number => (x * 5 + z * 3 >>> 2) % 2;
      for (let cz = -1; cz <= 1; cz++) for (let cx = -1; cx <= 1; cx++) {
        // by block in one case, by cells of four in the other
        const ids = Array.from({ length: 256 }, (_, i) => at(cx * 16 + (i & 15), cz * 16 + (i >> 4)));
        const cells = Array.from({ length: 64 }, (_, i) => at(cx * 4 + (i & 3), cz * 4 + (i >> 2 & 3) + (i >> 4) * 100));
        s.load(column(cx, cz, 0, 2, () => 0, kind === 'column' ? { kind, ids } : { kind, sections: [cells, 1] }));
      }
      const biome = (x: number, y: number, z: number): number => (kind === 'column' ? at(x, z) : y > 15 ? 1 : at(x >> 2, (z >> 2) + (y >> 2) * 100));
      const t = new Tints(s, new BiomeColors(biomes, maps));
      t.setRadius(radius);
      for (const sy of [0, 1]) {
        t.begin(s.column(0, 0), sy);
        for (const [x, y, z] of [[0, 0, 0], [15, 5, 15], [7, 9, 3], [8, 15, 12]]) {
          let red = 0, n = 0;
          for (let dz = -radius; dz <= radius; dz++) for (let dx = -radius; dx <= radius; dx++, n++) red += biome(x + dx, sy * 16 + y, z + dz) ? 255 : 0x20;
          expect(t.color(Tint.grass, x, y, z) >> 16).toBe(Math.floor(red / n));
        }
      }
    }
  });
});
