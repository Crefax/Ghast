/**
 * All entities the page knows, the bot among them: fed with the server's messages, stepped by the bot's client ticks. No GL
 * and no DOM; scene.ts draws it. The messages of wire revision 1 say things in 1.8's words; revision1.ts turns them.
 */
import type { Onlooker } from '../../clock.js';
import type { EntitiesFile } from '../../shared/entity-data.js';
import { EFLAG, EVENT, KIND, POSE, S, SELF, SKIN_FLAG, type Reader } from '../../shared/protocol.js';
import { S2, TABLES, mergePatch, readEquip2, readMeta, readSpawn2, type EntityMeta, type Spawn2 } from '../../shared/protocol2.js';
import { Track, type PoseSample } from '../../track.js';
import { defaultSkin } from '../../ui/assets.js';
import { Being, HURT_TICKS } from './being.js';
import type { BlockFacts } from './blockfacts.js';
import { factsOf } from './facts.js';
import { railShape } from './rails.js';
import { readOld } from './revision1.js';
import { sit } from './seats.js';
import { plain } from './uses.js';

/** Entities are drawn this many ms behind the bot: servers move them every 2 or 3 ticks. */
const BEHIND = 100;
/** Ticks an item flies to who picked it up. */
export const PICKUP_TICKS = 3;
/** POSE flag of revision 2: the blow was the off hand's. */
const OFF_HAND = 128;
/** Of the game's own entity events those that end something: a wolf is dry, a goat lifts its head. */
const ENDS: ReadonlySet<number> = new Set([56, 59]);
/** More ticks than this at once (the page was away) are not made up for. */
const MOST_STEPS = 10;

/** The size of what mostly comes out of spawners and is not as large as a man: only the server knows it of others. */
const SIZES: Record<string, { width: number; height: number }> = Object.fromEntries(([
  ['spider', 1.4, 0.9], ['cave_spider', 0.7, 0.5], ['silverfish', 0.4, 0.3], ['magma_cube', 2.04, 2.04], ['slime', 2.04, 2.04], ['pig', 0.9, 0.9], ['cow', 0.9, 1.4], ['sheep', 0.9, 1.3], ['chicken', 0.4, 0.7],
  ['enderman', 0.6, 2.9], ['iron_golem', 1.4, 2.7], ['ghast', 4, 4], ['breeze', 0.6, 1.77], ['Spider', 1.4, 0.9], ['CaveSpider', 0.7, 0.5], ['Silverfish', 0.4, 0.3], ['LavaSlime', 2.04, 2.04], ['Pig', 0.9, 0.9],
] as Array<[string, number, number]>).map(([n, width, height]) => [n, { width, height }]));

/** An entity that comes and goes with the server's word. */
export interface Member { being: Being; track: Track; vehicle: number }
/** An item or orb on its way to its collector; `at` in client ticks. */
export interface Pickup { being: Being; from: [number, number, number]; to: number; at: number }

/** Light (`sky << 4 | block`) and the server's block states at places, x, y, z in turn (world/link.ts `ask`). */
export type Ask = (at: Int32Array) => Promise<{ light: Uint8Array; states: Uint32Array } | null>;

export class Crowd {
  readonly members = new Map<number, Member>();
  readonly pickups: Pickup[] = [];
  /** The bot. */
  self: Being;
  /** What the bot rides, as `Member.vehicle`. */
  private vehicle = 0;
  /** The version: the minor of 1.x, else the major. */
  era = 8;
  /** The world's age in ticks, for angers that end. */
  clock = 0;
  thunder = false;
  private data: EntitiesFile | null = null;
  /** It has the nine default skins of 1.19.3 and later. */
  private modern = false;
  /** The blocks of the version. */
  facts: BlockFacts | null = null;
  /** The bot's client tick. */
  tick = NaN;
  private asked = 0;
  private asking = false;

  constructor(private readonly ask: Ask | null = null, private readonly onlooker: Pick<Onlooker, 'away'> = { away: false }) { this.self = this.make({ id: SELF, kind: KIND.PLAYER, type: 'player', width: 0.6, height: 1.8, data: 0, uuid: '' }); }

  /** The version of the session, and what its entities look like as soon as that is loaded. */
  use(era: number, data: EntitiesFile | null, facts: BlockFacts | null = this.facts): void {
    this.data = data; this.facts = facts;
    this.modern = !!data?.textures.some((t) => t.name === 'entity/player/wide/steve');
    if (era !== this.era) {
      this.era = era;
      // (the first messages are mostly here before the version's files: whoever is there was made for another version)
      this.self = this.again(this.self);
      for (const m of this.members.values()) m.being = this.again(m.being);
      for (const p of this.pickups) p.being = this.again(p.being);
    }
    for (const b of this.all()) this.dress(b);
  }

