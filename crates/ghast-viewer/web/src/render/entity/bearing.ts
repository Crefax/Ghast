/**
 * What living things hold, wear on their heads and carry: items in the hands, heads and pumpkins, an enderman's block, the
 * mushrooms of a mooshroom, arrows that stick in players, parrots on their shoulders. Drawn where the parts of the body
 * are that has just been posed.
 */
import type { ItemPlace } from '../../ui/itemmodel.js';
import type { Item } from '../../shared/protocol2.js';
import { JavaRandom } from '../../world/rng.js';
import type { Drawn, Hands } from './bodies.js';
import type { Handmade } from './handmade.js';
import { bodyFor, ruleFor, type Library } from './library.js';
import { copy, mat34, rotateX, rotateY, rotateZ, scale, translate } from './m34.js';
import { wornAs } from './outfit.js';
import { FORWARD, inOutExpo, inQuad, outBack, part, thrust } from './poses/spear.js';
import { HIDDEN, jointMatrix, type Joint, type Mat34 } from './rig.js';
import type { Specials } from './specials.js';
import { Stacks } from './stacks.js';
import { plain, useKind } from './uses.js';
import { View } from './view.js';

const { PI } = Math, DEG = PI / 180;
const SKELETONS = /^(skeleton|stray|wither_skeleton|bogged|parched)$/;
/** Heads of young ones are drawn smaller than their model has them (26.x). */
const YOUNG_HEADS: Record<string, number> = { zombie: 0.75, husk: 0.75, drowned: 0.75, zombie_villager: 0.85, piglin: 0.9, zombified_piglin: 0.9 };
/** Ticks an item is used until it is used up or let go, where that is seen. */
const LASTS: Record<string, number> = { brush: 200, eat: 32, drink: 32 };

export class Bearing implements Hands {
  private readonly m = mat34();
  private readonly up = mat34();
  private readonly bird = new View();
  private readonly random = new JavaRandom();

  constructor(private readonly stacks: Stacks, private readonly specials: Specials, private readonly lib: Library, private readonly hand: Handmade) {}

  extra(kind: string, d: Drawn): void {
    const { being: b, view: v } = d;
    switch (kind) {
      case 'held_item': this.held(d); break;
      case 'head_item': this.onHead(d); break;
      case 'carried_block': if (typeof b.meta.carry_state === 'number') this.carried(d, b.meta.carry_state); break;
      case 'flower': if (v.flower > 0) this.flower(d); break;
      case 'mushrooms': if (!v.baby && !b.invisible) this.mushrooms(d); break;
      case 'pumpkin': if (!b.invisible && (typeof b.meta.pumpkin !== 'number' || b.meta.pumpkin & 16)) this.pumpkin(d); break;
      case 'arrows': this.stuck(d, Number(b.meta.arrow_count ?? 0), false); break;
      case 'stingers': this.stuck(d, Number(b.meta.stinger_count ?? 0), true); break;
      case 'parrots': this.parrot(d, b.meta.shoulder_parrot_left, true); this.parrot(d, b.meta.shoulder_parrot_right, false); break;
      case 'decoration': { const s = this.stateOf(b.gear.saddle); if (s !== undefined) this.antenna(d, s); break; }
    }
  }

  // ---- parts

  /** Blocks in the space of the whole model (y down), as the game's layers start from. */
  private whole(d: Drawn): Mat34 { return scale(copy(this.m, d.world), 16); }

  /** Blocks in the space of a part, moved by `dx` pixels in its parent's. */
  private at(d: Drawn, name: string, dx = 0): Mat34 | null {
    const j = d.rig.find(name);
    return j ? scale(this.joint(d, j, dx, this.m), 16) : null;
  }
  private joint(d: Drawn, j: Joint, dx: number, out: Mat34): Mat34 {
    const { rig, base, batch, world } = d;
    let parent = world;
    if (j.parent >= 0) {
      parent = batch.matrixOf(base, j.parent);
      if (parent[3] === HIDDEN) parent = this.joint(d, rig.joints[j.parent], 0, this.up);
    }
    const x = j.x;
    j.x += dx;
    jointMatrix(parent, 0, j, out, 0);
    j.x = x;
    return out;
  }

  private place(d: Drawn, left: boolean, it: Item): ItemPlace {
    const { being: b, view: v } = d, used = v.using && v.useLeft === left, ticks = used ? Math.max(1, v.useTicks) : 0;
    return { context: Stacks.context(false, left), using: ticks, left: used ? Math.max(0, (LASTS[useKind(it.id)] ?? 72000) - ticks) : 0, mainHand: v.leftHanded ? 'left' : 'right', cast: b.casts && left === v.leftHanded };
  }

  // ---- hands

