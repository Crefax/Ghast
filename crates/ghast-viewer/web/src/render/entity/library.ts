/// <reference lib="dom" />
/**
 * The entities of the session's version as they are drawn: every model with its joints, vertices and pose, and every
 * texture, each made when something first needs it. The data is the file `entities` and its packs
 * (shared/entity-data.ts).
 */
import type { AlphaClass } from '../../shared/data.js';
import { ENTITY_PACKS, type Draw, type EntitiesFile, type EntityLook, type EntityPack, type ModelUse, type Rule, type When } from '../../shared/entity-data.js';
import type { Batch, Mesh } from './batch.js';
import { NOTHING, player, type Player } from './clips.js';
import type { Facts } from './facts.js';
import { POSES, poseName, unknown, type Pose } from './poses/index.js';
import { Rig, VertexWriter } from './rig.js';
import type { Pixels, Sheets, Tex } from './sheets.js';

/** Blended, of the alpha classes of shared/data.ts. */
const BLENDED = 2 satisfies AlphaClass;

/** A model ready to be posed and drawn. `name`: of its pose; `still`: which moves nothing. */
export interface Model { name: string; rig: Rig; mesh: Mesh; pose: Pose; draw: Draw; still: boolean }

/** By joint of `a` the one of `b` with the same name, place and parents; null when one has none. */
export function followed(a: Rig, b: Rig): Int16Array | null {
  const out = new Int16Array(a.joints.length), places = (r: Rig): number[][] => { r.reset(); return r.joints.map((j) => [j.x, j.y, j.z, j.rx, j.ry, j.rz, j.sx, j.sy, j.sz, j.visible ? 1 : 0]); };
  const pa = places(a), pb = places(b);
  for (const j of a.joints) {
    const parent = j.parent < 0 ? -1 : out[j.parent];
    const i = b.joints.findIndex((o, k) => o.name === j.name && o.parent === parent && pa[j.index].every((v, n) => v === pb[k][n]));
    if (i < 0) return null;
    out[j.index] = i;
  }
  return out;
}

export function holds(when: When | undefined, facts: Facts): boolean {
  if (when) for (const k in when) if (facts[k] !== when[k]) return false;
  return true;
}
/** The first rule that holds. */
export const ruleFor = (rules: readonly Rule[] | undefined, facts: Facts): Rule | undefined => rules?.find((r) => holds(r.when, facts));

/** The body a rule and the age choose. */
export function bodyFor(models: Record<string, ModelUse>, rule: Rule | undefined, baby: boolean): ModelUse | undefined {
  if (rule?.model && models[rule.model]) return models[rule.model];
  return (baby ? models.baby : undefined) ?? models.adult ?? Object.values(models)[0];
}

/** An animated texture's frame at a tick. */
export function frameOf(frames: ReadonlyArray<readonly [frame: number, ticks: number]>, tick: number): number {
  let total = 0;
  for (const [, n] of frames) total += n;
  let left = ((tick % total) + total) % total;
  for (const [frame, n] of frames) { if (left < n) return frame; left -= n; }
  return frames[0][0];
}

export async function decode(bytes: BlobPart): Promise<ImageBitmap> {
  return createImageBitmap(new Blob([bytes], { type: 'image/png' }), { premultiplyAlpha: 'none', colorSpaceConversion: 'none' });
}

/** The pixels of a picture. */
export function pixelsOf(img: ImageBitmap): ImageData {
  const c = new OffscreenCanvas(img.width, img.height), ctx = c.getContext('2d', { willReadFrequently: true })!;
  ctx.drawImage(img, 0, 0);
  return ctx.getImageData(0, 0, img.width, img.height);
}

export class Library {
  private readonly models = new Map<string, Model>();
  private readonly byUse = new WeakMap<ModelUse, Model>();
  private readonly meshes = new Map<number, Mesh>();
  private readonly textures: Array<Tex | undefined> = [];
  private readonly byName = new Map<string, number>();
  private readonly packs: Array<Promise<ArrayBuffer> | undefined> = [];

  /** `load` gets a pack of the manifest. */
  constructor(readonly data: EntitiesFile, private readonly batch: Batch, readonly sheets: Sheets, private readonly load: (pack: EntityPack) => Promise<ArrayBuffer>) {
    data.textures.forEach((t, i) => this.byName.set(t.name, i));
  }

  look(type: string): EntityLook | undefined { return this.data.entities[type]; }

