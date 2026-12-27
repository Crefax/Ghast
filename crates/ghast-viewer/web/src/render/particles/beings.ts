/**
 * Particles of entities: what they give off tick by tick (dust under runners, swirls of potions, the smoke of a blaze),
 * and what the server tells of them (hearts, critical hits, a totem, the puff at their end). It reads the crowd of the
 * entity renderer and changes nothing there.
 */
import { EFLAG, EVENT, KIND } from '../../shared/protocol.js';
import type { Item, SprayData } from '../../shared/protocol2.js';
import { WATER } from '../../world/box.js';
import type { Being } from '../entity/being.js';
import { eyes } from '../entity/crowd.js';
import { useKind } from '../entity/uses.js';
import type { Blocks } from './ambient.js';
import type { Burst, Events } from './events.js';
import type { ParticleSystem } from './system.js';

/** Who is there (entity/crowd.ts `Crowd`). */
export interface People {
  readonly self: Being;
  all(): Iterable<Being>;
  being(id: number): Being | undefined;
}

/** What it did the tick before. */
interface Memory { wet: boolean; ground: boolean; ended: boolean; used: number; shakes: number; fuse: number }

/** Nobody further from the camera than this is looked at, blocks. */
const RANGE = 48;
const { PI, floor, sin, cos } = Math;

/** Colours of the spells of illagers, by their number. */
const SPELLS = [0, 0xb3b3cc, 0x664d59, 0xb38033, 0x4d4dcc, 0x1a1a33];
/** What entity events throw up around an entity: the kind, how many, how high above its middle, how fast. */
const AROUND: Record<number, [name: string, count: number, up: number, fast?: number]> = {
  6: ['smoke', 7, 0.5], 7: ['heart', 7, 0.5], 12: ['heart', 5, 1], 13: ['angry_villager', 5, 1], 14: ['happy_villager', 5, 1], 18: ['heart', 7, 0.5], 38: ['happy_villager', 7, 0.2, 0.01], 40: ['smoke', 7, 0.5], 41: ['heart', 7, 0.5], 42: ['splash', 5, 1],
};
/** Whose things break, by the event. */
const BREAKS: Record<number, keyof Being['gear']> = { 47: 'main', 48: 'off', 49: 'head', 50: 'chest', 51: 'legs', 52: 'feet', 65: 'body', 68: 'saddle' };
const ARROWS = /^(arrow|spectral_arrow|trident)$/;

export class Beings {
  private readonly memories = new WeakMap<Being, Memory>();
  /** Particles all around somebody for some ticks: hits, a totem. */
  private readonly trackers: Array<{ of: Being; name: string; left: number }> = [];
  /** Who was removed just now: what the server said of them in the same tick may come after it. */
  private readonly gone = new Map<number, Being>();

  /** `numbers`: the names of the particles by the numbers of the versions before 1.13. */
  constructor(private readonly s: ParticleSystem, private readonly people: () => People | null, private readonly box: () => Blocks, private readonly events: Events, private readonly numbers: readonly string[] = []) {}

  clear(): void { this.trackers.length = 0; this.gone.clear(); }
  removed(id: number): void { const b = this.people()?.being(id); if (b) this.gone.set(id, b); }

  private memory(b: Being): Memory {
    let m = this.memories.get(b);
    if (!m) this.memories.set(b, m = { wet: this.wet(b), ground: true, ended: false, used: 0, shakes: -1, fuse: 0 });
    return m;
  }
  private wet(b: Being): boolean { return this.box().shapeAt(b.x, b.y + 0.1, b.z) === WATER; }

  // ---- places

  private dice(): number { return this.s.dice(); }
  private rx(b: Being, k = 0.5): number { return b.x + b.width * (2 * this.dice() - 1) * k; }
  private ry(b: Being): number { return b.y + b.height * this.dice(); }
  private rz(b: Being, k = 0.5): number { return b.z + b.width * (2 * this.dice() - 1) * k; }
  /** Somewhere in and close around it, drifting. */
  private around(b: Being, name: string, n: number, up: number, fast = 0.02, data?: SprayData): void {
    const { s } = this;
    for (let i = 0; i < n; i++) s.add(name, this.rx(b, 1), this.ry(b) + up, this.rz(b, 1), s.gauss() * fast, s.gauss() * fast, s.gauss() * fast, data);
  }

