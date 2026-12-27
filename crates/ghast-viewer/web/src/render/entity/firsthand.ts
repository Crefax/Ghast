/// <reference lib="dom" />
/**
 * The bot's own hands before the camera in the first person: what both hold, or the bare arm in its skin, with the way
 * the game moves them: they lag behind the look, dip when an item is changed, strike, eat, draw bows and block.
 */
import { mat4, multiply, perspective } from '../../math.js';
import type { Item } from '../../shared/protocol2.js';
import type { Frame } from '../frame.js';
import type { Being } from './being.js';
import type { Cast } from './cast.js';
import { Lag, wrap } from './lag.js';
import { copy, identity, mat34, rotateX, rotateY, rotateZ, scale, translate } from './m34.js';
import { inOutBack, inOutExpo, inOutSine, outBack, part, thrust } from './poses/spear.js';
import type { Mat34 } from './rig.js';
import { Stacks } from './stacks.js';
import { plain, useKind } from './uses.js';
import type { View } from './view.js';

const { PI, sin, cos, sqrt, min, max, abs } = Math, DEG = PI / 180;
/** Ticks something is eaten or drunk in, where it is not 32. */
const LASTS: Record<string, number> = { honey_bottle: 40, dried_kelp: 16 };

/** What the game takes for the same item: wear and number do not matter. */
export function sameItem(a: Item | undefined, b: Item | undefined): boolean {
  if (a === b) return true;
  if (!a || !b || a.id !== b.id) return false;
  const bare = ({ count, damage, max: most, charged, ...rest }: Item): string => { void count; void damage; void most; void charged; return JSON.stringify(rest); };
  return bare(a) === bare(b);
}

/** Blows a second with a weapon or tool, from 1.9 on: it comes up as slowly as it strikes. Everything else has 4. */
const SPEEDS: ReadonlyArray<readonly [RegExp, number]> = [[/_sword$/, 1.6], [/_pickaxe$/, 1.2], [/_shovel$|^(diamond|netherite|golden)_axe$|^(wooden|golden)_hoe$/, 1], [/^iron_axe$/, 0.9], [/_axe$/, 0.8], [/^stone_hoe$/, 2], [/^iron_hoe$/, 3], [/^trident$/, 1.1], [/^mace$/, 0.6]];
const speed = (id: string): number => SPEEDS.find(([p]) => p.test(id))?.[1] ?? 4;

interface Held { item: Item | undefined; up: Lag }

export class FirstHand {
  private readonly main: Held = { item: undefined, up: new Lag(1) };
  private readonly off: Held = { item: undefined, up: new Lag(1) };
  /** The look the hands follow, degrees as the game counts. */
  private readonly pitch = new Lag(); private readonly yaw = new Lag();
  private fresh = true;
  /** Ticks since another kind of item is in the main hand, and which. */
  private since = 1000; private kind = '';
  private readonly proj = mat4(); private readonly viewProj = mat4();

  /** One client tick. */
  tick(b: Being): void {
    const pitch = -b.pitch / DEG, yaw = (PI - b.yaw) / DEG;
    const kind = plain(b.gear.main?.id);
    this.since++;
    if (this.fresh) { this.fresh = false; this.kind = kind; this.pitch.set(pitch); this.yaw.set(yaw); this.main.item = b.gear.main; this.off.item = b.gear.off; }
    if (kind !== this.kind) { this.kind = kind; this.since = 0; }
    const risen = b.era < 9 ? 1 : min(1, (this.since + 1) * speed(kind) / 20) ** 3;
    this.pitch.to(this.pitch.now + (pitch - this.pitch.now) * 0.5);
    this.yaw.to(this.yaw.now + wrap((yaw - this.yaw.now) * DEG) / DEG * 0.5);
    for (const [h, next] of [[this.main, b.gear.main], [this.off, b.gear.off]] as const) {
      const same = sameItem(h.item, next);
      if (same) h.item = next;
      h.up.to(h.up.now + max(-0.4, min(0.4, (!same ? 0 : h === this.main ? risen : 1) - h.up.now)));
      if (h.up.now < 0.1) h.item = next;
    }
  }

