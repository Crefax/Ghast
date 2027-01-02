/**
 * Blocks that are models: chests and shulker boxes with their lids, beds, banners, heads, bells, books, pots, what lies on
 * campfires and shelves, what turns in a spawner, the texts of signs, beacon beams, blocks a piston moves.
 *
 * What stands still is kept as a print (print.ts) and only moved with the camera; the rest is drawn anew.
 */
import { boxVisible } from '../../math.js';
import type { EntityDrawn } from '../../shared/data.js';
import type { SignSide, TileData, WorldInfo } from '../../shared/protocol2.js';
import type { Answer, PlacedTile } from '../../world/link.js';
import { rgba, type Batch } from './batch.js';
import { Being } from './being.js';
import type { Bodies } from './bodies.js';
import { YAW_OF, type BlockFacts } from './blockfacts.js';
import { DYES, dyeRgb } from './facts.js';
import type { Handmade } from './handmade.js';
import { Lag, wrap } from './lag.js';
import type { Labels } from './labels.js';
import { ruleFor } from './library.js';
import { copy, identity, mat34, rotateQ, rotateX, rotateY, rotateZ, scale, translate } from './m34.js';
import { Print, type Canvas } from './print.js';
import type { Mat34 } from './rig.js';
import { christmas, type Specials } from './specials.js';
import type { Stacks } from './stacks.js';
import type { Eye } from './things.js';

const { PI, sin, cos, min, max, floor } = Math, DEG = PI / 180;
/** As far as the game draws them, blocks; beams are seen from everywhere. */
const FAR = 64;
/** Ticks after which the light of a section's blocks is asked for again. */
const RELIGHT = 30;
/** What stands in every block of the kinds that have to be drawn anew in each picture. */
const LIVE = new Set<EntityDrawn>(['banner', 'enchanting_table', 'spawner', 'trial_spawner', 'vault', 'beacon', 'end_portal', 'end_gateway', 'moving_piston']);

/** Kinds that look the same without a world. */
const ALONE = new Set<EntityDrawn>(['chest', 'shulker_box', 'bed', 'head', 'conduit', 'decorated_pot', 'copper_golem_statue', 'banner', 'sign', 'hanging_sign']);

/** The world as far as they need it (world/link.ts). */
export interface Site {
  readonly info: WorldInfo | null;
  readonly entityBlocks: ReadonlyMap<string, Uint32Array>;
  readonly tiles: ReadonlyMap<string, readonly PlacedTile[]>;
  readonly tilesVersion: number;
  ask(at: Int32Array): Promise<Answer | null>;
}
/** The chests and boxes somebody has open. */
export type Lids = ReadonlyMap<string, { x: number; y: number; z: number; viewers: number }>;

interface Block { x: number; y: number; z: number; state: number; kind: EntityDrawn; tile: TileData | undefined; print: Print | null; block: number; sky: number; /** What it does over time, by kind. */ life: Life | null; /** Of a chest up to 1.12.2: its other half, as it was at this number of `changes`. */ pair?: string | null; seen?: number }
interface Section { source: Uint32Array; version: number; blocks: Block[]; litAt: number; x: number; y: number; z: number }
interface Life { tick(b: Block): void }

/** An enchanting table's book. */
class Book implements Life {
  readonly open = new Lag(); readonly turn = new Lag(); readonly flip = new Lag();
  private way = Math.random() * 6; private to = 0; private speed = 0;
  time = floor(Math.random() * 1000);
  constructor(private readonly nearest: (b: Block) => { x: number; z: number } | null) {}
  tick(b: Block): void {
    const p = this.nearest(b);
    if (p) {
      this.way = Math.atan2(p.z - b.z - 0.5, p.x - b.x - 0.5);
      if (this.open.now < 0.5 || Math.random() < 1 / 40) { const was = this.to; while (this.to === was) this.to += floor(Math.random() * 4) - floor(Math.random() * 4); }
    } else this.way += 0.02;
    this.open.to(max(0, min(1, this.open.now + (p ? 0.1 : -0.1))));
    this.turn.to(this.turn.now + wrap(this.way - this.turn.now) * 0.4);
    this.speed += (max(-0.2, min(0.2, (this.to - this.flip.now) * 0.4)) - this.speed) * 0.9;
    this.flip.to(this.flip.now + this.speed);
    this.time++;
  }
}
/** What turns in a cage. */
class Cage implements Life {
  readonly spin = new Lag();
  constructor(readonly being: Being | null) {}
  // (faster the sooner something comes out, which nobody told the page: as in the middle of the wait)
  tick(): void { this.spin.to(this.spin.now + 5 / 3); this.being?.tick(); }
}
/** A bell that was struck, a pot that was touched: ticks since, or -1. */
class Stroke implements Life { at = -1; side = -1; tick(): void { if (this.at >= 0 && ++this.at > 50) this.at = -1; } }
/** A block on its way: 0..1, half a way in a tick. */
class Push implements Life {
  readonly way: Lag;
  constructor(from: number) { this.way = new Lag(from); }
  tick(): void { this.way.to(min(1, this.way.now + 0.5)); }
}
/** A beacon's beam: colours from the bottom up. */
class Beam implements Life {
  parts: Array<{ rgb: number; height: number }> = [];
  asked = -1000;
  tick(): void { /* it only turns with the time */ }
}
/** A conduit: whether its frame is complete. */
class Conduit implements Life { active = false; hunts = false; asked = -1000; turn = 0; tick(): void { if (this.active) this.turn++; } }

