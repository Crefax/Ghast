/**
 * The world's light and air for a picture: sky, fog and cloud colours, how far one sees, sun, moon and stars, the light
 * of the lightmap, rain. One `AirInput` in, one `Env` out that every renderer reads; pure, no GL.
 *
 * The three families compute it differently: 1.8.9 / 1.12.2 and 1.16.5 from the sun's height and the biome
 * (`older`), 26.x from the attributes of the place (`modern`, attributes.ts). What a world is for as long as the bot is
 * in it comes from a `WorldLook` (world-look.ts).
 */
import { clamp } from '../math.js';
import { profileOf, type VersionProfile } from '../profile.js';
import { starlight, sunTurn, twilight, type Value } from './attributes.js';
import { JavaRandom } from '../world/rng.js';
import { fillLightmap, lightCurve, lightInput, type LightInput } from './light-tone.js';
import { BiomeBlend, OVERWORLD, WorldLook, temperatureAt, warmSky, type BiomeSource, type Rgb, type SkyKind } from './world-look.js';

export type { Rgb } from './world-look.js';

/** Fog of the renderers that do not know air.ts yet (`u_fog`): start and end in blocks, 1 when the distance is the cylinder's (gl.ts FOG). */
export type Fog = [start: number, end: number, cylinder: number];

/** The fog. air.ts brings it to the shaders. */
export interface AirLook {
  color: Rgb;
  /** What the air itself hides, by the distance: from `start` on, all of it at `end`. */
  start: number; end: number;
  /** What the end of the view hides, by the distance or (`cylinder`) the larger of the horizontal and the vertical one. */
  viewStart: number; viewEnd: number; cylinder: boolean;
  /** Before 26, in water and lava: not from start to end but 1 − e^(−density · distance), `squared`: of the square. 0: not so. */
  density: number; squared: boolean;
  /** The same for the sky itself, which fades from here to `skyEnd` blocks. */
  skyStart: number; skyEnd: number;
  /** Far blocks fade into the sky behind them. */
  overSky: boolean;
  /** Nothing can be seen from here on. */
  reach: number;
}

/** `fancy`: with sides, four blocks thick; `fast`: flat. */
export type CloudMode = 'fancy' | 'fast' | 'off';

export interface CloudLook {
  mode: CloudMode;
  /** Their underside, blocks above the camera. */
  above: number;
  /** Red, green, blue, alpha; alpha 0: none. */
  color: Value;
  /** 26.x: they fade out up to this distance. Before (0) they go into the fog like blocks. */
  end: number;
  /** Blocks per texel, and how far the texture has gone towards the west and north. */
  cell: number; shiftX: number; shiftZ: number;
}

/** What the renderers need to know. */
export interface Env {
  /** The world of 26.x; else that of 1.8.9 to 1.16.5. */
  modern: boolean;
  /** `none` also where something hides the sky: only the fog's colour is behind the world then. */
  sky: SkyKind;
  skyColor: Rgb;
  /** Red, green, blue and strength of the sunrise or sunset. */
  twilight: Value;
  /** Radians since the highest point, towards the west. */
  sunAngle: number; moonAngle: number; starAngle: number;
  /** 0 full .. 4 new .. 7. */
  moonPhase: number;
  /** Brightness of the stars; sun and moon: 1, less in rain. */
  stars: number; celestial: number;
  /** 26.4: below `from` degrees over the horizon the sky begins to be fog, at `to` it is. */
  cover: { from: number; to: number } | null;
  /** Before: a dark plane so many blocks below the eye (0: none). */
  floor: { depth: number; color: Rgb };
  /** The End's flashes on 26.x: strength 0..1 and where, degrees. */
  endFlash: { strength: number; x: number; y: number };
  air: AirLook;
  clouds: CloudLook;
  /** Strength 0..1; thunder at most rain. */
  rain: number; thunder: number;
  /** What the lightmap is made of (light-tone.ts), and it: RGBA by `(sky * 16 + block) * 4`, new in every tick. */
  light: LightInput;
  tones: Uint8Array;
  /** The world this is about, and its age in ticks. */
  look: WorldLook;
  time: number;
  /** Levels the sky light loses at this time of day, 0..11. */
  darkening: number;
  /** How bright it is at the eyes, 0..1. */
  brightness: number;
  /** How well the eyes got used to the water, 0..1. */
  waterVision: number;
  /** What the camera is in. */
  medium: Medium;

