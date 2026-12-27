/**
 * How each type of particle looks and moves: a row per type with what makes it different from the plainest one, which
 * lives for a moment, slows down and is stopped by blocks. system.ts reads the rows; only types with a way of their own
 * have a `step`. The names are those of the wire (`Spray.name` in shared/protocol2.ts).
 *
 * Speeds are blocks per tick, sizes half the width in blocks, lives ticks, colours 0..1.
 */
import type { SprayData } from '../../shared/protocol2.js';
import { LAVA, WATER } from '../../world/box.js';
import type { Particle, ParticleSystem } from './system.js';

/** What `Place.shapeAt` says of a place with nothing in the way. */
export const OPEN = 0;

/** A random number, 0..1. */
export type Dice = () => number;
export type Rgb = readonly [number, number, number];

/** How the size goes with the age t (0..1), see {@link sizeAt}. */
export const Grow = { None: 0, Pop: 1, Shrink: 2, Vanish: 3, Portal: 4, Leave: 5, Shriek: 6, Flash: 7 } as const;
/** Where its light comes from: the world; `Full`: always bright; `Lit`: as beside a lamp; `Rise`, `Late`: brighter with its age, `Late` only at its end. */
export const Glow = { World: 0, Full: 1, Lit: 2, Rise: 3, Late: 4, Firefly: 5 } as const;

export interface Kind {
  /** Every particle can get a push in a random direction and a little upwards: the share of it that is left, to the sides and up. */
  push?: number | readonly [sides: number, up: number];
  /** The given speed bends that push. */
  bend?: true;
  /** Share of the given speed that is added (default: all of it, with `bend` nothing). */
  give?: number;
  /** By chance up to this much more speed on each axis, and this far off its place. */
  jitter?: number; scatter?: number;
  life(r: Dice): number;
  /** Times the usual size, which is by chance 0.1 to 0.2; or `wide`, the size itself. */
  size?: number; wide?: number;
  tint?: Rgb;
  /** A grey between these two, by chance. */
  grey?: readonly [number, number];
  alpha?: number;
  /** Mixed with what is behind it. Else a picture is cut out, as the game does from 1.14 on. */
  blend?: true;
  drag?: number; gravity?: number;
  /** Spreads where something keeps it from rising or falling. */
  slides?: true;
  /** Blocks do not stop it. */
  free?: boolean;
  /** Its pictures one after the other; else one of them, by chance. */
  plays?: true;
  /** Fades in the second half of its life. */
  fades?: true;
  grow?: number; glow?: number;
  /** Turns to the camera, but stands upright. */
  upright?: true;
  /** Comes from any distance, and all of them when there are to be fewer. */
  always?: true;
  /** Shows nothing itself: it makes others. */
  hidden?: true;
  /** Its first tick is over when it comes (from 1.14 on). */
  ahead?: true;
  /** After everything above, with the given speed. */
  born?(p: Particle, s: ParticleSystem, xs: number, ys: number, zs: number, d: SprayData): void;
  /** Its tick, instead of the common one; false: it is over. */
  step?(p: Particle, s: ParticleSystem): boolean;
  /** After its tick. */
  then?(p: Particle, s: ParticleSystem): void;
  /** Lies in the world instead of turning to the camera: half its width and height as vectors of length one into `out`. */
  lies?(p: Particle, part: number, out: Float32Array): void;
}

/** `n` ticks divided by a number from `least` to `least + spread`: many short lives and a few long ones. */
const over = (n: number, spread = 0.8, least = 0.2, more = 0, times = 1) => (r: Dice): number => Math.max(1, Math.floor(Math.floor(n / (r() * spread + least) + more) * times));
/** From `least` on, `spread` different ones. */
const from = (least: number, spread = 1) => (r: Dice): number => least + Math.floor(r() * spread);

const hex = (c: number): Rgb => [(c >> 16 & 255) / 255, (c >> 8 & 255) / 255, (c & 255) / 255];
const color = (p: Particle, c: number | undefined): void => { if (c !== undefined) { p.r = (c >> 16 & 255) / 255; p.g = (c >> 8 & 255) / 255; p.b = (c & 255) / 255; } };
const chance = (r: Dice): number => 2 * r() - 1;

/** The size at the age t. */
export function sizeAt(grow: number, t: number): number {
  switch (grow) {
    case Grow.Pop: return Math.min(1, t * 32);
    case Grow.Shrink: return 1 - t * t * 0.5;
    case Grow.Vanish: return 1 - t * t;
    case Grow.Portal: return 1 - (1 - t) * (1 - t);
    case Grow.Leave: return 1 - t / 1.5;
    case Grow.Shriek: return Math.min(1, t * 0.75);
    // (a quarter of its four ticks behind)
    case Grow.Flash: return Math.max(0, Math.sin((t - 0.25) * Math.PI));
    default: return 1;
  }
}

// ---- families ------------------------------------------------------------------------------------------

