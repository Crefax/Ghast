/**
 * Particles of what happens once: what the server spreads itself, the game's level events, explosions, blocks that break
 * and are dug at, fireworks. The numbers of the level events are the version's; most mean the same in all.
 */
import type { Blast, Spray, SprayData } from '../../shared/protocol2.js';
import type { Blocks } from './ambient.js';
import type { Matter } from './matter.js';
import type { ParticleSystem } from './system.js';

const { PI, floor, sin, cos, max } = Math;

/** A burst of a firework, as the rocket's stack has it (`fireworks` of its item). */
export interface Burst { shape?: string; colors?: number[]; fade?: number[]; trail?: boolean; twinkle?: boolean }
interface Rocket { x: number; y: number; z: number; vx: number; vy: number; vz: number; bursts: Burst[]; age: number }
/** What an explosion left, for {@link SOON} ticks: the blocks around the camera are told a moment later. */
interface Hole { x: number; y: number; z: number; radius: number; blocks: number; left: number }
const SOON = 3;

/** Corners of half a creeper's face and half a star, which are mirrored and turned. */
const CREEPER = [[0, 0.2], [0.2, 0.2], [0.2, 0.6], [0.6, 0.6], [0.6, 0.2], [0.2, 0.2], [0.2, 0], [0.4, 0], [0.4, -0.6], [0.2, -0.6], [0.2, -0.4], [0, -0.4]];
const STAR = [[0, 1], [0.3455, 0.309], [0.9511, 0.309], [0.3796, -0.1265], [0.6122, -0.8041], [0, -0.3592]];
/** 1.8.9 to 1.12.2 count the shapes. */
const SHAPES = ['small_ball', 'large_ball', 'star', 'creeper', 'burst'];

/** Sides as the game numbers them: down, up, north, south, west, east. */
const STEP = [[0, -1, 0], [0, 1, 0], [0, 0, -1], [0, 0, 1], [-1, 0, 0], [1, 0, 0]] as const;

export class Events {
  private readonly rockets: Rocket[] = [];
  private readonly holes: Hole[] = [];
  /** Blocks that were seen to break lately (x,y,z → tick), so that nothing breaks twice. */
  private readonly broken = new Map<string, number>();

  constructor(private readonly s: ParticleSystem, private readonly box: () => Blocks, private readonly matter: Matter) {}

  clear(): void { this.rockets.length = this.holes.length = 0; this.broken.clear(); }

  /** Once a tick. */
  tick(): void {
    for (let i = this.holes.length - 1; i >= 0; i--) if (--this.holes[i].left <= 0) this.smokes(this.holes.splice(i, 1)[0]);
    for (let i = this.rockets.length - 1; i >= 0; i--) {
      const r = this.rockets[i];
      if (r.age % 2 === 0) this.burst(r, r.bursts[r.age / 2]);
      if (++r.age >= r.bursts.length * 2) this.rockets.splice(i, 1);
    }
    if (this.broken.size) for (const [k, t] of this.broken) if (this.s.ticks - t > 20) this.broken.delete(k);
  }

  // ---- as the server says

  spray({ name, x, y, z, spread: [a, b, c], speed: [u, v, w], count, even, data }: Spray): void {
    const { s } = this, d = s.dice;
    if (!count) { s.add(name, x, y, z, a * u, b * v, c * w, data); return; }
    for (let i = Math.min(count, s.limit); i > 0; i--) {
      if (!even) { s.add(name, x + s.gauss() * a, y + s.gauss() * b, z + s.gauss() * c, s.gauss() * u, s.gauss() * v, s.gauss() * w, data); continue; }
      const k = (): number => (even === 2 ? d() : 1);
      s.add(name, x + d() * a, y + d() * b, z + d() * c, u * k(), v * k(), w * k(), data);
    }
  }