  /** The same one under the rules of the version that is known now, with all the messages have said of it. */
  private again(old: Being): Being {
    const { meta, gear, flags, skin, cape, slim, x, y, z, yaw, pitch, headYaw, hurt, death, gone } = old;
    return Object.assign(this.make(old), { meta, gear, flags, skin, cape, slim, x, y, z, yaw, pitch, headYaw, hurt, death, gone });
  }

  /** The bot's UUID, which only the player list tells. */
  identify(uuid: string): void { if (uuid !== this.self.uuid) { this.self.uuid = uuid; this.dress(this.self); } }

  /** The bot stands again: no message about entities says so (session.ts knows it by its health). */
  revive(): void { this.self.death = 0; }

  /** The world is gone. The bot is kept, with its clothes and flags: the server says only what changes of them. In another world it stands. */
  clear(): void { this.members.clear(); this.pickups.length = 0; this.vehicle = 0; this.self.mount = null; this.revive(); }

  *all(): Generator<Being> { yield this.self; for (const m of this.members.values()) yield m.being; }
  being(id: number): Being | undefined { return id === SELF ? this.self : this.members.get(id)?.being; }

  // ---- messages

  private make(s: Pick<Spawn2, 'id' | 'kind' | 'type' | 'width' | 'height' | 'data' | 'uuid'>): Being {
    const b = new Being(s.id, s.kind, plain(s.type), this.era, s.width, s.height, s.data, s.uuid);
    this.dress(b);
    return b;
  }

  /** One that is nowhere in the world: it turns in a spawner. */
  actor(type: string): Being { return this.make({ id: 0, kind: KIND.MOB, type, ...SIZES[plain(type)] ?? { width: 0.6, height: 1.8 }, data: 0, uuid: '' }); }

  *players(): Generator<Being> { for (const b of this.all()) if (b.player) yield b; }

  /** Its shape and which of the textures: after everything that can change them. */
  dress(b: Being): void {
    b.facts = factsOf(b, this.clock);
    if (b.kin === 'mannequin') { b.skin = typeof b.meta.skin === 'string' ? b.meta.skin : ''; b.slim = b.meta.slim === true; }
    // (by the UUID, with the arms that go with it)
    const standard = b.player && b.kin !== 'mannequin' && !b.skin && this.data ? defaultSkin(b.uuid, this.modern) : undefined;
    b.standard = standard?.name;
    if (standard) b.slim = standard.slim;
    b.outfit = null; b.changes++;
    b.look = this.data?.entities[b.player ? (b.slim ? 'player_slim' : 'player') : b.type];
  }

  spawn(s: Spawn2, t: number): Being {
    const being = this.make(s), track = new Track(60, 0, BEHIND);
    being.x = s.x; being.y = s.y; being.z = s.z; being.yaw = s.yaw; being.pitch = s.pitch; being.headYaw = s.headYaw;
    track.push({ t, x: s.x, y: s.y, z: s.z, yaw: s.yaw, pitch: s.pitch, headYaw: s.headYaw, flags: 0 });
    this.members.set(s.id, { being, track, vehicle: 0 });
    return being;
  }

  patch(id: number, patch: Partial<EntityMeta>): void {
    const b = this.being(id);
    if (!b) return;
    b.meta = mergePatch(b.meta, patch as Record<string, unknown>, TABLES[S2.META]) ?? {};
    this.dress(b);
  }

