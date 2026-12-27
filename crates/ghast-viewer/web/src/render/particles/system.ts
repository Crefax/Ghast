/**
 * All particles of the page: a fixed pool, moved 20 times a second and drawn between two ticks. What a type does is in
 * its row of kinds.ts, what it looks like comes from {@link Looks} (sprites.ts, matter.ts). No GL: renderer.ts takes
 * the numbers of {@link ParticleSystem.fill}. Nothing is made anew for a particle, a tick or a picture.
 */
import type { Item, SprayData } from '../../shared/protocol2.js';
import { Glow, Grow, KINDS, OLDER, OPEN, PLAIN, fadeIn, sizeAt, type Dice, type Kind } from './kinds.js';

/** The surface of a still fluid in its block. */
const SURFACE = 8 / 9;

/** The blocks around the camera (world/box.ts `WorldBox`). */
export interface Place {
  /** What a particle meets at a point: nothing ({@link OPEN}), a block filled up to n / 16 (1 to 16), a fluid (world/box.ts `WATER`, `LAVA`). */
  shapeAt(x: number, y: number, z: number): number;
  /** Sky << 4 | block. */
  lightAt(x: number, y: number, z: number): number;
}
export const NOWHERE: Place = { shapeAt: () => OPEN, lightAt: () => 0xf0 };

/** What pieces are cut out of: the number of a block texture, or a rectangle of the sprites' picture. */
export interface Cloth { sheet: number; sprite: number; blend: boolean; /** 0xRRGGBB. */ tint: number }

/** What particles look like in the session's version. */
export interface Looks {
  /** The pictures of a type, numbers into `rects`; undefined: the version does not have it. */
  pictures(name: string): readonly number[] | undefined;
  /** Of every picture: left, top, width, height, 0..1 of the whole. */
  readonly rects: Float32Array;
  /** Null: nothing comes off this block. */
  block(state: number, x: number, y: number, z: number): Cloth | null;
  /** Null: it has no picture, or that is being loaded. */
  item(it: Item): Cloth | null;
  /** The colour of the dust that trickles from under a block. */
  dust(state: number, x: number, y: number, z: number): number;
}

const NONE: SprayData = {}, NO_PICTURES: readonly number[] = [];

export class Particle {
  kind: Kind = PLAIN;
  x = 0; y = 0; z = 0; px = 0; py = 0; pz = 0; vx = 0; vy = 0; vz = 0;
  age = 0; life = 0; size = 0; r = 1; g = 1; b = 1; a = 1; drag = 1; grav = 0;
  /** Its pictures, and which of them it shows. */
  pictures: readonly number[] = NO_PICTURES; picture = 0;
  /** A block texture instead (−1: none); a quarter of it, or of its picture, from (tu, tv) quarters on. */
  sheet = -1; piece = false; tu = 0; tv = 0;
  blend = false;
  /** Made in this tick, by another one. */
  fresh = false;
  /** On the ground; the game lets one that was stopped from above or below never move again (from 1.14 on). */
  ground = false; stopped = false;
  /** Sky << 4 | block. */
  light = 0xf0;
  roll = 0; proll = 0; spin = 0;
  /** For what kinds.ts does with it: a place (at first where it began), a number, a colour it turns to, an entity it flies to. */
  ox = 0; oy = 0; oz = 0; n = 0; fade = -1; to: number | null = null;
  trail = false; twinkle = false;
}

/** 32-bit words of one in {@link ParticleSystem.fill}: place 3, right 3, up 3, rectangle 4, colour 1, texture 1, light and manner 1. */
export const WORDS = 16;
/** Further from the camera than this they are not made (but for those that are always). */
const RANGE = 32;

interface Row { kind: Kind; pictures: readonly number[] }

export class ParticleSystem {
  readonly pool: Particle[] = [];
  count = 0;
  /** 2 all, 1 fewer (a third less, half the rain), 0 none. */
  level = 2;
  /** Ticks so far. */
  ticks = 0;
  /** The version: the minor of 1.x, or the major. */
  era = 26;
  box: Place = NOWHERE;
  readonly camera = { x: 0, y: 0, z: 0 };
  /** The feet of a player within two blocks of a place. */
  playerNear?: (x: number, y: number, z: number) => number | undefined;
  /** Where an entity's middle is. */
  whereIs?: (entity: number) => { x: number; y: number; z: number } | undefined;
  private looks: Looks | null = null;
  private readonly rows = new Map<string, Row | null>();

  constructor(public limit: number, readonly dice: Dice = Math.random) {}

  /** Another version. */
  use(looks: Looks | null, era: number): void { this.looks = looks; this.era = era; this.rows.clear(); this.clear(); }
  clear(): void { this.count = 0; }