  blast({ x, y, z, radius, blocks, particle, offsets }: Blast): void {
    const { s } = this, d = s.dice;
    if (particle) s.add(particle, x, y, z, 1, 0, 0);
    // (from 1.14 on only the flash, and in 26.x smoke once the blocks are gone)
    if (s.era >= 26 && s.level === 2 && blocks) this.holes.push({ x, y, z, radius, blocks, left: SOON });
    if (s.era >= 14) return;
    const bx = floor(x), by = floor(y), bz = floor(z);
    for (let i = 0; i + 2 < offsets.length; i += 3) {
      const px = bx + offsets[i] + d(), py = by + offsets[i + 1] + d(), pz = bz + offsets[i + 2] + d(), a = px - x, b = py - y, c = pz - z, far = Math.hypot(a, b, c) || 1;
      const fast = 0.5 / (far / radius + 0.1) * (d() * d() + 0.3) / far;
      s.add('poof', (px + x) / 2, (py + y) / 2, (pz + z) / 2, a * fast, b * fast, c * fast);
      s.add('smoke', px, py, pz, a * fast, b * fast, c * fast);
    }
  }

  /** Smoke wherever an explosion has made room, as much as blocks are gone. */
  private smokes({ x, y, z, radius, blocks }: Hole): void {
    const { s } = this, d = s.dice;
    for (let i = Math.min(blocks, 512); i > 0; i--) {
      let a = d() * 2 - 1, b = d() * 2 - 1, c = d() * 2 - 1;
      const n = Math.hypot(a, b, c) || 1, far = Math.cbrt(d()) * radius;
      a /= n; b /= n; c /= n;
      if (this.box().stateAt(x + a * far, y + b * far, z + c * far) > 0) continue;
      const fast = 0.5 / (far / radius + 0.1) * d() * d() + 0.3, half = d() < 0.5, at = half ? far / 2 : far;
      s.add(half ? 'poof' : 'smoke', x + a * at, y + b * at, z + c * at, a * fast, b * fast, c * fast);
    }
  }

  /** `triggerEvent(a, b)` of the block at a place. */
  blockEvent(x: number, y: number, z: number, _a: number, b: number): void {
    const { facts } = this.matter, state = this.box().stateAt(x, y, z), name = state < 0 ? '' : facts.name(state);
    // (before 1.13 the event says the note, later the block)
    if (name === 'noteblock' || name === 'note_block') this.s.add('note', x + 0.5, y + 1.2, z + 0.5, (facts.legacy ? b : Number(facts.property(state, 'note') ?? 0)) / 24);
  }

