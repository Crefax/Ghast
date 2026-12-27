/**
 * Draws everything that is a model with a pose: living things, armour stands. What each is made of says its outfit
 * (outfit.ts); what it holds or carries is drawn by `Hands`.
 */
import type { Draw } from '../../shared/entity-data.js';
import { GLINT, WHITE, rgba, type Batch } from './batch.js';
import type { Being } from './being.js';
import type { Library, Model } from './library.js';
import { copy, mat34, translate } from './m34.js';
import { Wardrobe, type Layer, type Outfit } from './outfit.js';
import { place } from './place.js';
import { M34, type Mat34, type Rig } from './rig.js';
import type { Tex } from './sheets.js';
import type { Skins } from './skinsheet.js';
import type { Trimmings } from './trimmings.js';
import type { View } from './view.js';

/** A body just drawn: where its parts are, for what it carries. */
export interface Drawn { being: Being; view: View; rig: Rig; base: number; batch: Batch; world: Mat34 }
/** Draws what a body holds, wears on its head or carries: `kind` as in shared/entity-data.ts `Extra`. */
export interface Hands { extra(kind: string, d: Drawn): void }

/** The red of a hurt one, and the white flash of a creeper about to burst. */
const HURT = rgba(0xff0000, 0.3);
const flash = (k: number): number => rgba(0xffffff, k * 0.75);
const grey = (k: number): number => { const v = Math.round(k * 255); return rgba(v << 16 | v << 8 | v); };

export class Bodies {
  hands: Hands | null = null;
  readonly wardrobe: Wardrobe;
  private readonly world = mat34();
  private readonly behind = mat34();
  private readonly drawn: Drawn;

  constructor(private readonly lib: Library, private readonly batch: Batch, skins: Skins, trims: Trimmings) {
    this.wardrobe = new Wardrobe(lib, skins, trims);
    this.drawn = { being: null as unknown as Being, view: null as unknown as View, rig: null as unknown as Rig, base: 0, batch, world: this.world };
  }

  /**
   * Draws it with its feet at a place against the camera; false when nobody knows its shape. `outer`: the place is in the
   * space of this matrix (in a spawner).
   */
  draw(b: Being, pt: number, x: number, y: number, z: number, outer?: Mat34): boolean {
    const outfit = b.outfit ??= this.wardrobe.outfit(b) ?? null;
    if (!outfit) return false;
    const { batch, world } = this, { body, layers, hands } = outfit, v = b.at(pt);
    batch.block = b.burning ? 15 : Math.max(b.block, b.look!.glow ?? 0); batch.sky = b.sky;
    batch.far = outer ? outer[3] ** 2 + outer[7] ** 2 + outer[11] ** 2 : x * x + y * y + z * z;
    const red = b.hurt > 0 || (b.death > 0 && b.kin !== 'ender_dragon') ? HURT : b.kin === 'creeper' && Math.floor(v.swell * 10) % 2 ? flash(Math.max(0.5, Math.min(1, v.swell))) : 0;
    body.rig.reset();
    body.pose(v);
    const base = batch.pose(body.rig, place(world, b, v, x, y, z, outer)), seen = !b.invisible;
    if (seen) {
      batch.tint = this.tint(b, v, outfit); batch.overlay = red; batch.glint = GLINT.NONE;
      this.put(body, base, outfit.tex, b, body.draw, 0);
    }
    if (!v.spectator) for (const l of layers) if (seen || l.always) this.layer(l, b, v, body, base, l.hurts ? red : 0);
    batch.tint = WHITE; batch.overlay = 0; batch.glint = GLINT.NONE;
    if (hands.length && this.hands && !v.spectator) {
      const d = this.drawn;
      d.being = b; d.view = v; d.rig = body.rig; d.base = base;
      for (const kind of hands) this.hands.extra(kind, d);
    }
    return true;
  }

  private tint(b: Being, v: View, outfit: Outfit): number {
    if (v.wetShade < 1) return grey(v.wetShade);
    if (b.kin === 'ender_dragon' && b.death > 0) return rgba(0xffffff, Math.max(0, 1 - (b.death + v.age % 1) / 200));
    return outfit.tint;
  }

  private put(m: Model, base: number, tex: Layer['tex'], b: Being, draw: Draw, order: number): void {
    const t: Tex | null | undefined = typeof tex === 'number' ? this.lib.moving(tex, b.ticks) : tex();
    if (t) this.batch.put(m.mesh, base, t, draw, order);
  }

  private layer(l: Layer, b: Being, v: View, body: Model, base: number, red: number): void {
    const { batch, world, behind } = this;
    batch.tint = l.tint; batch.overlay = red; batch.glint = l.glint ? GLINT.ARMOUR : GLINT.NONE; batch.shiftU = batch.shiftV = 0;
    if (l.live && !l.live(b, v, batch)) return;
    if (l.model) {
      let at = world;
      switch (l.at) {
        case 'wings': at = translate(copy(behind, world), 0, 0, 2); break;
        // over a chestplate it hangs a little higher and further back
        case 'cape over armour': at = translate(copy(behind, world), 0, -0.85, 1.1); break;
      }
      if (l.at.startsWith('cape') && l.model.still) hang(at === world ? at = copy(behind, world) : at, v);
      base = this.pose(l.model, body, base, v, at, l.at === 'body');
    }
    this.put(l.model ?? body, base, l.tex, b, l.draw, l.order);
    batch.shiftU = batch.shiftV = 0;
  }

  /** The matrices of a layer's model: the body's own where its parts lie at the same places, else posed anew. */
  private pose(m: Model, body: Model, base: number, v: View, world: Mat34, same: boolean): number {
    const { batch } = this, from = same ? this.lib.follows(m, body) : null;
    if (!from) { m.rig.reset(); m.pose(v); return batch.pose(m.rig, world); }
    const at = batch.room(from.length), { matrices: all } = batch;
    for (let i = 0; i < from.length; i++) {
      const s = (base + from[i]) * M34, d = (at + i) * M34;
      for (let k = 0; k < M34; k++) all[d + k] = all[s + k];
    }
    return at;
  }
}

/** Before 26.x the cape is a model of its own: two pixels behind the neck, turned round, swinging with the way. */
function hang(m: Mat34, v: View): void {
  const deg = Math.PI / 180, back = (6 + v.capeLean / 2 + v.capeFlap + (v.crouching ? 25 : 0)) * deg, side = v.capeSide / 2 * deg, a = Math.PI - side;
  translate(m, 0, 0, 2);
  const cx = Math.cos(back), sx = Math.sin(back), cz = Math.cos(side), sz = Math.sin(side), cy = Math.cos(a), sy = Math.sin(a);
  // Rx(back) · Rz(side) · Ry(180° - side)
  const r = [cz * cy, -sz, cz * sy, cx * sz * cy + sx * sy, cx * cz, cx * sz * sy - sx * cy, sx * sz * cy - cx * sy, sx * cz, sx * sz * sy + cx * cy];
  for (let i = 0; i < 12; i += 4) {
    const x = m[i], y = m[i + 1], z = m[i + 2];
    m[i] = x * r[0] + y * r[3] + z * r[6]; m[i + 1] = x * r[1] + y * r[4] + z * r[7]; m[i + 2] = x * r[2] + y * r[5] + z * r[8];
  }
}