  draw(f: Frame, b: Being, cast: Cast, gl: WebGL2RenderingContext): void {
    const { batch } = cast, pt = f.partial, v = b.at(pt), { main, off } = this;
    if (v.spectator || v.sleeping) return;
    const used = v.using ? (v.useLeft === v.leftHanded ? main.item : off.item) : undefined;
    if (used && useKind(used.id) === 'spyglass') return;
    // its own projection and depth, so it never goes into blocks
    gl.clear(gl.DEPTH_BUFFER_BIT);
    multiply(this.viewProj, perspective(this.proj, 70 * DEG, f.width / f.height, 0.01, 16), f.view);
    batch.begin(false);
    batch.block = b.burning ? 15 : b.block; batch.sky = b.sky;
    const [showMain, showOff] = FirstHand.shown(main.item, off.item, v), m = identity(mat34());
    // into the camera's space, then behind its turns
    rotateY(m, f.cam.yaw); rotateX(m, f.cam.pitch);
    rotateX(m, (-b.pitch / DEG - this.pitch.at(pt)) * 0.1 * DEG); rotateY(m, wrap(PI - b.yaw - this.yaw.at(pt) * DEG) * 0.1);
    if (showMain) this.hand(cast, b, v, main, false, copy(mat34(), m), pt);
    if (showOff) this.hand(cast, b, v, off, true, m, pt);
    batch.draw({ viewProj: this.viewProj, now: f.now });
  }

  /** Bows and crossbows need both hands: the other one is out of the picture then. */
  static shown(main: Item | undefined, off: Item | undefined, v: Pick<View, 'using' | 'useLeft' | 'leftHanded'>): readonly [main: boolean, off: boolean] {
    const is = (it: Item | undefined): string => plain(it?.id), long = (it: Item | undefined): boolean => is(it) === 'bow' || is(it) === 'crossbow', loaded = (it: Item | undefined): boolean => is(it) === 'crossbow' && it?.charged !== undefined;
    if (!long(main) && !long(off)) return [true, true];
    if (!v.using) return loaded(main) ? [true, false] : [true, true];
    const mains = v.useLeft === v.leftHanded, item = mains ? main : off;
    if (long(item)) return [mains, !mains];
    return mains && loaded(off) ? [true, false] : [true, true];
  }

  private hand(cast: Cast, b: Being, v: View, h: Held, second: boolean, m: Mat34, pt: number): void {
    const { item } = h, left = second !== v.leftHanded, side = left ? -1 : 1, strikes = v.swing > 0 && v.swingLeft === left ? v.swing : 0, swap = item && cast.stacks?.items.swap?.[plain(item.id)];
    const low = (1 - h.up.at(pt)) * (swap === false ? 0 : swap ?? 1);
    if (!item) { if (!second && !b.invisible) this.arm(cast, b, v, left, low, strikes, m); return; }
    if (!cast.stacks) return;
    const uses = v.using && v.useLeft === left, kind = useKind(item.id), t = max(0, v.useTicks - 1), into = (): Mat34 => translate(m, side * 0.56, -0.52 - low * 0.6, -0.72);
    if (kind === 'crossbow') {
      into();
      if (uses && !item.charged) this.drawBow(m, side, [-0.4785682, -0.094387, 0.05731531], [-11.935, 65.3, -9.785], min(1, t / this.crossbow(item)), t);
      else {
        this.strike(m, side, strikes, v);
        if (item.charged && strikes < 0.001 && !second) { translate(m, side * -0.641864, 0, 0); rotateY(m, side * 10 * DEG); }
      }
    } else if (uses && b.era < 9 && (kind === 'block' || kind === 'bow')) { into(); this.old(m, kind, t); } else if (uses) switch (kind) {
      case 'eat': case 'drink': this.eat(m, side, t, LASTS[plain(item.id)] ?? 32); into(); break;
      case 'block':
        into();
        if (plain(item.id) !== 'shield') { translate(m, side * -0.14142136, 0.08, 0.14142136); rotateX(m, -102.25 * DEG); rotateY(m, side * 13.365 * DEG); rotateZ(m, side * 78.05 * DEG); }
        break;
      case 'bow': { into(); const k = t / 20; this.drawBow(m, side, [-0.2785682, 0.18344387, 0.15731531], [-13.935, 35.3, -9.785], min(1, (k * k + k * 2) / 3), t); break; }
      case 'trident': {
        into(); translate(m, side * -0.5, 0.7, 0.1); rotateX(m, -55 * DEG); rotateY(m, side * 35.3 * DEG); rotateZ(m, side * -9.785 * DEG);
        const k = min(1, t / 10);
        if (k > 0.1) translate(m, 0, sin((t - 0.1) * 1.3) * (k - 0.1) * 0.004, 0);
        translate(m, 0, 0, k * 0.2); scale(m, 1, 1, 1 + k * 0.2); rotateY(m, side * -45 * DEG);
        break;
      }
      case 'brush': into(); this.brush(m, left, t); break;
      case 'spear': translate(m, side * 0.56, -0.52, -0.72); this.couch(m, side, item, t); break;
      default: into(); if (kind === 'bundle') this.strike(m, side, strikes, v); break;
    } else if (b.is('spin_attack')) { into(); translate(m, side * -0.4, 0.8, 0.3); rotateY(m, side * 65 * DEG); rotateZ(m, side * -85 * DEG); } else { into(); this.strike(m, side, strikes, v); }
    cast.stacks.draw(cast.batch, item, { context: Stacks.context(true, left), using: uses ? max(1, v.useTicks) : 0, left: uses ? max(0, 200 - v.useTicks) : 0, mainHand: v.leftHanded ? 'left' : 'right', cast: b.casts && !second }, m);
  }

