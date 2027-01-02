/** What the look of the picture takes from the session and the blocks around (render/look.ts). */
import { describe, expect, it } from 'vitest';
import { profileOf } from '../src/profile.js';
import { firstPerson } from '../src/render/entity/anim.js';
import type { Frame } from '../src/render/frame.js';
import { Look, effectsAt, mediumAt, type LookSession, type Surroundings } from '../src/render/look.js';
import type { WorldLook } from '../src/render/world-look.js';
import { POSE } from '../src/shared/protocol.js';
import type { WorldInfo } from '../src/shared/protocol2.js';
import { LookOptions } from '../src/ui/look-options.js';
import { LAVA, WATER } from '../src/world/box.js';
import { Grounds } from '../src/world/link.js';

const NETHER: WorldInfo = { dimension: 'minecraft:the_nether', type: 'minecraft:the_nether', minY: 0, height: 256, hasSkyLight: false, hasCeiling: true, ambientLight: 0.1, seaLevel: 32, biomes: [{ name: 'minecraft:crimson_forest' }] };
const OVER: WorldInfo = { dimension: 'minecraft:overworld', type: 'minecraft:overworld', minY: -64, height: 384, hasSkyLight: true, hasCeiling: false, ambientLight: 0, seaLevel: 63, biomes: [{ name: 'minecraft:plains' }] };

const session = (over: Partial<LookSession> = {}): LookSession => ({
  profile: profileOf('26.4.1'), worldMinY: 0, viewDistance: 9, rain: 0, thunder: 0, timeOfDay: () => 6000, worldAge: () => 100, self: { view: firstPerson(), death: 0 }, ...over,
});
const frame = (over: Partial<Frame> = {}): Frame => ({
  tick: 50, partial: 0, serverNow: 0, mode: 'fp', cam: { x: 0.5, y: 70, z: 0.5, yaw: 0, pitch: 0 }, self: { pose: { t: 0, x: 0.5, y: 68, z: 0.5, yaw: 0, pitch: 0, headYaw: 0, flags: 0 }, viewPt: 0 }, ...over,
} as Frame);
const options = (look = '') => new LookOptions({ get: () => null, set: () => {} }, new URLSearchParams({ look }));
const dry: Surroundings = { lightAt: (_x, _y, _z, sky = 15) => sky << 4, shapeAt: () => 0 };
const none = { get: () => undefined };

describe('the blocks around the camera', () => {
  it('water ends a little below the next block, unless more is above', () => {
    const pool = (top: number, kind = WATER) => ({ shapeAt: (_x: number, y: number) => (y < top ? kind : 0) });
    expect([mediumAt(pool(64), 0, 63.5, 0), mediumAt(pool(64), 0, 63.95, 0), mediumAt(pool(65), 0, 63.95, 0), mediumAt(pool(64), 0, 64, 0)]).toEqual(['water', 'air', 'water', 'air']);
    expect(mediumAt(pool(64, LAVA), 0, 63.5, 0)).toBe('lava');
    expect(mediumAt({ shapeAt: () => 16 }, 0, 63.5, 0)).toBe('air');
  });
});

describe('effects', () => {
  it('count down by the client tick and are gone at the end', () => {
    const e = { effects: { 'minecraft:speed': { amp: 1, until: 100 }, 'minecraft:darkness': {} } }, out = { old: { amp: 0, left: 1 } };
    expect(effectsAt(e, 40, out)).toEqual({ speed: { amp: 1, left: 60 }, darkness: { amp: 0, left: Infinity } });
    expect(effectsAt(e, 100, out)).toEqual({ darkness: { amp: 0, left: Infinity } });
    expect(effectsAt(null, 0, out)).toEqual({});
  });
});

