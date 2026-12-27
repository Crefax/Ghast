/**
 * Sky, fog, clouds and light by time, weather, dimension and game version (render/env.ts, world-look.ts, attributes.ts, profile.ts).
 * The colours are worked out from the game's formulas and data files apart from this code, for a view of 8 chunks.
 */
import { describe, expect, it } from 'vitest';
import { STANDING_EYE, profileOf } from '../src/profile.js';
import { airBlock } from '../src/render/air.js';
import { overworldTimelines, readChanges, readTimeline, sample, sunTurn } from '../src/render/attributes.js';
import { eyeAt, stepEye } from '../src/render/entity/anim.js';
import { EndFlash, Environment, viewBlocks, type AirInput, type Env } from '../src/render/env.js';
import { BiomeBlend, OVERWORLD, WorldLook, columnBiomes, temperatureAt, type BiomeSource, type Dimension } from '../src/render/world-look.js';
import type { Biome } from '../src/shared/data.js';

const V8 = '1.8.9', V12 = '1.12.2', V16 = '1.16.5', V26 = '26.4.1';
const PLAINS: Biome = { name: 'plains', id: 0, temperature: 0.8, downfall: 0.4, water: 0, visual: { sky_color: '#78a7ff' } };
const WASTES: Biome = { name: 'nether_wastes', id: 1, temperature: 2, downfall: 0, precipitation: false, water: 0, visual: { fog_color: '#330808' } };
const VOID: Biome = { name: 'the_end', id: 2, temperature: 0.5, downfall: 0.5, precipitation: false, water: 0, visual: { fog_color: '#181318', sky_color: '#000000' } };
const NETHER: Dimension = { ...OVERWORLD, type: 'minecraft:the_nether', hasSkyLight: false, hasCeiling: true, ambientLight: 0.1 };
const END: Dimension = { ...OVERWORLD, type: 'minecraft:the_end' };
const all = (id: number): BiomeSource => ({ flat: true, biome: () => id });
/** Looking along +x and −x. */
const EAST = -Math.PI / 2, WEST = Math.PI / 2;

function input(game: string, over: Partial<AirInput> = {}, dimension: Dimension = OVERWORLD, biomes: Biome[] = [PLAINS, WASTES, VOID]): AirInput {
  const modern = game === V26;
  return {
    look: new WorldLook(profileOf(game), modern ? { ...dimension, minY: dimension === OVERWORLD ? -64 : 0 } : dimension, biomes), clock: 6000, gameTime: 0, tick: 100, partial: 0,
    rain: 0, thunder: 0, flash: 0, view: 128, camera: { x: 0, y: 70, z: 0, yaw: 0, pitch: 0 }, feetY: 68, medium: 'air', light: 0xf0, biomes: all(0), effects: {}, boss: { darken: false, fog: false },
    options: { brightness: 0, clouds: 'fancy', cloudRange: 128, fogOverSky: true }, ...over,
  };
}
const compute = (i: AirInput): Env => new Environment(() => 0).compute(i);
/** Colours in 0..255; one apart at most. */
function near(got: ArrayLike<number>, want: number[], by = 1): void {
  const g = Array.from(got).slice(0, want.length).map(v => v * 255);
  g.forEach((v, i) => expect(Math.abs(v - want[i]), `${g.map(x => x.toFixed(1))} for ${want}`).toBeLessThanOrEqual(by));
}

describe('without the fog at the end of the view', () => {
  const options = { ...input(V26).options, fog: false };
  it('the world ends with an edge, as far away as with it', () => {
    for (const v of [V8, V16, V26]) {
      const [plain, bare] = [compute(input(v)), compute(input(v, { options }))].map(e => ({ ...e.air }));
      expect(plain.viewStart).toBeLessThan(plain.viewEnd);
      expect(bare).toEqual({ ...plain, viewStart: plain.viewEnd });
    }
  });
  it('water and blindness hide as much as before', () => {
    const effects = { blindness: { amp: 0, left: 400 } };
    for (const v of [V8, V16, V26]) for (const over of [{ medium: 'water' as const }, { effects }]) {
      const reach = (o: Partial<AirInput>): number => compute(input(v, { ...over, ...o })).air.reach;
      expect(reach({ options })).toBe(reach({}));
      expect(reach({})).toBeLessThan(128);
    }
  });
});