  // for the renderers that do not use the above yet
  sunDir: Rgb; daylight: number; gamma: number; skyTop: Rgb; fogColor: Rgb; fog: Fog;
}

export type Medium = 'air' | 'water' | 'lava' | 'powder_snow';

/** Status effects by name without `minecraft:`; `left`: ticks until it ends (Infinity: it does not). */
export type StatusEffects = Partial<Record<string, { amp: number; left: number }>>;

/** What a picture's air is made of. Heights are the world's. */
export interface AirInput {
  look: WorldLook;
  /** The day clock in ticks, days included, and the age of the world; with their fractions. */
  clock: number; gameTime: number;
  /** The bot's client tick and its fraction. */
  tick: number; partial: number;
  /** As the server says, 0..1. */
  rain: number; thunder: number;
  /** A strike of lightning: 1, less in its last tick, 0 without one. */
  flash: number;
  /** How far the world is there in every direction, blocks. */
  view: number;
  camera: { x: number; y: number; z: number; yaw: number; pitch: number };
  /** Height of the bot's feet. */
  feetY: number;
  medium: Medium;
  /** Light at the camera, sky << 4 | block. */
  light: number;
  biomes: BiomeSource;
  effects: StatusEffects;
  boss: { darken: boolean; fog: boolean };
  options: AirOptions;
}

export interface AirOptions {
  brightness: number;
  clouds: CloudMode;
  /** How far 26.x shows clouds, chunks. */
  cloudRange: number;
  /** Far blocks fade into the sky where the version does so. */
  fogOverSky: boolean;
  /** Fog where the view ends (default); false: the world just ends there. */
  fog?: boolean;
}

/** How far the world is there in every direction, blocks: the server sends the columns nearer than `viewDistance`. */
export const viewBlocks = (viewDistance: number): number => Math.max(32, (viewDistance - 1) * 16);

const unit = (v: number): number => clamp(v, 0, 1);
const lerp = (a: number, b: number, k: number): number => a + (b - a) * k;
const FULL = Math.PI * 2, DEG = Math.PI / 180;
const NOWHERE: BiomeSource = { flat: true, biome: () => -1 };
const LAVA: Rgb = [0.6, 0.1, 0], SNOW: Rgb = [0x9f / 255, 0xbb / 255, 0xcc / 255];
/** What a darkening boss bar leaves of the fog. */
const BOSS: Rgb = [0.7, 0.6, 0.6];

function set(out: Rgb, r: number, g: number, b: number): Rgb { out[0] = r; out[1] = g; out[2] = b; return out; }
function copy(out: Rgb, from: ArrayLike<number>): Rgb { return set(out, from[0], from[1], from[2]); }
function mix(out: Rgb, to: ArrayLike<number>, k: number): Rgb { for (let i = 0; i < 3; i++) out[i] += (to[i] - out[i]) * k; return out; }

/** Turns a colour grey, `share` of the way to a grey of `level` times its brightness, in place. */
function grey(c: Rgb, level: number, share: number): Rgb {
  const g = (c[0] * 0.3 + c[1] * 0.59 + c[2] * 0.11) * level;
  for (let i = 0; i < 3; i++) c[i] += (g - c[i]) * share;
  return c;
}

/** Makes a colour as bright as it can be without changing its hue, by a share. */
function brighten(c: Rgb, share: number): void {
  const most = Math.max(c[0], c[1], c[2]);
  if (share > 0 && most > 0) for (let i = 0; i < 3; i++) c[i] *= 1 - share + share / most;
}

/** What is left of the sky light in rain and thunder. */
const wet = (rain: number, thunder: number): number => (1 - (rain * 5) / 16) * (1 - (thunder * 5) / 16);