  /** One message about entities; `t` is the time of its tick, `still`: no time goes by (a recording that stands). Others are left alone. */
  handle(type: number, r: Reader, t: number, still = false): void {
    switch (type) {
      case S.TIME: { r.f64(); this.clock = r.f64(); break; }
      // (where the bot is comes with `step`: here only that it struck)
      case S.POSE: { r.pos += 8 + 4 + 24 + 8; const f = r.u8(); if (f & POSE.SWING) this.self.strike((f & OFF_HAND) !== 0); break; }
      case S2.SPAWN2: this.spawn(readSpawn2(r), t); break;
      case S2.META: { const { id, patch } = readMeta(r); if (patch) this.patch(id, patch); break; }
      case S2.EQUIP2: { const { id, equipment } = readEquip2(r), b = this.being(id); if (b) { b.gear = equipment; this.dress(b); } break; }
      case S.MOVES:
        for (let n = r.u16(); n > 0; n--) {
          const id = r.u32(), x = r.f64(), y = r.f64(), z = r.f64(), yaw = r.f32(), pitch = r.f32(), headYaw = r.f32(), track = this.members.get(id)?.track;
          if (still) track?.clear();
          track?.push({ t, x, y, z, yaw, pitch, headYaw, flags: 0 });
        }
        break;
      case S.REMOVE:
        for (let n = r.u16(); n > 0; n--) {
          const id = r.u32(), b = this.members.get(id)?.being;
          // a dying one finishes its fall first, if anybody sees it
          if (b && b.death > 0 && b.death < b.dying && !this.onlooker.away) b.gone = true; else this.members.delete(id);
        }
        break;
      case S.EVENTS:
        for (let n = r.u16(); n > 0; n--) this.event(r.u32(), r.u8());
        break;
      case S.ESTATE:
        for (let n = r.u16(); n > 0; n--) {
          const id = r.u32(), flags = r.u8(), vehicle = r.u32(), m = this.members.get(id);
          if (m) { m.being.flags = flags; m.vehicle = vehicle; }
          else if (id === SELF) { this.self.flags = flags; this.vehicle = vehicle; }
        }
        break;
      case S.SKIN: {
        const b = this.being(r.u32()), flags = r.u8(), skin = r.str(), cape = r.str();
        if (b) { b.skin = skin; b.cape = cape; b.slim = (flags & SKIN_FLAG.SLIM) !== 0; this.dress(b); }
        break;
      }
      case S.COLLECT: {
        const id = r.u32(), to = r.u32(), m = this.members.get(id);
        if (!m) break;
        // one flies, the entity itself is out of the picture until it is removed
        this.members.delete(id);
        if (!this.onlooker.away) this.pickups.push({ being: m.being, from: [m.being.x, m.being.y, m.being.z], to, at: this.tick });
        break;
      }
      default: readOld(this, type, r, t);
    }
  }

  /** `EVENT` of protocol.ts; 3: a blow with the off hand; from 128 on the game's own entity events, less 128. */
  private event(id: number, ev: number): void {
    const b = this.being(id);
    if (!b) return;
    if (ev === EVENT.DEATH) { if (!b.death) b.death = 1; return; }
    if (this.onlooker.away && !ENDS.has(ev - 128)) return;
    if (ev === EVENT.SWING) b.strike(); else if (ev === 3) b.strike(true);
    else if (ev === EVENT.HURT) b.hurt = HURT_TICKS;
    else if (ev >= 128) b.event(ev - 128);
  }

  // ---- time

  /**
   * To a moment: `at` on the server's clock, `now` in page ms, the bot's client tick, and where the bot is. Every one is put
   * where it is then, and has done all ticks up to it.
   */
  step(at: number, now: number, tick: number, bot: PoseSample): void {
    const { self } = this;
    self.x = bot.x; self.y = bot.y; self.z = bot.z; self.yaw = bot.yaw; self.pitch = bot.pitch; self.headYaw = bot.yaw;
    const has = (bit: number, flag: number): number => (bot.flags & bit ? flag : 0);
    self.flags = self.flags & ~(EFLAG.SNEAK | EFLAG.SPRINT | EFLAG.USE) | has(POSE.SNEAK, EFLAG.SNEAK) | has(POSE.SPRINT, EFLAG.SPRINT) | has(POSE.USE, EFLAG.USE);
    self.seated = (bot.flags & POSE.RIDE) !== 0;
    for (const { being: b, track } of this.members.values()) {
      const p = track.at(at - BEHIND, now);
      if (!p) continue;
      b.x = p.x; b.y = p.y; b.z = p.z; b.yaw = p.yaw; b.pitch = p.pitch; b.headYaw = p.headYaw;
      b.ridden = false;
    }
    this.mount();
    const steps = this.tick === this.tick ? tick - this.tick : 1;
    this.tick = tick;
    for (let i = Math.min(steps, MOST_STEPS); i > 0; i--) this.ticks();
    if (steps > 0) void this.lights();
  }

  /** Riders onto their mounts, a rider's rider after its own. */
  private mount(): void {
    const riders = new Map<Being, Being[]>(), { self } = this;
    const ride = (b: Being, vehicle: number): void => {
      const on = vehicle ? this.being(vehicle - 1 >>> 0) ?? null : null;
      b.mount = on === b ? null : on;
      if (b.mount) riders.set(b.mount, [...(riders.get(b.mount) ?? []), b]);
    };
    self.ridden = false;
    ride(self, this.vehicle);
    for (const m of this.members.values()) ride(m.being, m.vehicle);
    if (!riders.size) return;
    const seat = (b: Being): number => Number(b.meta.seat ?? 0), seated = new Set<Being>();
    const put = (mount: Being, depth: number): void => {
      if (seated.has(mount) || depth > 8) return;
      seated.add(mount);
      mount.ridden = true;
      const list = riders.get(mount)!.sort((a, b) => seat(a) - seat(b)), own = list.indexOf(self);
      if (own >= 0) {
        // where the bot is, is known best: its mount goes below it
        const { x, y, z } = self;
        sit(self, mount, own, list.length);
        mount.x += x - self.x; mount.y += y - self.y; mount.z += z - self.z;
        self.x = x; self.y = y; self.z = z;
      }
      list.forEach((b, i) => { if (b !== self) sit(b, mount, i, list.length); if (riders.has(b)) put(b, depth + 1); });
    };
    for (const mount of riders.keys()) if (!mount.mount) put(mount, 0);
  }

