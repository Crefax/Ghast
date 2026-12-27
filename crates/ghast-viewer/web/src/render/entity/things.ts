/**
 * Everything that is there and does not live: dropped items, orbs, arrows and what is thrown, TNT and falling blocks,
 * boats and minecarts, frames, paintings, displays, crystals. And what any entity can have about it: a shadow, flames, a
 * leash, a beam.
 */
import { SELF } from '../../shared/protocol.js';
import type { Item } from '../../shared/protocol2.js';
import { JavaRandom } from '../../world/rng.js';
import type { WorldBox } from '../../world/box.js';
import { BLOCK_SHEET, GLINT, WHITE, rgba, type Batch, type Look } from './batch.js';
import type { Being } from './being.js';
import { Displays } from './displays.js';
import { RAY, type Handmade } from './handmade.js';
import type { Labels } from './labels.js';
import { bodyFor, ruleFor, type Library, type Model } from './library.js';
import { apply, copy, identity, mat34, rotateQ, rotateX, rotateY, rotateZ, scale, translate } from './m34.js';
import { place } from './place.js';
import { crystalHeight } from './poses/objects.js';
import { lie } from './rails.js';
import { rotateAbout } from './lag.js';
import type { Mat34 } from './rig.js';
import type { Tex } from './sheets.js';
import type { Stacks } from './stacks.js';
import { plain } from './uses.js';
import type { View } from './view.js';

const { PI, sin, cos, min, max, floor } = Math, DEG = PI / 180;

/** Where the camera is and looks: angles as on the wire (yaw 0 to -z, to the left; pitch up). */
export interface Eye { x: number; y: number; z: number; yaw: number; pitch: number; /** It is the bot's own. */ first?: boolean }

/** What is thrown and not told more exactly, as items. */
const THROWN: Record<string, string> = {
  snowball: 'snowball', ender_pearl: 'ender_pearl', eye_of_ender: 'ender_eye', egg: 'egg', experience_bottle: 'experience_bottle', splash_potion: 'splash_potion', lingering_potion: 'lingering_potion',
  fireball: 'fire_charge', small_fireball: 'fire_charge', firework_rocket: 'firework_rocket',
};
/** The blocks minecarts carry, and how high (sixteenths). */
const CARGO: Record<string, readonly [block: string, legacy: number, up: number]> = {
  chest_minecart: ['chest', 54 << 4 | 2, 8], furnace_minecart: ['furnace', 61 << 4 | 2, 6], tnt_minecart: ['tnt', 46 << 4, 6], hopper_minecart: ['hopper', 154 << 4, 1], spawner_minecart: ['spawner', 52 << 4, 6],
  command_block_minecart: ['command_block', 137 << 4, 6],
};
/** How many of a stack one sees. */
export const heap = (count: number): number => (count <= 1 ? 1 : count <= 16 ? 2 : count <= 32 ? 3 : count <= 48 ? 4 : 5);
/** Which of the eleven pictures an orb has. */
const ORBS = [3, 7, 17, 37, 73, 149, 307, 617, 1237, 2477];
export const orbPicture = (value: number): number => { const i = ORBS.findIndex((v) => value < v); return i < 0 ? 10 : i; };

/** Some number that is always the same for a name. */
function hash(s: string): number { let h = 0; for (let i = 0; i < s.length; i++) h = (h * 31 + s.charCodeAt(i)) | 0; return h; }

type Way = (b: Being, v: View, m: Mat34, eye: Eye, pt: number, find: (id: number) => Being | undefined) => void;

export class Things {
  private readonly m = mat34();
  private readonly n = mat34();
  private readonly random = new JavaRandom();
  private readonly displays = new Displays();
  /** Draws a map's picture into the square of 128 × 128 pixels before the matrix; false: it is not known. */
  map: ((number: number, m: Mat34) => boolean) | null = null;

  constructor(private readonly batch: Batch, private readonly lib: Library, private readonly items: () => Stacks | null, private readonly hand: Handmade, private readonly labels: Labels) {}

  private get stacks(): Stacks | null { return this.items(); }

  /** Draws it when it is one of these; `x, y, z`: against the camera. */
  draw(b: Being, pt: number, x: number, y: number, z: number, eye: Eye, find: (id: number) => Being | undefined): boolean {
    let how = this.ways.get(b.type);
    if (how === undefined) this.ways.set(b.type, how = this.way(b) ?? null);
    if (!how) return false;
    const { batch } = this, v = b.at(pt);
    batch.block = b.burning ? 15 : max(b.block, b.look?.glow ?? 0); batch.sky = b.sky; batch.far = x * x + y * y + z * z;
    how.call(this, b, v, translate(identity(this.m), x, y, z), eye, pt, find);
    batch.plain();
    return true;
  }

  private readonly ways = new Map<string, Way | null>();
  private way(b: Being): Way | undefined {
    const { kin } = b;
    switch (kin) {
      case 'item': return this.item;
      case 'experience_orb': return this.orb;
      case 'arrow': case 'spectral_arrow': return this.arrow;
      case 'trident': return this.trident;
      case 'tnt': return this.tnt;
      case 'falling_block': return this.falling;
      case 'item_frame': case 'glow_item_frame': return this.frame;
      case 'painting': return this.painting;
      case 'end_crystal': return this.crystal;
      case 'leash_knot': return this.knot;
      case 'llama_spit': return this.spit;
      case 'evoker_fangs': return this.fangs;
      case 'shulker_bullet': return this.bullet;
      case 'wither_skull': return this.skull;
      case 'dragon_fireball': return this.dragonFireball;
      case 'wind_charge': case 'breeze_wind_charge': return this.wind;
      case 'fishing_bobber': return this.float;
      case 'cushion': return this.cushion;
      case 'ominous_item_spawner': return this.ominous;
      case 'block_display': case 'item_display': case 'text_display': return this.display;
      case 'firework_rocket': return this.rocket;
      case 'marker': case 'interaction': case 'area_effect_cloud': case 'lightning_bolt': return () => { /* nothing to see */ };
    }
    if (THROWN[kin] || b.look?.sprite) return this.thrown;
    if (/(^|_)(boat|raft)$/.test(kin)) return this.boat;
    if (kin.endsWith('minecart')) return this.cart;
    return undefined;
  }