describe('Look', () => {
  it('follows the bot into another dimension', () => {
    let info: WorldInfo | null = OVER;
    const look = new Look(session(), options(), () => info, () => dry, none), f = frame();
    look.biomes([{ name: 'plains', temperature: 0.8, downfall: 0.4, water: 0 }, { name: 'crimson_forest', temperature: 2, downfall: 0, precipitation: false, water: 0, visual: { fog_color: '#330303' } }]);
    look.compute(f, 0);
    const { env } = look.environment, first = env.look;
    expect([env.sky, env.brightness]).toEqual(['overworld', 1]);
    look.compute(f, 0);
    expect(env.look).toBe(first); // made once
    info = NETHER;
    look.compute(f, 0);
    expect(env.sky).toBe('none');
    // the registry's only biome, looked up in the version's files
    expect(env.air.color.map(v => Math.round(v * 255))[0]).toBeGreaterThan(env.air.color.map(v => Math.round(v * 255))[1] * 8);
    expect(env.brightness).toBeCloseTo(0.1);
  });

  it('has the air of the biome also when the ground comes after the first picture, or changes around a bot that stands', () => {
    for (const game of ['1.16.5', '26.4.1']) {
      const ground = new Grounds(), info: WorldInfo = { ...NETHER, biomes: [{ name: 'minecraft:warped_forest' }, { name: 'minecraft:crimson_forest' }] };
      const look = new Look(session({ profile: profileOf(game) }), options(), () => info, () => dry, ground), f = frame();
      look.biomes(['#1a051a', '#330303'].map((fog_color, i) => ({ name: ['warped_forest', 'crimson_forest'][i], temperature: 2, downfall: 0, precipitation: false, water: 0, visual: { fog_color } })));
      const red = (): number => { look.compute(f, 0); const [r, , b] = look.environment.env.air.color; return r / b; };
      const biomes = (id: number): void => { for (let cx = -2; cx <= 2; cx++) for (let cz = -2; cz <= 2; cz++) ground.set(`${cx},${cz}`, { top: new Int16Array(256), biomes: new Uint16Array(256).fill(id) }); };
      expect(red()).toBeCloseTo(1);
      // (the same tick: a recording that stands still has no other)
      biomes(1);
      expect(red()).toBeGreaterThan(10);
      biomes(0);
      expect(red()).toBeCloseTo(1);
    }
  });

  it('looks at the ground again only when that changed or the camera moved', () => {
    const ground = new Grounds(), f = frame();
    let asked = 0;
    const counted = { get: (k: string) => { asked++; return ground.get(k); }, get version() { return ground.version; } };
    const look = new Look(session(), options(), () => OVER, () => dry, counted), cost = (): number => { const before = asked; f.tick++; look.compute(f, 0); return asked - before; };
    f.tick = 50;
    cost();
    expect([cost(), cost()]).toEqual([0, 0]);
    ground.set('0,0', { top: new Int16Array(256), biomes: new Uint16Array(256) });
    expect([cost() > 0, cost()]).toEqual([true, 0]);
    f.cam.x += 1;
    expect([cost() > 0, cost()]).toEqual([true, 0]);
    ground.delete('0,0');
    expect([cost() > 0, cost()]).toEqual([true, 0]);
  });

  it('takes the field of view, the reach and the overlays from bot and options', () => {
    const s = session({ panels: { status: { gameMode: 1, frozen: 70 } as never, effects: null, bossBars: { bars: { a: { title: '', progress: 1, darken: true, fog: true, at: 0 } } }, held: { id: 'minecraft:bow' } } });
    s.self.view.use = 20;
    const look = new Look(s, options('fov:90,vignette:0'), () => OVER, () => dry, none), f = frame();
    f.self!.pose.flags = POSE.SPRINT;
    look.compute(f, 0);
    expect((f.fov * 180) / Math.PI).toBeCloseTo(90 * 1.15 * 0.85);
    expect([look.reach, look.body.frozen, look.shown.vignette, look.shown.overlays]).toEqual([5, 70, false, true]);
    expect(look.environment.env.air.reach).toBe(96); // the boss bar's fog
    look.compute({ ...f, mode: 'free' } as Frame, 0);
    expect(new Look(session(), options('outline:0'), () => OVER, () => dry, none)).toBeTruthy();
    const off = new Look(session(), options('outline:0'), () => OVER, () => dry, none);
    off.compute(frame(), 0);
    expect(off.reach).toBe(0);
  });

  it('counts heights from the bottom of the world, also in the old recordings', () => {
    // revision 1 shows a world from −64 on as rows from 0
    const old = { ...OVER, minY: 0, biomes: [] }, look = new Look(session({ worldMinY: -64 }), options(), () => old, () => dry, none), f = frame();
    f.cam = { ...f.cam, y: 70 + 64 };
    look.compute(f, 0);
    const { env } = look.environment;
    expect(env.look.minY).toBe(-64);
    expect(env.clouds.above).toBeCloseTo(192.33 - 70);
    expect(look.depth).toBeGreaterThan(2048);
  });

  it('looks out of a pumpkin on the head, not out of one in the hand', () => {
    const with_ = (slots: Record<string, { id: string }>): boolean => {
      const look = new Look(session({ panels: { status: null, effects: null, bossBars: null, held: null, inventory: { slots: slots as never } } }), options(), () => OVER, () => dry, none);
      look.compute(frame(), 0);
      return look.body.pumpkin;
    };
    expect([with_({ 5: { id: 'minecraft:carved_pumpkin' } }), with_({ 36: { id: 'minecraft:carved_pumpkin' } }), with_({ 5: { id: 'minecraft:diamond_helmet' } }), with_({})]).toEqual([true, false, false, false]);
  });

  it('has the dark of the void where the camera is, not where the bot stands', () => {
    // (up to 1.12.2 it goes by the feet; the free camera has none)
    const old = { ...OVER, minY: 0, biomes: [] };
    const fog = (mode: Frame['mode'], y: number): number => {
      const look = new Look(session({ profile: profileOf('1.8.9') }), options(), () => old, () => dry, none), f = frame({ mode });
      f.self!.pose.y = 4;
      f.cam = { ...f.cam, y };
      look.compute(f, 0);
      return look.environment.env.air.color[2];
    };
    expect(fog('free', 60)).toBeCloseTo(fog('fp', 5.6)); // (a flat world, by its light)
    expect(fog('free', 60)).toBeGreaterThan(0.8);
  });

  it('sees by the ground that a world is flat, also from under a roof', () => {
    const roof: Surroundings = { ...dry, lightAt: () => 0x80 };
    /** Tops of the columns: `most`, with `other` in one of five; `far`: how many columns there are. */
    const look = (most: number, other = most, far = 9): WorldLook => {
      const ground = { get: (key: string) => { const [cx, cz] = key.split(',').map(Number); return Math.max(Math.abs(cx), Math.abs(cz)) > far ? undefined : { top: [cx === 0 ? other : most], biomes: [0] }; } };
      const l = new Look(session(), options(), () => OVER, () => roof, ground);
      l.compute(frame({ cam: { x: -0.5, y: -40, z: 0.5, yaw: 0, pitch: 0 } }), 0);
      return l.environment.env.look;
    };
    expect([look(-60).flat, look(-60, 120).flat, look(70).flat, look(70, -20).flat, look(-60, -60, 1).flat]).toEqual([true, true, false, false, undefined]);
    expect([look(-60).flatAt(-40, 8), look(70).flatAt(-40, 15), look(-60, -60, 1).flatAt(-40, 8)]).toEqual([true, false, false]);
  });

  it('shows a strike only when flashes are wanted', () => {
    const sky = (o: string): number => { const l = new Look(session({ timeOfDay: () => 18000 }), options(o), () => OVER, () => dry, none); l.compute(frame(), 1); return l.environment.env.skyColor[2]; };
    expect(sky('')).toBeGreaterThan(0.2);
    expect(sky('flashes:0')).toBe(0);
  });
});