const key = (x: number, y: number, z: number): string => `${x},${y},${z}`;
/** Bright colours of sign text by dye; what does not glow has two fifths of them. */
const TEXT = [0xffffff, 0xff681f, 0xff00ff, 0x9ac0cd, 0xffff00, 0xbfff00, 0xff69b4, 0x808080, 0xd3d3d3, 0x00ffff, 0xa020f0, 0x0000ff, 0x8b4513, 0x00ff00, 0xff0000, 0x000000];
const dim = (rgb: number): number => floor((rgb >> 16) * 0.4) << 16 | floor((rgb >> 8 & 255) * 0.4) << 8 | floor((rgb & 255) * 0.4);

export class Fixtures {
  private readonly sections = new Map<string, Section>();
  /** Goes up when blocks in them came or went. */
  private changes = 0;
  private readonly lids = new Map<string, Lag>();
  private tilesSeen = -1;
  private tiles = new Map<string, TileData>();
  private ticks = 0;
  private asking = 0;
  private readonly m = mat34();
  /** Blocks drawn in the last picture. */
  drawn = 0;
  /** For the end's portals, which have a way of their own. */
  readonly portals: Array<{ x: number; y: number; z: number; gateway: boolean }> = [];

  constructor(
    private readonly batch: Batch, private readonly facts: BlockFacts, private readonly specials: Specials, private readonly stacks: () => Stacks | null, private readonly labels: Labels,
    private readonly hand: Handmade, private readonly bodies: Bodies, private readonly site: Site, private readonly era: number, private readonly spawn: (type: string) => Being, private readonly players: () => Iterable<Being>,
  ) {}

  /** A world is gone. */
  clear(): void { this.sections.clear(); this.lids.clear(); this.tilesSeen = -1; }

  /** The game's block event (`BLOCKEVENT`): a bell is struck. */
  event(x: number, y: number, z: number, a: number, b: number): void {
    const l = this.at(x, y, z)?.life;
    if (l instanceof Stroke && a === 1) { l.at = 0; l.side = b; }
  }

  // ---- what there is

  /** One client tick. */
  tick(open: Lids): void {
    this.ticks++;
    for (const [k, l] of open) if (l.viewers > 0 && !this.lids.has(k)) this.lids.set(k, new Lag());
    for (const [k, lag] of this.lids) { lag.step((open.get(k)?.viewers ?? 0) > 0, 0.1, 0.1); if (!lag.now && !lag.prev) this.lids.delete(k); }
    for (const s of this.sections.values()) for (const b of s.blocks) b.life?.tick(b);
  }

  /** The sections' lists as the world has them now. */
  private refresh(): void {
    const { site, sections, facts } = this;
    if (site.tilesVersion !== this.tilesSeen) {
      this.tilesSeen = site.tilesVersion;
      this.tiles = new Map();
      for (const list of site.tiles.values()) for (const t of list) this.tiles.set(key(t.x, t.y, t.z), t.data);
    }
    const minY = site.info?.minY ?? 0;
    for (const k of sections.keys()) if (!site.entityBlocks.has(k)) { sections.delete(k); this.changes++; }
    for (const [k, source] of site.entityBlocks) {
      let s = sections.get(k);
      if (s && s.source === source && s.version === this.tilesSeen) continue;
      if (s?.source !== source) this.changes++;
      const [cx, sy, cz] = k.split(',').map(Number), old = new Map(s?.blocks.map((b) => [key(b.x, b.y, b.z), b]));
      s = { source, version: this.tilesSeen, blocks: [], litAt: s?.source === source ? s.litAt : -1000, x: cx * 16, y: minY + sy * 16, z: cz * 16 };
      for (let i = 0; i < source.length; i += 2) {
        const cell = source[i], state = source[i + 1], kind = facts.info(state)?.entity;
        if (!kind) continue;
        const x = s.x + (cell & 15), y = s.y + (cell >> 8), z = s.z + (cell >> 4 & 15), at = key(x, y, z), tile = this.tiles.get(at), was = old.get(at), same = was?.state === state && was.tile === tile;
        const b: Block = same ? was! : { x, y, z, state, kind, tile, print: null, block: was?.block ?? 0, sky: was?.sky ?? 15, life: null };
        if (!same) b.life = this.alive(b, was);
        s.blocks.push(b);
      }
      sections.set(k, s);
    }
  }