/** How much the sky's colour is in the fog: less the farther one sees. */
const skyShare = (chunks: number): number => 1 - unit(0.25 + 0.75 * chunks / 32) ** 0.25;

/** Night vision: steady, and wavering in its last ten seconds. */
export function nightVision(effects: StatusEffects, vision: number, partial: number): number {
  const e = effects.night_vision;
  if (e) return e.left > 200 ? 1 : 0.7 + Math.sin((e.left - partial) * Math.PI * 0.2) * 0.3;
  return effects.conduit_power ? vision : 0;
}

/** The End's sky lights up once in every 600 ticks of its clock. */
export class EndFlash {
  private seed = -1;
  private from = 0;
  private length = 1;
  x = 0;
  y = 0;

  /** Strength at a time, 0..1. */
  at(clock: number): number {
    const seed = Math.max(0, Math.floor(clock / 600));
    if (seed !== this.seed) {
      const r = new JavaRandom(), part = (): number => (r.next32() >>> 8) / 0x1000000;
      r.setSeed(Math.floor(seed / 0x100000000), seed | 0);
      part();
      this.seed = seed;
      this.from = r.nextInt(201);
      this.length = 100 + r.nextInt(Math.min(380, 600 - this.from) - 99);
      this.x = part() * 70 - 60;
      this.y = part() * 360 - 180;
    }
    const t = clock - seed * 600 - this.from;
    return t > 0 && t < this.length ? Math.sin((t * Math.PI) / this.length) : 0;
  }
}

/** A number that changes once per tick and is drawn in between. */
class Eased {
  private last = 0;
  now = 0;
  set(v: number): void { this.last = this.now = v; }
  step(v: number): void { this.last = this.now; this.now = v; }
  at(partial: number): number { return this.last + (this.now - this.last) * partial; }
}

/** Ticks a picture may be behind before what eases starts from new. */
const GAP = 20;

export class Environment {
  readonly env: Env = {
    modern: false, sky: 'overworld', skyColor: [0, 0, 0], twilight: [0, 0, 0, 0], sunAngle: 0, moonAngle: Math.PI, starAngle: 0, moonPhase: 0, stars: 0, celestial: 1,
    cover: null, floor: { depth: 0, color: [0, 0, 0] }, endFlash: { strength: 0, x: 0, y: 0 },
    air: { color: [0, 0, 0], start: 0, end: 1024, viewStart: 0, viewEnd: 128, cylinder: false, density: 0, squared: false, skyStart: 0, skyEnd: 128, overSky: false, reach: 128 },
    clouds: { mode: 'off', above: 0, color: [1, 1, 1, 0], end: 0, cell: 12, shiftX: 0, shiftZ: 0 }, rain: 0, thunder: 0, light: lightInput(), tones: new Uint8Array(1024), look: new WorldLook(profileOf(), OVERWORLD), time: 0, darkening: 0, brightness: 1, waterVision: 0, medium: 'air',
    sunDir: [0, 1, 0], daylight: 1, gamma: 0, skyTop: [0, 0, 0], fogColor: [0, 0, 0], fog: [0, 128, 0],
  };

  private readonly blend = new BiomeBlend();
  private readonly flash = new EndFlash();
  private look: WorldLook | null = null;
  /** Of the biomes that {@link blend} was made of. */
  private biomes: number | undefined;
  private tick = NaN;
  private time = 0;
  private readonly rain = new Eased();
  private readonly thunder = new Eased();
  private readonly boss = new Eased();
  /** Before 1.13: the fog is darker in dark places. */
  private readonly fogLight = new Eased();
  private readonly darkness = new Eased();
  private flicker = 0;
  /** Ticks under water, up to 600. */
  private wetTicks = 0;
  /** How much of the rain's own fog is there. */
  private rainFog = 0;
  /** 1.16.5: the water's colour goes to that of another biome in five seconds. */
  private readonly water = { now: [0, 0, 0] as Rgb, from: [0, 0, 0] as Rgb, to: [0, 0, 0] as Rgb, since: NaN };