  // ---- what they are made of

  private body(b: Being): { model: Model; tex: Tex } | null {
    const { look, facts } = b, rule = ruleFor(look?.rules, facts), use = look && bodyFor(look.models, rule, false);
    return use && rule?.tex !== undefined ? { model: this.lib.model(use), tex: this.lib.moving(rule.tex, b.ticks) } : null;
  }

  /** Its own model, posed; `m` in blocks. */
  private model(b: Being, v: View, m: Mat34, draw?: Look): void {
    const body = this.body(b);
    if (!body) return;
    const { model, tex } = body;
    model.rig.reset(); model.pose(v);
    this.batch.put(model.mesh, this.batch.pose(model.rig, scale(copy(this.n, m), 1 / 16)), tex, draw ?? model.draw);
  }

  private texture(b: Being): Tex | undefined { const tex = ruleFor(b.look?.rules, b.facts)?.tex; return tex === undefined ? undefined : this.lib.texture(tex); }
  private named(...names: string[]): Tex | undefined { for (const n of names) { const t = this.lib.named(n); if (t) return t; } return undefined; }

  /** The game's angle of a thing that lies as it flies: 0 to the south, clockwise. */
  private static facing(b: Being): number { return PI - b.yaw; }
  private static turnTo(m: Mat34, eye: Eye): Mat34 { return rotateX(rotateY(m, eye.yaw), eye.pitch); }

  private stack(b: Being): Item { return b.meta.item_stack as Item | undefined ?? b.meta.item ?? b.meta.fireworks_item as Item | undefined ?? { id: `minecraft:${THROWN[b.kin] ?? 'stone'}`, ...(b.data > 0 ? { damage: b.data } : {}) }; }
  private state(name: string, legacy: number, props?: Record<string, string>): number { const f = this.stacks?.facts; return !f || f.legacy ? legacy : f.state(name, props) ?? 0; }

  // ---- items

  private item(b: Being, v: View, m: Mat34): void {
    const it = b.meta.item, { stacks } = this;
    if (!it || !stacks) return;
    const set = stacks.arrange(it, { context: 'ground' }), offset = Math.abs(hash(b.uuid || String(b.id))) % 1000 / 1000 * 2 * PI;
    // (it floats a sixteenth above the ground; before 1.21.4 by its size)
    translate(m, 0, sin(v.age / 10 + offset) * 0.1 + 0.1 + (b.era >= 21 ? 1 / 16 - set.low[1] : 0.25 * set.lift), 0);
    this.pile(it, rotateY(m, v.age / 20 + offset));
  }

  /** A stack as a small heap. */
  private pile(it: Item, m: Mat34): void {
    const { stacks, batch, random: r, n } = this;
    if (!stacks) return;
    const set = stacks.arrange(it, { context: 'ground' }), amount = heap(it.count ?? 1), deep = set.high[2] - set.low[2], flat = deep <= 1 / 16 + 1e-4, some = (): number => ((r.next32() >>> 8) / 0x1000000 * 2 - 1) * 0.15;
    r.setSeed(0, hash(it.id) + (it.damage ?? 0) | 0);
    copy(n, m);
    if (flat) translate(n, 0, 0, -deep * 1.5 * (amount - 1) / 2);
    const own = mat34();
    for (let i = 0; i < amount; i++) {
      copy(own, n);
      if (i) { const x = some(), y = some(); if (flat) translate(own, x / 2, y / 2, 0); else translate(own, x, y, some()); }
      stacks.show(batch, it, set, own);
      if (flat) translate(n, 0, 0, deep * 1.5);
    }
  }

  private thrown(b: Being, _: View, m: Mat34, eye: Eye): void {
    const sprite = b.look?.sprite, it = this.stack(b);
    if (sprite?.bright) this.batch.block = 15;
    // (before 1.14 fireballs are the bare picture, that many blocks wide; an item on the ground has half its size)
    scale(m, (sprite?.scale ?? 1) * (b.look?.renderer === 'fireball' ? 2 : 1));
    this.stacks?.draw(this.batch, it, { context: 'ground' }, Things.turnTo(m, eye));
  }

  private rocket(b: Being, _: View, m: Mat34, eye: Eye): void {
    if (b.meta.attached_to_target !== undefined && b.meta.attached_to_target !== null) return; // it pulls somebody along
    Things.turnTo(m, eye);
    if (b.meta.shot_at_angle === true) { rotateZ(m, PI); rotateY(m, PI); rotateX(m, PI / 2); }
    const own = this.stack(b);
    this.stacks?.draw(this.batch, own.id === 'minecraft:firework_rocket' && this.stacks.facts.legacy ? { ...own, id: 'minecraft:fireworks' } : own, { context: 'ground' }, m);
  }