  private held(d: Drawn): void {
    const { being: b, view: v } = d, { main, off } = b.gear;
    if (!main && !off) return;
    switch (b.kin) {
      case 'fox': if (main) this.inMouth(d, main); return;
      case 'panda': if (main && v.sit > 0 && !v.scared) {
        const m = this.whole(d), chew = v.eating ? Math.sin(v.age * 0.6) : 0;
        this.ground(d, main, translate(m, 0.1, 1.4 - 0.09 * chew, -0.6 - (v.eating ? 0.2 * chew + 0.2 : 0)));
      } return;
      case 'dolphin': if (main) {
        const k = Math.abs(v.headX) / DEG / 60;
        this.ground(d, main, v.headX < 0 ? translate(this.whole(d), 0, 1 - k * 0.5, -1 + k * 0.5) : translate(this.whole(d), 0, 1 + k * 0.8, -1 + k * 0.2));
      } return;
      case 'witch': case 'villager': case 'wandering_trader': if (main) this.folded(d, main); return;
      case 'evoker': case 'vindicator': case 'illusioner': if (v.body === 'crossed' || v.body === 'celebrating') return;
    }
    const right = v.leftHanded ? off : main, left = v.leftHanded ? main : off;
    if (right) this.arm(d, right, false);
    if (left) this.arm(d, left, true);
  }

  private arm(d: Drawn, it: Item, left: boolean): void {
    const { being: b, view: v, batch } = d, side = left ? -1 : 1, modern = b.era >= 20, small = b.facts.baby === true && b.kin !== 'armor_stand' && modern;
    if (v.using && v.useLeft === left && v.swing < 1e-5 && useKind(it.id) === 'spyglass') { this.toEye(d, it, left); return; }
    const m = this.at(d, left ? 'left_arm' : 'right_arm', b.player && b.slim ? side * 0.5 : SKELETONS.test(b.kin) ? side : 0);
    if (!m) return;
    if (modern && b.kin === 'vex') { scale(m, 0.55); translate(m, side * 0.046875, -0.15625, 0.078125); }
    else if (b.kin === 'allay') this.allay(d, m);
    else if (b.kin === 'copper_golem') {
      if (['idle', '0', 'undefined'].includes(plain(String(b.meta.copper_golem_state)))) { rotateY(m, -side * PI / 2); translate(m, 0, 0, 0.125); }
      else { scale(m, 0.55); translate(m, -0.125, 0.3125, -0.1875); }
    }
    rotateX(m, -PI / 2); rotateY(m, PI);
    translate(m, small ? 0 : side / 16, (small ? 1 : 2) / 16, (small ? -4.5 : -10) / 16);
    if (v.stab && v.swing > 0 && v.swingLeft === left) this.stab(m, v.swing);
    if (v.using && v.useLeft === left && v.useTicks > 0 && useKind(it.id) === 'spear') this.couch(m, it, v, side);
    this.stacks.draw(batch, it, this.place(d, left, it), m);
  }

  /** An allay holds things before its body. */
  private allay(d: Drawn, m: Mat34): void {
    const body = this.at(d, 'body');
    if (!body) return;
    copy(m, body);
    translate(m, 0, 0.0625, 0.1875); rotateX(m, d.rig.joint('right_arm').rx); scale(m, 0.7); translate(m, 0.0625, 0, 0);
  }

  /** A stab: the spear tips forward and flies out. */
  private stab(m: Mat34, t: number): void {
    const k = inQuad(part(t, 0.05, 0.2)) - inOutExpo(part(t, 0.4, 1));
    about(m, 0, -0.125, 0.125, () => rotateX(m, -70 * k * DEG));
    translate(m, 0, FORWARD * k, 0);
  }

  /** A spear held level while it is used. */
  private couch(m: Mat34, it: Item, v: View, side: number): void {
    const t = thrust(it.id, v.useTicks), hit = inQuad(part(v.swing, 0.05, 0.2)), back = inOutExpo(part(v.swing, 0.4, 1));
    translate(m, 0, 0, -FORWARD * (1 - outBack(1 - t.raise) - t.back));
    about(m, 0, -0.03125, 0.125, () => rotateX(m, -(70 * (t.raise - t.back) - 40 * (hit - back)) * DEG));
    about(m, 0, 0, 0.125, () => rotateY(m, side * 90 * (t.raise - t.sway + 3 * back + hit) * DEG));
  }

  private toEye(d: Drawn, it: Item, left: boolean): void {
    const head = d.rig.joint('head'), rx = head.rx;
    head.rx = Math.max(-PI / 6, Math.min(PI / 2, rx));
    const m = this.at(d, 'head');
    head.rx = rx;
    if (!m) return;
    headItem(m, 0);
    translate(m, (left ? -2.5 : 2.5) / 16, -0.0625, 0);
    this.stacks.draw(d.batch, it, { ...this.place(d, left, it), context: 'head' }, m);
  }