  levelEvent(event: number, x: number, y: number, z: number, data: number): void {
    const { s } = this, d = s.dice, g = s.gauss.bind(s), many = (n: number, f: (i: number) => void): void => { for (let i = 0; i < n; i++) f(i); };
    /** So many of a kind somewhere above the block. */
    const over = (n: number, name: string): void => many(n, () => s.add(name, x + d(), y + 1.2, z + d()));
    switch (event) {
      case 1500: { const h = this.top(x, y, z) + 1 / 32; many(10, () => s.add('composter', x + 0.1875 + 0.625 * d(), y + h + d() * (1 - h), z + 0.1875 + 0.625 * d(), g() * 0.02, g() * 0.02, g() * 0.02)); break; }
      case 1501: over(8, 'large_smoke'); break;
      case 1502: many(5, () => s.add('smoke', x + d() * 0.6 + 0.2, y + d() * 0.6 + 0.2, z + d() * 0.6 + 0.2)); break;
      case 1503: many(16, () => s.add('smoke', x + (5 + d() * 6) / 16, y + 0.8125, z + (5 + d() * 6) / 16)); break;
      case 1505: case 2005: this.growth(x, y, z, data || 15); break;
      case 2000: this.shot('smoke', x, y, z, data); break;
      case 2010: this.shot('white_smoke', x, y, z, data); break;
      case 2001: case 2014: case 3008: this.breaks(x, y, z, data); break;
      case 2002: this.potion('effect', x, y, z, data); break;
      case 2007: this.potion('instant_effect', x, y, z, data); break;
      case 2003:
        many(8, () => s.add('item', x + 0.5, y, z + 0.5, g() * 0.15, d() * 0.2, g() * 0.15, { item: { id: 'minecraft:ender_eye' } }));
        for (let a = 0; a < 2 * PI; a += PI / 20) for (const v of [-5, -7]) s.add('portal', x + 0.5 + cos(a) * 5, y - 0.4, z + 0.5 + sin(a) * 5, cos(a) * v, 0, sin(a) * v);
        break;
      case 2004: this.fires('flame', x, y, z); break;
      case 2006: many(200, () => { const far = d() * 4, a = d() * 2 * PI, u = cos(a) * far, w = sin(a) * far; s.add('dragon_breath', x + u * 0.1, y + 0.3, z + w * 0.1, u, 0.01 + d() * 0.5, w, { power: s.era < 26 ? undefined : far }); }); break;
      case 2008: s.add('explosion', x + 0.5, y + 0.5, z + 0.5); break;
      case 2009: over(8, 'cloud'); break;
      case 2011: case 2012: this.inside('happy_villager', x, y, z, data); break;
      case 2013: this.smash(x, y, z, data); break;
      case 2015: this.jump(x, y, z, data, 16, 8); break;
      case 2016: this.jump(x, y, z, data, 8, 8); break;
      case 2017: case 2018: this.jump(x, y, z, data, 127, 127, event === 2018); break;
      case 2019: case 2020: this.hit(x, y, z, data); break;
      case 3000: s.add('explosion_emitter', x + 0.5, y + 0.5, z + 0.5); break;
      case 3002:
        // (along a lightning rod, or on all sides of what it struck)
        if (data >= 0 && data < 3) many(10 + floor(d() * 10), () => { const at = (i: number): number => 0.5 + (d() * 2 - 1) * (i === data ? 0.5 : 0.125), v = (i: number): number => (i === data ? d() * 2 - 1 : 0); s.add('electric_spark', x + at(0), y + at(1), z + at(2), v(0), v(1), v(2)); });
        else this.faces('electric_spark', x, y, z, 3, 5);
        break;
      case 3003: this.faces('wax_on', x, y, z, 3, 5); break;
      case 3004: this.faces('wax_off', x, y, z, 3, 5); break;
      case 3005: this.faces('scrape', x, y, z, 3, 5); break;
      case 3006: this.sculk(x, y, z, data); break;
      case 3007: many(10, (i) => s.add('shriek', x + 0.5, y + 0.5, z + 0.5, 0, 0, 0, { delay: i * 5 })); break;
      case 3009: this.faces('egg_crack', x, y, z, 3, 6); break;
      case 3011: case 3012: case 3021: this.fires(data === 0 ? 'flame' : 'soul_fire_flame', x, y, z); break;
      case 3013: case 3019: case 3020:
        many(30 + Math.min(event === 3020 ? 0 : data, 10) * 5, () => s.add(event === 3013 ? 'trial_spawner_detection' : 'trial_spawner_detection_ominous', x + 0.5 + (2 * d() - 1) * 0.65, y + 0.1 + d() * 0.8, z + 0.5 + (2 * d() - 1) * 0.65));
        if (event === 3020) many(20, () => { const px = x - 0.5 + d() * 2, py = y - 0.5 + d() * 2, pz = z - 0.5 + d() * 2; for (const n of ['trial_omen', 'soul_fire_flame']) s.add(n, px, py, pz, g() * 0.02, g() * 0.02, g() * 0.02); });
        break;
      case 3014: case 3017: many(20, () => { const px = x + 0.4 + d() * 0.2, py = y + 0.4 + d() * 0.2, pz = z + 0.4 + d() * 0.2, u = g() * 0.02, v = g() * 0.02, w = g() * 0.02; s.add('small_flame', px, py, pz, u, v, w / 4); s.add('smoke', px, py, pz, u, v, w); }); break;
      case 3015: many(20, () => { const px = x + 0.1 + d() * 0.8, py = y + 0.25 + d() * 0.5, pz = z + 0.1 + d() * 0.8; s.add('smoke', px, py, pz); s.add(data === 0 ? 'small_flame' : 'soul_fire_flame', px, py, pz); }); break;
      case 3016: many(20, () => s.add(data === 0 ? 'small_flame' : 'soul_fire_flame', x + 0.4 + d() * 0.2, y + 0.4 + d() * 0.2, z + 0.4 + d() * 0.2, g() * 0.02, g() * 0.02, g() * 0.02)); break;
      case 3018: many(10, () => s.add('poof', x + d(), y + d(), z + d(), g() * 0.02, g() * 0.02, g() * 0.02)); break;
    }
  }

  /** How high the block at a place is, by its outline. */
  private top(x: number, y: number, z: number): number { return this.box().outlineOf(x, y, z).reduce((h, o) => max(h, o[4]), 0) || 1; }