  private ominous(b: Being, v: View, m: Mat34): void {
    const it = b.meta.item;
    if (!it) return;
    this.batch.block = this.batch.sky = 15;
    if (v.age <= 50) scale(m, max(0.01, v.age / 50));
    this.pile(it, rotateY(m, v.age * 40 * DEG));
  }

  private orb(b: Being, v: View, m: Mat34, eye: Eye): void {
    const tex = this.texture(b) ?? this.named('entity/experience_orb'), { batch } = this;
    if (!tex) return;
    const i = orbPicture(Number(b.meta.value ?? b.data)), u = i % 4 / 4, w = floor(i / 4) / 4, t = v.age / 2;
    batch.block = min(15, batch.block + 7);
    batch.tint = rgba(floor((sin(t) + 1) * 0.5 * 255) << 16 | 0xff00 | floor((sin(t + 4.1887903) + 1) * 0.1 * 255), 128 / 255);
    Things.turnTo(translate(m, 0, 0.1, 0), eye);
    batch.put(this.hand.sprite([u, w, u + 0.25, w + 0.25], [-0.5, -0.25, 0.5, 0.75]), batch.at(scale(m, 0.3)), tex, 'translucent');
  }

  // ---- what flies

  private along(b: Being, m: Mat34): Mat34 { return rotateZ(rotateY(m, Things.facing(b) - PI / 2), -b.pitch); }

  private arrow(b: Being, v: View, m: Mat34): void {
    this.along(b, m);
    if (b.look && Object.keys(b.look.models).length) { this.model(b, v, m); return; }
    const tex = this.texture(b);
    if (v.tremble > 0) rotateZ(m, -sin(v.tremble * 3) * v.tremble * DEG);
    if (tex) this.batch.put(this.hand.arrow(), this.batch.at(m), tex, 'cutout_cull');
  }

  private trident(b: Being, v: View, m: Mat34): void {
    rotateZ(rotateY(m, Things.facing(b) - PI / 2), -b.pitch + PI / 2);
    this.batch.glint = b.meta.foil === true ? GLINT.MODEL : GLINT.NONE;
    this.model(b, v, m, 'solid');
  }

  private spit(b: Being, v: View, m: Mat34): void { this.model(b, v, this.along(b, translate(m, 0, 0.15, 0))); }

  private bullet(b: Being, v: View, m: Mat34): void {
    const { batch } = this, body = this.body(b);
    if (!body) return;
    translate(m, 0, 0.15, 0); rotateY(m, sin(v.age * 0.1) * PI); rotateX(m, cos(v.age * 0.1) * PI); rotateZ(m, sin(v.age * 0.15) * 2 * PI); scale(m, -0.5, -0.5, 0.5);
    v.headY = Things.facing(b); v.headX = -b.pitch;
    this.model(b, v, m);
    batch.tint = rgba(0xffffff, 0.15);
    this.model(b, v, scale(m, 1.5), 'translucent');
  }

  private skull(b: Being, v: View, m: Mat34): void {
    v.headY = Things.facing(b); v.headX = -b.pitch;
    this.model(b, v, scale(m, -1, -1, 1));
  }

  private dragonFireball(b: Being, _: View, m: Mat34, eye: Eye): void {
    const tex = this.texture(b);
    if (tex) this.batch.put(this.hand.sprite([0, 0, 1, 1], [-0.5, -0.25, 0.5, 0.75]), this.batch.at(Things.turnTo(scale(m, 2), eye)), tex, 'cutout');
  }

  private wind(b: Being, v: View, m: Mat34): void { this.batch.shiftU = v.age * 0.03 % 1; this.model(b, v, m, 'translucent'); }

  private float(b: Being, _: View, m: Mat34, eye: Eye, pt: number): void {
    const { batch, hand } = this, tex = this.texture(b) ?? this.named('entity/fishing_hook'), from = b.owner;
    const x = m[3], y = m[7], z = m[11];
    const at = batch.at(Things.turnTo(scale(copy(this.n, m), 0.5), eye));
    if (tex) batch.put(hand.sprite(), at, tex, 'cutout');
    // (before 1.14 it is one of the particles, which the entity files do not have: red over white)
    else for (const [rgb, low] of [[0xd02020, 0.02], [0xf0f0f0, -0.14]] as const) { batch.tint = rgba(rgb); batch.put(hand.sprite([0, 0, 1, 1], [-0.12, low, 0.12, low + 0.16]), at, batch.sheets.white, 'cutout'); batch.tint = WHITE; }
    if (!from) return;
    // from the tip of the rod, which the game knows roughly
    const rod = (it?: Item): boolean => plain(it?.id) === 'fishing_rod', side = rod(from.gear.main) !== from.leftHanded ? 1 : -1, ends = (to: V3): void => this.thread([x, y + 0.25, z], to, 16, (t) => (t * t + t) * 0.5, 0x000000, WIRE);
    if (eye.first && from.view.id === SELF) { const t = apply(Things.turnTo(identity(this.n), eye), side * 0.448, -0.048, -0.685); ends(t); return; }
    const body = from.body.turn(pt), s = sin(body), c = cos(body), up = from.is('sneaking') ? -0.1875 : 0, eyes = from.is('sneaking') ? 1.27 : 1.62;
    const fx = from.x - eye.x - c * side * 0.35 - s * 0.8, fy = from.y - eye.y + eyes + up - 0.45, fz = from.z - eye.z - s * side * 0.35 + c * 0.8;
    ends([fx, fy, fz]);
  }