  /** `random`: for the flicker of torches. */
  constructor(private readonly random: () => number = Math.random) {}

  /** The environment of a picture. The result is the same object every time. */
  compute(i: AirInput): Env {
    const e = this.env, { look, partial } = i, { version } = i.biomes, other = look !== this.look || version !== this.biomes, fresh = i.tick !== this.tick || other;
    // (the first pictures are drawn before the worker has told of any ground)
    if (other) { this.biomes = version; this.blend.forget(); }
    if (look !== this.look) { this.look = look; this.tick = NaN; }
    e.medium = i.medium;
    e.look = look;
    e.time = i.gameTime;
    this.advance(i);
    e.rain = look.weather ? this.rain.at(partial) : 0;
    e.thunder = look.weather ? this.thunder.at(partial) : 0;
    e.celestial = 1 - e.rain;
    e.waterVision = i.medium === 'water' ? this.vision() : 0;
    this.blend.update(i.biomes, i.camera.x, i.camera.y, i.camera.z);

    const l = e.light;
    l.formula = look.profile.family;
    l.brightness = i.options.brightness;
    l.nightVision = nightVision(i.effects, e.waterVision, partial);
    l.boss = this.boss.at(partial);
    l.ambient = look.ambient;
    e.modern = look.modern;
    if (look.layers) this.modern(i, e); else this.older(i, e);
    this.clouds(i, e.clouds);
    this.finish(i, e);
    if (fresh) fillLightmap(e, e.tones);
    return e;
  }

  private clouds({ look, options, gameTime }: AirInput, c: CloudLook): void {
    c.mode = c.color[3] > 0 ? options.clouds : 'off';
    // (the flat clouds of 1.8.9 and 1.12.2 have smaller cells that begin elsewhere)
    const small = look.profile.family === 'legacy' && c.mode === 'fast';
    c.cell = small ? 8 : 12;
    c.shiftX = (gameTime * 0.03) % (c.cell * 256);
    c.shiftZ = small ? 0 : 3.96;
  }

  /** What changes once per tick. */
  private advance(i: AirInput): void {
    const ticks = i.tick - this.tick, thunder = i.thunder * i.rain, dark = i.effects.darkness, gloomy = dark && dark.left > 22 ? 1 : 0;
    const bright = this.fogTarget(i);
    if (!(ticks >= 0 && ticks <= GAP)) {
      this.rain.set(i.rain); this.thunder.set(thunder); this.boss.set(i.boss.darken ? 1 : 0); this.fogLight.set(bright); this.darkness.set(gloomy);
      this.wetTicks = 0;
      this.rainFog = this.rainFogTarget(i);
      this.water.since = NaN;
    } else {
      for (let n = 0; n < ticks; n++) {
        this.rain.step(i.rain); this.thunder.step(thunder);
        this.boss.step(unit(this.boss.now + (i.boss.darken ? 0.05 : -0.0125)));
        this.fogLight.step(this.fogLight.now + (bright - this.fogLight.now) * 0.1);
        this.darkness.step(this.darkness.now + clamp(gloomy - this.darkness.now, -1 / 22, 1 / 22));
        this.wetTicks = clamp(this.wetTicks + (i.medium === 'water' ? 1 : -10), 0, 600);
        const r = this.random;
        this.flicker = (this.flicker + (r() - r()) * r() * r() * 0.1) * 0.9;
      }
      this.rainFog += (this.rainFogTarget(i) - this.rainFog) * Math.min(1, Math.max(0, i.tick + i.partial - this.time) * 0.2);
    }
    this.tick = i.tick;
    this.time = i.tick + i.partial;
    this.env.light.flicker = this.flicker;
  }

  private vision(): number { return Math.min(1, this.wetTicks / 100) * 0.6 + unit((this.wetTicks - 100) / 500) * 0.4; }

