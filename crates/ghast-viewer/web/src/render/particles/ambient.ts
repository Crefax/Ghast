/**
 * What the world gives off by itself: torches, fire, drips, portals, leaves, the air of the Nether, the splashes of rain.
 *
 * The game asks random blocks around the camera in every tick, near ones more often than far ones; so does this, with the
 * same numbers. What a block does then says {@link ruleOf}. Campfires, spawners and vaults do something in every tick:
 * the entity renderer's list of blocks has them.
 */
import type { Biome } from '../../shared/data.js';
import type { SprayData, WorldInfo } from '../../shared/protocol2.js';
import { LAVA, WATER } from '../../world/box.js';
import type { BlockFacts } from '../entity/blockfacts.js';
import { OPEN } from './kinds.js';
import type { BiomeAt, Matter } from './matter.js';
import type { ParticleSystem, Place } from './system.js';

/** The blocks around the camera, with their states. */
export interface Blocks extends Place {
  /** The server's state; -1 where nobody knows. */
  stateAt(x: number, y: number, z: number): number;
  /** The outline as boxes in blocks from the corner. */
  outlineOf(x: number, y: number, z: number): number[][];
  /** The block there is gone. */
  clear(x: number, y: number, z: number): void;
}

/** What a block does when it is asked; x, y, z: its corner. */
type Rule = (a: Ambient, x: number, y: number, z: number, state: number) => void;

/** Steps to the six sides (blockfacts.ts `SIDE`). */
const STEP = [[0, -1, 0], [0, 1, 0], [0, 0, -1], [0, 0, 1], [-1, 0, 0], [1, 0, 0]] as const;
/** Where 1.8's torches on walls look: east, west, south, north. */
const OLD_TORCH = [1, 5, 4, 3, 2, 1, 1, 1];
const REDSTONE: SprayData = { color: 0xff0000, scale: 1 };
/** Where the flames of one to four candles are, sixteenths. */
const CANDLES = [[[8, 8, 8]], [[6, 7, 8], [10, 8, 7]], [[8, 5, 10], [6, 7, 8], [9, 8, 7]], [[7, 5, 9], [10, 7, 9], [6, 7, 6], [9, 8, 6]]];
/** Leaves that let some fall: by chance, and which. Others of their colour, one in a hundred times. */
const FALLING: Record<string, [name: string, chance: number]> = {
  cherry_leaves: ['cherry_leaves', 0.1], pale_oak_leaves: ['pale_oak_leaves', 0.02], red_poplar_leaves: ['red_poplar_leaves', 0.01], orange_poplar_leaves: ['orange_poplar_leaves', 0.01], yellow_poplar_leaves: ['yellow_poplar_leaves', 0.01],
};
const FALLS = /^((red_|suspicious_)?sand|(suspicious_)?gravel|.*concrete_powder|(chipped_|damaged_)?anvil|dragon_egg|scaffolding)$/;
/** Blocks with something to do in every tick. */
const STEADY = /^((soul_)?campfire|(mob_)?spawner|trial_spawner|vault|conduit)$/;
/** How far away those do it, blocks. */
const STEADY_RANGE = 96;

/** What floats in the air of 1.16.5's Nether, when its server does not say. */
const AIRS: Record<string, [name: string, chance: number]> = {
  basalt_deltas: ['white_ash', 0.118093334], crimson_forest: ['crimson_spore', 0.025], soul_sand_valley: ['ash', 0.00625], warped_forest: ['warped_spore', 0.01428],
};

export class Ambient {
  private readonly rules: Array<Rule | null | undefined> = [];
  /** By biome, where something floats in its air: what. */
  private readonly airs: Array<Array<[name: string, chance: number]> | undefined> = [];
  private info: WorldInfo | null = null;
  /** It rains, and how much; the y rain falls to on a column, -1 where none does. */
  rain = 0;
  rainTop: (x: number, z: number) => number = () => -1;
  private steady: number[] = [];
  private steadyVersion = -1;

  constructor(readonly s: ParticleSystem, readonly box: () => Blocks, readonly facts: BlockFacts, readonly matter: Matter, private readonly biomes: readonly Biome[], private readonly biomeAt: BiomeAt) {}