describe('versions', () => {
  it('picks the row of the game version, 1.8.9 without one', () => {
    expect(profileOf()).toBe(profileOf(V8));
    expect([V8, V12, V16, '26.1', V26].map(v => profileOf(v).family)).toEqual(['legacy', 'legacy', 'classic', 'modern', 'modern']);
    expect([V8, V12, V16, V26].map(v => profileOf(v).cloudY)).toEqual([128.33, 128.33, 128.33, 192.33]);
    expect(profileOf('1.12.1')).toBe(profileOf(V12));
    expect(profileOf('26')).toBe(profileOf('26.3'));
    expect(['26.1', '26.3', '26.4', V26].map(v => profileOf(v).fogOverSky)).toEqual([false, false, true, true]);
    expect([V8, V16, V26].map(v => profileOf(v).brightness)).toEqual([0, 0, 0.5]);
  });

  it('eases the eyes down over a few ticks from 1.14 on, before that they snap', () => {
    const old = { now: STANDING_EYE, prev: STANDING_EYE }, v8 = profileOf(V8);
    stepEye(old, v8.sneakEye, v8.eyeEases);
    expect([eyeAt(old, 0), eyeAt(old, 1)]).toEqual([1.54, 1.54]);
    const now = { now: STANDING_EYE, prev: STANDING_EYE }, v26 = profileOf(V26);
    stepEye(now, v26.sneakEye, v26.eyeEases);
    expect(eyeAt(now, 0)).toBe(1.62);
    expect(eyeAt(now, 1)).toBeCloseTo((1.62 + 1.27) / 2);
    for (let i = 0; i < 12; i++) stepEye(now, v26.sneakEye, v26.eyeEases);
    expect(eyeAt(now, 0.5)).toBeCloseTo(1.27, 3);
  });
});

describe('the sun', () => {
  it('stands overhead at noon, sets in the west and rises in the east', () => {
    for (const game of [V8, V26]) {
      const e = compute(input(game));
      expect(e.sunDir[1]).toBeCloseTo(1, 5);
      for (const [clock, x] of [[23500, 1], [1000, 1], [11000, -1], [12500, -1]]) expect(Math.sign(compute(input(game, { clock })).sunDir[0]), `${game} at ${clock}`).toBe(x);
      expect(compute(input(game, { clock: 18000 })).sunDir[1]).toBeCloseTo(-1, 5);
    }
  });

  it('goes the same way in the timeline of 26.x as before, to a sixteenth of a degree', () => {
    const [day] = overworldTimelines(), out: number[] = [];
    for (let t = 0; t < 24000; t += 250) {
      const was = sunTurn(t) * 360, is = sample(day.sun_angle!, t, out)[0];
      expect(Math.abs(((is - was + 540) % 360) - 180), `at ${t}`).toBeLessThan(0.0625);
    }
    expect([0, 3000, 12000, 18000, 23000].map(t => Math.round(sunTurn(t) * 36000) / 100)).toEqual([282.43, 325.43, 77.57, 180, 266.53]);
  });

  it('the moon has eight phases', () => {
    for (const game of [V8, V26]) expect([0, 1, 4, 7, 8, 9].map(day => compute(input(game, { clock: day * 24000 + 18000 })).moonPhase), game).toEqual([0, 1, 4, 7, 0, 1]);
  });

  it('stars come out at night, not in rain', () => {
    for (const game of [V8, V26]) {
      expect(compute(input(game)).stars).toBe(0);
      expect(compute(input(game, { clock: 18000 })).stars).toBeCloseTo(0.5, 5);
      expect(compute(input(game, { clock: 12000 })).stars).toBeCloseTo(0.0511, 2);
      const wet = compute(input(game, { clock: 18000, rain: 1 }));
      expect([wet.stars, wet.celestial]).toEqual([0, 0]);
    }
  });
});