  /** Out of a dispenser: by the side it looks to, before 1.13 by a number for both ways it can. */
  private shot(name: string, x: number, y: number, z: number, data: number): void {
    const { s } = this, d = s.dice, old = s.era < 13, [i, j, k] = old ? [data % 3 - 1, 0, floor(data / 3) % 3 - 1] : STEP[data] ?? STEP[1];
    for (let n = 0; n < 10; n++) {
      const fast = d() * 0.2 + 0.01;
      s.add(name, x + 0.5 + i * 0.61 + (d() - 0.5) * k * 0.5, y + 0.5 + j * 0.61 + (d() - 0.5) * (old ? 0.5 : j * 0.5), z + 0.5 + k * 0.61 + (d() - 0.5) * i * 0.5,
        i * fast + s.gauss() * 0.01, j * fast - (old ? 0.03 : 0) + s.gauss() * 0.01, k * fast + s.gauss() * 0.01);
    }
  }

  private fires(flame: string, x: number, y: number, z: number): void {
    const { s } = this, d = s.dice;
    for (let i = 0; i < 20; i++) { const px = x - 0.5 + d() * 2, py = y - 0.5 + d() * 2, pz = z - 0.5 + d() * 2; s.add('smoke', px, py, pz); s.add(flame, px, py, pz); }
  }

  private inside(name: string, x: number, y: number, z: number, n: number): void {
    const { s } = this, d = s.dice, h = this.box().stateAt(x, y, z) > 0 ? this.top(x, y, z) : 1;
    for (let i = Math.min(n, 256); i > 0; i--) s.add(name, x + d(), y + d() * h, z + d(), s.gauss() * 0.02, s.gauss() * 0.02, s.gauss() * 0.02);
  }

  /** Bone meal: in the plant, or over the ground around grass and under water. */
  private growth(x: number, y: number, z: number, n: number): void {
    const { s } = this, d = s.dice, state = this.box().stateAt(x, y, z), name = state > 0 ? this.matter.facts.name(state) : '';
    if (s.era < 13 || !/^(grass_block|water|.*nylium|(pale_)?moss_block)$/.test(name)) { this.inside('happy_villager', x, y, z, n); return; }
    for (let i = Math.min(n * 3, 256); i > 0; i--) {
      const px = x - 2.5 + d() * 6, py = y + (name === 'water' ? 0 : 1) + d(), pz = z - 2.5 + d() * 6;
      if (this.box().stateAt(px, py - 1, pz) > 0) s.add('happy_villager', px, py, pz, s.gauss() * 0.02, s.gauss() * 0.02, s.gauss() * 0.02);
    }
  }

  /** A splash potion: shards of its bottle and a ring of its colour; `data`: the colour, in 1.8.9 the potion. */
  private potion(name: string, x: number, y: number, z: number, data: number): void {
    const { s } = this, d = s.dice, bottle = { item: this.matter.facts.legacy ? { id: 'minecraft:potion', damage: s.era < 9 ? data : 0 } : { id: 'minecraft:splash_potion' } };
    for (let i = 0; i < 8; i++) s.add('item', x + 0.5, y, z + 0.5, s.gauss() * 0.15, d() * 0.2, s.gauss() * 0.15, bottle);
    const color = s.era < 9 ? this.matter.potion(data) : data;
    for (let i = 0; i < 100; i++) {
      const far = d() * 4, a = d() * 2 * PI, u = cos(a) * far, w = sin(a) * far, f = 0.75 + d() * 0.25, c = (shift: number): number => floor((color >> shift & 255) * f) << shift;
      s.add(name, x + 0.5 + u * 0.1, y + 0.3, z + 0.5 + w * 0.1, u, 0.01 + d() * 0.5, w, { color: c(16) | c(8) | c(0), power: far });
    }
  }

  private faces(name: string, x: number, y: number, z: number, least: number, most: number): void {
    for (let side = 0; side < 6; side++) for (let n = least + floor(this.s.dice() * (most - least + 1)); n > 0; n--) this.face(name, x, y, z, side, 0.55, 0.5);
  }
  /** On a side of a block, moving along it. */
  private face(name: string, x: number, y: number, z: number, side: number, out: number, fast: number, data?: SprayData): void {
    const { s } = this, step = STEP[side], at = (i: number): number => 0.5 + (step[i] ? step[i] * out : s.dice() - 0.5), v = (i: number): number => (step[i] ? 0 : (s.dice() * 2 - 1) * fast);
    s.add(name, x + at(0), y + at(1), z + at(2), v(0), v(1), v(2), data);
  }