  private alive(b: Block, was: Block | undefined): Life | null {
    const keep = was?.kind === b.kind ? was.life : null;
    switch (b.kind) {
      case 'enchanting_table': return keep ?? new Book((at) => this.nearest(at));
      case 'bell': return keep ?? new Stroke();
      case 'conduit': return keep ?? new Conduit();
      case 'beacon': return keep ?? new Beam();
      case 'spawner': case 'trial_spawner': {
        const type = b.tile?.kind === 'spawner' ? b.tile.entity : '';
        if (keep instanceof Cage && keep.being?.type === type.replace(/^minecraft:/, '')) return keep;
        return new Cage(type ? this.spawn(type) : null);
      }
      case 'vault': return keep ?? new Cage(null);
      case 'moving_piston': return b.tile?.kind === 'moving' ? new Push(b.tile.progress) : null;
      default: return null;
    }
  }

  private nearest(b: Block): { x: number; z: number } | null {
    let best: Being | null = null, near = 9;
    for (const p of this.players()) { const d = (p.x - b.x - 0.5) ** 2 + (p.y - b.y - 0.5) ** 2 + (p.z - b.z - 0.5) ** 2; if (d < near) { near = d; best = p; } }
    return best;
  }

  /** Asks for the light of a section's blocks. */
  private relight(s: Section): void {
    if (this.ticks - s.litAt < RELIGHT || this.asking > 8) return;
    s.litAt = this.ticks;
    const { blocks } = s;
    this.asking++;
    void this.site.ask(Int32Array.from(blocks.flatMap((b) => [b.x, b.y, b.z]))).catch(() => null).then((a) => {
      this.asking--;
      if (a) blocks.forEach((b, i) => { b.block = a.light[i] & 15; b.sky = a.light[i] >> 4; });
    });
  }

  // ---- drawing

  draw(eye: Eye, pt: number, planes: Float32Array, sees: (x: number, y: number, z: number) => boolean): void {
    this.refresh();
    this.drawn = 0; this.portals.length = 0;
    for (const s of this.sections.values()) {
      const x = s.x - eye.x, y = s.y - eye.y, z = s.z - eye.z, away = Math.hypot(max(x, 0, -x - 16), max(y, 0, -y - 16), max(z, 0, -z - 16)), beams = s.blocks.some((b) => b.kind === 'beacon' || b.kind === 'end_gateway');
      if (!s.blocks.length || (away > FAR && !beams)) continue;
      if (!beams && (!boxVisible(planes, x - 1, y - 1, z - 1, x + 17, y + 17, z + 17) || !sees(s.x + 8, s.y + 8, s.z + 8))) continue;
      this.relight(s);
      for (const b of s.blocks) this.one(b, eye, pt);
    }
  }

  private one(b: Block, eye: Eye, pt: number): void {
    const { batch } = this, x = b.x - eye.x, y = b.y - eye.y, z = b.z - eye.z, far = x * x + y * y + z * z;
    if (b.kind === 'beacon') { this.beacon(b, eye, pt); return; }
    if (b.kind === 'end_portal' || b.kind === 'end_gateway') { if (far < 256 * 256) this.portals.push({ x: b.x, y: b.y, z: b.z, gateway: b.kind === 'end_gateway' }); return; }
    if (far > FAR * FAR) return;
    this.drawn++;
    batch.block = b.block; batch.sky = b.sky; batch.far = far;
    if (LIVE.has(b.kind) || this.moves(b)) { this.live(b, batch, translate(identity(this.m), x, y, z), pt, eye); batch.plain(); } else {
      if (b.kind === 'chest' && this.facts.legacy && b.seen !== this.changes) {
        b.seen = this.changes;
        const pair = this.other(b);
        if (pair !== b.pair) { b.pair = pair; b.print = null; }
      }
      if (!b.print?.good) { b.print = new Print(); this.still(b, b.print, identity(this.m)); }
      b.print.replay(batch, x, y, z, b.block, b.sky);
    }
    if (b.tile?.kind === 'sign') this.sign(b, b.tile.front, b.tile.back, translate(identity(this.m), x, y, z));
  }

  /** Something on it is in motion now. */
  private moves(b: Block): boolean {
    switch (b.kind) {
      case 'chest': case 'shulker_box': return this.lids.size > 0 && (this.lids.has(key(b.x, b.y, b.z)) || this.other(b) !== null && this.lids.has(this.other(b)!));
      case 'bell': return b.life instanceof Stroke && b.life.at >= 0;
      case 'head': return this.facts.property(b.state, 'powered') === 'true' && /^(dragon|piglin)/.test(this.facts.name(b.state));
      case 'conduit': this.frame(b); return (b.life as Conduit).active;
      default: return false;
    }
  }

  private openness(b: Block, pt: number): number {
    const own = this.lids.get(key(b.x, b.y, b.z)), at = this.other(b), other = at === null ? undefined : this.lids.get(at);
    return max(own?.at(pt) ?? 0, other?.at(pt) ?? 0);
  }

  /** The other half of a double chest. */
  private other(b: Block): string | null {
    const { facts } = this;
    if (b.kind !== 'chest') return null;
    if (facts.legacy) { const n = this.beside(b); return n && key(b.x + n[0], b.y, b.z + n[1]); }
    const type = facts.property(b.state, 'type'), side = facts.facing(b.state);
    if (type !== 'left' && type !== 'right') return null;
    // seen from behind: the left half has the other one to the right of where it looks
    const [dx, dz] = type === 'left' ? [[1, 0], [-1, 0], [0, -1], [0, 1]][side - 2] : [[-1, 0], [1, 0], [0, 1], [0, -1]][side - 2];
    return key(b.x + dx, b.y, b.z + dz);
  }