  /** A line through the air: from `a`, `rise` says how much of the height it has at a part of the way. */
  private thread(a: V3, b: V3, steps: number, rise: (t: number) => number, rgb: number, width: number): void {
    const { batch } = this, mesh = this.hand.page(), at = (t: number): V3 => [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * rise(t), a[2] + (b[2] - a[2]) * t];
    batch.tint = rgba(rgb);
    for (let i = 0, p = at(0); i < steps; i++) {
      const q = at((i + 1) / steps), d: V3 = [q[0] - p[0], q[1] - p[1], q[2] - p[2]], w = cross(d, p), l = Math.hypot(...w) || 1, k = width * Math.hypot(...p) / l;
      batch.put(mesh, batch.at(patch(this.n, [p[0] - w[0] * k / 2, p[1] - w[1] * k / 2, p[2] - w[2] * k / 2], [w[0] * k, w[1] * k, w[2] * k], d)), batch.sheets.white, 'text');
      p = q;
    }
    batch.tint = WHITE;
  }

  // ---- blocks

  /** TNT at the end of its fuse grows a little. */
  private static swelling(fuse: number): number { return 1 + max(0, min(1, 1 - fuse / 10)) ** 4 * 0.3; }
  /** It flashes white, five ticks on and five off. */
  private static flash(batch: Batch, fuse: number): void { if (floor(fuse / 5) % 2 === 0) batch.overlay = rgba(0xffffff, 0.75); }

  private tnt(b: Being, v: View, m: Mat34): void {
    const state = Number(b.meta.block_state ?? this.state('tnt', 46 << 4)), fuse = v.fuse, { batch, stacks } = this;
    translate(m, 0, 0.5, 0);
    if (fuse < 10) scale(m, Things.swelling(fuse));
    rotateY(m, -PI / 2); translate(m, -0.5, -0.5, 0.5); rotateY(m, PI / 2);
    Things.flash(batch, fuse);
    stacks?.block(batch, state, m);
  }

  private falling(b: Being, _: View, m: Mat34): void { this.stacks?.block(this.batch, b.data, translate(m, -0.5, 0, -0.5), true); }

  // ---- what one rides

  /** Shakes with the blows it gets. */
  private rock(b: Being, m: Mat34, pt: number): void {
    const hurt = Number(b.meta.hurt ?? 0) - pt, damage = max(0, Number(b.meta.damage ?? 0) - pt);
    if (hurt > 0) rotateX(m, sin(hurt) * hurt * damage / 10 * Number(b.meta.hurtdir ?? 1) * DEG);
  }

  private boat(b: Being, v: View, m: Mat34, _: Eye, pt: number): void {
    translate(m, 0, b.era < 9 ? 0.25 : 0.375, 0); rotateY(m, PI - Things.facing(b));
    this.rock(b, m, pt);
    if (v.bubbles) { const a = v.bubbles * DEG / 2, k = sin(a) / Math.SQRT2; rotateQ(m, k, 0, k, cos(a)); }
    scale(m, -1, -1, 1);
    if (b.era >= 9) rotateY(m, PI / 2);
    this.model(b, v, m);
    // no water inside
    const mask = b.look?.extras?.find((e) => e.kind === 'water_mask'), use = mask?.models && bodyFor(mask.models, undefined, false);
    if (use) { const model = this.lib.model(use); model.rig.reset(); this.batch.put(model.mesh, this.batch.pose(model.rig, scale(copy(this.n, m), 1 / 16)), this.batch.sheets.white, 'mask', 1); }
  }

  private cart(b: Being, v: View, m: Mat34, eye: Eye, pt: number): void {
    const { batch, stacks } = this, on = b.track && lie(b.track, b.x, b.z);
    let yaw = Things.facing(b) / DEG, pitch = -b.pitch / DEG;
    if (on) { translate(m, on.x - b.x, on.y - b.y, on.z - b.z); yaw = on.yaw; pitch = on.pitch; }
    translate(m, 0, 0.375, 0); rotateY(m, (180 - yaw) * DEG); rotateZ(m, -pitch * DEG);
    this.rock(b, m, pt);
    const cargo = CARGO[b.kin], shown = b.meta.custom_display_block, lit = b.kin === 'furnace_minecart' && b.meta.fuel === true;
    const state = typeof shown === 'number' ? shown : cargo && this.state(cargo[0], lit ? 62 << 4 | 2 : cargo[1], lit ? { lit: 'true' } : {});
    if (state && stacks) {
      const c = scale(copy(mat34(), m), 0.75);
      translate(c, -0.5, (Number(b.meta.display_offset ?? cargo?.[2] ?? 6) - 8) / 16, 0.5);
      const burns = b.kin === 'tnt_minecart' && v.fuse >= 0;
      if (burns && v.fuse < 10) { const k = Things.swelling(v.fuse); translate(c, 0.5, 0, -0.5); scale(c, k); translate(c, -0.5, 0, 0.5); }
      if (burns) Things.flash(batch, v.fuse);
      stacks.block(batch, state, rotateY(c, PI / 2));
      batch.overlay = 0;
    }
    this.model(b, v, scale(m, -1, -1, 1));
  }

  private cushion(b: Being, v: View, m: Mat34): void {
    rotateY(m, PI - Math.round(Things.facing(b) / (PI / 2)) * PI / 2); rotateX(m, PI);
    this.model(b, v, translate(m, 0, -0.25, 0));
  }

  // ---- what hangs