  /** A charge that runs over sculk; `data`: how strong it is and on which sides, or that it ends. */
  private sculk(x: number, y: number, z: number, data: number): void {
    const { s } = this, d = s.dice, n = data >> 6, sides = data & 63;
    if (n > 0) {
      for (let side = 0; side < 6; side++) {
        if (sides && !(sides >> side & 1)) continue;
        const roll = side === (sides ? 1 : 0) ? PI : 0;
        for (let i = floor(d() * (n + 1)); i > 0; i--) this.face('sculk_charge', x, y, z, side, sides ? 0.35 : side < 2 ? 0.65 : 0.57, 0.005, { roll });
      }
      return;
    }
    const full = this.box().shapeAt(x, y, z) === 16, wide = full ? 0.45 : 0.25;
    for (let i = full ? 40 : 20; i > 0; i--) { const a = 2 * d() - 1, b = 2 * d() - 1, c = 2 * d() - 1; s.add('sculk_charge_pop', x + 0.5 + a * wide, y + 0.5 + b * wide, z + 0.5 + c * wide, a * 0.07, b * 0.07, c * 0.07); }
  }

  /** The blow of a mace: the ground jumps up. */
  private smash(x: number, y: number, z: number, n: number): void {
    const { s } = this, g = s.gauss.bind(s), state = this.box().stateAt(x, y, z);
    if (state <= 0) return;
    const data = { block: state };
    for (let i = 0; i < n / 3; i++) s.add('dust_pillar', x + 0.5 + g() / 2, y + 1, z + 0.5 + g() / 2, 0, g() * 0.2, 0, data);
    for (let i = 0; i < n / 1.5; i++) s.add('dust_pillar', x + 0.5 + 3.5 * cos(i) + g() / 2, y + 1, z + 0.5 + 3.5 * sin(i) + g() / 2, 0, g() * 0.05, 0, data);
  }

  /** The way of something that was gone and is somewhere else: `data` has the difference, a byte for each axis, `half` and `up` added. */
  private jump(x: number, y: number, z: number, data: number, half: number, up: number, tall = false): void {
    const { s } = this, d = s.dice, tx = x + (data >> 16 & 255) - half, ty = y + (data >> 8 & 255) - up, tz = z + (data & 255) - half;
    for (let i = 0; i < 128; i++) {
      const t = d(), at = (a: number, b: number): number => a + (b - a) * t;
      s.add('portal', at(tx, x) + (tall ? (d() - 0.5) * 1.2 : d()), at(ty, y) + (tall ? d() * 2.9 : d() - 0.5), at(tz, z) + (tall ? (d() - 0.5) * 1.2 : d()), (d() - 0.5) * 0.2, (d() - 0.5) * 0.2, (d() - 0.5) * 0.2);
    }
  }

  // ---- blocks

  /** A block breaks into pieces: each box of its outline into a grid of them (before 1.14: always the whole block). Once for a place in a while. */
  breaks(x: number, y: number, z: number, state: number): void {
    const key = `${x},${y},${z}`, { s } = this, { facts } = this.matter;
    if (state <= 0 || this.broken.has(key)) return;
    this.broken.set(key, s.ticks);
    // (it is air now, whatever the worker said last)
    this.box().clear(x, y, z);
    const shape = s.era < 14 ? undefined : facts.blocks.shapes[facts.table.outline[state]], boxes = shape?.length ? shape : undefined, data = { block: state };
    for (let b = 0; b < (boxes ? boxes.length : 6); b += 6) {
      const at = (i: number): number => (boxes ? boxes[b + i] / 16 : i > 2 ? 1 : 0), w = at(3) - at(0), h = at(4) - at(1), l = at(5) - at(2), n = (v: number): number => max(2, Math.ceil(Math.min(1, v) * 4)), nx = n(w), ny = n(h), nz = n(l);
      for (let i = 0; i < nx; i++) for (let j = 0; j < ny; j++) for (let k = 0; k < nz; k++) {
        const u = (i + 0.5) / nx, v = (j + 0.5) / ny, t = (k + 0.5) / nz;
        s.add('block', x + at(0) + u * w, y + at(1) + v * h, z + at(2) + t * l, u - 0.5, v - 0.5, t - 0.5, data);
      }
    }
  }