  /** Before 1.13 chests that stand beside each other are one. */
  private beside(b: Block): [x: number, z: number] | null {
    const id = b.state >> 4;
    if (id === 130) return null;
    for (const [dx, dz] of [[-1, 0], [1, 0], [0, -1], [0, 1]] as Array<[number, number]>) if (this.stateAt(b.x + dx, b.y, b.z + dz) >> 4 === id) return [dx, dz];
    return null;
  }
  private at(x: number, y: number, z: number): Block | undefined {
    const minY = this.site.info?.minY ?? 0, s = this.sections.get(`${floor(x / 16)},${floor((y - minY) / 16)},${floor(z / 16)}`);
    return s?.blocks.find((b) => b.x === x && b.y === y && b.z === z);
  }
  private stateAt(x: number, y: number, z: number): number { return this.at(x, y, z)?.state ?? 0; }

  /** Degrees a thing on the ground is turned by, or that hangs on a wall. */
  private yaw(state: number, tile?: TileData): number {
    const { facts } = this;
    if (facts.legacy) return tile?.kind === 'head' ? (tile.rot ?? 0) * 22.5 : (state & 15) * 22.5;
    return Number(facts.property(state, 'rotation') ?? 0) * 22.5;
  }
  private onWall(state: number): boolean {
    const { facts } = this, name = facts.name(state);
    return facts.legacy ? /^wall_/.test(name) || (name === 'skull' && (state & 7) !== 1) : name.includes('_wall_') || name.startsWith('wall_');
  }

  /** One of these blocks without a world: on a minecart, in a display. */
  alone(c: Canvas, state: number, m: Mat34): boolean {
    const kind = this.facts.info(state)?.entity;
    if (!kind || !ALONE.has(kind)) return false;
    const b: Block = { x: 1e7, y: 0, z: 0, state, kind, tile: undefined, print: null, block: 0, sky: 0, life: null };
    if (kind === 'banner') this.banner(b, c, copy(mat34(), m), 0); else this.still(b, c, copy(mat34(), m));
    return true;
  }

  // ---- things that stand still

  private still(b: Block, c: Canvas, m: Mat34): void {
    const { facts, specials } = this, { state } = b, name = facts.name(state);
    switch (b.kind) {
      case 'chest': this.chest(b, c, m, 0); break;
      case 'shulker_box': this.shulker(b, c, m, 0); break;
      case 'bed': {
        const [part, side] = facts.legacy ? [state & 8 ? 'head' : 'foot', [3, 4, 2, 5][state & 3]] : [facts.property(state, 'part') ?? 'foot', facts.facing(state)];
        translate(m, 0, 0.5625, 0); rotateX(m, PI / 2); translate(m, 0.5, 0.5, 0.5); rotateZ(m, (180 + YAW_OF[side]) * DEG); translate(m, -0.5, -0.5, -0.5);
        specials.bed(c, m, part, b.tile?.kind === 'bed' ? b.tile.color : name.replace(/_bed$/, ''));
        break;
      }
      case 'head': this.head(b, c, m, 0); break;
      case 'conduit': specials.conduit(c, translate(m, 0.5, 0.5, 0.5)); break;
      case 'decorated_pot': turnedAbout(m, 180 - YAW_OF[facts.facing(state)]); specials.pot(c, m, b.tile?.kind === 'sherds' ? b.tile.sherds : []); break;
      case 'copper_golem_statue': {
        const pose = facts.property(state, 'copper_golem_pose') ?? 'standing';
        translate(m, 0.5, 0, 0.5); rotateY(m, -(YAW_OF[facts.facing(state)] + 180) * DEG);
        specials.statue(c, m, pose, /(exposed|weathered|oxidized)/.exec(name)?.[1], (r) => { r.root.y = 0; r.root.rz = PI; });
        break;
      }
      case 'bell': this.bell(c, m, -1, -1); break;
      case 'lectern':
        if (facts.property(state, 'has_book') !== 'true') break;
        translate(m, 0.5, 1.0625, 0.5); rotateY(m, -(YAW_OF[facts.facing(state)] + 90) * DEG); rotateZ(m, 67.5 * DEG); translate(m, 0, -0.125, 0);
        this.book(c, m, 'lectern', 0, 0.1, 0.9, 1.2);
        break;
      case 'campfire': case 'shelf': case 'brushable': this.items(b, c, m); break;
      case 'sign': case 'hanging_sign': this.board(b, c, m); break;
      default: break;
    }
  }