  // ---- tick by tick

  tick(): void {
    const people = this.people(), { s, trackers } = this;
    for (let i = trackers.length - 1; i >= 0; i--) { this.surround(trackers[i].of, trackers[i].name); if (--trackers[i].left <= 0) trackers.splice(i, 1); }
    this.gone.clear();
    if (!people) return;
    const { camera: c } = s;
    for (const b of people.all()) if (Math.abs(b.x - c.x) < RANGE && Math.abs(b.z - c.z) < RANGE && Math.abs(b.y - c.y) < RANGE) this.one(b, b === people.self);
  }

  private one(b: Being, self: boolean): void {
    const { s } = this, m = this.memory(b), was = m.wet, landed = b.onGround && !m.ground, fast = b.vx * b.vx + b.vz * b.vz;
    m.wet = this.wet(b);
    m.ground = b.onGround;
    if (m.wet && !was) this.plunge(b);
    if (b.alive) {
      // (from 1.17 on the server says when it is over)
      if (b.death) { if (s.era < 17 && b.death >= b.dying - 1 && !m.ended && b.kin !== 'ender_dragon') { m.ended = true; this.puff(b); } } else {
        if (b.flags & EFLAG.SPRINT && !m.wet && !b.is('sneaking')) this.dust(b, self);
        else if (b.kin === 'iron_golem' && fast > 2.5e-7 && this.dice() < 0.2) this.dust(b, false);
        this.swirls(b);
        this.eats(b, m);
      }
    }
    if (m.fuse > 0) { m.fuse--; s.add('smoke', b.x, b.y + 0.5, b.z); }
    if (m.shakes >= 0) this.shakes(b, m);
    this.own(b, m, landed, fast);
  }

  /** Pieces of the ground under who runs. */
  private dust(b: Being, self: boolean): void {
    const state = this.box().stateAt(b.x, b.y - 0.2, b.z);
    // (only of the bot is it known how fast it is)
    if (state > 0) this.s.add('block', this.rx(b), b.y + 0.1, this.rz(b), self ? b.vx * -4 : 0, 1.5, self ? b.vz * -4 : 0, { block: state });
  }

  /** Into water: bubbles below, drops above. */
  private plunge(b: Being): void {
    const { s } = this, y = floor(b.y + 0.1) + 8 / 9;
    for (let i = 0; i < 1 + b.width * 20; i++) s.add('bubble', this.rx(b, 1), y, this.rz(b, 1), b.vx, b.vy - this.dice() * 0.2, b.vz);
    for (let i = 0; i < 1 + b.width * 20; i++) s.add('splash', this.rx(b, 1), y, this.rz(b, 1), b.vx, b.vy, b.vz);
  }

  /** Potions somebody is under: from 1.20.5 on by effect, before in the mean of their colours. */
  private swirls(b: Being): void {
    const list = b.meta.effect_particles as Array<SprayData & { name?: string }> | undefined, color = Number(b.meta.effect_color ?? 0), some = Array.isArray(list) && list.length > 0;
    if (!some && !(color > 0)) return;
    const often = (b.invisible ? 15 : some ? 4 : 2) * (b.meta.effect_ambience === true ? 5 : 1);
    if (floor(this.dice() * often)) return;
    const e = some ? list[floor(this.dice() * list.length)] : { name: b.meta.effect_ambience === true ? 'ambient_entity_effect' : 'entity_effect', color };
    this.s.add((e.name ?? 'entity_effect').replace(/^minecraft:/, ''), this.rx(b), this.ry(b), this.rz(b), 1, 1, 1, e);
  }