  private rainFogTarget(i: AirInput): number {
    return i.look.weather ? i.rain * unit(((i.light >> 4) - 8) / 7) * (i.look.biome(this.blend.here).rains ? 1 : 0.5) : 0;
  }
  private fogTarget(i: AirInput): number {
    const share = i.view / 16 / 32;
    return this.brightnessOf(i) * (1 - share) + share;
  }
  /** How bright a place with the light at the camera is, by the darkening of the last picture. */
  private brightnessOf(i: AirInput): number {
    return lerp(i.look.ambient, 1, lightCurve(Math.max((i.light >> 4) - this.env.darkening, i.light & 15, 0) / 15));
  }

  /** Whether the camera looks towards the sun's side of the horizon, 0..1. */
  private towardsSun(i: AirInput, sunAngle: number): number {
    const { yaw, pitch } = i.camera, x = -Math.sin(yaw) * Math.cos(pitch);
    return Math.max(0, Math.sin(sunAngle) > 0 ? -x : x);
  }

  // ---- 1.8.9 to 1.16.5

  private older(i: AirInput, e: Env): void {
    const { look, camera, view: far } = i, { rain, thunder, air, light: l } = e, legacy = look.profile.family === 'legacy', chunks = far / 16;
    const clock = look.fixedTime ?? i.clock, turn = sunTurn(clock), height = Math.cos(turn * FULL), day = unit(height * 2 + 0.5);
    e.sunAngle = e.starAngle = turn * FULL;
    e.moonAngle = e.sunAngle + Math.PI;
    e.moonPhase = ((Math.floor(clock / 24000) % 8) + 8) % 8;
    e.stars = starlight(turn) * (1 - rain);
    twilight(turn, e.twilight);
    if (look.sky !== 'overworld') e.twilight[3] = 0;
    e.sky = chunks >= 4 ? look.sky : 'none';
    e.endFlash.strength = 0;
    e.darkening = Math.floor((1 - day * wet(rain, thunder)) * 11);
    l.sun = unit(height * 2 + 0.2) * wet(rain, thunder) * 0.8 + 0.2;
    l.flash = i.flash > 0;
    l.end = look.sky === 'end';

    // the sky
    const biome = look.biome(this.blend.here), sky = e.skyColor;
    if (legacy) { if (l.end) set(sky, 0, 0, 0); else warmSky(temperatureAt(biome.temperature, camera.x, camera.y, camera.z, false), sky); } else copy(sky, biome.sky);
    for (let k = 0; k < 3; k++) sky[k] *= day;
    grey(sky, 0.6, rain * 0.75);
    grey(sky, 0.2, thunder * 0.75);
    if (i.flash > 0) mix(sky, FLASH, i.flash * 0.45);

    // the clouds
    const c = e.clouds, white = tint;
    grey(set(white, 1, 1, 1), 0.6, rain * 0.95);
    white[0] *= day * 0.9 + 0.1; white[1] *= day * 0.9 + 0.1; white[2] *= day * 0.85 + 0.15;
    grey(white, 0.2, thunder * 0.95);
    for (let k = 0; k < 3; k++) c.color[k] = white[k];
    c.color[3] = look.clouds ? 0.8 : 0;
    c.above = look.profile.cloudY - camera.y;
    c.end = 0;

    // the fog's colour
    const fog = air.color;
    if (!legacy) this.blend.mean(id => look.biome(id).fog, fog);
    else if (look.sky === 'none') set(fog, 0.2, 0.03, 0.03);
    else if (l.end) set(fog, 0xa0 / 255, 0x80 / 255, 0xa0 / 255);
    else set(fog, 0.7529412, 0.84705883, 1);
    if (l.end) for (let k = 0; k < 3; k++) fog[k] *= 0.15;
    else if (look.sky === 'overworld') { fog[0] *= day * 0.94 + 0.06; fog[1] *= day * 0.94 + 0.06; fog[2] *= day * 0.91 + 0.09; }
    if (chunks >= 4) mix(fog, e.twilight, this.towardsSun(i, e.sunAngle) * e.twilight[3]);
    mix(fog, sky, skyShare(chunks));
    for (let k = 0; k < 3; k++) fog[k] *= (1 - rain * (k < 2 ? 0.5 : 0.4)) * (1 - thunder * 0.5);
    if (i.medium === 'lava') copy(fog, LAVA);
    else if (i.medium === 'water') {
      const breath = legacy && i.effects.water_breathing ? 0.6 : 0;
      if (legacy) set(fog, 0.02 + breath, 0.02 + breath, 0.2 + breath); else this.waterColor(biome.waterFog, i.gameTime, fog);
    }
    const { blindness } = i.effects;
    const flat = look.flatAt(camera.y, i.light >> 4);
    let depth = (legacy ? i.feetY : camera.y) / (flat ? 1 : VOID);
    if (blindness) depth *= blindness.left < 20 ? 1 - blindness.left / 20 : 0;
    const left = (depth < 1 && (legacy || i.medium !== 'lava') ? Math.max(0, depth) ** 2 : 1) * (legacy ? this.fogLight.at(i.partial) : 1);
    for (let k = 0; k < 3; k++) fog[k] *= left * (1 - l.boss * (1 - BOSS[k]));
    if (!legacy && i.medium === 'water') brighten(fog, e.waterVision); else brighten(fog, l.nightVision);

    // how far one sees
    air.start = air.end = NEVER; // the end of the view is all there is
    air.viewStart = look.profile.fogStart(far); air.viewEnd = far;
    air.density = 0; air.squared = !legacy;
    air.skyStart = 0; air.skyEnd = far;
    const between = (start: number, end: number): void => { air.viewStart = air.skyStart = start; air.viewEnd = air.skyEnd = end; };
    const blind = (): void => { if (blindness) { const d = blindFrom(far, blindness.left); between(d * 0.25, d); air.skyStart = 0; air.skyEnd = d * 0.8; } };
    if (look.thickFog || i.boss.fog) between(far * 0.05, Math.min(far, 192) * 0.5);
    if (legacy) {
      if (i.medium === 'water') air.density = i.effects.water_breathing ? 0.01 : 0.1;
      else if (i.medium === 'lava') air.density = 2;
      if (blindness) { air.density = 0; blind(); }
    } else {
      blind();
      if (i.medium === 'water') air.density = 0.05 - e.waterVision ** 2 * 0.03 + (biome.swamp ? 0.005 : 0);
      else if (i.medium === 'lava') { if (i.effects.fire_resistance) between(0, 3); else between(0.25, 1); }
    }

    // under the horizon
    const below = camera.y - look.horizon(flat);
    e.cover = null;
    e.floor.depth = below < 0 ? 4 : legacy ? below : 0;
    if (below < 0) set(e.floor.color, 0, 0, 0); else set(e.floor.color, sky[0] * 0.2 + 0.04, sky[1] * 0.2 + 0.04, sky[2] * 0.6 + 0.1);
  }