  /** How 1.8.9 holds a sword that blocks and draws a bow: turned within the item's own place, which its data has in it. */
  private old(m: Mat34, kind: 'block' | 'bow', t: number): void {
    rotateY(m, 45 * DEG); scale(m, 0.4);
    if (kind === 'block') { translate(m, -0.5, 0.2, 0); rotateY(m, 30 * DEG); rotateX(m, -80 * DEG); rotateY(m, 60 * DEG); } else {
      const s = t / 20, k = min(1, (s * s + s * 2) / 3);
      rotateZ(m, -18 * DEG); rotateY(m, -12 * DEG); rotateX(m, -8 * DEG); translate(m, -0.9, 0.2, 0);
      if (k > 0.1) translate(m, 0, sin((t - 0.1) * 1.3) * (k - 0.1) * 0.01, 0);
      translate(m, 0, 0, k * 0.1); scale(m, 1, 1, 1 + k * 0.2);
    }
    scale(m, 2.5); rotateY(m, -45 * DEG);
  }

  private crossbow(item: Item): number { return max(1, 25 - 5 * (item.ench?.find(([id]) => plain(id) === 'quick_charge')?.[1] ?? 0)); }

  /** An item in the way of a blow. */
  private strike(m: Mat34, side: number, t: number, v: View): void {
    if (v.stab && t > 0) { stab(m, t, side); return; }
    const a = sin(t * t * PI), b = sin(sqrt(t) * PI);
    translate(m, side * -0.4 * b, 0.2 * sin(sqrt(t) * 2 * PI), -0.2 * sin(t * PI));
    rotateY(m, side * (45 - a * 20) * DEG); rotateZ(m, side * b * -20 * DEG); rotateX(m, b * -80 * DEG); rotateY(m, side * -45 * DEG);
  }

  private eat(m: Mat34, side: number, t: number, lasts: number): void {
    const left = lasts - t, k = left / lasts, near = 1 - max(0, k) ** 27;
    if (k < 0.8) translate(m, 0, abs(cos(left / 4 * PI) * 0.1), 0);
    translate(m, near * 0.6 * side, near * -0.5, 0); rotateY(m, side * near * 90 * DEG); rotateX(m, near * 10 * DEG); rotateZ(m, side * near * 30 * DEG);
  }

  /** A bow or crossbow that is drawn: held before the eye, trembling the more the longer. */
  private drawBow(m: Mat34, side: number, at: readonly [number, number, number], turn: readonly [number, number, number], k: number, t: number): void {
    translate(m, side * at[0], at[1], at[2]); rotateX(m, turn[0] * DEG); rotateY(m, side * turn[1] * DEG); rotateZ(m, side * turn[2] * DEG);
    if (k > 0.1) translate(m, 0, sin((t - 0.1) * 1.3) * (k - 0.1) * 0.004, 0);
    translate(m, 0, 0, k * 0.04); scale(m, 1, 1, 1 + k * 0.2); rotateY(m, side * -45 * DEG);
  }