  private chest(b: Block, c: Canvas, m: Mat34, open: number): void {
    const { facts, specials } = this, { state } = b, name = facts.name(state), k = 1 - (1 - open) ** 3;
    let material = name === 'ender_chest' ? 'ender' : name === 'trapped_chest' ? 'trapped' : 'normal';
    if (name.endsWith('copper_chest')) material = ['copper', /(exposed|weathered|oxidized)/.exec(name)?.[1]].filter(Boolean).join('_');
    else if (material !== 'ender' && christmas()) material = 'christmas';
    if (!facts.legacy) {
      translate(m, 0.5, 0, 0.5); rotateY(m, -YAW_OF[facts.facing(state)] * DEG); translate(m, -0.5, 0, -0.5);
      specials.chest(c, m, material, facts.property(state, 'type') ?? 'single', k);
      return;
    }
    const side = facts.facing(state), pair = this.beside(b);
    // one half draws both
    if (pair && (pair[0] < 0 || pair[1] < 0)) return;
    translate(m, 0, 1, 1); scale(m, 1, -1, -1); translate(m, 0.5, 0.5, 0.5);
    if (pair && side === 2) translate(m, 1, 0, 0);
    if (pair && side === 5) translate(m, 0, 0, -1);
    rotateY(m, [180, 0, 90, -90][side - 2] * DEG); translate(m, -0.5, -0.5, -0.5);
    specials.chest(c, m, material, pair ? 'double' : 'single', k);
  }

  private shulker(b: Block, c: Canvas, m: Mat34, open: number): void {
    const { facts } = this, name = facts.name(b.state), side = facts.legacy ? b.state & 7 : facts.facing(b.state, 1), color = name.replace(/_?shulker_box$/, '');
    translate(m, 0.5, 0.5, 0.5); scale(m, 0.9995);
    if (side === 0) rotateX(m, PI);
    else if (side > 1) { rotateX(m, PI / 2); rotateZ(m, [PI, 0, PI / 2, -PI / 2][side - 2]); }
    scale(m, 1, -1, -1); translate(m, 0, -1, 0);
    this.specials.shulker(c, m, color === 'silver' ? 'light_gray' : color || undefined, open);
  }

  private head(b: Block, c: Canvas, m: Mat34, time: number): void {
    const { facts } = this, { state, tile } = b, known = tile?.kind === 'head' ? tile : undefined, type = known?.type ?? facts.name(state).replace(/_(wall_)?(head|skull)$/, '');
    let yaw = this.yaw(state, tile);
    if (this.onWall(state)) {
      const side = facts.facing(state), dx = side === 4 ? -1 : side === 5 ? 1 : 0, dz = side === 2 ? -1 : side === 3 ? 1 : 0;
      yaw = YAW_OF[side] + 180;
      translate(m, 0.5 - dx * 0.25, 0.25, 0.5 - dz * 0.25);
    } else translate(m, 0.5, 0, 0.5);
    rotateY(m, -yaw * DEG); scale(m, -1, -1, 1);
    this.specials.head(c, m, type, known?.skin, time);
    // (a skin on its way is drawn when it is there: until then the print is not the last word)
    if (known?.skin && c instanceof Print && this.specials.skins.waits(known.skin)) c.unfinished = true;
  }

  private bell(c: Canvas, m: Mat34, ring: number, side: number): void {
    const look = this.specials.lib.data.blocks.bell, v = this.specials.view, tex = ruleFor(look?.rules, {})?.tex;
    v.ring = ring; v.ringSide = side;
    if (tex !== undefined) this.specials.model(c, look?.models.main, m, this.specials.lib.texture(tex));
  }

  private book(c: Canvas, m: Mat34, kind: 'lectern' | 'enchanting_table', time: number, flip1: number, flip2: number, open: number): void {
    const look = this.specials.lib.data.blocks[kind] ?? this.specials.lib.data.blocks.enchanting_table, v = this.specials.view, tex = ruleFor(look?.rules, {})?.tex;
    v.age = time; v.flip1 = flip1; v.flip2 = flip2; v.open = open;
    if (tex !== undefined) this.specials.model(c, look?.models.main, m, this.specials.lib.texture(tex));
  }

  /** What lies on a campfire, stands on a shelf, looks out of sand. */
  private items({ tile, state, kind }: Block, c: Canvas, m: Mat34): void {
    const stacks = this.stacks(), { facts } = this, n = mat34(), side = facts.facing(state);
    if (!stacks) { if (c instanceof Print) c.unfinished = true; return; }
    if (tile?.kind === 'items') tile.items.forEach((it, i) => {
      if (!it) return;
      copy(n, m);
      if (kind === 'campfire') {
        translate(n, 0.5, 0.44921875, 0.5); rotateY(n, -((i + YAW_OF[side] / 90) % 4) * PI / 2); rotateX(n, PI / 2); translate(n, -0.3125, -0.3125, 0);
        stacks.draw(c, it, { context: 'fixed' }, scale(n, 0.375));
        return;
      }
      const set = stacks.arrange(it, { context: 'on_shelf' });
      translate(n, 0.5, 0.5, 0.5); rotateY(n, -YAW_OF[side] * DEG); translate(n, (i - 1) * 0.3125, tile.bottom ? -0.25 : 0, -0.25); scale(n, 0.25);
      stacks.show(c, it, set, translate(n, 0, -set.low[1] - (tile.bottom ? 0 : (set.high[1] - set.low[1]) / 2), 0));
    });
    if (tile?.kind === 'brushed') {
      const dust = Number(facts.property(state, 'dusted') ?? 0), out = dust / 10 * 0.75, at = [0.5, 0, 0.5];
      if (!dust) return;
      at[[1, 1, 2, 2, 0, 0][tile.side]] = [-0.23 - out, 0.25 + out, 0.25 - out, 0.73 + out, 0.25 - out, 0.73 + out][tile.side];
      translate(m, at[0], 0.5 + at[1], at[2]); rotateY(m, (75 + 11 + (tile.side > 3 ? 90 : 0)) * DEG);
      stacks.draw(c, tile.item, { context: 'fixed' }, scale(m, 0.5));
    }
  }