  /** By the bell curve. */
  gauss(): number { return Math.sqrt(-2 * Math.log(1 - this.dice())) * Math.cos(2 * Math.PI * this.dice()); }

  private row(name: string): Row | null {
    let r = this.rows.get(name);
    if (r === undefined) {
      const pictures = this.looks?.pictures(name), own = KINDS[name] as Kind | undefined;
      // pieces are cut later, and makers have none; anything else without a picture is not of this version
      const kind = own ?? (pictures?.length ? PLAIN : null), old = this.era < 14 ? OLDER[name] : undefined;
      r = kind && (pictures?.length || kind.hidden || CUT.has(name)) ? { kind: old ? { ...kind, ...old } : kind, pictures: pictures ?? NO_PICTURES } : null;
      this.rows.set(name, r);
    }
    return r;
  }

  /** Whether the version has such particles. */
  has(name: string): boolean { return !!this.looks && this.row(name) !== null; }

  /** A new one with the given speed; null when it is too far away, there is no room, or nothing to show. `always`: from any distance. */
  add(name: string, x: number, y: number, z: number, xs = 0, ys = 0, zs = 0, data: SprayData = NONE, always = false): Particle | null {
    if (!this.level || !this.looks || this.count >= this.limit) return null;
    const row = this.row(name), { dice, camera: c } = this;
    if (!row) return null;
    const k = row.kind;
    if (!always && !k.always) {
      const dx = x - c.x, dy = y - c.y, dz = z - c.z;
      if (!(dx * dx + dy * dy + dz * dz <= RANGE * RANGE) || (this.level === 1 && dice() < 1 / 3)) return null;
    }
    const p = this.pool[this.count] ??= new Particle();
    p.kind = k; p.pictures = row.pictures; p.picture = k.plays ? 0 : Math.floor(dice() * row.pictures.length);
    p.sheet = -1; p.piece = false; p.blend = k.blend === true || this.era < 14;
    p.ox = x; p.oy = y; p.oz = z; p.n = 0; p.fade = -1; p.to = null; p.trail = p.twinkle = false;
    p.fresh = this.busy; p.ground = p.stopped = false; p.age = 0; p.roll = p.proll = p.spin = 0;
    p.r = p.g = p.b = 1; p.a = k.alpha ?? 1;
    if (k.tint) { p.r = k.tint[0]; p.g = k.tint[1]; p.b = k.tint[2]; } else if (k.grey) p.r = p.g = p.b = k.grey[0] + dice() * (k.grey[1] - k.grey[0]);
    p.life = k.life(dice);
    p.size = k.wide ?? 0.1 * (dice() + 1) * (k.size ?? 1);
    p.drag = k.drag ?? 0.98; p.grav = k.gravity ?? 0;
    // the push and the given speed
    p.vx = p.vy = p.vz = 0;
    if (k.push !== undefined) {
      const [sides, up] = typeof k.push === 'number' ? [k.push, k.push] : k.push;
      if (k.bend) this.push(p, xs, ys, zs); else this.push(p, 0, 0, 0);
      p.vx *= sides; p.vy *= up; p.vz *= sides;
    }
    const give = k.give ?? (k.bend ? 0 : 1);
    p.vx += xs * give; p.vy += ys * give; p.vz += zs * give;
    if (k.jitter) { p.vx += (dice() * 2 - 1) * k.jitter; p.vy += (dice() * 2 - 1) * k.jitter; p.vz += (dice() * 2 - 1) * k.jitter; }
    if (k.scatter) { x += (dice() - dice()) * k.scatter; y += (dice() - dice()) * k.scatter; z += (dice() - dice()) * k.scatter; }
    p.x = p.px = x; p.y = p.py = y; p.z = p.pz = z;
    k.born?.(p, this, xs, ys, zs, data);
    // (a piece of something that has no picture: nothing)
    if (p.life <= 0 || (!p.pictures.length && p.sheet < 0 && !k.hidden)) return null;
    p.light = this.box.lightAt(p.x, p.y, p.z);
    if (k.ahead && this.era >= 14) this.live(p);
    this.count++;
    return p;
  }

  /** Gives it a speed in a random direction, bent by (x, y, z), 0.06 to 0.18 fast, and 0.1 upwards. */
  push(p: Particle, x: number, y: number, z: number): void {
    const { dice } = this, a = x + (dice() * 2 - 1) * 0.4, b = y + (dice() * 2 - 1) * 0.4, c = z + (dice() * 2 - 1) * 0.4;
    const f = (dice() + dice() + 1) * 0.06 / (Math.sqrt(a * a + b * b + c * c) || 1);
    p.vx = a * f; p.vy = b * f + 0.1; p.vz = c * f;
  }

  // ---- pieces