describe('colours of the overworld', () => {
  const at = (game: string, over: Partial<AirInput>): Env => compute(input(game, over));
  it('noon', () => {
    for (const game of [V8, V16, V26]) {
      const e = at(game, {});
      near(e.skyColor, [120, 167, 255]);
      near(e.air.color, [178.6, 206.9, 255]);
      near(e.clouds.color, [255, 255, 255]);
      expect(e.twilight[3]).toBeLessThan(0.001);
    }
  });
  it('sunset, looking at it and away', () => {
    near(at(V26, { clock: 12732 }).skyColor, [62.4, 86.9, 132.7]);
    near(at(V26, { clock: 12732, camera: { x: 0, y: 70, z: 0, yaw: WEST, pitch: 0 } }).air.color, [188.6, 96.8, 66.5]);
    near(at(V26, { clock: 12732 }).twilight, [218, 99, 51, 254]);
    for (const game of [V8, V16]) {
      near(at(game, { clock: 12732 }).skyColor, [63.6, 88.5, 135.1]);
      near(at(game, { clock: 12732, camera: { x: 0, y: 70, z: 0, yaw: WEST, pitch: 0 }, light: 0xff }).air.color, [189, 97.1, 67]);
      near(at(game, { clock: 12732 }).clouds.color, [147.1, 147.1, 153.1]);
    }
    const away = at(V26, { clock: 12732, camera: { x: 0, y: 70, z: 0, yaw: EAST, pitch: 0 } }).air.color;
    expect(away[2]).toBeGreaterThan(away[0]);
    near(at(V26, { clock: 13035 }).air.color, [68.8, 79.6, 101.4]);
  });
  it('midnight', () => {
    near(at(V26, { clock: 18000 }).skyColor, [0, 0, 0]);
    near(at(V26, { clock: 18000 }).air.color, [9.2, 10.3, 17.9]);
    near(at(V16, { clock: 18000 }).air.color, [9.4, 10.5, 18.7]);
    // before 1.13 the fog goes with the light around: 4 of 15 levels are left of the sky's at night
    const v = 4 / 15, k = (v / (4 - 3 * v)) * 0.75 + 0.25;
    near(at(V8, { clock: 18000, light: 0x40 }).air.color, [9.4, 10.5, 18.7].map(c => c * 0.25), 2.5);
    const e = new Environment(() => 0), i = input(V8, { clock: 18000 });
    for (let tick = 100; tick < 300; tick++) e.compute({ ...i, tick });
    near(e.env.air.color, [9.4 * k, 10.5 * k, 18.7 * k]);
    expect(e.env.darkening).toBe(11);
    expect(at(V26, { clock: 18000 }).darkening).toBe(11);
  });
  it('rain', () => {
    for (const game of [V8, V16, V26]) {
      const e = at(game, { rain: 1, light: 0xff });
      near(e.skyColor, [103.2, 114.9, 136.9]);
      near(e.air.color, [87.7, 98.6, 139.8]);
    }
    near(at(V8, { rain: 1 }).clouds.color, [158.1, 158.1, 158.1]);
    // the light goes down by 5/16, on 26.x towards the night's
    expect(at(V8, { rain: 1 }).light.sun).toBeCloseTo(0.75);
    expect(at(V26, { rain: 1 }).light.skyFactor).toBeCloseTo(1 - 0.76 * 0.3125);
    // thunder counts only as far as it rains
    expect(at(V26, { rain: 0, thunder: 1 }).thunder).toBe(0);
  });
  it('a strike of lightning lights the sky and the ground', () => {
    const v8 = at(V8, { clock: 18000, flash: 1 }), v26 = at(V26, { clock: 18000, flash: 1 });
    near(v8.skyColor, [0.36 * 255, 0.36 * 255, 0.45 * 255]);
    expect(v8.light.flash).toBe(true);
    near(v26.skyColor, [0.176 * 255, 0.176 * 255, 0.22 * 255]);
    expect(v26.light.skyFactor).toBe(1);
  });
});