  // ---- signs

  /** The boards, in the versions that have none in the block's model. */
  private board({ state, kind }: Block, c: Canvas, m: Mat34): void {
    const { facts, specials } = this, look = specials.lib.data.blocks[kind as 'sign' | 'hanging_sign'], name = facts.name(state), wall = this.onWall(state);
    if (!look) return;
    const tex = specials.texture(look, { material: name.replace(/(_wall)?(_hanging)?_sign$/, '') }), yaw = wall ? YAW_OF[facts.facing(state)] : this.yaw(state);
    if (kind === 'hanging_sign') {
      translate(m, 0.5, 0.9375, 0.5); rotateY(m, -yaw * DEG); translate(m, 0, -0.3125, 0); scale(m, 1, -1, -1);
      specials.model(c, look.models[wall ? 'wall' : facts.property(state, 'attached') === 'true' ? 'ceiling_middle' : 'ceiling'], m, tex);
      return;
    }
    translate(m, 0.5, 0.5, 0.5); rotateY(m, -yaw * DEG);
    if (wall) translate(m, 0, -0.3125, -0.4375);
    scale(m, 2 / 3, -2 / 3, -2 / 3);
    specials.model(c, look.models[wall ? 'wall' : 'standing'], m, tex);
  }

  private sign(b: Block, front: SignSide, back: SignSide | undefined, m: Mat34): void {
    const { facts } = this, hangs = b.kind === 'hanging_sign', wall = this.onWall(b.state), yaw = wall ? YAW_OF[facts.facing(b.state)] : this.yaw(b.state);
    if (hangs) { translate(m, 0.5, 0.9375, 0.5); rotateY(m, -yaw * DEG); translate(m, 0, -0.3125, 0); } else {
      translate(m, 0.5, 0.5, 0.5); rotateY(m, -yaw * DEG);
      if (wall) translate(m, 0, -0.3125, -0.4375);
    }
    this.side(b, front, hangs, copy(mat34(), m));
    if (back) this.side(b, back, hangs, rotateY(m, PI));
  }

  private side(b: Block, s: SignSide, hangs: boolean, m: Mat34): void {
    const { batch, labels } = this, step = hangs ? 9 : 10, color = TEXT[max(0, (DYES as readonly string[]).indexOf(s.color ?? 'black'))], glow = s.glow === true, black = (s.color ?? 'black') === 'black';
    const l = labels.get(`sign ${step} ${s.color} ${glow} ${JSON.stringify(s.lines)}`, (f) => {
      const lines = s.lines.map((t) => f.layout(t, { maxWidth: hangs ? 60 : 90, maxLines: 1 })[0] ?? { runs: [], width: 0, fine: false, animated: false, wrapped: false });
      return lines.some((x) => x.width) ? lines : [];
    }, { lineHeight: step, color: glow ? color : dim(color), align: 'center', pad: 2, ...(glow ? { outline: black ? 0xf0ebcc : dim(color) } : {}) });
    if (!l) return;
    const size = hangs ? 0.0140625 : 0.010416667;
    if (hangs) translate(m, 0, -0.32, 0.073); else translate(m, 0, 0.33333334, 0.046666667);
    scale(m, size, -size, size);
    batch.sky = b.sky; batch.block = b.block;
    const w = l.w - 2 * l.pad;
    labels.text(batch, l, m, -floor(w / 2), -2 * step, glow ? 'glow' : 'text');
  }

  // ---- things in motion

  private live(b: Block, c: Batch, m: Mat34, pt: number, eye: Eye): void {
    const { tile, life } = b;
    switch (b.kind) {
      case 'chest': this.chest(b, c, m, this.openness(b, pt)); break;
      case 'shulker_box': this.shulker(b, c, m, this.openness(b, pt)); break;
      case 'head': this.head(b, c, m, this.ticks + pt); break;
      case 'banner': this.banner(b, c, m, pt); break;
      case 'bell': if (life instanceof Stroke) this.bell(c, m, life.at + pt, life.side); break;
      case 'enchanting_table': if (life instanceof Book) {
        const t = life.time + pt, flip = life.flip.at(pt), page = (k: number): number => max(0, min(1, ((flip + k) % 1 + 1) % 1 * 1.6 - 0.3));
        translate(m, 0.5, 0.85 + sin(t * 0.1) * 0.01, 0.5); rotateY(m, -life.turn.turn(pt)); rotateZ(m, 80 * DEG);
        this.book(c, m, 'enchanting_table', t, page(0.25), page(0.75), life.open.at(pt));
      } break;
      case 'spawner': case 'trial_spawner': if (life instanceof Cage && life.being) {
        const { being } = life, k = 0.53125 / max(1, being.width, being.height);
        being.block = b.block; being.sky = b.sky;
        translate(m, 0.5, 0.4, 0.5); rotateY(m, life.spin.at(pt) * 10 * DEG); translate(m, 0, -0.2, 0); rotateX(m, -30 * DEG);
        this.bodies.draw(being, pt, 0, 0, 0, copy(mat34(), scale(m, k)));
      } break;
      case 'vault': if (tile?.kind === 'vault' && life instanceof Cage) { translate(m, 0.5, 0.4, 0.5); rotateY(m, (this.ticks + pt) * 10 * DEG); this.stacks()?.draw(c, tile.item, { context: 'ground' }, m); } break;
      case 'moving_piston': if (tile?.kind === 'moving' && life instanceof Push) this.pushed(tile, life.way.at(pt), c, m); break;
      case 'conduit': this.conduit(b, c, m, pt, eye); break;
    }
  }