  /** Another world: its biomes. */
  world(info: WorldInfo | null): void {
    if (info === this.info) return;
    this.info = info;
    this.airs.length = 0;
    if (this.s.era < 16) return;
    const list = info?.biomes.length ? info.biomes : this.biomes.filter((b) => b.id !== undefined).sort((a, b) => a.id! - b.id!);
    list.forEach((b, i) => {
      if (!b) return;
      const name = b.name.replace(/^minecraft:/, ''), id = 'temperature' in b ? b.id! : i, own = this.biomes.find((o) => o.name === name), told = airOf('data' in b ? b.data : undefined);
      const air = told ?? airOf(own?.visual && { attributes: own.visual }) ?? (this.s.era < 26 && AIRS[name] ? [AIRS[name]] : []);
      // (where no biome has any, nobody asks which one it is)
      if (air.length) this.airs[id] = air;
    });
  }
  get nether(): boolean { return /nether/.test(this.info?.type ?? ''); }

  dice(): number { return this.s.dice(); }
  /** A number from 0 to `n` - 1. */
  pick(n: number): number { return Math.floor(this.s.dice() * n); }
  add(name: string, x: number, y: number, z: number, xs = 0, ys = 0, zs = 0, data?: SprayData): void { this.s.add(name, x, y, z, xs, ys, zs, data); }
  full(x: number, y: number, z: number): boolean { return this.box().shapeAt(x, y, z) === 16; }
  name(x: number, y: number, z: number): string { const s = this.box().stateAt(x, y, z); return s < 0 ? '' : this.facts.name(s); }
  /** Somewhere under a block. */
  below(name: string, x: number, y: number, z: number, data?: SprayData): void { this.add(name, x + this.dice(), y - 0.05, z + this.dice(), 0, 0, 0, data); }

  // ---- once a tick

  tick(): void {
    const { s, box } = this, b = box(), { x, y, z } = s.camera, bx = Math.floor(x), by = Math.floor(y), bz = Math.floor(z);
    // (a crowded pool is kept for what happens)
    const room = s.limit * 0.75;
    for (let i = s.era < 9 ? 1000 : 667; i > 0 && s.count < room; i--) {
      this.ask(b, bx, by, bz, 16);
      if (s.era >= 9) this.ask(b, bx, by, bz, 32);
    }
    if (this.rain > 0.02) this.splash(b, bx, by, bz);
  }

  private ask(b: Blocks, bx: number, by: number, bz: number, r: number): void {
    const x = bx + this.pick(r) - this.pick(r), y = by + this.pick(r) - this.pick(r), z = bz + this.pick(r) - this.pick(r), state = b.stateAt(x, y, z);
    if (state < 0) return;
    if (state > 0) {
      let rule = this.rules[state];
      if (rule === undefined) rule = this.rules[state] = ruleOf(this.facts, state, this.s.era);
      rule?.(this, x, y, z, state);
      const fluid = this.facts.table.fluid[state];
      if (fluid) this.fluid(b, x, y, z, fluid);
    }
    if (this.airs.length && b.shapeAt(x, y, z) !== 16) {
      const air = this.airs[this.biomeAt(x, z)];
      if (air) for (const [name, chance] of air) if (this.dice() <= chance) this.add(name, x + this.dice(), y + this.dice(), z + this.dice());
    }
  }

  /** Lava spits, water has bits in it, and both drip through a ceiling. */
  private fluid(b: Blocks, x: number, y: number, z: number, fluid: number): void {
    const lava = fluid >> 5 === 2, amount = fluid & 15, falling = (fluid & 16) !== 0;
    if (lava) { if (b.stateAt(x, y + 1, z) === 0 && this.dice() < 0.01) this.add('lava', x + this.dice(), y + 1, z + this.dice()); } else if ((amount === 8 || falling) && this.dice() < 0.1) this.add('underwater', x + this.dice(), y + this.dice(), z + this.dice());
    if (this.dice() >= 0.1 || b.shapeAt(x, y - 1, z) !== 16) return;
    const under = b.outlineOf(x, y - 1, z).reduce((low, o) => Math.min(low, o[1]), 1);
    // (from 1.14 on glass keeps it back)
    if (this.s.era >= 14 && /glass/.test(this.name(x, y - 1, z))) return;
    if (under <= 0 || under >= 1) { const next = b.shapeAt(x, y - 2, z); if (next === 16 || next === WATER || next === LAVA) return; }
    this.add(lava ? 'dripping_lava' : 'dripping_water', x + this.dice(), y - 1 + (under < 1 ? under : 0) - 0.05, z + this.dice());
  }