  private eats(b: Being, m: Memory): void {
    const it = b.inUse;
    m.used = it && useKind(it.id) === 'eat' ? m.used + 1 : 0;
    // (32 ticks, with crumbs from the eighth on)
    if (m.used > 7 && m.used % 4 === 0) this.crumbs(b, it!, m.used % 32 === 0 ? 16 : 5);
  }
  private crumbs(b: Being, item: Item, n: number): void {
    const { s } = this, sy = sin(b.headYaw), cy = cos(b.headYaw), sp = sin(b.pitch), cp = cos(b.pitch), y = b.y + eyes(b), data = { item };
    for (let i = 0; i < n; i++) {
      // to its side, up and ahead, as its head is turned
      const side = (this.dice() - 0.5) * 0.3, up = -this.dice() * 0.6 - 0.3, u = (this.dice() - 0.5) * 0.1, v = this.dice() * 0.1 + 0.1;
      s.add('item', b.x + side * cy + up * sy * sp - 0.6 * sy * cp, y + up * cp + 0.6 * sp, b.z - side * sy + up * cy * sp - 0.6 * cy * cp, u * cy + v * sy * sp, v * cp + 0.05, -u * sy + v * cy * sp, data);
    }
  }

  /** A wolf shakes the water off. */
  private shakes(b: Being, m: Memory): void {
    m.shakes += 0.05;
    if (m.shakes >= 2) { m.shakes = -1; return; }
    for (let n = m.shakes > 0.4 ? floor(sin((m.shakes - 0.4) * PI) * 7) : 0; n > 0; n--) this.s.add('splash', this.rx(b), b.y + 0.8, this.rz(b), b.vx, b.vy, b.vz);
  }