describe('other worlds', () => {
  it('the Nether has fog and no sky', () => {
    for (const [game, end] of [[V8, 64], [V16, 64], [V26, 96]] as const) {
      const e = compute(input(game, { biomes: all(1), light: 0x0f }, NETHER));
      expect(e.sky, game).toBe('none');
      near(e.air.color, game === V8 ? [41.5, 6.2, 6.2] : [41.5, 6.5, 6.5]);
      expect(e.air.reach).toBe(end);
      expect([e.clouds.mode, e.rain]).toEqual(['off', 0]);
      expect(e.light.ambient).toBe(0.1);
    }
    const v26 = compute(input(V26, { biomes: all(1) }, NETHER));
    expect([v26.air.start, v26.air.end]).toEqual([10, 96]);
    near(v26.light.ambientColor, [0x30, 0x28, 0x21]);
    expect(v26.light.skyFactor).toBe(0);
  });

  it('the End has its own sky and light, and flashes on 26.x', () => {
    for (const game of [V8, V16, V26]) {
      const e = compute(input(game, { biomes: all(2) }, END, [PLAINS, WASTES, game === V16 ? { ...VOID, visual: { fog_color: '#a080a0', sky_color: '#000000' } } : VOID]));
      expect(e.sky).toBe('end');
      near(e.air.color, [19.5, 15.5, 19.5]);
      expect(e.clouds.mode).toBe('off');
      expect(e.light.end).toBe(game !== V26);
      expect(e.air.reach).toBe(game === V8 ? 64 : 128);
    }
    const flash = new EndFlash();
    for (let n = 1; n < 40; n++) {
      let most = 0, lit = 0;
      for (let t = 0; t < 600; t++) { const s = flash.at(n * 600 + t); most = Math.max(most, s); if (s > 0) lit++; }
      expect(most).toBeGreaterThan(0.99);
      expect(lit).toBeGreaterThanOrEqual(99);
      expect(lit).toBeLessThanOrEqual(380);
      expect(flash.x).toBeGreaterThanOrEqual(-60); expect(flash.x).toBeLessThanOrEqual(10);
    }
  });

  it('a server says what its dimension and biomes look like', () => {
    const type: Dimension = {
      ...OVERWORLD, type: 'mini:dusk', minY: 0, typeData: {
        skybox: 'overworld', timelines: [], attributes: { 'minecraft:visual/sky_color': '#ff0000', 'minecraft:visual/fog_color': 0x00ff00, 'minecraft:visual/sky_light_factor': { modifier: 'multiply', argument: 0.5 }, 'minecraft:audio/x': 1 },
      },
    };
    const look = new WorldLook(profileOf(V26), type, [PLAINS], [{ name: 'minecraft:plains', data: { temperature: 0, has_precipitation: 1, attributes: { 'minecraft:visual/fog_color': '#0000ff' } } }, null]);
    const e = compute(input(V26, { look, clock: 18000 }));
    // no timeline: it is the same day and night; the biome's fog goes before the dimension's
    near(e.skyColor, [255, 0, 0]);
    expect(e.light.skyFactor).toBe(0.5);
    expect(e.air.color[2]).toBeGreaterThan(0.7);
    expect(e.air.color[1]).toBeLessThan(0.01);
    expect(look.precipitation(0, 0, 64, 0)).toBe('snow');
    // 1.16 names the look
    const old = new WorldLook(profileOf(V16), { ...OVERWORLD, type: 'mini:hell', typeData: { effects: 'minecraft:the_nether', fixed_time: 18000 } });
    expect([old.sky, old.thickFog, old.fixedTime]).toEqual(['none', true, 18000]);
  });
});