  /** Rain on what it falls on, ten blocks around. */
  private splash(b: Blocks, bx: number, by: number, bz: number): void {
    const { s, rain } = this, old = s.era < 13;
    for (let n = Math.floor((s.era < 26 ? 100 : 99.225) * rain * rain) >> (s.level === 1 ? 1 : 0); n > 0; n--) {
      const x = bx + (old ? this.pick(10) - this.pick(10) : this.pick(21) - 10), z = bz + (old ? this.pick(10) - this.pick(10) : this.pick(21) - 10), top = this.rainTop(x, z);
      if (top <= by + 10 && top >= by - 10 && top !== -1) {
        const shape = b.shapeAt(x, top - 1, z), high = shape === WATER || shape === LAVA ? (old ? 1 : 8 / 9) : shape === OPEN ? (old ? 1 : 0) : shape / 16, hot = shape === LAVA || HOT.test(this.name(x, top - 1, z));
        // (what is to be fewer is halved already)
        s.add(hot ? 'smoke' : 'rain', x + this.dice(), top - 1 + high + (old ? 0.1 : 0), z + this.dice(), 0, 0, 0, undefined, true);
      }
    }
  }

  // ---- every tick

  /** `sections`: the blocks the entity renderer draws (world/link.ts `entityBlocks`), `version` of them; `bot`: where it is. */
  steadily(sections: ReadonlyMap<string, Uint32Array>, version: number, minY: number, bot: { x: number; y: number; z: number }): void {
    if (version !== this.steadyVersion) {
      this.steadyVersion = version;
      this.steady.length = 0;
      for (const [section, list] of sections) for (let i = 0; i < list.length; i += 2) {
        const name = this.facts.name(list[i + 1]);
        if (!STEADY.test(name) || this.facts.property(list[i + 1], 'lit') === 'false') continue;
        const [cx, sy, cz] = section.split(',').map(Number), c = list[i];
        this.steady.push(cx * 16 + (c & 15), minY + sy * 16 + (c >> 8), cz * 16 + (c >> 4 & 15), list[i + 1]);
      }
    }
    const { steady: l, s: { camera: c } } = this;
    for (let i = 0; i < l.length; i += 4) if (Math.abs(l[i] - c.x) < STEADY_RANGE && Math.abs(l[i + 2] - c.z) < STEADY_RANGE) this.keepOn(l[i], l[i + 1], l[i + 2], l[i + 3], bot);
  }

  private keepOn(x: number, y: number, z: number, state: number, bot: { x: number; y: number; z: number }): void {
    const { facts, s } = this, name = facts.name(state), r = (a: number, b: number): number => a + this.dice() * (b - a);
    if (name.endsWith('campfire')) {
      if (this.dice() >= 0.11) return;
      const smoke = facts.property(state, 'signal_fire') === 'true' ? 'campfire_signal_smoke' : 'campfire_cosy_smoke';
      for (let n = 2 + this.pick(2); n > 0; n--) this.add(smoke, x + 0.5 + r(-1, 1) / 3, y + this.dice() + this.dice(), z + 0.5 + r(-1, 1) / 3, 0, 0.07, 0);
    } else if (name.endsWith('spawner') && name !== 'trial_spawner') {
      // only while the bot is close enough to make it work
      if ((x + 0.5 - bot.x) ** 2 + (y + 0.5 - bot.y) ** 2 + (z + 0.5 - bot.z) ** 2 > 256) return;
      const px = x + this.dice(), py = y + this.dice(), pz = z + this.dice();
      this.add('smoke', px, py, pz); this.add('flame', px, py, pz);
    } else if (name === 'trial_spawner') {
      const what = facts.property(state, 'trial_spawner_state'), flame = facts.property(state, 'ominous') === 'true' ? 'soul_fire_flame' : what === 'active' ? 'flame' : 'small_flame', at = (d: number): number => 0.5 + (this.dice() - 0.5) * d;
      if (what === 'inactive') return;
      if (what === 'cooldown') {
        if (this.dice() < 1 / 3) this.add('smoke', x + at(0.9), y + at(0.9), z + at(0.9));
        if (s.ticks % 20 === 0) for (let n = 20 + this.pick(4); n > 0; n--) this.add('smoke', x + 0.5, y + 1, z + 0.5);
      } else if (what === 'active' || this.dice() < 0.5) {
        const d = what === 'active' ? 1 : 0.9, px = x + at(d), py = y + at(d), pz = z + at(d);
        if (what === 'active') this.add('smoke', px, py, pz);
        this.add(flame, px, py, pz);
      }
    } else if (name === 'vault') {
      if (this.dice() > 0.5) return;
      const px = x + r(0.1, 0.9), py = y + r(0.25, 0.75), pz = z + r(0.1, 0.9);
      this.add('smoke', px, py, pz);
      if (facts.property(state, 'vault_state') !== 'inactive') this.add(facts.property(state, 'ominous') === 'true' ? 'soul_fire_flame' : 'small_flame', px, py, pz);
    } else if (name === 'conduit') this.conduit(x, y, z);
  }