const smoke: Kind = { push: 0.1, grey: [0, 0.3], size: 0.75, life: over(8), drag: 0.96, gravity: -0.1, slides: true, plays: true, grow: Grow.Pop };
const ash: Kind = { ...smoke, push: [0.1, -0.1], give: 0, grey: [0, 0.5], life: over(20), gravity: 0.1, free: true };
const flame: Kind = { push: 0.01, bend: true, give: 1, scatter: 0.05, life: over(8, 0.8, 0.2, 4), drag: 0.96, free: true, grow: Grow.Shrink, glow: Glow.Rise };
const soul: Kind = { ...flame, free: false, size: 1.5, grow: Grow.None, glow: Glow.World, plays: true, blend: true };
const crit: Kind = { push: 0.1, give: 0.4, grey: [0.6, 0.9], size: 0.75, life: over(6, 0.8, 0.6), drag: 0.7, gravity: 0.5, free: true, ahead: true, grow: Grow.Pop, then: (p) => { p.g *= 0.96; p.b *= 0.9; } };
const heart: Kind = { push: 0.01, give: 0, size: 1.5, life: from(16), drag: 0.86, slides: true, free: true, grow: Grow.Pop, born: (p) => { p.vy += 0.1; } };
const poof: Kind = {
  jitter: 0.05, grey: [0.7, 1], life: over(16, 0.8, 0.2, 2), drag: 0.9, gravity: -0.1, plays: true, always: true,
  born: (p, { dice }) => { p.size = 0.1 * (dice() * dice() * 6 + 1); },
};
const cloud: Kind = {
  push: 0.1, grey: [0.7, 1], size: 1.875, life: over(8, 0.8, 0.3, 0, 2.5), drag: 0.96, free: true, blend: true, plays: true, grow: Grow.Pop,
  // it comes down on a player close by
  then: (p, s) => { const y = s.playerNear?.(p.x, p.y, p.z); if (y !== undefined && p.y > y) { p.y += (y - p.y) * 0.2; p.vy -= p.vy * 0.2; } },
};

/** Swirls of potions: rise, wide where the speed says so. The colour is given; before 1.20.5 as the speed. */
const spell: Kind = {
  life: over(8), size: 0.75, drag: 0.96, gravity: -0.1, slides: true, free: true, blend: true, plays: true, give: 0,
  born: (p, s, xs, ys, zs, d) => {
    const { dice } = s;
    s.push(p, 0.5 - dice(), ys, 0.5 - dice());
    p.vy *= 0.2;
    if (xs === 0 && zs === 0) { p.vx *= 0.1; p.vz *= 0.1; }
    color(p, d.color);
    if (d.alpha !== undefined) p.a = d.alpha;
    if (d.power !== undefined) { p.vx *= d.power; p.vy = (p.vy - 0.1) * d.power + 0.1; p.vz *= d.power; }
  },
};
const mobSpell: Kind = { ...spell, born: (p, s, xs, ys, zs, d) => { spell.born!(p, s, xs, ys, zs, d); if (d.color === undefined) { p.r = clamp(xs); p.g = clamp(ys); p.b = clamp(zs); } } };
const clamp = (v: number): number => Math.max(0, Math.min(1, v));

/** Bits in the air of villages, over mycelium, green ones over crops. */
const mote: Kind = {
  push: 0.02, bend: true, give: 0, grey: [0.2, 0.3], life: over(20), free: true, glow: Glow.World,
  born: (p, { dice }) => { p.size *= dice() * 0.6 + 0.5; },
  step: (p, s) => { if (p.age++ >= p.life) return false; s.move(p); p.vx *= 0.99; p.vy *= 0.99; p.vz *= 0.99; return true; },
};
const glint: Kind = { ...mote, grey: undefined };

const dust: Kind = {
  push: 0.1, bend: true, give: 0, size: 0.75, life: over(8), drag: 0.96, slides: true, plays: true, grow: Grow.Pop,
  born: (p, s, xs, ys, zs, d) => {
    const { dice } = s, scale = d.scale ?? 1, f = dice() * 0.4 + 0.6;
    p.size *= scale; p.life = Math.max(1, Math.floor(p.life * scale));
    // (before 1.13 the speed is the colour, and no red at all is all of it)
    if (d.color !== undefined) color(p, d.color); else { p.r = clamp(xs || 1); p.g = clamp(ys); p.b = clamp(zs); }
    p.r *= (dice() * 0.2 + 0.8) * f; p.g *= (dice() * 0.2 + 0.8) * f; p.b *= (dice() * 0.2 + 0.8) * f;
  },
};

/** Sparks that turn dark: end rods, totems, fireworks, ink. */
const spark: Kind = { size: 0.75, life: from(60, 12), drag: 0.91, plays: true, fades: true, blend: true, glow: Glow.Full, then: (p) => { if (p.fade >= 0) { p.r += ((p.fade >> 16) / 255 - p.r) * 0.2; p.g += ((p.fade >> 8 & 255) / 255 - p.g) * 0.2; p.b += ((p.fade & 255) / 255 - p.b) * 0.2; } } };
const ink: Kind = { ...spark, wide: 0.5, drag: 0.92, free: true, always: true, life: (r) => Math.floor(6 / (r() * 0.8 + 0.2)), then: (p, s) => { if (s.box.shapeAt(p.x, p.y, p.z) === OPEN) p.vy -= 0.0074; } };

/** Pictures that stand where they are and play once: explosions, gusts, the sweep of a sword. */
const still: Kind = { life: from(6, 4), plays: true, glow: Glow.Full, always: true, step: (p) => p.age++ < p.life };
const boom: Kind = { ...still, grey: [0.4, 1], born: (p, _s, xs) => { p.size = 2 * (1 - xs * 0.5); } };