  private banner(b: Block, c: Canvas, m: Mat34, pt: number): void {
    const { facts, era } = this, { state, tile } = b, wall = this.onWall(state), yaw = wall ? YAW_OF[facts.facing(state)] : this.yaw(state), t = tile?.kind === 'banner' ? tile : undefined;
    if (era >= 20) { translate(m, 0.5, 0, 0.5); rotateY(m, -yaw * DEG); } else {
      translate(m, 0.5, wall ? -1 / 6 : 0.5, 0.5); rotateY(m, -yaw * DEG);
      if (wall) translate(m, 0, -0.3125, -0.4375);
    }
    scale(m, 2 / 3, -2 / 3, -2 / 3);
    const phase = (((b.x * 7 + b.y * 9 + b.z * 13 + this.ticks) % 100 + 100) % 100 + pt) / 100;
    this.specials.banner(c, m, t?.base ?? facts.name(state).replace(/_(wall_)?banner$/, ''), t?.patterns, !wall, phase);
  }

  /** A block a piston moves, or the piston's own head. */
  private pushed(t: Extract<TileData, { kind: 'moving' }>, way: number, c: Canvas, m: Mat34): void {
    const { facts } = this, stacks = this.stacks(), k = t.extending ? way - 1 : 1 - way, d = [[0, -1, 0], [0, 1, 0], [0, 0, -1], [0, 0, 1], [-1, 0, 0], [1, 0, 0]][t.dir];
    if (!stacks || !d) return;
    const at = translate(copy(mat34(), m), d[0] * k, d[1] * k, d[2] * k);
    if (!t.source || t.extending) { stacks.block(c, t.state, at, true); return; }
    // the piston pulls its head back in
    const sticky = facts.name(t.state) === 'sticky_piston', facing = ['down', 'up', 'north', 'south', 'west', 'east'][facts.legacy ? t.state & 7 : facts.facing(t.state)];
    const head = facts.legacy ? 34 << 4 | t.state & 7 | (sticky ? 8 : 0) : facts.state('piston_head', { type: sticky ? 'sticky' : 'normal', facing, short: String(way >= 0.5) });
    if (head !== undefined) stacks.block(c, head, at, true);
    const base = facts.legacy ? t.state | 8 : facts.state(facts.name(t.state), { extended: 'true', facing });
    if (base !== undefined) stacks.block(c, base, m, true);
  }

  // ---- conduits and beacons, which look at the blocks around them

  /** Whether water and enough of the ocean's blocks are around a conduit. */
  private frame(b: Block): void {
    const l = b.life as Conduit;
    if (this.ticks - l.asked < 40) return;
    l.asked = this.ticks;
    const at: number[] = [];
    for (let y = -2; y <= 2; y++) for (let z = -2; z <= 2; z++) for (let x = -2; x <= 2; x++) at.push(b.x + x, b.y + y, b.z + z);
    void this.site.ask(Int32Array.from(at)).catch(() => null).then((a) => {
      if (!a) return;
      let wet = true, ring = 0;
      a.states.forEach((s, i) => {
        const x = Math.abs(i % 5 - 2), z = Math.abs(floor(i / 5) % 5 - 2), y = Math.abs(floor(i / 25) - 2);
        if (x < 2 && y < 2 && z < 2) { if (x + y + z && !this.facts.water(s)) wet = false; } else if ((x === 0 && (y === 2 || z === 2)) || (y === 0 && (x === 2 || z === 2)) || (z === 0 && (x === 2 || y === 2))) {
          if (/^((dark_)?prismarine(_bricks)?|sea_lantern)$/.test(this.facts.name(s))) ring++;
        }
      });
      l.active = wet && ring >= 16; l.hunts = l.active && ring >= 42;
    });
  }