  /** Shells come from the blocks of the frame around it, each once in 50 ticks. */
  private conduit(x: number, y: number, z: number): void {
    for (let n = 2 + this.pick(2); n > 0; n--) {
      const dx = this.pick(5) - 2, dy = this.pick(5) - 2, dz = this.pick(5) - 2;
      if (!framed(dx, dy, dz) || !FRAME.test(this.name(x + dx, y + dy, z + dz))) continue;
      let parts = 0;
      for (let i = -2; i <= 2; i++) for (let j = -2; j <= 2; j++) for (let k = -2; k <= 2; k++) if (framed(i, j, k) && FRAME.test(this.name(x + i, y + j, z + k))) parts++;
      if (parts < 16) return;
      const bob = Math.sin((this.s.ticks + 35) * 0.1) / 2 + 0.5;
      this.add('nautilus', x + 0.5, y + 1.5 + (bob * bob + bob) * 0.3, z + 0.5, dx - 0.5 + this.dice(), dy - 2 + this.dice(), dz - 0.5 + this.dice());
    }
  }
}

const HOT = /^(magma(_block)?|(soul_)?campfire)$/, FRAME = /^(prismarine|sea_lantern|prismarine_bricks|dark_prismarine)$/;
/** In one of the three rings, two blocks from the middle. */
const framed = (x: number, y: number, z: number): boolean => (x === 0 || y === 0 || z === 0) && Math.max(Math.abs(x), Math.abs(y), Math.abs(z)) === 2;

/** `ambient_particles` of a biome's attributes (26.x), or the `particle` of its effects (1.16.5). */
export function airOf(data: Record<string, unknown> | undefined): Array<[name: string, chance: number]> | null {
  if (!data) return null;
  const get = (o: unknown, key: string): unknown => (typeof o === 'object' && o !== null ? (o as Record<string, unknown>)[key] : undefined), plain = (v: unknown): string => String(v).replace(/^minecraft:/, '');
  const old = get(get(data, 'effects'), 'particle');
  if (old) return [[plain(get(get(old, 'options'), 'type')), Number(get(old, 'probability')) || 0]];
  const all = get(data, 'attributes'), own = get(all, 'minecraft:visual/ambient_particles') ?? get(all, 'visual/ambient_particles') ?? get(all, 'ambient_particles'), list = Array.isArray(own) ? own : get(own, 'argument');
  return Array.isArray(list) ? list.map((e): [string, number] => [plain(get(get(e, 'particle'), 'type')), Number(get(e, 'probability')) || 0]) : null;
}

// ---- the blocks ----------------------------------------------------------------------------------------

/** Smoke and a flame at one place. */
const burn = (flame: string, a: Ambient, x: number, y: number, z: number): void => { a.add('smoke', x, y, z); a.add(flame, x, y, z); };