/** Drops: they hang (`next`: what falls then), fall (`land`: what is left of them), lie. */
const WATER_DROP: Rgb = [0.2, 0.3, 1], LAVA_DROP: Rgb = [1, 0.2857143, 0.083333336], TEAR: Rgb = [0.51171875, 0.03125, 0.890625];
interface Drop { tint: Rgb; life?: number; heavy?: number; in?: number; glow?: number }
const drips = (p: Particle, s: ParticleSystem, gravity: number, liquid: number | undefined): boolean => {
  p.vy -= gravity;
  s.move(p);
  p.vx *= 0.98; p.vy *= 0.98; p.vz *= 0.98;
  return liquid === undefined || !s.under(p, liquid);
};
const hang = (next: string, d: Drop): Kind => ({
  give: 0, tint: d.tint, life: from(d.life ?? 40), glow: d.glow,
  step: (p, s) => {
    if (p.age++ >= p.life) { s.add(next, p.x, p.y, p.z, p.vx, p.vy, p.vz); return false; }
    // lava cools down
    if (d.in === LAVA) { p.r = 1; p.g = 16 / (p.age + 15); p.b = 4 / (p.age + 7); }
    const lives = drips(p, s, 0.0012 * (d.heavy ?? 1), d.in);
    p.vx *= 0.02; p.vy *= 0.02; p.vz *= 0.02;
    return lives;
  },
});
const fall = (land: string, d: Drop, life = over(64)): Kind => ({
  give: 0, tint: d.tint, life, glow: d.glow,
  step: (p, s) => {
    if (p.age++ >= p.life) return false;
    const lives = drips(p, s, d.heavy ?? 0.06, d.in);
    if (p.ground) { if (land) s.add(land, p.x, p.y, p.z); return false; }
    return lives;
  },
});
const lie = (d: Drop, life = over(16)): Kind => ({ give: 0, tint: d.tint, life, glow: d.glow, step: (p, s) => p.age++ < p.life && drips(p, s, 0.06, d.in) });
const water: Drop = { tint: WATER_DROP, in: WATER }, lava: Drop = { tint: LAVA_DROP, in: LAVA, glow: Glow.Lit }, tear: Drop = { tint: TEAR, glow: Glow.Lit };

/** What rain and splashes throw up: hops, and is gone in whatever it falls into. */
const drop: Kind = {
  push: 0.3, give: 0, life: over(8), gravity: 0.06,
  born: (p, { dice }) => { p.vy = dice() * 0.2 + 0.1; },
  step: (p, s) => {
    if (p.age++ >= p.life) return false;
    p.vy -= p.grav;
    s.move(p);
    p.vx *= 0.98; p.vy *= 0.98; p.vz *= 0.98;
    if (p.ground) { if (s.dice() < 0.5) return false; p.vx *= 0.7; p.vz *= 0.7; }
    return !s.within(p);
  },
};

const inWater = (p: Particle, s: ParticleSystem): boolean => s.box.shapeAt(p.x, p.y, p.z) === WATER;
const small = (p: Particle, s: ParticleSystem): void => { p.size *= s.dice() * 0.6 + 0.2; };
const bubble: Kind = {
  life: over(8), give: 0.2, jitter: 0.02, born: small,
  step: (p, s) => { if (p.age++ >= p.life) return false; p.vy += 0.002; s.move(p); p.vx *= 0.85; p.vy *= 0.85; p.vz *= 0.85; return inWater(p, s); },
};

/** Floats in water, and in the air of the Nether's forests. */
const float: Kind = { push: 1, bend: true, give: 0, life: over(16), drag: 1, free: true, born: (p, { dice }) => { p.y -= 0.125; p.py = p.y; p.size *= dice() * 0.6 + 0.6; } };

/** Flies from `place + speed` to its place; letters into an enchanting table, shells to a conduit. */
const flies = (p: Particle, sink: number): void => {
  const t = p.age / p.life, late = t * t * t * t;
  p.x = p.ox + p.vx * (1 - t); p.y = p.oy + p.vy * (1 - t) - late * sink; p.z = p.oz + p.vz * (1 - t);
};
const letters: Kind = {
  life: from(30, 10), free: true, glow: Glow.Late,
  born: (p, { dice }, xs, ys, zs) => {
    const f = dice() * 0.6 + 0.4;
    p.size = 0.1 * (dice() * 0.5 + 0.2); p.r = p.g = 0.9 * f; p.b = f;
    p.x = p.px = p.ox + xs; p.y = p.py = p.oy + ys; p.z = p.pz = p.oz + zs;
  },
  step: (p) => { if (p.age++ >= p.life) return false; flies(p, 1.2); return true; },
};
/** Bits that a portal draws in. */
const portal: Kind = {
  life: from(40, 10), free: true, grow: Grow.Portal, glow: Glow.Late,
  born: (p, { dice }) => { const f = dice() * 0.6 + 0.4; p.size = 0.1 * (dice() * 0.2 + 0.5); p.r = f * 0.9; p.g = f * 0.3; p.b = f; },
  step: (p) => {
    if (p.age++ >= p.life) return false;
    const t = p.age / p.life, way = 1 + t - 2 * t * t;
    p.x = p.ox + p.vx * way; p.y = p.oy + p.vy * way + 1 - t; p.z = p.oz + p.vz * way;
    return true;
  },
};

/** The smoke of a campfire, which hardly moves aside; over a hay block it goes up for a quarter of a minute. */
const plume = (least: number, alpha: number): Kind => ({
  size: 3, life: from(least, 50), alpha, blend: true, always: true,
  born: (p, { dice }) => { p.vy += dice() / 500; },
  step: (p, s) => {
    if (p.age++ >= p.life || p.a <= 0) return false;
    p.vx += chance(s.dice) / 5000; p.vz += chance(s.dice) / 5000; p.vy -= 3e-6;
    s.move(p);
    if (p.age >= p.life - 60 && p.a > 0.01) p.a -= 0.015;
    return true;
  },
});