  /** To the middle of the block it hangs in, looking away from the wall along -z; `side`: 0 down … 5 east. */
  private hang(b: Being, m: Mat34, side: number): void {
    translate(m, floor(b.x) + 0.5 - b.x, floor(b.y) + 0.5 - b.y, floor(b.z) + 0.5 - b.z);
    if (side < 2) { rotateX(m, side ? -PI / 2 : PI / 2); rotateY(m, PI); } else rotateY(m, (180 - [180, 0, 90, 270][side - 2]) * DEG);
  }

  private frame(b: Being, _: View, m: Mat34): void {
    const { batch, stacks } = this, it = b.meta.item, glows = b.kin === 'glow_item_frame', map = it?.map !== undefined && this.map ? it.map : undefined, light = batch.block;
    this.hang(b, m, b.data);
    if (glows) batch.block = max(5, light);
    if (!b.invisible) stacks?.frame(batch, translate(copy(this.n, m), -0.5, -0.5, -0.5), map !== undefined, glows);
    translate(m, 0, 0, b.invisible ? 0.5 : 0.4375);
    const turn = Number(b.meta.rotation ?? 0);
    if (glows) batch.block = batch.sky = 15;
    if (map !== undefined) {
      rotateZ(m, turn % 4 * PI / 2 + PI); scale(m, 1 / 128);
      if (this.map!(map, translate(m, -64, -64, -1))) return;
      translate(m, 64, 64, 1); scale(m, 128); rotateZ(m, -(turn % 4) * PI / 2 - PI);
    }
    if (it) stacks?.draw(batch, it, { context: 'fixed' }, scale(rotateZ(m, turn * PI / 4), 0.5));
  }

  private painting(b: Being, _: View, m: Mat34): void {
    const { paintings, paintingBack } = this.lib.data, said = b.meta.painting_variant ?? b.meta.variant, name = plain(typeof said === 'string' ? said : ''), p = paintings[name] ?? Object.entries(paintings).find(([k]) => k.toLowerCase() === name.toLowerCase())?.[1] ?? Object.values(paintings)[0];
    if (!p) return;
    // from 1.19 on only the block it hangs in is known (1.8 too has it there for a while)
    if (b.x === floor(b.x) && b.y === floor(b.y) && b.z === floor(b.z)) {
      const [ox, oz] = [[0, 0], [0, 0], [0, -1], [0, 1], [-1, 0], [1, 0]][b.data] ?? [0, 0], along = p.size[0] % 2 ? 0 : 0.5;
      translate(m, 0.5 - ox * 0.46875 + oz * along, p.size[1] % 2 ? 0.5 : 1, 0.5 - oz * 0.46875 - ox * along);
    }
    const { batch, hand, lib } = this, uv = ({ tex, x, y, w, h }: typeof paintingBack): [number, number, number, number] => { const t = lib.data.textures[tex]; return [x / t.w, y / t.h, (x + w) / t.w, (y + h) / t.h]; };
    rotateY(m, (180 - [0, 0, 180, 0, 90, 270][b.data] || 0) * DEG);
    const at = batch.at(m);
    batch.put(hand.painting(p.size[0], p.size[1], true, uv(p)), at, lib.texture(p.tex), 'cutout_cull');
    batch.put(hand.painting(p.size[0], p.size[1], false, uv(paintingBack)), at, lib.texture(paintingBack.tex), 'cutout_cull');
  }

  private knot(b: Being, v: View, m: Mat34): void { this.model(b, v, scale(m, -1, -1, 1)); }

  // ---- magic

  private fangs(b: Being, v: View, m: Mat34): void {
    if (v.bite <= 0) return;
    rotateY(m, PI / 2 - Things.facing(b)); scale(m, -1, -1, 1);
    this.model(b, v, translate(m, 0, -1.501, 0));
  }

  private crystal(b: Being, v: View, m: Mat34): void {
    const target = b.meta.beam_target, low = copy(mat34(), m);
    scale(m, 2); translate(m, 0, -0.5, 0);
    const body = this.body(b);
    if (body && body.model.rig.has('inner_glass')) this.model(b, v, m); else if (body) this.glasses(body.model, body.tex, v, m);
    if (!Array.isArray(target)) return;
    const [x, y, z] = [target[0] + 0.5 - b.x, target[1] + 0.5 - b.y, target[2] + 0.5 - b.z];
    this.crystalBeam(translate(low, x, y, z), -x, -y + crystalHeight(v.age), -z, v.age);
  }

  /** Before 26.x: one glass drawn twice, the smaller in the larger, and the core in it. */
  private glasses({ rig, mesh, draw }: Model, tex: Tex, v: View, m: Mat34): void {
    const { batch } = this, spin = v.age * 3 * DEG, tilt = (): void => { rotateY(m, -PI / 4); rotateX(m, PI / 3); rotateY(m, PI / 4); };
    const show = (part: string): void => { rig.reset(); for (const j of rig.joints) j.bare = j.name !== part; batch.put(mesh, batch.pose(rig, scale(copy(this.n, m), 1 / 16)), tex, draw); };
    if (v.bottom) show('base');
    rotateY(m, spin); translate(m, 0, 1.5 + crystalHeight(v.age) / 2, 0); tilt(); show('outer_glass');
    scale(m, 0.875); tilt(); rotateY(m, spin); show('outer_glass');
    scale(m, 0.875); tilt(); rotateY(m, spin); show('cube');
  }

