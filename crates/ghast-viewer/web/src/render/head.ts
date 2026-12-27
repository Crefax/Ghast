/**
 * What the eyes are in: the block that covers the picture when the bot's head is inside one, and powder snow around the
 * camera. Of the blocks around the camera the page only has shapes (world/box.ts), so it asks the world's worker for
 * their states, and that only where there is a block at all. No GL.
 */
import { StateFlag, type BlocksFile, type Family, type StateTable } from '../shared/data.js';

/** The world the eyes are in (render/scene.ts): `link` knows the states of its blocks, `box` which of those near the camera have any shape. */
export interface Site {
  readonly link: { ask(at: Int32Array): Promise<{ states: Uint32Array } | null> };
  readonly box: { outlineOf(x: number, y: number, z: number): ArrayLike<unknown> };
}

interface Point { x: number; y: number; z: number }

/** Full blocks that one sees out of all the same, and what is not drawn. */
const CLEAR = /(^|_)(glass|leaves2?|grate)$|^(barrier|mangrove_roots|moving_piston|piston_extension)$/;
/** Up to 1.12.2 also these. */
const CLEAR_BEFORE = /^(beacon|piston|sticky_piston)$/;

/** What the states of a version do to eyes in them. */
export class Covers {
  constructor(private readonly blocks: BlocksFile, private readonly table: StateTable, private readonly family: Family) {}

  private name(state: number): string {
    const { blocks } = this.blocks;
    let lo = 0, hi = blocks.length - 1;
    while (lo < hi) { const mid = (lo + hi + 1) >> 1; if (blocks[mid].first <= state) lo = mid; else hi = mid - 1; }
    const b = blocks[lo];
    return b && state >= b.first && state < b.first + b.count ? b.name : '';
  }

  isSnow(state: number): boolean { return this.name(state) === 'powder_snow'; }

  /** The texture over the picture: that of the block's fragments; '' when one sees out of it. */
  textureOf(state: number): string {
    const { blocks: b, table: t } = this;
    if (state >= t.count || t.flags[state] & StateFlag.Air || !(t.flags[state] & StateFlag.FullCollision)) return '';
    const name = this.name(state);
    if (!name || CLEAR.test(name) || (this.family === 'legacy' && CLEAR_BEFORE.test(name))) return '';
    const visual = b.visuals[t.visual[state]]?.[0], ref = Array.isArray(visual) ? visual[0]?.[0] : visual, model = ref === undefined ? undefined : b.models[b.refs[ref].model];
    const texture = model?.particle ?? Object.values(model?.elements[0]?.faces ?? {})[0]?.tex;
    return texture === undefined ? '' : b.textures[texture]?.name ?? '';
  }
}

/** How far around the eyes a block covers them, blocks: from 26 on the corners of the near plane, before most of the body's width. */
const AROUND: Record<Family, readonly [side: number, up: number]> = { legacy: [0.24, 0.05], classic: [0.24, 0.05], modern: [0.06, 0.035] };
/** The same place is asked about again after so many ticks: the block may be another one. */
const AGAIN = 10;

export class Head {
  /** Texture of the block over the eyes, '' for none. */
  texture = '';
  /** The camera is in powder snow. */
  snow = false;
  private site: Site | null = null;
  private covers: Covers | null = null;
  /** The places of the last question, and when it was asked. */
  private places = '';
  private askedAt = NaN;
  private open = false;

  /** Another version's blocks, and the world. */
  use(covers: Covers | null, site: Site | null): void { this.covers = covers; this.site = site; this.forget(); }
  private forget(): void { this.texture = ''; this.snow = false; this.places = ''; this.askedAt = NaN; }

  /** Once per tick. `eyes`: those the picture is seen with, null when nothing covers them. */
  update(tick: number, camera: Point, eyes: Point | null, family: Family): void {
    const { covers, site } = this;
    if (!covers || !site || tick === this.askedAt) return;
    const at: number[] = [], add = (x: number, y: number, z: number): void => {
      const p = [Math.floor(x), Math.floor(y), Math.floor(z)];
      for (let i = 0; i < at.length; i += 3) if (at[i] === p[0] && at[i + 1] === p[1] && at[i + 2] === p[2]) return;
      at.push(...p);
    };
    add(camera.x, camera.y, camera.z);
    if (eyes) { const [side, up] = AROUND[family]; for (let i = 0; i < 8; i++) add(eyes.x + (i & 1 ? side : -side), eyes.y + (i & 2 ? up : -up), eyes.z + (i & 4 ? side : -side)); }
    let any = false;
    for (let i = 0; i < at.length; i += 3) any ||= site.box.outlineOf(at[i], at[i + 1], at[i + 2]).length > 0;
    if (!any) { this.forget(); return; }
    const places = `${eyes ? 1 : 0},${at}`;
    if (this.open || (places === this.places && tick - this.askedAt < AGAIN && tick >= this.askedAt)) return;
    this.places = places; this.askedAt = tick; this.open = true;
    void site.link.ask(Int32Array.from(at)).then((a) => {
      this.open = false;
      // (what was asked about is not around the eyes any more)
      if (!a || this.places !== places || this.covers !== covers) return;
      this.snow = covers.isSnow(a.states[0]);
      this.texture = '';
      if (eyes) for (const s of a.states) if ((this.texture = covers.textureOf(s))) break;
    });
  }
}