  /** What only some kinds do. */
  private own(b: Being, m: Memory, landed: boolean, fast: number): void {
    const { s } = this, d = s.dice, { kin, meta } = b;
    if (b.death && kin !== 'ender_dragon') return;
    switch (kin) {
      case 'enderman': case 'endermite': for (let i = 0; i < 2; i++) s.add('portal', this.rx(b), this.ry(b) - (kin === 'enderman' ? 0.25 : 0), this.rz(b), (d() - 0.5) * 2, -d(), (d() - 0.5) * 2); return;
      case 'blaze': for (let i = 0; i < 2; i++) s.add('large_smoke', this.rx(b), this.ry(b), this.rz(b)); return;
      case 'wither': this.wither(b); return;
      case 'glow_squid': s.add('glow', this.rx(b, 0.6), this.ry(b), this.rz(b, 0.6)); return;
      case 'phantom': {
        const w = b.width * 1.48, x = cos(PI - b.yaw) * w, z = sin(PI - b.yaw) * w, h = (0.3 + cos((b.id * 3 + b.ticks) * 0.13 + PI) * 0.45) * b.height * 2.5;
        for (const side of [1, -1]) s.add('mycelium', b.x + x * side, b.y + h, b.z + z * side);
        return;
      }
      case 'dolphin': case 'guardian': case 'elder_guardian': {
        if (!m.wet || fast + b.vy * b.vy < (kin === 'dolphin' ? 0.03 : 0.001)) return;
        const x = -sin(b.yaw) * cos(b.pitch), y = sin(b.pitch), z = -cos(b.yaw) * cos(b.pitch);
        if (kin !== 'dolphin') { for (let i = 0; i < 2; i++) s.add('bubble', this.rx(b) - x * 1.5, this.ry(b) - y * 1.5, this.rz(b) - z * 1.5); return; }
        const far = 1.2 - d() * 0.7, sx = cos(b.yaw) * 0.3, sz = -sin(b.yaw) * 0.3;
        for (let i = 0; i < 2; i++) for (const side of [1, -1]) s.add('dolphin', b.x - x * far + sx * side, b.y - y, b.z - z * far + sz * side);
        return;
      }
      case 'bee': if ((Number(meta.flags ?? 0) & 8) && d() < 0.05) for (let i = 1 + floor(d() * 2); i > 0; i--) s.add('falling_nectar', b.x + (d() - 0.5) * 0.6, b.y + b.height / 2, b.z + (d() - 0.5) * 0.6); return;
      case 'evoker': case 'illusioner': {
        const spell = Number(meta.spell_casting ?? 0);
        if (!spell) return;
        const a = b.body.now + cos(b.ticks * 0.6662) * 0.25;
        for (const side of [1, -1]) s.add('entity_effect', b.x + cos(a) * 0.6 * side, b.y + 1.8, b.z + sin(a) * 0.6 * side, 0, 0, 0, { color: SPELLS[spell] ?? 0xffffff });
        return;
      }
      case 'slime': case 'magma_cube': if (landed) {
        const size = b.width * 2;
        for (let i = floor(size * (s.era < 26 ? 8 : 16)); i > 0; i--) { const a = d() * 2 * PI, r = size / 2 * (d() * 0.5 + 0.5); s.add(kin === 'slime' ? 'item_slime' : 'flame', b.x + sin(a) * r, b.y, b.z + cos(a) * r); }
      } return;
      case 'ender_dragon':
        if (b.death >= 180) s.add('explosion_emitter', b.x + (d() - 0.5) * 8, b.y + 2 + (d() - 0.5) * 4, b.z + (d() - 0.5) * 8);
        else if (b.death) s.add('explosion', b.x + (d() - 0.5) * 8, b.y + 2 + (d() - 0.5) * 4, b.z + (d() - 0.5) * 8);
        return;
      case 'tnt': s.add('smoke', b.x, b.y + 0.5, b.z); return;
      case 'furnace_minecart': if (meta.fuel === true && d() < 0.25) s.add('large_smoke', b.x, b.y + 0.8, b.z); return;
      case 'shulker_bullet': s.add('end_rod', b.x - b.vx, b.y - b.vy + 0.15, b.z - b.vz); return;
      case 'firework_rocket': s.add('firework', b.x, b.y, b.z, s.gauss() * 0.05, -b.vy * 0.5, s.gauss() * 0.05); return;
      case 'fireball': case 'small_fireball': case 'wither_skull': s.add('smoke', b.x, b.y + 0.5, b.z); return;
      case 'dragon_fireball': s.add('dragon_breath', b.x, b.y + 0.5, b.z, 0, 0, 0, { power: 1 }); return;
      case 'eye_of_ender': if (m.wet) this.trail(b, 'bubble', 4); else s.add('portal', b.x - b.vx / 4 + d() * 0.6 - 0.3, b.y - b.vy / 4 - 0.5, b.z - b.vz / 4 + d() * 0.6 - 0.3, b.vx, b.vy, b.vz); return;
      case 'area_effect_cloud': this.cloud(b); return;
    }
    if (ARROWS.test(kin)) this.arrow(b, m.wet, fast + b.vy * b.vy > 0.01);
    else if (b.kind === KIND.OBJECT && m.wet && fast + b.vy * b.vy > 0.04) this.trail(b, 'bubble', 4);
  }

  /** Behind something that flies. */
  private trail(b: Being, name: string, n: number): void { for (let i = 0; i < n; i++) this.s.add(name, b.x - b.vx / 4, b.y - b.vy / 4, b.z - b.vz / 4, b.vx, b.vy, b.vz); }

  private arrow(b: Being, wet: boolean, flies: boolean): void {
    const { s } = this, color = Number(b.meta.effect_color ?? -1);
    if (flies && wet) this.trail(b, 'bubble', 4);
    if (flies && Number(b.meta.flags ?? 0) & 1) for (let i = 0; i < 4; i++) s.add('crit', b.x + b.vx * i / 4, b.y + b.vy * i / 4, b.z + b.vz * i / 4, -b.vx, -b.vy + 0.2, -b.vz);
    if (flies && b.kin === 'spectral_arrow') s.add('effect', b.x, b.y, b.z, 0, 0, 0, { color: 0xffffff });
    if (b.kin === 'arrow' && color > 0) for (let i = flies ? 2 : b.ticks % 5 ? 0 : 1; i > 0; i--) s.add('entity_effect', this.rx(b), this.ry(b), this.rz(b), 0, 0, 0, { color });
  }