  model(use: ModelUse): Model {
    const known = this.byUse.get(use);
    if (known) return known;
    const key = `${use.tree} ${use.pose} ${use.draw ?? ''}`;
    let m = this.models.get(key);
    if (!m) this.models.set(key, m = this.make(use));
    this.byUse.set(use, m);
    return m;
  }

  /** The same model without its hat (villagers before 26.x: the hat of their work goes there). */
  hatless(m: Model): Model {
    const key = `hatless ${m.mesh.id} ${m.name}`;
    let out = this.models.get(key);
    if (!out) {
      const hats = ['hat', 'hat_rim'].map((n) => m.rig.joint(n));
      this.models.set(key, out = { ...m, name: `${m.name} hatless`, pose: (v) => { m.pose(v); for (const j of hats) j.visible = false; } });
    }
    return out;
  }

  /**
   * The parts of `body` that the parts of `m` lie on in every pose, by index: those of the same names at the same places,
   * moved by the same pose. Null when some have no such part.
   */
  follows(m: Model, body: Model): Int16Array | null {
    let known = this.followers.get(m);
    if (!known) this.followers.set(m, known = new Map());
    let from = known.get(body);
    if (from === undefined) known.set(body, from = m.name === body.name ? followed(m.rig, body.rig) : null);
    return from;
  }
  private readonly followers = new Map<Model, Map<Model, Int16Array | null>>();

  /** A layer by the client's name (`shield#main`). */
  layer(name: string, pose = 'static', draw?: Draw): Model | undefined {
    const tree = this.data.layers[name];
    return tree === undefined ? undefined : this.model({ tree, pose, draw });
  }

  private make(use: ModelUse): Model {
    const tree = this.data.trees[use.tree], rig = new Rig(tree), { poses, clips } = this.data;
    let mesh = this.meshes.get(use.tree);
    if (!mesh) {
      const w = new VertexWriter();
      w.tree(tree);
      this.meshes.set(use.tree, mesh = this.batch.mesh(w));
    }
    // a class has the clips of the ones it extends too
    const clipOf = (field: string): Player => {
      for (let n: string | undefined = use.pose, i = 0; n && i < 8; n = poses[n]?.base, i++) {
        const clip = clips[poses[n]?.clips?.[field] ?? ''];
        if (clip) return player(clip, rig);
      }
      return NOTHING;
    };
    const name = poseName(use.pose, poses);
    return { name: name ?? `? ${use.pose}`, rig, mesh, pose: (name ? POSES[name] : unknown)(rig, clipOf), draw: use.draw ?? 'cutout', still: name === 'static' };
  }

  // ---- textures

  texture(index: number): Tex {
    let tex = this.textures[index];
    if (!tex) {
      const t = this.data.textures[index], size = t.frames ? t.w : Math.max(t.w, t.h);
      tex = this.textures[index] = this.sheets.take(t.frames ? size : t.w, t.h);
      tex.blended = t.alpha === BLENDED;
      void this.fill(index, tex);
    }
    return tex;
  }
  named(name: string): Tex | undefined { const i = this.byName.get(name); return i === undefined ? undefined : this.texture(i); }
  indexOf(name: string): number | undefined { return this.byName.get(name); }

  /** The decoded picture of a texture (for what the page paints itself: trims, banners). */
  async picture(index: number): Promise<ImageBitmap> {
    const { pack, at, len } = this.data.textures[index];
    const bytes = await (this.packs[pack] ??= this.load(ENTITY_PACKS[pack]));
    return decode(new Uint8Array(bytes, at, len));
  }

  private async fill(index: number, tex: Tex): Promise<void> {
    const t = this.data.textures[index];
    try {
      const img: Pixels = await this.picture(index);
      const frames = t.frames ? Math.max(1, Math.floor(img.height / t.h)) : 1;
      if (frames === 1) { this.sheets.fill(tex, img); return; }
      tex.frames = [tex.layer];
      for (let i = 1; i < frames; i++) tex.frames.push(this.sheets.take(t.w, t.h).layer);
      for (let i = 0; i < frames; i++) this.sheets.fill(tex, await createImageBitmap(img, 0, i * t.h, t.w, t.h), tex.frames[i]);
    } catch (e) { console.warn(`texture ${t.name}:`, e); }
  }

  /** The texture as it is at a tick: another layer for an animated one. */
  moving(index: number, tick: number): Tex {
    const tex = this.texture(index), { frames } = this.data.textures[index];
    if (!frames || !tex.frames) return tex;
    return { ...tex, layer: tex.frames[frameOf(frames, tick)] ?? tex.layer };
  }
}