  /** On folded arms; a witch holds a potion to her nose. */
  private folded(d: Drawn, it: Item): void {
    const { being: b } = d;
    if (b.kin === 'witch' && plain(it.id) === 'potion') {
      const m = this.at(d, 'nose');
      if (m) { translate(m, 0.0625, 0.25, 0); rotateZ(m, PI); rotateX(m, 140 * DEG); rotateZ(m, 10 * DEG); rotateX(m, PI); this.ground(d, it, m); }
      return;
    }
    const m = this.at(d, 'arms');
    if (b.era < 20 || !m) { const w = this.whole(d); translate(w, 0, 0.4, -0.4); rotateX(w, PI); this.ground(d, it, w); return; }
    rotateX(m, 0.75); scale(m, 1.07); translate(m, 0, 0.13, -0.34); rotateX(m, PI);
    this.ground(d, it, m);
  }

  private inMouth(d: Drawn, it: Item): void {
    const { view: v } = d, m = this.whole(d), head = d.rig.joint('head'), sleeping = v.sleeping || (Number(d.being.meta.flags ?? 0) & 32) !== 0;
    translate(m, head.x / 16, head.y / 16, head.z / 16);
    if (v.baby) scale(m, 0.75);
    rotateZ(m, v.headRoll); rotateY(m, v.headY); rotateX(m, v.headX);
    if (sleeping) translate(m, v.baby ? 0.4 : 0.46, 0.26, v.baby ? 0.15 : 0.22); else translate(m, 0.06, v.baby ? 0.26 : 0.27, -0.5);
    rotateX(m, PI / 2);
    if (sleeping) rotateZ(m, PI / 2);
    this.ground(d, it, m);
  }

  private ground(d: Drawn, it: Item, m: Mat34): void { this.stacks.draw(d.batch, it, { context: 'ground' }, m); }

  // ---- heads

  private onHead(d: Drawn): void {
    const { being: b, batch } = d, cube = b.kin === 'sulfur_cube', it = cube ? b.gear.body : b.gear.head;
    if (!it) return;
    const set = this.stacks.arrange(it, { context: 'head' }), special = set.parts[0]?.part.special, skull = special?.kind === 'head' ? special as { type?: string } : null;
    if (cube && !skull) { this.swallowed(d, it); return; }
    // (what armour draws is not drawn again)
    if (!skull && wornAs(it, this.stacks.items.wear)?.[0] === 'head') return;
    const m = cube ? this.whole(d) : this.at(d, 'head'), villager = b.kin === 'villager' || b.kin === 'zombie_villager', piglin = b.kin.includes('piglin') ? 1.0019531 : 1;
    if (!m) return;
    if (b.facts.baby === true && b.era >= 26) scale(m, YOUNG_HEADS[b.kin] ?? 1);
    if (piglin !== 1) scale(m, piglin, 1, piglin);
    if (skull) {
      if (cube) scale(m, 0.84210527);
      translate(m, 0, cube ? 0.625 : villager ? -0.07421875 : 0, 0); scale(m, 1.1875);
      this.specials.head(batch, m, skull.type ?? 'player', it.skin, d.view.pos);
      return;
    }
    headItem(m, villager ? -0.1171875 : 0);
    this.stacks.show(batch, it, set, m);
  }

  /** The block in a sulfur cube. */
  private swallowed(d: Drawn, it: Item): void {
    const state = this.stateOf(it), m = this.whole(d);
    if (state === undefined) return;
    rotateX(m, PI);
    if (d.view.baby) scale(m, 0.5);
    this.stacks.block(d.batch, state, translate(m, -0.5, -0.518, -0.5));
  }

  // ---- blocks

  /** The block an item places. */
  private stateOf(it: Item | undefined): number | undefined { return it && this.stacks.facts.state(plain(it.id)); }
  private named(name: string, legacy: number): number { const { facts } = this.stacks; return facts.legacy ? legacy : facts.state(name) ?? 0; }

  private carried(d: Drawn, state: number): void {
    const m = this.whole(d);
    translate(m, 0, 0.6875, -0.75); rotateX(m, 20 * DEG); rotateY(m, 45 * DEG); translate(m, 0.25, 0.1875, 0.25); scale(m, -0.5, -0.5, 0.5); rotateY(m, PI / 2);
    this.stacks.block(d.batch, state, m);
  }

  private flower(d: Drawn): void {
    const m = this.at(d, 'right_arm');
    if (!m) return;
    translate(m, -0.6875, 1.5625, -0.4375); scale(m, 0.5); rotateX(m, -PI / 2);
    this.stacks.block(d.batch, this.named('poppy', 38 << 4), translate(m, -0.5, -0.5, -0.5));
  }