  /** A piece of a block, in its colour at the place; `whole`: all of its texture. */
  cutBlock(p: Particle, state: number | undefined, whole = false): void {
    // (where it comes from: a piece thrown out of a block has that block's colour)
    const c = state === undefined ? null : this.looks!.block(state, Math.floor(p.ox), Math.floor(p.oy), Math.floor(p.oz));
    if (!c) { p.life = 0; return; }
    this.dress(p, c, whole);
    if (whole) return;
    p.r *= (c.tint >> 16) / 255; p.g *= (c.tint >> 8 & 255) / 255; p.b *= (c.tint & 255) / 255;
  }
  cutItem(p: Particle, it: Item | undefined, whole = false): void {
    const c = it && this.looks!.item(it);
    if (c) this.dress(p, c, whole); else p.life = 0;
  }
  private dress(p: Particle, c: Cloth, whole: boolean): void {
    p.sheet = c.sheet;
    // (a list of its own for every picture of an item: there are few)
    if (c.sheet < 0) p.pictures = one(c.sprite);
    p.picture = 0;
    p.blend = c.blend || this.era < 14;
    if (!whole) this.cut(p);
  }
  /** Shows a quarter of its picture, by chance somewhere. */
  cut(p: Particle): void { p.piece = true; p.tu = this.dice() * 3; p.tv = this.dice() * 3; }
  dustOf(state: number | undefined, x: number, y: number, z: number): number | undefined { return state === undefined ? undefined : this.looks!.dust(state, Math.floor(x), Math.floor(y), Math.floor(z)); }

  // ---- ways

  /** The place an entity it flies to is at; false: that one is gone. */
  aim(p: Particle): boolean {
    if (p.to === null) return true;
    const e = this.whereIs?.(p.to);
    if (e) { p.ox = e.x; p.oy = e.y; p.oz = e.z; }
    return !!e;
  }

  /** In this fluid, and not above its surface. */
  under(p: Particle, liquid: number): boolean { return this.box.shapeAt(p.x, p.y, p.z) === liquid && p.y - Math.floor(p.y) < SURFACE; }
  /** Inside of anything. */
  within(p: Particle): boolean { const s = this.box.shapeAt(p.x, p.y, p.z); return s !== OPEN && p.y - Math.floor(p.y) < (s > 16 ? SURFACE : s / 16); }

  private blocked(x: number, y: number, z: number): boolean { const s = this.box.shapeAt(x, y, z); return s > 0 && s <= 16 && y - Math.floor(y) < s / 16; }

  /** Moves it by its speed until something is in the way, first up or down, then to the sides. What it is in already does not stop it. */
  move(p: Particle): void {
    if (p.kind.free) { p.x += p.vx; p.y += p.vy; p.z += p.vz; return; }
    if (p.stopped) return;
    const was = p.y, inside = this.blocked(p.x, was + 0.001, p.z);
    p.ground = false;
    let y = was + p.vy;
    if (!inside) {
      if (p.vy < 0) {
        const s = this.box.shapeAt(p.x, y, p.z), top = Math.floor(y) + s / 16;
        if (s > 0 && s <= 16 && y < top && was >= top - 1e-6) { y = top; p.ground = true; }
      } else if (p.vy > 0 && this.blocked(p.x, y + 0.02, p.z)) y = was;
    }
    if (Math.abs(p.vy) >= 1e-5 && Math.abs(y - was) < 1e-5 && this.era >= 14) p.stopped = true;
    if (y !== was + p.vy) p.vy = 0;
    p.y = y;
    const x = p.x + p.vx, z = p.z + p.vz;
    if (!inside && this.blocked(x, y + 0.01, p.z)) p.vx = 0; else p.x = x;
    if (!inside && this.blocked(p.x, y + 0.01, z)) p.vz = 0; else p.z = z;
  }

  /** One tick of all of them. */
  tick(): void {
    this.ticks++;
    this.busy = true;
    for (let i = 0; i < this.count;) {
      const p = this.pool[i];
      // (those that are made meanwhile have their first tick next time)
      if (p.fresh) p.fresh = false; else if (!this.live(p)) {
        const last = --this.count;
        this.pool[i] = this.pool[last]; this.pool[last] = p;
        continue;
      }
      i++;
    }
    this.busy = false;
  }
  private busy = false;