  /** The cloud of a lingering potion or a dragon's breath: over all of its circle, or while it waits a little in its middle. */
  private cloud(b: Being): void {
    const { s } = this, d = s.dice, { meta } = b, waits = meta.waiting === true, radius = Number(meta.radius ?? 3), what = meta.particle as SprayData & { name?: string } | number | undefined, own = meta.effect_color as number | undefined;
    // what it is made of: a number to 1.12.2; where nobody says, swirls if it has a colour (0 may be any other kind's), else nothing
    let data = typeof what === 'object' ? what : undefined;
    const name = (typeof what === 'number' ? this.numbers[what] : what?.name)?.replace(/^minecraft:/, '') ?? (own ? 'entity_effect' : undefined);
    if (!name) return;
    if (name === 'entity_effect' && data?.color === undefined) { if (own === undefined) return; data = { color: own }; }
    if (waits && d() < 0.5) return;
    const r = waits ? 0.2 : radius, plain = name === 'entity_effect' || waits;
    for (let i = waits ? 2 : Math.ceil(PI * r * r); i > 0; i--) {
      const a = d() * 2 * PI, far = Math.sqrt(d()) * r;
      s.add(name, b.x + cos(a) * far, b.y, b.z + sin(a) * far, plain ? 0 : (0.5 - d()) * 0.15, plain ? 0 : 0.01, plain ? 0 : (0.5 - d()) * 0.15, data);
    }
  }

  private wither(b: Being): void {
    const { s } = this, g = (k: number): number => s.gauss() * k, a = b.body.now, weak = typeof b.meta.health === 'number' && b.meta.health <= 150;
    for (let i = 0; i < 3; i++) {
      const side = i ? (i === 1 ? 1.3 : -1.3) : 0, x = b.x + cos(a) * side, y = b.y + (i ? 2.2 : 3), z = b.z + sin(a) * side;
      s.add('smoke', x + g(0.3), y + g(0.3), z + g(0.3));
      if (weak && s.dice() < 0.25) s.add('entity_effect', x + g(0.3), y + g(0.3), z + g(0.3), 0, 0, 0, { color: 0xb3b380 });
    }
    if (Number(b.meta.inv ?? b.meta.invulnerable_ticks ?? 0) > 0) for (let i = 0; i < 3; i++) s.add('entity_effect', b.x + g(1), b.y + s.dice() * 3.3, b.z + g(1), 0, 0, 0, { color: 0xb3b3e6 });
  }

  // ---- what is told of them

  /** `EVENT` of shared/protocol.ts, 4 and 5 critical hits, from 128 on the game's own entity events. */
  event(id: number, code: number): void {
    const b = this.people()?.being(id) ?? this.gone.get(id), { s } = this;
    if (!b) return;
    if (code === EVENT.DEATH) { this.shatters(b); return; }
    if (code === 4 || code === 5) { this.track(b, code === 4 ? 'crit' : 'enchanted_hit', 3); return; }
    if (code < 128) return;
    const what = code - 128, all = AROUND[what], slot = BREAKS[what];
    // (12 to 14 are of villagers, 40 and 41 of ocelots and cats; others mean something else by them)
    if (all && !((what === 12 || what === 13 || what === 14 || what === 42) && !b.kin.endsWith('villager'))) { this.around(b, ...all); return; }
    if (slot) { const it = b.gear[slot]; if (it) this.crumbs(b, it, 5); return; }
    switch (what) {
      case 0: { const color = Number(b.meta.effect_color ?? -1); if (b.kin === 'arrow' && color > 0) for (let i = 0; i < 20; i++) s.add('entity_effect', this.rx(b), this.ry(b), this.rz(b), 0, 0, 0, { color }); break; }
      case 4: if (b.kin === 'evoker_fangs') for (let i = 0; i < 12; i++) s.add('crit', this.rx(b), b.y + 1.05 + this.dice(), this.rz(b), (this.dice() * 2 - 1) * 0.3, 0.3 + this.dice() * 0.3, (this.dice() * 2 - 1) * 0.3); break;
      case 8: if (b.kin === 'wolf') this.memory(b).shakes = 0; break;
      case 56: this.memory(b).shakes = -1; break;
      case 10: if (b.kin === 'tnt_minecart') this.memory(b).fuse = 80; break;
      case 15: if (b.kin === 'witch') for (let i = 10 + floor(this.dice() * 35); i > 0; i--) s.add('witch', b.x + s.gauss() * 0.13, b.y + b.height + 0.5 + s.gauss() * 0.13, b.z + s.gauss() * 0.13); break;
      case 17: if (b.kin === 'firework_rocket') this.events.firework(b.x, b.y, b.z, b.vx, b.vy, b.vz, burstsOf(b)); break;
      case 20: case 60: this.puff(b); break;
      case 35: this.track(b, 'totem_of_undying', 30); break;
      case 45: if (b.gear.main) this.crumbs(b, b.gear.main, 8); break;
      case 46: this.teleports(b); break;
      case 53: case 54: { const state = this.box().stateAt(b.x, b.y - 0.2, b.z); if (state > 0) for (let i = what === 54 ? 10 : 5; i > 0; i--) s.add('block', b.x, b.y, b.z, 0, 0, 0, { block: state }); break; }
      case 67: for (let i = 0; i < 8; i++) { const at = (): number => this.dice() - this.dice(); s.add('bubble', b.x + at(), b.y + eyes(b) + at(), b.z + at(), b.vx, b.vy, b.vz); } break;
      case 69: if (b.kin === 'ravager') for (let i = 0; i < 40; i++) s.add('poof', b.x, b.y + b.height / 2, b.z, s.gauss() * 0.2, s.gauss() * 0.2, s.gauss() * 0.2); break;
    }
  }