  private ticks(): void {
    this.clock++;
    this.self.casts = false;
    for (const { being: b } of this.members.values()) b.casts = false;
    // a float's owner; one the page does not know is the bot, whose number nobody told it
    for (const { being: b } of this.members.values()) {
      if (b.kin === 'fishing_bobber') { b.owner = this.being(b.data) ?? this.self; b.owner.casts = true; }
      else if (b.kin.endsWith('guardian')) { b.near = this.self; b.aims = (typeof b.meta.attack_target === 'number' && b.meta.attack_target > 0 && this.being(b.meta.attack_target)) || null; }
    }
    for (const [id, { being: b }] of this.members) {
      b.storm = this.thunder;
      b.tick();
      // an anger that is over
      if (b.facts.angry !== undefined && typeof b.meta.anger_end_time === 'number' && b.meta.anger_end_time > this.clock !== b.facts.angry) this.dress(b);
      if (b.gone && b.death >= b.dying) this.members.delete(id);
    }
    this.self.tick();
  }

  /**
   * Asks for the light where they stand, once a tick at most: for all that came into another block, and in turn for a
   * tenth of the others, whose light may have changed around them.
   */
  private async lights(): Promise<void> {
    if (!this.ask || this.asking) return;
    const { facts } = this, who: Being[] = [], at: number[] = [], then: Array<(light: Uint8Array, states: Uint32Array) => void> = [], turn = this.asked++ % 10;
    /** Asks for more places; `then` gets the answer with the number of the first of them. */
    const look = (places: readonly number[], what: (first: number, light: Uint8Array, states: Uint32Array) => void): void => { const first = at.length / 3; at.push(...places); then.push((l, s) => what(first, l, s)); };
    let i = 0;
    for (const b of this.all()) {
      const x = Math.floor(b.x), y = Math.floor(b.y + eyes(b)), z = Math.floor(b.z), bed = b.meta.sleeping_pos;
      if (b.litX === x && b.litY === y && b.litZ === z && i++ % 10 !== turn) continue;
      b.litX = x; b.litY = y; b.litZ = z;
      who.push(b);
      look([x, y, z], (k, light, states) => { b.block = light[k] & 15; b.sky = light[k] >> 4; b.inWater = facts?.water(states[k]) ?? false; });
      if (!facts) continue;
      if (b.kin.endsWith('minecart')) {
        const low = Math.floor(b.y);
        look([x, low - 1, z, x, low, z], (k, _, s) => { const below = railShape(facts, s[k]), here = railShape(facts, s[k + 1]); b.track = below ? { shape: below, x, y: low - 1, z } : here ? { shape: here, x, y: low, z } : null; });
      }
      if (bed && b.is('sleeping')) look(bed, (k, _, s) => { b.bed = bedAngle(facts, s[k]); }); else b.bed = undefined;
    }
    if (!who.length) return;
    this.asking = true;
    const answer = await this.ask(Int32Array.from(at)).catch(() => null);
    this.asking = false;
    if (!answer) { for (const b of who) b.litX = NaN; return; }
    for (const t of then) t(answer.light, answer.states);
  }
}

/** The angle a sleeper's head end lies at in a bed (`Being.bed`); undefined: that is none. */
function bedAngle(facts: BlockFacts, state: number): number | undefined {
  if (!/(^|_)bed$/.test(facts.name(state))) return undefined;
  const side = facts.legacy ? [3, 4, 2, 5][state & 3] : facts.facing(state);
  return [NaN, NaN, 1.5, 0.5, 0, 1][side] * Math.PI;
}

/** Eye height: where the game takes an entity's light. */
export function eyes(b: Being): number {
  if (b.player) return b.is('swimming') || b.is('fall_flying') || b.is('spin_attack') ? 0.4 : b.is('sleeping') ? 0.2 : b.is('sneaking') ? 1.27 : 1.62;
  return b.kind === KIND.MOB || b.kin === 'armor_stand' ? b.height * 0.85 : b.kind === KIND.ITEM ? 0.2 : b.height / 2;
}