  private live(p: Particle): boolean {
    const k = p.kind;
    p.px = p.x; p.py = p.y; p.pz = p.z; p.proll = p.roll;
    if (k.step) { if (!k.step(p, this)) return false; } else {
      if (p.age++ >= p.life) return false;
      p.vy -= 0.04 * p.grav;
      this.move(p);
      if (k.slides && p.y === p.py) { p.vx *= 1.1; p.vz *= 1.1; }
      p.vx *= p.drag; p.vy *= p.drag; p.vz *= p.drag;
      if (p.ground) { p.vx *= 0.7; p.vz *= 0.7; }
    }
    if (k.hidden) return true;
    k.then?.(p, this);
    if (k.plays) p.picture = Math.min(p.pictures.length - 1, Math.floor(p.age * (p.pictures.length - 1) / p.life));
    if (k.fades && p.age > p.life >> 1) p.a = Math.max(0, 1 - (p.age - (p.life >> 1)) / p.life);
    if (k.glow !== Glow.Full) p.light = this.box.lightAt(p.x, p.y, p.z);
    return true;
  }

  // ---- the picture

  private readonly axes = new Float32Array(6);

  /**
   * The numbers of a picture ({@link WORDS} per particle, `floats` and `words` over the same memory): places relative to
   * the camera, `part` of the way from the last tick to this one. `right` and `up`: the camera's. What is cut out comes first, then
   * what is mixed. How many there are.
   */
  fill(floats: Float32Array, words: Uint32Array, camera: { x: number; y: number; z: number }, right: ArrayLike<number>, up: ArrayLike<number>, part: number): number {
    const most = Math.floor(floats.length / WORDS), rects = this.looks?.rects, { axes, pool, count } = this;
    if (!rects) return 0;
    const flat = Math.hypot(right[0], right[2]) || 1;
    let n = 0;
    for (let pass = 0; pass < 2; pass++) for (let i = 0; i < count && n < most; i++) {
      const p = pool[i], k = p.kind;
      if (p.blend !== (pass === 1) || k.hidden || p.a <= 0) continue;
      if (p.twinkle && p.age >= p.life / 3 && Math.floor((p.age + p.life) / 3) % 2) continue;
      const t = Math.min(1, (p.age + part) / Math.max(1, p.life)), size = p.size * sizeAt(k.grow ?? Grow.None, t), o = n * WORDS;
      if (size <= 0) continue;
      floats[o] = p.px + (p.x - p.px) * part - camera.x; floats[o + 1] = p.py + (p.y - p.py) * part - camera.y; floats[o + 2] = p.pz + (p.z - p.pz) * part - camera.z;
      if (k.lies) { k.lies(p, part, axes); for (let j = 0; j < 6; j++) floats[o + 3 + j] = axes[j] * size; } else if (k.upright) {
        floats[o + 3] = right[0] / flat * size; floats[o + 4] = 0; floats[o + 5] = right[2] / flat * size;
        floats[o + 6] = 0; floats[o + 7] = size; floats[o + 8] = 0;
      } else {
        const roll = p.proll + (p.roll - p.proll) * part, c = roll ? Math.cos(roll) * size : size, s = roll ? Math.sin(roll) * size : 0;
        for (let j = 0; j < 3; j++) { floats[o + 3 + j] = right[j] * c + up[j] * s; floats[o + 6 + j] = up[j] * c - right[j] * s; }
      }
      let u = 0, v = 0, w = 1, h = 1;
      if (p.sheet < 0) { const at = p.pictures[p.picture] * 4; u = rects[at]; v = rects[at + 1]; w = rects[at + 2]; h = rects[at + 3]; }
      if (p.piece) { w /= 4; h /= 4; u += p.tu * w; v += p.tv * h; }
      floats[o + 9] = u; floats[o + 10] = v; floats[o + 11] = w; floats[o + 12] = h;
      words[o + 13] = byte(p.r) | byte(p.g) << 8 | byte(p.b) << 16 | byte(p.a) << 24;
      floats[o + 14] = p.sheet;
      let sky = p.light >> 4, block = p.light & 15;
      switch (k.glow) {
        case Glow.Full: sky = block = 15; break;
        case Glow.Lit: block = 15; break;
        case Glow.Rise: block = Math.min(15, block + t * 15); break;
        case Glow.Late: block = Math.min(15, block + t * t * t * t * 15); break;
        case Glow.Firefly: sky = 0; block = 15 * fadeIn(t, 0.1, 0.3); break;
      }
      words[o + 15] = Math.round(sky * 17) | Math.round(block * 17) << 8 | (pass ? 0xff0000 : 0);
      n++;
    }
    return n;
  }
}

/** Kinds whose picture is cut out of something else. */
const CUT: ReadonlySet<string> = new Set(['block', 'block_crumble', 'dust_pillar', 'block_marker', 'barrier', 'item', 'item_slime', 'item_snowball', 'item_cobweb']);

const byte = (v: number): number => (v <= 0 ? 0 : v >= 1 ? 255 : v * 255 + 0.5 | 0);

const lists: Array<readonly number[]> = [];
/** The list with only this number. */
const one = (n: number): readonly number[] => lists[n] ??= [n];