  private mushrooms(d: Drawn): void {
    const brown = d.being.facts.variant === 'brown', state = brown ? this.named('brown_mushroom', 39 << 4) : this.named('red_mushroom', 40 << 4);
    const grow = (m: Mat34, turn: number): void => { rotateY(m, turn * DEG); scale(m, -1, -1, 1); this.stacks.block(d.batch, state, translate(m, -0.5, -0.5, -0.5)); };
    grow(translate(this.whole(d), 0.2, -0.35, 0.5), -48);
    grow(translate(rotateY(translate(this.whole(d), 0.2, -0.35, 0.5), 42 * DEG), 0.1, 0, -0.6), -48);
    const head = this.at(d, 'head');
    if (head) grow(translate(head, 0, -0.7, -0.2), -78);
  }

  private pumpkin(d: Drawn): void {
    const m = this.at(d, 'head');
    if (!m) return;
    translate(m, 0, -0.34375, 0); rotateY(m, PI); scale(m, 0.625, -0.625, -0.625);
    // (1.8.9 to 1.12.2: the face of metadata 2 looks north)
    this.stacks.block(d.batch, this.named('carved_pumpkin', 86 << 4 | 2), translate(m, -0.5, -0.5, -0.5));
  }

  private antenna(d: Drawn, state: number): void {
    const m = this.at(d, 'head');
    if (!m) return;
    translate(m, 0, -1.75, 0); translate(m, -0.5, 0, -0.5);
    about(m, 0.5, 0.5, 0.5, () => rotateZ(m, PI));
    this.stacks.block(d.batch, state, m);
  }

  // ---- players

  private parrot(d: Drawn, variant: unknown, left: boolean): void {
    if (typeof variant !== 'number') return;
    const look = this.lib.look('parrot'), v = this.bird, of = d.view;
    const use = look && bodyFor(look.models, undefined, false), tex = ruleFor(look?.rules, { variant: ['red_blue', 'blue', 'green', 'yellow_blue', 'gray'][variant] ?? 'red_blue' })?.tex;
    if (!use || tex === undefined) return;
    v.perched = true; v.age = of.age; v.pos = of.pos; v.speed = of.speed; v.headX = of.headX; v.headY = of.headY; v.onGround = true; v.era = of.era;
    const model = this.lib.model(use), m = translate(this.whole(d), left ? 0.4 : -0.4, of.crouching ? -1.3 : -1.5, 0);
    model.rig.reset(); model.pose(v);
    d.batch.put(model.mesh, d.batch.pose(model.rig, scale(m, 1 / 16)), this.lib.texture(tex), 'cutout');
  }

  /** Arrows and stingers that stick in the body, always at the same places. */
  private stuck(d: Drawn, count: number, sting: boolean): void {
    if (count <= 0 || count > 200) return;
    const { random: r, lib } = this, { being: b, rig, batch } = d, parts = ['head', 'body', 'left_arm', 'right_arm', 'left_leg', 'right_leg'], half = (): number => (r.next32() >>> 8) / 0x1000000;
    const use = sting ? lib.layer('bee_stinger#main') : lib.layer('arrow#main', 'arrow'), tex = sting ? lib.named('entity/bee/bee_stinger') : lib.named('entity/projectiles/arrow') ?? lib.named('entity/arrow');
    if (!tex) return;
    r.setSeed(0, b.id | 0);
    for (let i = 0; i < count; i++) {
      const name = parts[r.nextInt(6)], j = rig.find(name), cubes = j && rig.tree.parts[j.index].cubes, cube = cubes?.[r.nextInt(cubes.length)], at = [half(), half(), half()];
      if (sting) { const side = r.nextInt(3); at[side] = at[side] > 0.5 ? 1 : 0.5; }
      const m = cube && this.at(d, name);
      if (!m) continue;
      translate(m, ...([0, 1, 2].map((a) => (cube.from[a] + cube.size[a] * at[a]) / 16) as [number, number, number]));
      const [x, y, z] = at.map((t) => -(t * 2 - 1));
      rotateY(m, Math.atan2(x, z) - PI / 2); rotateZ(m, Math.atan2(y, Math.hypot(x, z)));
      if (use) { use.rig.reset(); batch.put(use.mesh, batch.pose(use.rig, scale(m, 1 / 16)), tex, 'cutout'); } else if (!sting) batch.put(this.hand.arrow(), batch.at(m), tex, 'cutout_cull');
    }
  }
}

/** From a head's part to where an item goes on it. */
function headItem(m: Mat34, up: number): void { translate(m, 0, -0.25 + up, 0); rotateY(m, PI); scale(m, 0.625, -0.625, -0.625); }

/** Turns about a point. */
function about(m: Mat34, x: number, y: number, z: number, turn: () => void): void { translate(m, x, y, z); turn(); translate(m, -x, -y, -z); }