  /** A blow on a side of a block that is being dug: one small, slow piece. */
  hit(x: number, y: number, z: number, side: number): void {
    const { s } = this, box = this.box(), state = box.stateAt(x, y, z), step = STEP[side] ?? STEP[1];
    if (state <= 0) return;
    const low = [1, 1, 1], high = [0, 0, 0];
    for (const o of box.outlineOf(x, y, z)) for (let i = 0; i < 3; i++) { low[i] = Math.min(low[i], o[i]); high[i] = max(high[i], o[i + 3]); }
    const at = (i: number): number => (step[i] < 0 ? low[i] - 0.1 : step[i] > 0 ? high[i] + 0.1 : low[i] + 0.1 + s.dice() * max(0, high[i] - low[i] - 0.2));
    const p = s.add('block', x + at(0), y + at(1), z + at(2), 0, 0, 0, { block: state });
    if (p) { p.vx *= 0.2; p.vy = (p.vy - 0.1) * 0.2 + 0.1; p.vz *= 0.2; p.size *= 0.6; }
  }

  // ---- fireworks

  /** A rocket goes off with a speed; without a burst only a puff is seen. */
  firework(x: number, y: number, z: number, vx: number, vy: number, vz: number, bursts: Burst[]): void {
    const { s } = this;
    if (!bursts.length) { for (let i = 2 + floor(s.dice() * 3); i > 0; i--) s.add('poof', x, y, z, s.gauss() * 0.05, 0.005, s.gauss() * 0.05); return; }
    this.rockets.push({ x, y, z, vx, vy, vz, bursts: bursts.slice(0, 16), age: 0 });
  }

  private burst(r: Rocket, b: Burst): void {
    const { s } = this, d = s.dice, colors = b.colors?.length ? b.colors : [0x1e1b1b], fades = b.fade ?? [], shape = typeof b.shape === 'number' ? SHAPES[b.shape] : (b.shape ?? '').replace(/^minecraft:/, '');
    const one = (vx: number, vy: number, vz: number): void => {
      const p = s.add('firework', r.x, r.y, r.z, vx, vy, vz, { color: colors[floor(d() * colors.length)] }, true);
      if (p) { p.trail = b.trail === true; p.twinkle = b.twinkle === true; if (fades.length) p.fade = fades[floor(d() * fades.length)]; }
    };
    const ball = (fast: number, n: number): void => {
      for (let j = -n; j <= n; j++) for (let i = -n; i <= n; i++) for (let k = -n; k <= n; k++) {
        const u = i + (d() - d()) * 0.5, v = j + (d() - d()) * 0.5, w = k + (d() - d()) * 0.5, len = Math.hypot(u, v, w) / fast + s.gauss() * 0.05;
        one(u / len, v / len, w / len);
        // (only the shell)
        if (Math.abs(j) !== n && Math.abs(i) !== n) k += n * 2 - 1;
      }
    };
    const figure = (corners: number[][], flat: boolean): void => {
      const turn = d() * PI;
      one(corners[0][0] * 0.5, corners[0][1] * 0.5, 0);
      for (let n = 0; n < 3; n++) {
        const a = turn + n * PI * (flat ? 0.034 : 0.34);
        for (let c = 1; c < corners.length; c++) for (let t = 0.25; t <= 1; t += 0.25) {
          const u = (corners[c - 1][0] + (corners[c][0] - corners[c - 1][0]) * t) * 0.5, v = (corners[c - 1][1] + (corners[c][1] - corners[c - 1][1]) * t) * 0.5;
          for (const side of [-1, 1]) one(u * cos(a) * side, v, u * sin(a) * side);
        }
      }
    };
    switch (shape) {
      case 'large_ball': ball(0.5, 4); break;
      case 'star': figure(STAR, false); break;
      case 'creeper': figure(CREEPER, true); break;
      case 'burst': { const u = s.gauss() * 0.05, w = s.gauss() * 0.05; for (let i = 0; i < 70; i++) one(r.vx * 0.5 + s.gauss() * 0.15 + u, r.vy * 0.5 + d() * 0.5, r.vz * 0.5 + s.gauss() * 0.15 + w); break; }
      default: ball(0.25, 2);
    }
    s.add('flash', r.x, r.y, r.z, 0, 0, 0, { color: colors[0] }, true);
  }
}