  private conduit(b: Block, c: Canvas, m: Mat34, pt: number, eye: Eye): void {
    const l = b.life as Conduit, { specials } = this, look = specials.lib.data.blocks.conduit, t = this.ticks + pt, h = sin(t * 0.1) / 2 + 0.5, up = 0.3 + (h * h + h) * 0.2, n = mat34(), phase = floor(this.ticks / 66) % 3;
    if (!look) return;
    const named = (name: string) => { const i = specials.lib.indexOf(`entity/conduit/${name}`); return i === undefined ? undefined : specials.lib.moving(i, this.ticks); }, turn = (l.turn + pt) * -0.0375;
    translate(copy(n, m), 0.5, up, 0.5); rotateQ(n, 0.40824829 * sin(turn / 2), 0.81649658 * sin(turn / 2), 0.40824829 * sin(turn / 2), cos(turn / 2));
    specials.model(c, look.models.cage, n, named('cage'));
    const wind = named(phase === 1 ? 'wind_vertical' : 'wind');
    translate(copy(n, m), 0.5, 0.5, 0.5);
    if (phase === 1) rotateX(n, PI / 2); else if (phase === 2) rotateZ(n, PI / 2);
    specials.model(c, look.models.wind, n, wind);
    translate(copy(n, m), 0.5, 0.5, 0.5); scale(n, 0.875); rotateX(n, PI); rotateZ(n, PI);
    specials.model(c, look.models.wind, n, wind);
    translate(copy(n, m), 0.5, up, 0.5); scale(n, 0.5); rotateY(n, eye.yaw); rotateX(n, eye.pitch); rotateZ(n, PI); rotateY(n, PI); scale(n, 4 / 3);
    specials.model(c, look.models.eye, n, named(l.hunts ? 'open_eye' : 'closed_eye'));
  }

  private beacon(b: Block, eye: Eye, pt: number): void {
    const l = b.life as Beam;
    if (b.tile?.kind !== 'beacon' || b.tile.levels <= 0) return;
    if (this.ticks - l.asked > 80) { l.asked = this.ticks; this.climb(b, l); }
    const { specials } = this, tex = specials.lib.named('entity/beacon/beacon_beam') ?? specials.lib.named('entity/beacon_beam');
    if (!tex) return;
    const wide = this.era >= 20 ? max(1, Math.hypot(b.x + 0.5 - eye.x, b.z + 0.5 - eye.z) / 96) : 1, t = this.ticks % 40 + pt;
    let y = b.y;
    l.parts.forEach((p, i) => { const h = i === l.parts.length - 1 ? 1024 : p.height; this.beam(b.x + 0.5 - eye.x, y - eye.y, b.z + 0.5 - eye.z, h, p.rgb, t, 0.2 * wide, 0.25 * wide, tex); y += p.height; });
  }

  /** The beam's bright core and the light around it. */
  private beam(x: number, y: number, z: number, height: number, rgb: number, t: number, core: number, glow: number, tex: NonNullable<ReturnType<Specials['lib']['named']>>): void {
    const { batch, hand } = this, m = mat34(), off = -t * 0.2 - floor(-t * 0.1), v = off - floor(off) - 1;
    batch.far = x * x + z * z; batch.tint = rgba(rgb); batch.shiftV = v; batch.stretch = height * 0.5 / core;
    rotateY(translate(m, x, y, z), (t * 2.25 - 45) * DEG);
    batch.put(hand.shaft(false), batch.at(scale(m, core, height, core)), tex, 'beam');
    batch.tint = rgba(rgb, 32 / 255); batch.stretch = height;
    batch.put(hand.shaft(true), batch.at(scale(translate(identity(m), x, y, z), glow, height, glow)), tex, 'glow');
    batch.plain();
  }

  /** What stands above a beacon: glass colours the beam, anything solid ends it. */
  private climb(b: Block, l: Beam): void {
    const top = (this.site.info?.minY ?? 0) + (this.site.info?.height ?? 256), at: number[] = [];
    for (let y = b.y + 1; y < top; y++) at.push(b.x, y, b.z);
    void this.site.ask(Int32Array.from(at)).catch(() => null).then((a) => {
      if (!a) return;
      const parts: Beam['parts'] = [{ rgb: 0xffffff, height: 1 }], { facts } = this;
      for (const s of a.states) {
        const name = facts.name(s), last = parts[parts.length - 1], dye = facts.legacy ? (/^stained_glass/.test(name) ? DYES[s & 15] : undefined) : /^(\w+)_stained_glass(_pane)?$/.exec(name)?.[1];
        if (dye) {
          const rgb = dyeRgb(dye, this.era);
          if (parts.length === 1) parts.push({ rgb, height: 1 });
          else if (last.rgb === rgb) last.height++;
          else parts.push({ rgb: mean(last.rgb, rgb), height: 1 });
        } else if ((facts.table.light[s] & 15) >= 15 && name !== 'bedrock') { l.parts = []; return; } else last.height++;
      }
      l.parts = parts;
    });
  }
}

const mean = (a: number, b: number): number => ((a >> 16) + (b >> 16) >> 1) << 16 | ((a >> 8 & 255) + (b >> 8 & 255) >> 1) << 8 | (a & 255) + (b & 255) >> 1;
/** Turns about the block's middle. */
function turnedAbout(m: Mat34, deg: number): void { translate(m, 0.5, 0.5, 0.5); rotateY(m, deg * DEG); translate(m, -0.5, -0.5, -0.5); }