/** What a state does when it is asked, null: nothing. Only what a version has gets drawn, so most need not ask for it. */
export function ruleOf(f: BlockFacts, state: number, era: number): Rule | null {
  const name = f.name(state), p = (n: string): string | undefined => f.property(state, n), on = (n: string): boolean => p(n) === 'true', lit = f.legacy || p('lit') !== 'false';
  const torch = /^(soul_|copper_|redstone_)?(wall_)?torch$/.exec(name);
  if (torch) {
    if (!lit) return null;
    const side = f.legacy ? OLD_TORCH[state & 7] : torch[2] ? f.facing(state) : 1, [sx, , sz] = STEP[side], wall = side > 1 ? 0.22 : 0, dx = 0.5 - 0.27 * sx, dz = 0.5 - 0.27 * sz, flame = torch[1] === 'soul_' ? 'soul_fire_flame' : torch[1] === 'copper_' ? 'copper_fire_flame' : 'flame';
    if (torch[1] === 'redstone_') return (a, x, y, z) => a.add('dust', x + dx + (a.dice() - 0.5) * 0.2, y + 0.7 + wall + (a.dice() - 0.5) * 0.2, z + dz + (a.dice() - 0.5) * 0.2, 0, 0, 0, REDSTONE);
    return (a, x, y, z) => burn(flame, a, x + dx, y + 0.7 + wall, z + dz);
  }
  if (/leaves2?$/.test(name)) return leavesRule(f, state, name, era);
  const candle = /(^|_)candle(_cake)?$/.exec(name);
  if (candle) {
    if (!on('lit')) return null;
    const flames = candle[2] ? [[8, 16, 8]] : CANDLES[Number(p('candles') ?? 1) - 1];
    return (a, x, y, z) => { for (const [i, j, k] of flames) { if (a.dice() < 0.3) a.add('smoke', x + i / 16, y + j / 16, z + k / 16); a.add('small_flame', x + i / 16, y + j / 16, z + k / 16); } };
  }
  if (FALLS.test(name)) {
    if (name === 'scaffolding' || era < 10) return null;
    const data = { block: state };
    return (a, x, y, z) => { if (a.pick(16) === 0 && a.box().shapeAt(x, y - 1, z) !== 16 && loose(a, x, y - 1, z)) a.below('falling_dust', x, y, z, data); };
  }
  switch (name) {
    case 'fire': case 'soul_fire': {
      const sides = ['west', 'east', 'north', 'south', 'up'].filter(on);
      return (a, x, y, z) => {
        const { box } = a, shape = box().shapeAt(x, y - 1, z);
        if (!sides.length || (shape > 0 && shape <= 16)) { for (let i = 0; i < 3; i++) a.add('large_smoke', x + a.dice(), y + a.dice() * 0.5 + 0.5, z + a.dice()); return; }
        for (const side of sides) for (let i = 0; i < 2; i++) {
          const edge = a.dice() * 0.1, u = a.dice(), v = a.dice();
          a.add('large_smoke', x + (side === 'west' ? edge : side === 'east' ? 1 - edge : u), y + (side === 'up' ? 1 - edge : v), z + (side === 'north' ? edge : side === 'south' ? 1 - edge : side === 'up' ? v : u));
        }
      };
    }
    case 'lit_furnace': case 'furnace': case 'blast_furnace': {
      if (name === 'furnace' ? f.legacy || !lit : !lit) return null;
      const [sx, , sz] = STEP[f.facing(state)], blast = name === 'blast_furnace';
      return (a, x, y, z) => {
        const d = a.dice() * 0.6 - 0.3, px = x + 0.5 + (sx ? sx * 0.52 : d), py = y + a.dice() * (blast ? 9 : 6) / 16, pz = z + 0.5 + (sz ? sz * 0.52 : d);
        if (blast) a.add('smoke', px, py, pz); else burn('flame', a, px, py, pz);
      };
    }
    case 'smoker': return lit ? (a, x, y, z) => a.add('smoke', x + 0.5, y + 1.1, z + 0.5) : null;
    case 'portal': case 'nether_portal': return (a, x, y, z, own) => {
      const beside = (dx: number): boolean => { const s = a.box().stateAt(x + dx, y, z); return s >= 0 && f.name(s) === f.name(own); }, along = beside(-1) || beside(1);
      for (let i = 0; i < 4; i++) sparkle(a, x, y, z, !along);
    };
    case 'end_gateway': return (a, x, y, z) => { for (const [i, j, k] of STEP) if (!a.full(x + i, y + j, z + k)) sparkle(a, x, y, z, a.dice() < 0.5); };
    case 'end_portal': return (a, x, y, z) => a.add('smoke', x + a.dice(), y + 0.8, z + a.dice());
    case 'ender_chest': return (a, x, y, z) => {
      for (let i = 0; i < 3; i++) {
        const j = a.pick(2) * 2 - 1, k = a.pick(2) * 2 - 1;
        a.add('portal', x + 0.5 + 0.25 * j, y + a.dice(), z + 0.5 + 0.25 * k, a.dice() * j, (a.dice() - 0.5) * 0.125, a.dice() * k);
      }
    };
    case 'enchanting_table': return (a, x, y, z) => {
      for (let i = -2; i <= 2; i++) for (let k = -2; k <= 2; k++) if (Math.max(Math.abs(i), Math.abs(k)) === 2) for (let j = 0; j < 2; j++) {
        if (a.pick(16) || a.name(x + i, y + j, z + k) !== 'bookshelf' || a.box().shapeAt(x + Math.trunc(i / 2), y + j, z + Math.trunc(k / 2)) !== OPEN) continue;
        a.add('enchant', x + 0.5, y + 2, z + 0.5, i + a.dice() - 0.5, j - a.dice() - 1, k + a.dice() - 0.5);
      }
    };
    case 'brewing_stand': return (a, x, y, z) => a.add('smoke', x + 0.4 + a.dice() * 0.2, y + 0.7 + a.dice() * 0.3, z + 0.4 + a.dice() * 0.2);
    case 'mycelium': return (a, x, y, z) => { if (a.pick(10) === 0) a.add('mycelium', x + a.dice(), y + 1.1, z + a.dice()); };
    case 'lit_redstone_ore': case 'redstone_ore': case 'deepslate_redstone_ore': return (f.legacy ? name === 'lit_redstone_ore' : lit) ? (a, x, y, z) => {
      for (const [i, j, k] of STEP) if (!a.full(x + i, y + j, z + k)) a.add('dust', x + (i ? 0.5 + 0.5625 * i : a.dice()), y + (j ? 0.5 + 0.5625 * j : a.dice()), z + (k ? 0.5 + 0.5625 * k : a.dice()), 0, 0, 0, REDSTONE);
    } : null;
    case 'redstone_wire': return wireRule(f, state, era);
    case 'powered_repeater': case 'repeater': {
      if (name === 'repeater' && !on('powered')) return null;
      // (it looks to where its power comes from)
      const [sx, , sz] = STEP[f.legacy ? [3, 4, 2, 5][state & 3] : f.facing(state)], delay = f.legacy ? (state >> 2 & 3) + 1 : Number(p('delay') ?? 1);
      return (a, x, y, z) => { const o = (a.dice() < 0.5 ? delay * 2 - 1 : -5) / 16; a.add('dust', x + 0.5 + (a.dice() - 0.5) * 0.2 + o * sx, y + 0.4 + (a.dice() - 0.5) * 0.2, z + 0.5 + (a.dice() - 0.5) * 0.2 + o * sz, 0, 0, 0, REDSTONE); };
    }
    case 'lever': {
      if (era < 14 || !on('powered')) return null;
      const face = p('face'), look = STEP[f.facing(state)], out = face === 'floor' ? STEP[1] : face === 'ceiling' ? STEP[0] : look, at = (i: number): number => 0.5 - 0.1 * look[i] - 0.2 * out[i], data = { color: 0xff0000, scale: 0.5 };
      return (a, x, y, z) => { if (a.dice() < 0.25) a.add('dust', x + at(0), y + at(1), z + at(2), 0, 0, 0, data); };
    }
    case 'end_rod': {
      const [i, j, k] = STEP[f.legacy ? state & 7 : f.facing(state, 1)] ?? STEP[1];
      return (a, x, y, z) => {
        if (a.pick(5)) return;
        const d = 0.4 - (a.dice() + a.dice()) * 0.4, at = (o: number, v: number): number => o + 0.55 - a.dice() * 0.1 + v * d;
        a.add('end_rod', at(x, i), at(y, j), at(z, k), a.s.gauss() * 0.005, a.s.gauss() * 0.005, a.s.gauss() * 0.005);
      };
    }
    case 'crying_obsidian': return (a, x, y, z) => { if (a.pick(5) === 0) weep(a, 'dripping_obsidian_tear', x, y, z, 0.6); };
    case 'sponge': case 'wet_sponge': return name === 'wet_sponge' || (f.legacy && (state & 1)) ? (a, x, y, z) => weep(a, 'dripping_water', x, y, z, 0.55) : null;
    case 'respawn_anchor': return p('charges') !== '0' ? (a, x, y, z) => a.add('reverse_portal', x + a.dice(), y + 1, z + a.dice(), 0, a.dice() * 0.04, 0) : null;
    case 'spore_blossom': return (a, x, y, z) => {
      a.add('falling_spore_blossom', x + a.dice(), y + 0.7, z + a.dice());
      for (let i = 0; i < 14; i++) { const px = x + a.pick(21) - 10, py = y - a.pick(10), pz = z + a.pick(21) - 10; if (!a.full(px, py, pz)) a.add('spore_blossom_air', px + a.dice(), py + a.dice(), pz + a.dice()); }
    };
    case 'wither_rose': return (a, x, y, z) => { for (let i = 0; i < 3; i++) if (a.dice() < 0.5) a.add('smoke', x + 0.5 + a.dice() / 5, y + 0.5 - a.dice(), z + 0.5 + a.dice() / 5); };
    case 'beehive': case 'bee_nest': return p('honey_level') === '5' ? (a, x, y, z) => { if (a.dice() >= 0.3 && !a.full(x, y - 1, z)) a.below('dripping_honey', x, y, z); } : null;
    case 'bubble_column': return on('drag') ? (a, x, y, z) => a.add('current_down', x + 0.5, y + 0.8, z) : (a, x, y, z) => { a.add('bubble_column_up', x + 0.5, y, z + 0.5, 0, 0.04, 0); a.add('bubble_column_up', x + a.dice(), y + a.dice(), z + a.dice(), 0, 0.04, 0); };
    case 'sculk_sensor': case 'calibrated_sculk_sensor': return p('sculk_sensor_phase') === 'active' ? (a, x, y, z) => {
      const [i, , k] = STEP[a.pick(6)];
      if (i || k) a.add('dust_color_transition', x + 0.5 + (i ? i * 0.6 : 0.5 - a.dice()), y + 0.25, z + 0.5 + (k ? k * 0.6 : 0.5 - a.dice()), 0, a.dice() * 0.04, 0, SCULK);
    } : null;
    case 'firefly_bush': return (a, x, y, z) => { const l = a.box().lightAt(x, y, z); if (Math.max(l & 15, l >> 4) <= 13 && a.dice() <= 0.7) a.add('firefly', x + a.dice() * 10 - 5, y + a.dice() * 5, z + a.dice() * 10 - 5); };
    case 'dried_ghast': return on('waterlogged')
      ? (a, x, y, z) => { if (a.pick(6) === 0) a.add('happy_villager', x + 0.5 + (a.dice() * 2 - 1) / 3, y + 0.9, z + 0.5 + (a.dice() * 2 - 1) / 3, 0, a.dice(), 0); }
      : (a, x, y, z) => { if (a.pick(6) === 0) a.add('white_smoke', x + 0.5, y + 0.5, z + 0.5, 0, 0.02, 0); };
    // (what glows in it; its smoke comes in every tick)
    case 'campfire': return lit ? (a, x, y, z) => { if (a.pick(5) === 0) a.add('lava', x + 0.5, y + 0.5, z + 0.5); } : null;
    case 'pointed_dripstone': case 'icicle': return p('thickness') === 'tip' && p('vertical_direction') === 'down' && !on('waterlogged') ? (a, x, y, z) => tip(a, name, x, y, z) : null;
    case 'potent_sulfur': return p('potent_sulfur_state') !== 'dry' ? (a, x, y, z) => { if (a.box().shapeAt(x, y + 1, z) === WATER) for (let i = 0; i < 2; i++) a.add('sulfur_bubbles', x + a.dice(), y + 1 + a.dice(), z + a.dice()); } : null;
    default: return null;
  }
}