  /** The beam of a crystal, from where `m` is to a place against it. */
  crystalBeam(m: Mat34, x: number, y: number, z: number, age: number): void {
    const { batch, hand } = this, tex = this.named('entity/end_crystal/end_crystal_beam', 'entity/endercrystal/endercrystal_beam');
    if (!tex) return;
    const flat = Math.hypot(x, z), length = Math.hypot(x, y, z), steps = 16;
    translate(m, 0, 2, 0); rotateY(m, -Math.atan2(z, x) - PI / 2); rotateX(m, -Math.atan2(flat, y) - PI / 2); scale(m, 1, 1, length);
    batch.stretch = length / 32; batch.shiftV = -age * 0.01 % 1;
    const at = batch.at(m);
    // it is black where it begins and grows white
    for (let i = 0; i < steps; i++) { const k = floor((i + 0.5) / steps * 255); batch.tint = rgba(k << 16 | k << 8 | k); batch.put(hand.cone(i / steps, (i + 1) / steps), at, tex, 'beam'); }
    batch.plain();
  }

  /** The beam that heals a dragon, from the crystal's height to it. */
  healing(b: Being, crystal: Being, eye: Eye, pt: number): void {
    const { batch } = this, age = b.ticks + pt;
    batch.block = b.block; batch.sky = b.sky; batch.far = 0;
    this.crystalBeam(translate(identity(this.m), b.x - eye.x, b.y - eye.y, b.z - eye.z), crystal.x - b.x, crystal.y + crystalHeight(crystal.ticks + pt) - b.y, crystal.z - b.z, age);
  }

  /** What a guardian aims at. `age`: ticks since it began. */
  guardianBeam(b: Being, eye: Eye, target: Being, age: number): void {
    const { batch, hand } = this, tex = this.named('entity/guardian/guardian_beam', 'entity/guardian_beam');
    if (!tex) return;
    const m = translate(identity(this.m), b.x - eye.x, b.y - eye.y + b.height * 0.5, b.z - eye.z), dx = target.x - b.x, dy = target.y + target.height / 2 - b.y - b.height * 0.5, dz = target.z - b.z;
    const l = Math.hypot(dx, dy, dz), length = l + 1, k = min(1, age / 80) ** 2, turn = -age * 0.05 * 1.5;
    rotateY(m, PI / 2 - Math.atan2(dz, dx)); rotateX(m, Math.acos(dy / (l || 1))); rotateY(m, -turn);
    batch.tint = rgba(floor(64 + k * 191) << 16 | floor(32 + k * 191) << 8 | floor(128 - k * 64)); batch.block = batch.sky = 15; batch.far = 0;
    batch.stretch = length * 2.5; batch.shiftV = age * 0.5 % 1;
    batch.put(hand.bands(), batch.at(scale(copy(this.n, m), 1, length, 1)), tex, 'beam');
    batch.stretch = 1; batch.shiftV = 0;
    const row = floor(age) % 2 ? 0 : 0.5;
    batch.put(hand.sprite([0.5, row, 1, row + 0.5], [-0.2, -0.2, 0.2, 0.2]), batch.at(rotateX(translate(m, 0, length, 0), -PI / 2)), tex, 'beam');
    batch.plain();
  }

  // ---- displays

  private display(b: Being, _: View, m: Mat34, eye: Eye, pt: number): void {
    const { batch, stacks, labels } = this, { meta } = b, s = this.displays.at(b, pt), bright = Number(meta.brightness_override ?? -1);
    if (bright >= 0) { batch.block = bright >> 4 & 15; batch.sky = bright >> 20 & 15; }
    // 1 turns to the camera, 2 tips to it, 3 does both
    const how = Number(meta.billboard_render_constraints ?? 0), own = Things.facing(b);
    rotateY(m, how & 1 ? eye.yaw : -own); rotateX(m, how & 2 ? eye.pitch : -b.pitch);
    Displays.apply(m, s);
    if (b.kin === 'block_display') { if (typeof meta.block_state === 'number') stacks?.block(batch, meta.block_state, m); return; }
    if (b.kin === 'item_display') {
      const it = meta.item_stack as Item | undefined ?? meta.item, place = CONTEXTS[Number(meta.item_display ?? 0)] ?? 'none';
      if (it) stacks?.draw(batch, it, { context: place }, place === 'none' ? translate(rotateY(m, PI), -0.5, -0.5, -0.5) : rotateY(m, PI));
      return;
    }
    const text = meta.text;
    if (text === undefined || text === null) return;
    const flags = Number(meta.style_flags ?? 0), wide = Number(meta.line_width ?? 200), align = flags & 8 ? 'left' : flags & 16 ? 'right' : 'center', shadow = (flags & 1) !== 0;
    const l = labels.get(`${wide} ${align} ${shadow} ${JSON.stringify(text)}`, (f) => f.layout(text as never, { maxWidth: wide }), { align, shadow, lineHeight: 10 });
    if (!l) return;
    const w = l.w - 2 * l.pad, h = l.h - 2 * l.pad, look: Look = flags & 2 ? 'behind' : 'text', ground = flags & 4 ? 0x40000000 : Number(meta.background_color ?? 0x40000000) >>> 0, opacity = Number(meta.text_opacity ?? -1) & 255;
    scale(m, 0.025, -0.025, 0.025); translate(m, 1 - w / 2, -h, 0);
    if (ground >>> 24) labels.field(batch, m, -1, -1, w, h, ground, look);
    if (opacity > 25) labels.text(batch, l, m, 0, 0, look, rgba(0xffffff, opacity / 255));
  }

  /** How dark a display's shadow is, and how wide. */
  shade(b: Being, pt: number): readonly [radius: number, strength: number] { const s = this.displays.at(b, pt); return [s.radius, s.strength]; }

  // ---- what anybody can have