  private brush(m: Mat34, left: boolean, t: number): void {
    const k = t % 10 / 10, swipe = (-15 + 75 * cos(k * 2 * PI)) * DEG;
    if (left) { translate(m, 0.1, 0.83, 0.35); rotateX(m, -80 * DEG); rotateY(m, -PI / 2); rotateX(m, swipe); translate(m, -0.3, 0.22, 0.35); } else { translate(m, -0.25, 0.22, 0.35); rotateX(m, -80 * DEG); rotateY(m, PI / 2); rotateX(m, swipe); }
  }

  /** A spear held level. */
  private couch(m: Mat34, side: number, item: Item, time: number): void {
    const t = thrust(item.id, time);
    translate(m, side * (t.raise * 0.15 - t.raise3 * 0.05 - t.sway * 0.1 + t.slow * 0.005), t.raise * -0.075 + t.raise2 * 0.075 + t.fast * 0.01, t.raise1 * 0.05 - t.raise3 * 0.05 + t.slow * 0.005);
    translate(m, 0, 0.1, 0); rotateX(m, (-65 * inOutBack(t.raise) - 35 * t.lower + 100 * t.back - 0.5 * t.fast) * DEG); translate(m, 0, -0.1, 0);
    translate(m, side * 0.15, 0, 0); rotateY(m, -side * (-90 * part(t.raise, 0.5, 0.55) + 90 * t.sway + 2 * t.slow) * DEG); translate(m, side * -0.15, 0, 0);
  }

  /** The bare arm. */
  private arm(cast: Cast, b: Being, v: View, left: boolean, low: number, t: number, m: Mat34): void {
    const side = left ? -1 : 1, whole = v.stab ? 0 : t, q = sqrt(whole), outfit = b.outfit ??= cast.bodies.wardrobe.outfit(b) ?? null;
    if (!outfit) return;
    translate(m, side * (0.64000005 - 0.3 * sin(q * PI)), 0.4 * sin(q * 2 * PI) - 0.6 - low * 0.6, -0.4 * sin(whole * PI) - 0.71999997);
    rotateY(m, side * 45 * DEG);
    if (v.stab && t > 0) stab(m, t, side); else { rotateY(m, side * sin(q * PI) * 70 * DEG); rotateZ(m, side * sin(whole * whole * PI) * -20 * DEG); }
    translate(m, -side, 3.6, 3.5); rotateZ(m, side * 120 * DEG); rotateX(m, 200 * DEG); rotateY(m, side * -135 * DEG); translate(m, side * 5.6, 0, 0);
    const { model: body, tex } = { model: outfit.body, tex: outfit.tex }, { rig } = body, name = left ? 'left' : 'right', arm = rig.joint(`${name}_arm`), sleeve = rig.joint(`${name}_sleeve`), picture = typeof tex === 'number' ? cast.library.texture(tex) : tex();
    if (!picture) return;
    rig.reset();
    for (const j of rig.joints) if (j.parent === 0) j.visible = j === arm || j === sleeve;
    arm.rz = side * 0.1;
    // (before 26.x the sleeve is not a part of the arm)
    if (sleeve.parent !== arm.index) sleeve.copy(arm);
    if (v.hiddenParts & (left ? 4 : 8)) sleeve.visible = false;
    cast.batch.put(body.mesh, cast.batch.pose(rig, scale(m, 1 / 16)), picture, body.draw);
  }
}

/** A stab before the camera: the hand goes back and shoots forward. */
function stab(m: Mat34, t: number, side: number): void {
  const a = inOutSine(part(t, 0, 0.05)), b = outBack(part(t, 0.05, 0.2)), c = inOutExpo(part(t, 0.4, 1));
  translate(m, side * 0.1 * (a - b), -0.075 * (a - c), 0.65 * (a - b));
  rotateX(m, -70 * (a - c) * DEG);
  translate(m, 0, 0, -0.25 * (c - b));
}