/** Leaves sail down and turn; `fall` and `side`: how fast they do more so. */
interface Leaf { fall: number; side: number; swirl: boolean; away: boolean; size: number; start: number }
const LEAF: Leaf = { fall: 0.07, side: 10, swirl: true, away: false, size: 2, start: 0.021 };
const leaves = ({ fall: down, side, swirl, away, size, start }: Leaf): Kind => ({
  life: from(300), give: 0,
  born: (p, { dice }, _x, _y, _z, d) => {
    const way = dice();
    p.size = size * (dice() < 0.5 ? 0.05 : 0.075); p.vy = -start; p.grav = down * 0.003;
    // which way it drifts, and how its circles are
    p.ox = Math.cos(way * Math.PI / 3); p.oz = Math.sin(way * Math.PI / 3); p.oy = (1000 + way * 3000) * Math.PI / 180;
    p.spin = (dice() < 0.5 ? -30 : 30) * Math.PI / 180; p.n = (dice() < 0.5 ? -5 : 5) * Math.PI / 180;
    color(p, d.color);
  },
  step: (p, s) => {
    if (p.age++ >= p.life) return false;
    const t = p.age / 300;
    let x = 0, z = 0;
    if (away) { const k = Math.pow(t, 1.25); x = p.ox * k; z = p.oz * k; }
    if (swirl) { x += t * Math.cos(t * p.oy); z += t * Math.sin(t * p.oy); }
    p.vx += x * side * 0.0025; p.vz += z * side * 0.0025; p.vy -= p.grav;
    p.spin += p.n / 20; p.roll += p.spin / 20;
    s.move(p);
    return !(p.ground || (p.age > 1 && (p.vx === 0 || p.vz === 0)));
  },
});

/** Turns while it falls. */
const flake = (p: Particle, s: ParticleSystem): void => { s.move(p); p.vy = Math.max(p.vy - 0.003, -0.14); };

/** Pieces of blocks and items: a quarter of their texture. */
const piece: Kind = { life: over(4, 0.9, 0.1), size: 0.5, gravity: 1, push: 1, bend: true, give: 0, tint: [0.6, 0.6, 0.6] };
const crumb: Kind = { ...piece, bend: undefined, push: 0.1, give: 1, tint: undefined };
const ofBlock = (then?: Kind['born']): Kind['born'] => (p, s, xs, ys, zs, d) => { s.cutBlock(p, d.block); then?.(p, s, xs, ys, zs, d); };
const thrown = (item: string): Kind => ({ ...crumb, push: 1, give: 0, born: (p, s) => s.cutItem(p, { id: s.era < 13 && item === 'cobweb' ? 'web' : item }) });

/** Bright bits that glow up: wax, sparks, the squid. */
const shine: Kind = { size: 0.75, drag: 0.96, slides: true, free: true, plays: true, glow: Glow.Rise, always: true, life: from(10, 30) };
const scraped = (tint: Rgb, sides: number): Kind => ({ ...shine, give: 0.01, tint, born: (p) => { p.vx *= sides; p.vz *= sides; } });

/** Makes others for a while. */
const maker = (life: number, step: (p: Particle, s: ParticleSystem) => void): Kind => ({ hidden: true, always: true, free: true, life: from(life), step: (p, s) => { step(p, s); return ++p.age < p.life; } });
const spread = (r: Dice, d: number): number => (r() - r()) * d;
const gusts = (d: number, life: number, every: number): Kind => maker(life + 1, (p, s) => {
  if (p.age % every === 0) for (let i = 0; i < 3; i++) s.add('gust', p.x + spread(s.dice, d), p.y + spread(s.dice, d), p.z + spread(s.dice, d));
});

/** Goes to a target and is there when its life is over. */
const homes = (p: Particle, s: ParticleSystem): boolean => {
  if (p.age++ >= p.life || !s.aim(p)) return false;
  const k = Math.min(1, 1 / Math.max(1, p.life - p.age));
  p.x += (p.ox - p.x) * k; p.y += (p.oy - p.y) * k; p.z += (p.oz - p.z) * k;
  return true;
};

const gas: Kind = { ...smoke, grey: undefined, size: 2.25, life: over(6, 0.5, 0.5, 0, 3), gravity: -0.02, blend: true, fades: true };
const geyser = (burst: number): Kind => ({
  ...smoke, push: burst + 0.25, grey: undefined, size: 0.75 * 3.125, gravity: 0, drag: 0.725, life: (r) => Math.floor(25 * (0.8 + 0.2 * r())), scatter: 0.25,
  born: (p) => { p.y += 0.2; p.vy = Math.abs(p.vy); },
});

// ---- the types -----------------------------------------------------------------------------------------

/** A type nobody has a row for: the common motion with its own picture. */
export const PLAIN: Kind = { push: 1, bend: true, give: 0, life: over(4, 0.9, 0.1) };