  private waterColor(to: Rgb, time: number, out: Rgb): void {
    const w = this.water;
    if (!(time - w.since >= 0)) { copy(w.from, to); copy(w.to, to); w.since = time; } else if (to[0] !== w.to[0] || to[1] !== w.to[1] || to[2] !== w.to[2]) { copy(w.from, w.now); copy(w.to, to); w.since = time; }
    mix(copy(w.now, w.from), w.to, unit((time - w.since) / 100));
    copy(out, w.now);
  }

  // ---- 26.x

  private modern(i: AirInput, e: Env): void {
    const { look, camera, view: far, effects } = i, { rain, thunder, air, light: l } = e;
    const a = look.layers!.compute(i.clock, this.blend, rain, thunder, i.flash > 0);
    e.sunAngle = a.sun_angle[0] * DEG; e.moonAngle = a.moon_angle[0] * DEG; e.starAngle = a.star_angle[0] * DEG;
    e.moonPhase = a.moon_phase[0];
    e.stars = a.star_brightness[0];
    copy(e.skyColor, a.sky_color);
    for (let k = 0; k < 4; k++) { e.twilight[k] = a.sunrise_sunset_color[k]; e.clouds.color[k] = a.cloud_color[k]; }
    e.clouds.above = a.cloud_height[0] - camera.y;
    e.darkening = Math.floor(15 - a.sky_light_level[0] + 1e-6);
    const { blindness, darkness } = effects, blind = this.darkness.at(i.partial), { medium } = i;
    e.sky = medium === 'lava' || medium === 'powder_snow' || blindness || darkness ? 'none' : look.sky;
    e.endFlash.strength = look.sky === 'end' ? this.flash.at(i.clock) : 0;
    e.endFlash.x = this.flash.x; e.endFlash.y = this.flash.y;

    copy(l.skyColor, a.sky_light_color); copy(l.blockTint, a.block_light_tint); copy(l.ambientColor, a.ambient_light_color); copy(l.nightColor, a.night_vision_color);
    l.skyFactor = a.sky_light_factor[0] + e.endFlash.strength / (i.boss.fog ? 3 : 1);
    l.brightness = Math.max(0, l.brightness - blind);
    l.gloom = Math.max(0, Math.cos((i.tick - i.partial) * Math.PI * 0.025) * 0.45 * blind);

    // the fog's colour
    const fog = air.color, chunks = far / 16;
    if (medium === 'lava') copy(fog, LAVA_MODERN);
    else if (medium === 'powder_snow') copy(fog, SNOW);
    else if (medium === 'water') copy(fog, a.water_fog_color);
    else {
      copy(fog, a.fog_color);
      if (chunks >= 4) mix(fog, a.sunrise_sunset_color, this.towardsSun(i, e.sunAngle) * a.sunrise_sunset_color[3]);
      const sky = copy(tint, a.sky_color);
      for (let k = 0; k < 3; k++) sky[k] *= (1 - rain * (k < 2 ? 0.5 : 0.4)) * (1 - thunder * 0.5);
      mix(fog, sky, skyShare(Math.min(a.sky_fog_end_distance[0] / 16, chunks)));
    }
    const flat = look.flatAt(camera.y, i.light >> 4), range = flat ? 1 : VOID;
    let deep = unit((range + look.minY - camera.y) / range);
    if (blindness) deep = blindness.left <= 19 ? Math.max(blindness.left / 20, deep) : 1;
    else if (darkness) deep = Math.max(blind, deep);
    const left = medium === 'lava' || medium === 'powder_snow' ? 1 : (1 - deep) ** 2;
    for (let k = 0; k < 3; k++) fog[k] *= left * (1 - l.boss * (1 - BOSS[k]));
    if (fog[0] && fog[1] && fog[2]) brighten(fog, medium === 'water' ? e.waterVision : effects.night_vision && !darkness ? l.nightVision : 0);

    // how far one sees
    air.viewStart = look.profile.fogStart(far); air.viewEnd = far;
    air.density = 0;
    air.skyStart = 0;
    const all = (start: number, end: number, rest = end): void => { air.start = start; air.end = end; air.skyEnd = e.clouds.end = rest; };
    if (medium === 'lava') { if (effects.fire_resistance) all(0, 5); else all(0.25, 1); }
    else if (medium === 'powder_snow') all(0, 2);
    else if (blindness) { const d = blindFrom(far, blindness.left); all(d * 0.25, d, d * 0.8); }
    else if (darkness) { const d = lerp(far, 15, blind); all(d * 0.75, d); }
    else if (medium === 'water') all(a.water_fog_start_distance[0], a.water_fog_end_distance[0] * Math.max(0.25, e.waterVision));
    else {
      const end = a.fog_end_distance[0];
      air.start = a.fog_start_distance[0] - 160 * this.rainFog;
      air.end = Math.max(Math.min(96, end), end - 256 * this.rainFog);
      air.skyEnd = Math.min(far, a.sky_fog_end_distance[0]);
      e.clouds.end = Math.min(i.options.cloudRange * 16, a.cloud_fog_end_distance[0]);
      if (i.boss.fog) all(Math.min(air.start, 10), Math.min(air.end, 96));
    }

    // under the horizon
    e.floor.depth = 0;
    if (a.has_sky_occluder[0]) {
      const cover = this.covers;
      if (camera.y < look.minY) { cover.from = 15; cover.to = 10; } else if (medium === 'water') { cover.from = 40; cover.to = 20; } else { cover.from = -1; cover.to = -8; }
      e.cover = cover;
    } else {
      e.cover = null;
      if (camera.y < look.horizon(flat)) { e.floor.depth = 4; set(e.floor.color, 0, 0, 0); }
    }
  }
  private readonly covers = { from: -1, to: -8 };