const SCULK: SprayData = { color: 0x39d6e0, to: 0xff0000, scale: 1 };

/** Air, fire, water: nothing a block of sand would lie on. */
function loose(a: Ambient, x: number, y: number, z: number): boolean { const s = a.box().shapeAt(x, y, z); return s === OPEN || s === WATER || s === LAVA; }

/** A bit that a portal draws in: from both sides of its sheet, which looks to the east and west or (`across`) not. */
function sparkle(a: Ambient, x: number, y: number, z: number, east: boolean): void {
  const side = a.pick(2) * 2 - 1, speed = (): number => (a.dice() - 0.5) * 0.5, fast = a.dice() * 2 * side;
  a.add('portal', east ? x + 0.5 + 0.25 * side : x + a.dice(), y + a.dice(), east ? z + a.dice() : z + 0.5 + 0.25 * side, east ? fast : speed(), speed(), east ? speed() : fast);
}

/** Wet on every side but the top. */
function weep(a: Ambient, name: string, x: number, y: number, z: number, out: number): void {
  const [i, j, k] = STEP[a.pick(6)];
  if (j === 1 || a.full(x + i, y + j, z + k)) return;
  a.add(name, x + (i ? 0.5 + i * out : a.dice()), y + (j ? 0.5 + j * out : a.dice()), z + (k ? 0.5 + k * out : a.dice()));
}