export const KINDS: Record<string, Kind> = {
  smoke, ash, flame, crit, heart, poof, cloud, dust, portal, bubble, item: { ...crumb, born: (p, s, _x, _y, _z, d) => s.cutItem(p, d.item) },
  large_smoke: { ...smoke, size: 1.875, life: over(8, 0.8, 0.2, 0, 2.5) },
  snow_shovel: { ...smoke, grey: [0.7, 1], gravity: 0.75 },
  white_smoke: { ...smoke, grey: undefined, tint: [0.7294118, 0.69411767, 0.7607843] },
  white_ash: {
    ...ash, grey: undefined, tint: hex(0xbab1c2), gravity: 0.0125,
    born: (p, { dice: r }) => { p.vx -= 0.19 * chance(r) * chance(r); p.vy -= 0.25 * r() * r(); p.vz -= 0.19 * chance(r) * chance(r); },
  },
  dust_plume: {
    ...smoke, push: [0.7, 0.6], grey: undefined, life: over(7), gravity: 0.5, free: true,
    born: (p, { dice }) => { const d = dice() * 0.2; p.vy += 0.15; [p.r, p.g, p.b] = [0xba / 255 - d, 0xb1 / 255 - d, 0xc2 / 255 - d]; },
    then: (p) => { p.grav *= 0.88; p.drag *= 0.92; },
  },
  small_flame: { ...flame, size: 0.5 }, soul_fire_flame: flame, copper_fire_flame: flame,
  soul, sculk_soul: { ...soul, glow: Glow.Lit },
  enchanted_hit: { ...crit, born: (p) => { p.r *= 0.3; p.g *= 0.8; } },
  damage_indicator: { ...crit, life: from(20), always: true, born: (p) => { p.vy += 0.4; } },
  angry_villager: { ...heart, born: (p) => { p.vy += 0.1; p.y += 0.5; p.py = p.y; } },
  note: {
    push: 0.01, give: 0, size: 1.5, life: from(6), drag: 0.66, slides: true, grow: Grow.Pop,
    born: (p, _s, xs) => { const c = (off: number): number => Math.max(0, Math.sin((xs + off) * 2 * Math.PI) * 0.65 + 0.35); p.vy += 0.2; p.r = c(0); p.g = c(1 / 3); p.b = c(2 / 3); },
  },
  spit: { ...poof, gravity: 0.5 },
  snowflake: {
    ...poof, always: undefined, grey: undefined, tint: [0.923, 0.964, 0.999], drag: 1, gravity: 0.225,
    born: (p, { dice }) => { p.size = 0.1 * (dice() * dice() + 1); }, then: (p) => { p.vx *= 0.95; p.vy *= 0.9; p.vz *= 0.95; },
  },
  sneeze: { ...cloud, grey: undefined, tint: [0.22, 1, 0.53], alpha: 0.4 },
  lava: {
    push: 0.8, give: 0, life: over(16), drag: 0.999, gravity: 0.75, grow: Grow.Vanish, glow: Glow.Lit,
    born: (p, { dice }) => { p.vy = dice() * 0.4 + 0.05; p.size *= dice() * 2 + 0.2; },
    then: (p, s) => { if (s.dice() > p.age / p.life) s.add('smoke', p.x, p.y, p.z, p.vx, p.vy, p.vz); },
  },

  // potions
  effect: spell, instant_effect: spell, infested: spell, raid_omen: spell, trial_omen: spell,
  entity_effect: mobSpell, ambient_entity_effect: { ...mobSpell, alpha: 0.15 },
  witch: { ...spell, born: (p, s, xs, ys, zs, d) => { spell.born!(p, s, xs, ys, zs, d); const f = s.dice() * 0.5 + 0.35; p.r = f; p.g = 0; p.b = f; } },

  // bits
  mycelium: mote, happy_villager: glint, egg_crack: glint, composter: { ...glint, life: from(3, 5) },
  dolphin: { ...mote, grey: undefined, tint: [0.3, 0.5, 1], life: over(20, 0.8, 0.2, 0, 0.5), born: (p, s, ...rest) => { mote.born!(p, s, ...rest); p.a = 1 - s.dice() * 0.7; } },
  dust_color_transition: {
    ...dust,
    born: (p, s, xs, ys, zs, d) => { dust.born!(p, s, xs, ys, zs, d); p.fade = d.to ?? -1; [p.ox, p.oy, p.oz] = [p.r, p.g, p.b]; p.n = s.dice() * 0.52 + 0.48; },
    then: (p) => {
      if (p.fade < 0) return;
      const t = p.age / (p.life + 1), c = (a: number, shift: number): number => a + ((p.fade >> shift & 255) / 255 * p.n - a) * t;
      p.r = c(p.ox, 16); p.g = c(p.oy, 8); p.b = c(p.oz, 0);
    },
  },
  falling_dust: {
    size: 0.675, life: over(32, 0.8, 0.2, 0, 0.9), give: 0, plays: true, grow: Grow.Pop,
    born: (p, s, _x, _y, _z, d) => { color(p, s.dustOf(d.block, p.x, p.y, p.z)); p.spin = (s.dice() - 0.5) * 0.1; p.roll = p.proll = s.dice() * 2 * Math.PI; },
    step: (p, s) => { if (p.age++ >= p.life) return false; p.roll += 2 * Math.PI * p.spin; if (p.ground) p.roll = p.proll = 0; flake(p, s); return true; },
  },
  freezing: {
    size: 0.81, life: over(32, 0.8, 0.2, 0, 0.9), give: 0,
    born: (p, { dice }) => { p.life = Math.max(10, p.life); p.vx = chance(dice) * 0.01; p.vy = chance(dice) * 0.0025; p.vz = chance(dice) * 0.01; p.spin = (dice() - 0.5) * 0.1; p.roll = p.proll = p.spin * 5; },
    step: (p, s) => {
      if (p.age++ >= p.life) return false;
      p.roll += 2 * Math.PI * p.spin * Math.exp(-p.age / 8);
      if (p.ground && !p.n) { p.life = p.age + 20; p.n = 1; }
      flake(p, s);
      return true;
    },
  },
  cherry_leaves: leaves({ fall: 0.25, side: 2, swirl: false, away: true, size: 1, start: 0 }),
  pale_oak_leaves: leaves(LEAF), tinted_leaves: leaves(LEAF), red_poplar_leaves: leaves(LEAF), orange_poplar_leaves: leaves(LEAF), yellow_poplar_leaves: leaves(LEAF),
  firefly: {
    life: from(200, 101), size: 1.125, drag: 0.96, slides: true, blend: true, glow: Glow.Firefly, alpha: 0, give: 0,
    born: (p, s, _x, ys) => { const { dice } = s; s.push(p, 0.5 - dice(), dice() < 0.5 ? ys : -ys, 0.5 - dice()); p.vx *= 0.8; p.vy *= 0.8; p.vz *= 0.8; },
    then: (p, s) => {
      if (s.box.shapeAt(p.x, p.y, p.z) !== OPEN) { p.age = p.life; p.a = 0; return; }
      p.a = fadeIn(p.age / p.life, 0.3, 0.5);
      if (s.dice() > 0.95 || p.age === 1) { p.vx = 0.05 * chance(s.dice); p.vy = 0.05 * chance(s.dice); p.vz = 0.05 * chance(s.dice); }
    },
  },

  // water
  rain: drop,
  splash: { ...drop, gravity: 0.04, born: (p, s, xs, ys, zs, d) => { drop.born!(p, s, xs, ys, zs, d); if (ys === 0 && (xs || zs)) { p.vx = xs; p.vy = 0.1; p.vz = zs; } } },
  fishing: { life: over(8), step: (p, s) => { if (p.age++ >= p.life) return false; s.move(p); p.vx *= 0.98; p.vy *= 0.98; p.vz *= 0.98; p.picture = Math.floor(((60 - p.life + p.age) % 4) * 3 / 4); return true; } },
  bubble_column_up: { ...bubble, life: over(40), drag: 0.85, gravity: -0.125, step: undefined, then: (p, s) => { if (!inWater(p, s)) { if (s.era < 26 || s.dice() < 0.5) s.add('bubble_pop', p.x, p.y, p.z); p.age = p.life; p.size = 0; } } },
  bubble_pop: { life: from(4), plays: true, step: (p, s) => { if (p.age++ >= p.life) return false; p.vy -= 0.008; s.move(p); return true; } },
  current_down: {
    life: from(30, 60), give: 0, free: true, born: (p, s) => { small(p, s); p.vy = -0.05; },
    step: (p, s) => { if (p.age++ >= p.life) return false; const r = s.era < 26 ? 0.6 : 0.5; p.vx = (p.vx + r * Math.cos(p.n)) * 0.07; p.vz = (p.vz + r * Math.sin(p.n)) * 0.07; p.n += 0.08; s.move(p); return inWater(p, s); },
  },
  underwater: { give: 0, life: over(16), tint: [0.4, 0.4, 0.7], free: true, born: (p, s) => { p.y -= 0.125; p.py = p.y; small(p, s); }, step: (p, s) => p.age++ < p.life && (s.era >= 14 || inWater(p, s)) },
  dripping_water: hang('falling_water', water), falling_water: fall('splash', water), dripping_lava: hang('falling_lava', lava), falling_lava: fall('landing_lava', lava), landing_lava: lie(lava),
  dripping_dripstone_water: hang('falling_dripstone_water', water), falling_dripstone_water: fall('splash', water),
  dripping_dripstone_lava: hang('falling_dripstone_lava', lava), falling_dripstone_lava: fall('landing_lava', lava),
  dripping_honey: hang('falling_honey', { tint: [0.622, 0.508, 0.082], life: 100, heavy: 0.01 }), falling_honey: fall('landing_honey', { tint: [0.582, 0.448, 0.082], heavy: 0.01 }),
  landing_honey: lie({ tint: [0.522, 0.408, 0.082] }, over(128)),
  dripping_obsidian_tear: hang('falling_obsidian_tear', { ...tear, life: 100, heavy: 0.01 }), falling_obsidian_tear: fall('landing_obsidian_tear', { ...tear, heavy: 0.01 }), landing_obsidian_tear: lie(tear, over(28)),
  falling_nectar: fall('', { tint: [0.92, 0.782, 0.72], heavy: 0.007 }, over(16)),
  falling_spore_blossom: fall('', { tint: [0.32, 0.5, 0.22], heavy: 0.005 }, over(64, 0.8, 0.1)),
  spore_blossom_air: { ...float, life: from(500, 501), gravity: 0.01, tint: [0.32, 0.5, 0.22], born: (p, s, xs, _y, zs, d) => { s.push(p, 0, -0.8, 0); float.born!(p, s, xs, 0, zs, d); } },
  crimson_spore: { ...float, tint: [0.9, 0.4, 0.5] },
  warped_spore: { ...float, tint: [0.1, 0.1, 0.3], born: (p, s, xs, _y, zs, d) => { s.push(p, 0, -0.19 * s.dice() * s.dice(), 0); float.born!(p, s, xs, 0, zs, d); } },

  // magic
  reverse_portal: { ...portal, life: from(60, 2), grow: Grow.Leave, born: (p, s, ...rest) => { portal.born!(p, s, ...rest); p.size *= 1.5; }, step: (p) => { if (p.age++ >= p.life) return false; const t = p.age / p.life; p.x += p.vx * t; p.y += p.vy * t; p.z += p.vz * t; return true; } },
  enchant: letters, nautilus: letters,
  vault_connection: { ...letters, glow: Glow.Lit, blend: true, alpha: 0, always: true, born: (p, s, ...rest) => { letters.born!(p, s, ...rest); p.size *= 1.5; }, then: (p) => { p.a = clamp((p.age / p.life - 0.25) / 0.75) * 0.6; } },
  ominous_spawning: {
    ...letters, life: from(25, 5), glow: Glow.Lit, always: true, born: (p, s, ...rest) => { letters.born!(p, s, ...rest); p.size *= s.dice() * 2 + 3; [p.r, p.g, p.b] = hex(0x45aefe); },
    step: (p) => { if (p.age++ >= p.life) return false; flies(p, 0); const t = p.age / p.life, [r, g, b] = hex(0x45aefe); p.r = r + (1 - r) * t; p.g = g + (1 - g) * t; p.b = b + (1 - b) * t; return true; },
  },
  end_rod: { ...spark, gravity: 0.0125, free: true, born: (p) => { p.fade = 0xf2dec9; } },
  totem_of_undying: {
    ...spark, drag: 0.6, gravity: 1.25,
    born: (p, { dice: r }) => { const gold = r() < 0.25; p.r = (gold ? 0.6 : 0.1) + r() * 0.2; p.g = (gold ? 0.6 : 0.4) + r() * 0.3; p.b = r() * 0.2; },
  },
  firework: {
    ...spark, life: from(48, 12), gravity: 0.1, alpha: 0.99, born: (p, _s, _x, _y, _z, d) => color(p, d.color),
    then: (p, s) => {
      spark.then!(p, s);
      if (!p.trail || p.age >= p.life >> 1 || (p.age + p.life) % 2) return;
      const t = s.add('firework', p.x, p.y, p.z);
      if (t) { t.age = t.life >> 1; t.r = p.r; t.g = p.g; t.b = p.b; t.fade = p.fade; t.twinkle = p.twinkle; }
    },
  },
  flash: { life: from(4), wide: 7.1, blend: true, grow: Grow.Flash, alpha: 0.6, give: 0, born: (p, _s, _x, _y, _z, d) => color(p, d.color), then: (p) => { p.a = 0.6 - (p.age - 1) * 0.125; } },
  squid_ink: { ...ink, tint: [0, 0, 0] }, glow_squid_ink: { ...ink, tint: [0.2, 0.8, 0.6] },
  dragon_breath: {
    size: 0.75, life: over(20), drag: 0.96, free: true, plays: true, grow: Grow.Pop,
    born: (p, { dice: r }, _x, _y, _z, d) => { const k = d.power ?? 1; p.r = 0.7176471 + r() * 0.1568627; p.g = 0; p.b = 0.8235294 + r() * 0.1529412; p.vx *= k; p.vy = d.power === undefined ? p.vy : (p.vy - 0.1) * k + 0.1; p.vz *= k; },
    // it creeps along where it cannot fall further
    step: (p, s) => {
      if (p.age++ >= p.life) return false;
      if (p.ground) { p.vy = 0; p.n = 1; }
      if (p.n) p.vy += 0.002;
      s.move(p);
      if (p.y === p.py) { p.vx *= 1.1; p.vz *= 1.1; }
      p.vx *= p.drag; p.vz *= p.drag;
      if (p.n) p.vy *= p.drag;
      return true;
    },
  },
  glow: {
    ...shine, life: over(8), give: 0,
    born: (p, s, xs, ys, zs) => { const { dice } = s; s.push(p, 0.5 - dice(), ys, 0.5 - dice()); p.vy *= 0.2; if (!xs && !zs) { p.vx *= 0.1; p.vz *= 0.1; } [p.r, p.g, p.b] = dice() < 0.5 ? [0.6, 1, 0.8] : [0.08, 0.4, 0.4]; },
  },
  electric_spark: { ...shine, give: 0.25, life: from(2, 2), tint: [1, 0.9, 1] }, wax_on: scraped([0.91, 0.55, 0.08], 0.5), wax_off: scraped([1, 0.9, 1], 0.5),
  scrape: { ...shine, give: 0.01, born: (p, { dice }) => { [p.r, p.g, p.b] = dice() < 0.5 ? [0.29, 0.58, 0.51] : [0.43, 0.77, 0.62]; } },
  sculk_charge: { size: 1.5, life: from(8, 12), drag: 0.96, free: true, plays: true, blend: true, glow: Glow.Lit, born: (p, _s, _x, _y, _z, d) => { p.roll = p.proll = d.roll ?? 0; } },
  sculk_charge_pop: { life: from(6, 4), drag: 0.96, free: true, plays: true, blend: true, glow: Glow.Lit, always: true },
  shriek: {
    wide: 0.85, life: from(30), blend: true, glow: Glow.Lit, grow: Grow.Shriek, give: 0,
    born: (p, _s, _x, _y, _z, d) => { p.vy = 0.1; p.n = d.delay ?? 0; if (p.n > 0) p.a = 0; },
    step: (p, s) => { if (p.n > 0) { p.n--; return true; } if (p.age++ >= p.life) return false; s.move(p); p.vy *= 0.98; p.a = 1 - p.age / p.life; return true; },
    lies: (_p, _t, out) => { out[0] = 1; out[1] = out[2] = out[3] = 0; out[4] = 0.5; out[5] = -0.8660254; },
  },
  vibration: {
    wide: 0.3, life: from(20), blend: true, glow: Glow.Lit, give: 0, free: true,
    born: (p, s, _x, _y, _z, d) => { p.life = Math.max(1, d.ticks ?? 20); p.to = d.entity ?? null; if (d.target) [p.ox, p.oy, p.oz] = d.target; s.aim(p); },
    step: (p, s) => { if (!homes(p, s)) return false; p.picture = p.age % Math.max(1, p.pictures.length); return true; },
    lies: (p, part, out) => {
      const dx = p.x - p.ox, dy = p.y - p.oy, dz = p.z - p.oz, yaw = Math.atan2(dx, dz), tilt = -(Math.atan2(dy, Math.hypot(dx, dz)) + Math.PI / 2), sway = Math.sin((p.age + part - 2 * Math.PI) * 0.05) * 2;
      // about y by the yaw, x by the tilt, y by the sway
      const cy = Math.cos(yaw), sy = Math.sin(yaw), ct = Math.cos(tilt), st = Math.sin(tilt), cs = Math.cos(sway), ss = Math.sin(sway);
      out[0] = cy * cs - sy * ct * ss; out[1] = st * ss; out[2] = -sy * cs - cy * ct * ss; out[3] = sy * st; out[4] = ct; out[5] = cy * st;
    },
  },
  trail: {
    wide: 0.26, life: from(20), glow: Glow.Full, give: 0, free: true, step: homes,
    born: (p, { dice }, _x, _y, _z, d) => { p.life = Math.max(1, d.ticks ?? 20); if (d.target) [p.ox, p.oy, p.oz] = d.target; color(p, d.color); p.r = clamp(p.r * (0.875 + dice() * 0.25)); p.g = clamp(p.g * (0.875 + dice() * 0.25)); p.b = clamp(p.b * (0.875 + dice() * 0.25)); },
  },

  // blows
  explosion: boom, sonic_boom: { ...boom, life: from(16), born: (p) => { p.size = 1.5; } },
  sweep_attack: { ...boom, life: from(4), born: (p, _s, xs) => { p.size = 1 - xs * 0.5; } },
  gust: { ...still, wide: 1, life: from(12, 4) }, small_gust: { ...still, wide: 0.15, life: from(12, 4), always: undefined },
  explosion_emitter: maker(8, (p, s) => { for (let i = 0; i < 6; i++) s.add('explosion', p.x + spread(s.dice, 4), p.y + spread(s.dice, 4), p.z + spread(s.dice, 4), p.age / p.life); }),
  gust_emitter_large: gusts(3, 7, 1), gust_emitter_small: gusts(1, 3, 3),
  campfire_cosy_smoke: plume(80, 0.9), campfire_signal_smoke: plume(280, 0.95),
  trial_spawner_detection: { push: [0, 0.9], size: 1.125, life: over(8, 0.5, 0.5, 0, 1.5), drag: 0.96, gravity: -0.1, slides: true, plays: true, glow: Glow.Lit, grow: Grow.Pop, upright: true, always: true },
  pause_mob_growth: { life: from(8), born: (p, { dice }) => { p.vy -= 0.03; p.size *= dice() * 0.6 + 0.5; } },
  reset_mob_growth: { life: from(8), born: (p, { dice }) => { p.vy += 0.03; p.size *= dice() * 0.6 + 0.5; } },

  // pieces
  block: { ...piece, born: ofBlock() },
  block_crumble: { ...piece, born: ofBlock((p, { dice }) => { p.vx = p.vy = p.vz = 0; p.life = 1 + Math.floor(dice() * 10); }) },
  dust_pillar: { ...piece, born: ofBlock((p, s, _x, ys) => { p.vx = s.gauss() / 30; p.vy = ys + s.gauss() / 2; p.vz = s.gauss() / 30; p.life = 20 + Math.floor(s.dice() * 20); }) },
  item_slime: thrown('slime_ball'), item_snowball: thrown('snowball'), item_cobweb: thrown('cobweb'), sulfur_cube_goo: { ...crumb, push: 1, give: 0, born: (p, s) => s.cut(p) },
  block_marker: { wide: 0.5, life: from(80), give: 0, free: true, drag: 1, born: (p, s, _x, _y, _z, d) => { s.cutBlock(p, d.block, true); } },
  barrier: { wide: 0.5, life: from(80), give: 0, free: true, drag: 1, born: (p, s) => { s.cutItem(p, { id: 'barrier' }, true); } },

  // hot springs
  sulfur_bubbles: {
    life: from(400), give: 0, born: (p, { dice }) => { p.oy = p.y; p.n = p.size = 0.02 + 0.02 * dice(); p.vx = chance(dice) * 0.02; p.vz = chance(dice) * 0.02; },
    step: (p, s) => {
      if (p.age++ >= p.life) return false;
      p.vy = (p.vy + 0.0016) * 0.85; p.vx = p.vx * 0.85 + chance(s.dice) * 0.0015; p.vz = p.vz * 0.85 + chance(s.dice) * 0.0015;
      s.move(p);
      p.size = p.n + (p.y - p.oy) / 3 * (0.15 - p.n);
      return inWater(p, s) && p.y < p.oy + 3 && p.y > p.py;
    },
  },
  noxious_gas: gas,
  noxious_gas_cloud: maker(20, (p, s) => { if (p.age % 2 === 0) { const a = s.dice() * 2 * Math.PI, d = s.dice() * 3; s.add('noxious_gas', p.x + Math.cos(a) * d, p.y - 0.25, p.z + Math.sin(a) * d); } }),
  geyser: maker(20, (p, s) => {
    if (p.age % 2 === 0) { for (let i = 0; i < 2; i++) s.add('geyser_base', p.x, p.y, p.z); for (let i = 0; i < 3; i++) s.add('geyser_plume', p.x, p.y, p.z); }
    if (p.age % 10 === 0) for (let i = 0; i < 20; i++) s.add('geyser_poof', p.x, p.y, p.z);
  }),
  geyser_base: geyser(1.5), geyser_poof: geyser(2),
  geyser_plume: {
    ...PLAIN, life: from(25), drag: 1, plays: true, slides: true,
    born: (p, { dice }) => {
      p.x = p.px = p.x + (dice() - 0.5) * 0.2; p.y = p.py = p.y + dice(); p.z = p.pz = p.z + (dice() - 0.5) * 0.2;
      p.vx = p.vy = p.vz = 0; p.oy = p.y; p.ox = (dice() - 0.5) * 0.2; p.oz = (dice() - 0.5) * 0.2; p.n = p.size * 0.75; p.size = p.n * 2.625; p.grav = -10.875;
    },
    then: (p) => {
      if (p.drag && (p.vy < 0 || p.y > p.oy + 4 || p.y === p.py)) { p.life = Math.min(p.life, p.age + 5); p.drag = 0; }
      const t = clamp((p.y - p.oy) / 4);
      p.grav = 10.875 * t * t * t * 0.12; p.vx = t * p.ox; p.vz = t * p.oz; p.size = p.n * (2.625 + t);
    },
  },
};
KINDS.trial_spawner_detection_ominous = KINDS.trial_spawner_detection;

/** What was different before 1.14: more of them were stopped by blocks. */
export const OLDER: Record<string, Partial<Kind>> = Object.fromEntries(
  ['crit', 'enchanted_hit', 'damage_indicator', 'cloud', 'heart', 'angry_villager', 'effect', 'instant_effect', 'entity_effect', 'ambient_entity_effect', 'witch'].map((n) => [n, { free: false }]),
);

/** Comes and goes: 0 at both ends of a life, `last` and `first` of it long. */
export function fadeIn(t: number, last: number, first: number): number { return t >= 1 - last ? Math.max(0, 1 - t) / last : t <= first ? t / first : 1; }