  private track(of: Being, name: string, left: number): void { this.surround(of, name); this.trackers.push({ of, name, left: left - 1 }); }
  /** One tick of particles that fly off somebody to all sides. */
  private surround(b: Being, name: string): void {
    for (let i = 0; i < 16; i++) {
      const u = this.dice() * 2 - 1, v = this.dice() * 2 - 1, w = this.dice() * 2 - 1;
      if (u * u + v * v + w * w <= 1) this.s.add(name, b.x + u * b.width / 4, b.y + b.height * (0.5 + v / 4), b.z + w * b.width / 4, u, v + 0.2, w);
    }
  }

  /** The white puff of something that is gone, or has just come. */
  private puff(b: Being): void {
    const { s } = this;
    this.memory(b).ended = true;
    for (let i = 0; i < 20; i++) { const u = s.gauss() * 0.02, v = s.gauss() * 0.02, w = s.gauss() * 0.02; s.add('poof', this.rx(b, 1) - u * 10, this.ry(b) - v * 10, this.rz(b, 1) - w * 10, u, v, w); }
  }

  /** Thrown things that hit something. */
  private shatters(b: Being): void {
    const { s } = this, half = (): number => (this.dice() - 0.5) * 0.08;
    if (b.kin === 'snowball') for (let i = 0; i < 8; i++) s.add(s.era < 26 ? 'item_snowball' : 'item', b.x, b.y, b.z, 0, 0, 0, { item: b.meta.item ?? { id: 'minecraft:snowball' } });
    else if (b.kin === 'egg') { const item = b.meta.item ?? { id: 'minecraft:egg' }; for (let i = 0; i < 8; i++) s.add('item', b.x, b.y, b.z, half(), half(), half(), { item }); }
  }

  private teleports(b: Being): void {
    const { s } = this;
    for (let i = 0; i < 128; i++) { const k = i / 127; s.add('portal', b.x - b.vx * (1 - k) + (this.dice() - 0.5) * b.width * 2, b.y - b.vy * (1 - k) + this.dice() * b.height, b.z - b.vz * (1 - k) + (this.dice() - 0.5) * b.width * 2, (this.dice() - 0.5) * 0.2, (this.dice() - 0.5) * 0.2, (this.dice() - 0.5) * 0.2); }
  }
}

/** The bursts of a rocket, out of its stack. */
function burstsOf(b: Being): Burst[] {
  const item = (b.meta.fireworks_item ?? b.meta.item) as { fireworks?: Burst[] } | undefined;
  return Array.isArray(item?.fireworks) ? item.fireworks : [];
}