/** The end of a dripstone: a drop of what is above its foot, in the Nether lava. An icicle: a little snow. */
function tip(a: Ambient, name: string, x: number, y: number, z: number): void {
  const often = a.dice();
  if (often > (name === 'icicle' ? 0.02 : 0.12)) return;
  if (name === 'icicle') { const snow = a.facts.state('snow'); if (snow !== undefined) a.add('falling_dust', x + 0.5, y + 0.25, z + 0.5, 0, 0, 0, { block: snow }); return; }
  let up = y + 1;
  while (up < y + 11 && a.name(x, up, z) === name) up++;
  const above = a.box().shapeAt(x, up + 1, z), fluid = above === LAVA || above === WATER;
  if (often < 0.02 || fluid) a.add((fluid ? above === LAVA : a.nether) ? 'dripping_dripstone_lava' : 'dripping_dripstone_water', x + 0.5, y + 0.25, z + 0.5);
}

/** Leaves let water through when it rains, and from 1.21.5 on leaves fall from them. */
function leavesRule(f: BlockFacts, state: number, name: string, era: number): Rule {
  const own = FALLING[name], falls = era >= 26 && name !== 'spruce_leaves', data = { color: 0xffffff };
  return (a, x, y, z) => {
    const covered = a.full(x, y - 1, z);
    if (covered) return;
    if (a.rain > 0.2 && a.pick(15) === 1) { const top = a.rainTop(x, z); if (top !== -1 && top <= y + 1) a.below('dripping_water', x, y, z); }
    if (!falls || a.dice() >= (own?.[1] ?? 0.01)) return;
    if (own) { a.below(own[0], x, y, z); return; }
    data.color = /azalea/.test(name) ? 0x70922d : a.matter.leaf(state, x, z);
    a.below('tinted_leaves', x, y, z, data);
  };
}