  /** The stain on the ground below an entity: on every full block, weaker the farther down. */
  shadow(b: Being, eye: Eye, box: WorldBox, pt: number): void {
    const { batch } = this, tex = this.named('misc/shadow');
    if (!tex || b.invisible) return;
    let [radius, strength = 1] = b.look?.shadow ?? [0];
    if (b.kin.endsWith('_display')) [radius, strength] = this.shade(b, pt);
    if (b.kin === 'slime' || b.kin === 'magma_cube') radius = 0.25 * b.size;
    if (b.baby && b.alive) radius /= 2;
    radius = min(32, radius * b.scale);
    if (radius <= 0) return;
    const far = (b.x - eye.x) ** 2 + (b.y - eye.y) ** 2 + (b.z - eye.z) ** 2, power = (1 - far / 256) * strength;
    if (power <= 0) return;
    const depth = min(power / 0.5 - 1, radius);
    for (let y = floor(b.y); y >= floor(b.y - depth); y--) for (let z = floor(b.z - radius); z <= floor(b.z + radius); z++) for (let x = floor(b.x - radius); x <= floor(b.x + radius); x++) {
      if (box.shapeAt(x + 0.5, y - 0.5, z + 0.5) !== 16) continue;
      const l = box.lightAt(x + 0.5, y + 0.5, z + 0.5), level = max(l >> 4, l & 15) / 15;
      if (level <= 0.2) continue;
      const alpha = max(0, min(1, (power - (b.y - y) * 0.5) * 0.5 * level / (4 - 3 * level)));
      if (alpha <= 0.004) continue;
      // the picture lies over all blocks around the entity; each shows its part of it
      const u = (x - b.x) / (2 * radius) + 0.5, v = (z - b.z) / (2 * radius) + 0.5, size = 1 / (2 * radius);
      this.stain(x - eye.x, y - eye.y + 0.002, z - eye.z, u, v, size, alpha, tex, far);
    }
    batch.plain();
  }

  /** A part of a picture on the ground: what of the square lies in it. */
  private stain(x: number, y: number, z: number, u: number, v: number, size: number, alpha: number, tex: Tex, far: number): void {
    const { batch } = this, u0 = max(0, u), v0 = max(0, v), u1 = min(1, u + size), v1 = min(1, v + size);
    if (u1 <= u0 || v1 <= v0) return;
    batch.far = far; batch.tint = rgba(0xffffff, alpha);
    const m = identity(this.n);
    m[0] = (u1 - u0) / size; m[10] = (v1 - v0) / size; m[3] = x + (u0 - u) / size; m[7] = y; m[11] = z + (v0 - v) / size;
    batch.shiftU = u0; batch.shiftV = v0; batch.stretchU = u1 - u0; batch.stretch = v1 - v0;
    batch.put(this.hand.ground(), batch.at(m), tex, 'shadow');
  }

  /** Flames around something that burns, always towards the camera. */
  flames(b: Being, eye: Eye, fire: readonly number[]): void {
    const { batch, hand } = this, w = b.width * b.scale * 1.4, m = translate(identity(this.m), b.x - eye.x, b.y - eye.y, b.z - eye.z);
    let h = b.height * b.scale / w, r = 0.5, up = 0, z = 0;
    batch.block = 15; batch.sky = b.sky; batch.far = 0;
    scale(m, w); rotateY(m, eye.yaw); translate(m, 0, 0, 0.3 - floor(h) * 0.02);
    for (let i = 0; h > 0 && i < 64; i++) {
      const turned = floor(i / 2) % 2 === 0;
      batch.putBlocks(hand.sprite(turned ? [1, 0, 0, 1] : [0, 0, 1, 1], [-0.5, 0, 0.5, 1.4], fire[i % 2]), batch.at(scale(translate(copy(this.n, m), 0, up, z), r * 2, 1, 1)), BLOCK_SHEET, 'cutout');
      h -= 0.45; up += 0.45; r *= 0.9; z -= 0.03;
    }
    batch.plain();
  }

  /** Light breaks out of a dying dragon, more and more of it. */
  rays(b: Being, eye: Eye, pt: number): void {
    const { batch, random: r } = this, t = min(1, (b.death + pt) / 200), over = max(0, (t - 0.8) / 0.2), m = place(this.m, b, b.view, b.x - eye.x, b.y - eye.y, b.z - eye.z), turn = (): number => (r.next32() >>> 8) / 0x1000000;
    const tex = batch.sheets.keyed('ray', (s) => {
      // from white to nothing by way of violet, on black: it is added to what is there
      const image = new ImageData(RAY, 1);
      for (let i = 0; i < RAY; i++) { const k = 1 - i / (RAY - 1); image.data.set([255 * k, 255 * k * k, 255 * k, 255], i * 4); }
      const tex = s.take(RAY, 1);
      s.fill(tex, image);
      return tex;
    });
    scale(m, 16); translate(m, 0, -1, -2);
    r.setSeed(0, 432);
    const light = floor(255 * (1 - over));
    batch.plain(); batch.tint = rgba(light << 16 | light << 8 | light);
    for (let i = floor((t + t * t) / 2 * 60); i > 0; i--) {
      // (every ray turns on from the last one)
      for (let k = 0; k < 2; k++) { rotateX(m, turn() * 2 * PI); rotateY(m, turn() * 2 * PI); rotateZ(m, turn() * 2 * PI + k * t * PI / 2); }
      const long = turn() * 20 + 5 + over * 10, wide = turn() * 2 + 1 + over * 2;
      batch.put(this.hand.ray(), batch.at(scale(copy(this.n, m), wide, long, wide)), tex, 'swirl');
    }
    batch.plain();
  }