describe('what hides the view', () => {
  const at = (game: string, over: Partial<AirInput>): Env => compute(input(game, over));
  it('ends the view as the version does', () => {
    const ends = (e: Env) => [e.air.viewStart, e.air.viewEnd, e.air.cylinder].map(v => (typeof v === 'number' ? Math.round(v * 10) / 10 : v));
    expect(ends(at(V8, {}))).toEqual([96, 128, false]);
    expect(ends(at(V26, {}))).toEqual([115.2, 128, true]);
    expect(ends(at(V26, { view: 32 }))).toEqual([28, 32, true]); // at least 4 blocks of it
    expect([viewBlocks(9), viewBlocks(2)]).toEqual([128, 32]);
    expect([at(V26, {}).air.start, at(V26, {}).air.end]).toEqual([0, 1024]);
    expect(at(V26, {}).air.overSky).toBe(true);
    expect(at(V8, {}).air.overSky).toBe(false);
  });

  it('rain on 26.x brings fog of its own, under the open sky', () => {
    const e = at(V26, { rain: 1 }).air;
    expect([e.start, e.end]).toEqual([-160, 768]);
    expect(at(V26, { rain: 1, light: 0x80 }).air.start).toBe(0);
  });

  it('water: near and blue at first, then the eyes get used to it', () => {
    const e = new Environment(() => 0), i = input(V26, { medium: 'water' });
    e.compute(i);
    near(e.env.air.color, [5, 5, 51]);
    expect([e.env.air.start, e.env.air.end]).toEqual([-8, 24]);
    for (let t = 1; t <= 50; t++) e.compute({ ...i, tick: 100 + t });
    expect(e.env.waterVision).toBeCloseTo(0.3);
    near(e.env.air.color, [11, 11, 112.2]);
    for (let t = 51; t <= 700; t++) e.compute({ ...i, tick: 100 + t });
    expect(e.env.air.end).toBeCloseTo(96);
    near(e.env.air.color, [25, 25, 255]);
    expect(e.env.cover).toEqual({ from: 40, to: 20 });
    const v8 = at(V8, { medium: 'water' }).air, v16 = at(V16, { medium: 'water' }).air;
    expect([v8.density, v8.squared, v16.density, v16.squared]).toEqual([0.1, false, 0.05, true]);
    near(v8.color, [5.1, 5.1, 51]);
  });

  it('lava, powder snow, blindness and darkness', () => {
    const blind = { blindness: { amp: 0, left: 200 } }, dark = { darkness: { amp: 0, left: 200 } };
    expect([at(V26, { medium: 'lava' }).air.end, at(V16, { medium: 'lava' }).air.reach, at(V8, { medium: 'lava' }).air.density]).toEqual([1, 1, 2]);
    expect(at(V26, { medium: 'lava', effects: { fire_resistance: { amp: 0, left: 9 } } }).air.end).toBe(5);
    expect(at(V26, { medium: 'powder_snow' }).sky).toBe('none');
    for (const game of [V8, V16, V26]) {
      const e = at(game, { effects: blind });
      near(e.air.color, [0, 0, 0]);
      expect([e.air.reach, e.air.skyEnd]).toEqual([5, 4]);
    }
    expect(at(V26, { effects: dark }).air.end).toBe(15);
    // darkness comes and goes in 22 ticks
    const e = new Environment(() => 0), i = input(V26);
    e.compute(i);
    for (let t = 1; t <= 11; t++) e.compute({ ...i, tick: 100 + t, partial: 1, effects: dark });
    expect(e.env.air.end).toBeCloseTo((128 + 15) / 2);
  });

  it('the void is dark, but not that of a flat world', () => {
    const deep = { camera: { x: 0, y: -60, z: 0, yaw: 0, pitch: 0 }, light: 0 }, noon = [178.6, 206.9, 255];
    const world = (flat?: boolean) => ({ look: new WorldLook(profileOf(V26), { ...OVERWORLD, minY: -64, flat }, [PLAINS]) });
    near(at(V26, deep).air.color, noon.map(c => c * 0.125 ** 2));
    near(at(V26, { ...deep, ...world(true) }).air.color, noon);
    // nobody said: a place down there that sees the sky is one
    near(at(V26, { ...deep, light: 0xf0 }).air.color, noon);
    near(at(V26, { ...deep, light: 0xf0, ...world(false) }).air.color, noon.map(c => c * 0.125 ** 2));
    expect([at(V8, { camera: { x: 0, y: 50, z: 0, yaw: 0, pitch: 0 } }).floor.depth, at(V8, {}).floor.depth, at(V16, {}).floor.depth]).toEqual([4, 7, 0]);
  });

  it('reaches the shaders as twelve numbers', () => {
    const { air } = at(V26, {}), block = airBlock({ air }, new Float32Array(12));
    expect([...block].slice(3).map(v => Math.round(v * 10) / 10)).toEqual([1, 0, 1024, 115.2, 128, 0, 0, 1, 0]);
  });
});