  /** What follows from the rest. */
  private finish(i: AirInput, e: Env): void {
    const { air } = e, { profile } = i.look;
    air.cylinder = profile.fogCylinder;
    air.overSky = profile.fogOverSky && i.options.fogOverSky && e.sky !== 'none';
    air.reach = air.viewEnd;
    if (air.end > air.start) air.reach = Math.min(air.reach, air.end);
    if (air.density > 0) air.reach = Math.min(air.reach, (air.squared ? Math.sqrt(HIDDEN) : HIDDEN) / air.density);
    e.brightness = this.brightnessOf(i);

    copy(e.skyTop, e.skyColor);
    copy(e.fogColor, air.color);
    set(e.sunDir, -Math.sin(e.sunAngle), Math.cos(e.sunAngle), 0);
    e.gamma = i.options.brightness;
    e.daylight = i.flash > 0 ? 1 : i.look.modern ? 0.2 + 0.8 * unit((e.light.skyFactor - 0.24) / 0.76) : e.light.sun;
    const near = air.reach < air.viewEnd;
    e.fog[0] = near ? (air.density > 0 ? 0 : air.start) : air.viewStart; e.fog[1] = air.reach; e.fog[2] = !near && air.cylinder ? 1 : 0;
    // (only the end of the view: what the dimension, a fluid or an effect hides stays hidden)
    if (i.options.fog === false && air.viewEnd === i.view) { air.viewStart = air.viewEnd; if (!near) e.fog[0] = air.reach - 1e-3; }
  }