  /** A leash from who is led to who leads. */
  leash(b: Being, to: Being, eye: Eye, pt: number): void {
    const body = b.alive ? b.body.turn(pt) : Things.facing(b), points = to.kin === 'happy_ghast' && /boat$|raft$/.test(b.kin) ? BOAT : to.kin === 'happy_ghast' ? FOUR[b.kin] : undefined;
    const from = ({ x, y, z }: Being): V3 => [x - eye.x, y - eye.y, z - eye.z];
    if (points) {
      // a happy ghast carries by four ropes, that are tight
      const under = corners(to, HOLD, to.body.turn(pt), from(to));
      corners(b, points, body, from(b)).forEach((a, i) => this.rope(b, to, a, under[i], false));
      return;
    }
    const forth = b.width * 0.4, end = holdAt(to, pt), [x, y, z] = from(b);
    this.rope(b, to, [x - sin(body) * forth, y + b.height * 0.85, z + cos(body) * forth], [end[0] - eye.x, end[1] - eye.y, end[2] - eye.z], true);
  }

  private rope(b: Being, to: Being, a: V3, e: V3, slack: boolean): void {
    const { batch } = this, [dx, dy, dz] = [e[0] - a[0], e[1] - a[1], e[2] - a[2]], k = 0.025 / (Math.hypot(dx, dz) || 1), ox = dz * k, oz = dx * k, steps = 24, page = this.hand.page();
    const at = (i: number): V3 => { const t = i / steps; return [a[0] + dx * t, a[1] + (!slack ? dy * t : dy > 0 ? dy * t * t : dy - dy * (1 - t) ** 2), a[2] + dz * t]; };
    batch.far = a[0] ** 2 + a[1] ** 2 + a[2] ** 2;
    for (let i = 0; i < steps; i++) {
      const p = at(i), q = at(i + 1), d: V3 = [q[0] - p[0], q[1] - p[1], q[2] - p[2]], t = i / steps;
      batch.block = floor(b.block + (to.block - b.block) * t); batch.sky = floor(b.sky + (to.sky - b.sky) * t);
      // two bands across each other, light and dark in turn
      for (const up of [true, false]) {
        const dark = (i % 2 === 0) !== up ? 0.7 : 1;
        batch.tint = rgba(floor(0.5 * dark * 255) << 16 | floor(0.4 * dark * 255) << 8 | floor(0.3 * dark * 255));
        batch.put(page, batch.at(patch(this.n, [p[0] - ox, p[1] + (up ? 0.05 : 0), p[2] + oz], [2 * ox, up ? -0.05 : 0.05, -2 * oz], d)), batch.sheets.white, 'text');
      }
    }
    batch.plain();
  }
}

type V3 = readonly [number, number, number];
/** Where four ropes are tied: before the middle, and how far each way (forth, to the side, up), of its width and height. */
type Knots = readonly [front: number, forth: number, side: number, up: number];
const BOAT: Knots = [0, 0.64, 0.382, 0.88], HOLD: Knots = [-0.03125, 0.4375, 0.46875, 0.03125], HORSE: Knots = [0.04, 0.52, 0.23, 0.87], SMALL: Knots = [0.04, 0.41, 0.18, 0.73], CAMEL: Knots = [0.02, 0.48, 0.25, 0.82];
const FOUR: Record<string, Knots | undefined> = { horse: HORSE, skeleton_horse: HORSE, zombie_horse: SMALL, donkey: SMALL, mule: SMALL, camel: CAMEL, camel_husk: CAMEL, sniffer: [-0.01, 0.63, 0.38, 1.15] };
function corners(b: Being, [front, forth, side, up]: Knots, body: number, [x, y, z]: V3): V3[] {
  const w = b.width * b.scale, h = b.height * b.scale * up;
  return [[-1, 1], [-1, -1], [1, -1], [1, 1]].map(([s, f]) => { const [dx, dz] = rotateAbout(s * side * w, (f * forth + front) * w, body); return [x + dx, y + h, z + dz]; });
}
/** Width of a fishing line, blocks per block of distance: two and a half pixels of a screen of a thousand. */
const WIRE = 0.0025;
const CONTEXTS = ['none', 'thirdperson_lefthand', 'thirdperson_righthand', 'firstperson_lefthand', 'firstperson_righthand', 'head', 'gui', 'ground', 'fixed', 'on_shelf'] as const;

const cross = (a: V3, b: V3): V3 => [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
/** The matrix that lays the unit square with a corner at `p`, its first side along `a` and its second along `b`. */
function patch(m: Mat34, p: V3, a: V3, b: V3): Mat34 {
  for (let i = 0; i < 3; i++) { m[i * 4] = a[i]; m[i * 4 + 1] = b[i]; m[i * 4 + 2] = 0; m[i * 4 + 3] = p[i]; }
  return m;
}

/** Where somebody holds a leash: at the hip, a knot in its middle. */
function holdAt(b: Being, pt: number): V3 {
  if (b.kin === 'leash_knot') return [b.x, b.y + 0.2, b.z];
  if (!b.player) return [b.x, b.y + b.height * 0.85 * 0.7, b.z];
  const body = b.body.turn(pt), side = b.leftHanded ? 0.22 : -0.22, forth = b.is('sneaking') ? -0.2 : 0.07, s = sin(body), c = cos(body);
  return [b.x + side * c - forth * s, b.y + b.height - 1, b.z + forth * c + side * s];
}