describe('between biomes', () => {
  it('fog and sky are mixed over the cells around, and sum to a whole', () => {
    const half: BiomeSource = { flat: true, biome: x => (x < 0 ? 0 : 1) }, b = new BiomeBlend();
    b.update(half, 0, 64, 0);
    expect(b.count).toBe(2);
    expect(b.weights[0]).toBeCloseTo(b.weights[1]);
    const deep: BiomeSource = { biome: x => (x < 0 ? 0 : 1) }, c = new BiomeBlend();
    c.update(deep, 0, 64, 0);
    expect(c.weights[0] / (c.weights[0] + c.weights[1])).toBeCloseTo(0.5);
    b.update(half, 14, 64, 0);
    expect([b.count, b.ids[0], b.here]).toEqual([1, 1, 1]);
    const colors = (x: number): number[] => { const a = new BiomeBlend(); a.update(half, x, 64, 0); return a.mean(id => (id ? [1, 0, 0] : [0, 0, 1]), [0, 0, 0]); };
    expect(colors(-3)[0]).toBeLessThan(colors(3)[0]);
  });

  it('comes from the tops of the columns where the page knows no more', () => {
    const cols = new Map([['-1,0', { biomes: new Uint16Array(256).fill(7) }]]), source = columnBiomes(cols);
    expect([source.biome(-1, 0, 5), source.biome(0, 0, 0)]).toEqual([7, -1]);
    const b = new BiomeBlend();
    b.update(source, -8, 64, 8);
    expect([b.count, b.ids[0]]).toEqual([1, 7]); // what is not loaded does not count
  });

  it('it gets colder with the height', () => {
    expect(temperatureAt(0.8, 5, 64, 5, false)).toBe(0.8);
    expect(temperatureAt(0.8, 5, 80, 5, true)).toBe(0.8);
    expect(temperatureAt(0.8, 5, 364, 5, false)).toBeLessThan(0.32);
    expect(temperatureAt(0.8, 5, 364, 5, true)).toBeCloseTo(0.45, 1);
  });
});

describe('timelines and changes', () => {
  it('reads the files of the game', () => {
    const t = readTimeline({ period_ticks: 100, tracks: { 'minecraft:visual/sky_color': { modifier: 'multiply', keyframes: [{ ticks: 10, value: '#ffffff' }, { ticks: 60, value: '#000000' }] }, 'minecraft:gameplay/other': { keyframes: [] } } });
    expect(Object.keys(t)).toEqual(['sky_color']);
    const v = (at: number): number => sample(t.sky_color!, at, [])[0];
    expect([v(10), v(35), v(60), v(85), v(0), v(110)].map(x => Math.round(x * 100) / 100)).toEqual([1, 0.5, 0, 0.5, 0.8, 1]);
    const phase = readTimeline({ period_ticks: 20, tracks: { 'minecraft:visual/moon_phase': { keyframes: [{ ticks: 0, value: 'full_moon' }, { ticks: 10, value: 'new_moon' }] } } });
    expect([0, 9, 10, 19, 20].map(at => sample(phase.moon_phase!, at, [])[0])).toEqual([0, 0, 4, 4, 0]);
  });

  it('leaves out what it does not know', () => {
    expect(readChanges({ 'minecraft:visual/sky_color': 'blue', 'minecraft:visual/nonsense': 1, 'minecraft:visual/fog_end_distance': { modifier: 'multiply', argument: 0.85 } })).toEqual({ fog_end_distance: { op: 'multiply', arg: [0.85] } });
    expect(readChanges(undefined)).toEqual({});
  });
});