  // ---- the page before it knows dimensions, biomes and effects

  private plain: WorldLook | null = null;
  private ticks = 0;

  /** From a session of wire revision 1: always the overworld, seen from its middle heights. */
  update(dt: number, s: EnvSource, timeOfDay: number, gamma: number, flash: number): void {
    if (this.plain?.profile !== s.profile) this.plain = new WorldLook(s.profile, { ...OVERWORLD, minY: s.worldMinY, flat: true });
    this.ticks += dt * 20;
    const tick = Math.floor(this.ticks);
    this.compute({
      look: this.plain, clock: timeOfDay, gameTime: this.ticks, tick, partial: this.ticks - tick, rain: s.rain, thunder: s.thunder, flash, view: viewBlocks(s.viewDistance),
      camera: { x: 0, y: 80, z: 0, yaw: 0, pitch: 0 }, feetY: 80, medium: 'air', light: 0xf0, biomes: NOWHERE, effects: {}, boss: { darken: false, fog: false },
      options: { brightness: gamma, clouds: 'fancy', cloudRange: 128, fogOverSky: false },
    });
  }
}

/** So many blocks over the bottom of a world it begins to get dark. */
const VOID = 32;
/** Farther than any block, for fog that does not begin. */
const NEVER = 1e9;
/** −ln of what is left of a block behind fog that hides it. */
const HIDDEN = 5.5;
const FLASH: Rgb = [0.8, 0.8, 1], LAVA_MODERN: Rgb = [0x99 / 255, 0x19 / 255, 0];
/** Scratch. */
const tint: Rgb = [0, 0, 0];

/** How far one sees when blind: five blocks, and more again in the last second. */
const blindFrom = (far: number, left: number): number => lerp(far, 5, Math.min(1, left / 20));

/** What {@link Environment.update} takes (session.ts has these). */
export interface EnvSource { rain: number; thunder: number; profile: VersionProfile; viewDistance: number; worldMinY: number }