/** Sparks over a wire with power, in its colour: along its arms (from 1.16 on), or over its middle. */
function wireRule(f: BlockFacts, state: number, era: number): Rule | null {
  const power = f.legacy ? state & 15 : Number(f.property(state, 'power') ?? 0);
  if (!power) return null;
  const data = { color: f.tint(state, 0), scale: 1 };
  if (era < 16) return (a, x, y, z) => a.add('dust', x + 0.5 + (a.dice() - 0.5) * 0.2, y + 0.0625, z + 0.5 + (a.dice() - 0.5) * 0.2, 0, 0, 0, data);
  const arms = ([['north', 2], ['south', 3], ['west', 4], ['east', 5]] as const).map(([side, n]) => ({ how: f.property(state, side), to: STEP[n] }));
  return (a, x, y, z) => {
    for (const { how, to: [i, , k] } of arms) {
      // up the side of the block beside it, then along the ground
      if (how === 'up' && a.dice() < 0.2) a.add('dust', x + 0.5 + 0.4375 * i, y + a.dice(), z + 0.5 + 0.4375 * k, 0, 0, 0, data);
      const long = how === 'none' ? 0.3 : 0.5;
      if (a.dice() < 0.2 * long) { const d = long * a.dice(); a.add('dust', x + 0.5 + d * i, y + 0.0625, z + 0.5 + d * k, 0, 0, 0, data); }
    }
  };
}
