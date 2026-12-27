/// <reference lib="dom" />
/**
 * The world in the picture: loads the data of the session's version, feeds the world worker (world/link.ts) and draws what
 * it meshes (terrain.ts). There is one for the whole page; its terrain and textures are made anew when the session
 * turns out to be of another version.
 */
import type { AssetRef, BlocksFile } from '../shared/data.js';
import type { View } from '../camera.js';
import { WorldBox, type BoxMessage } from '../world/box.js';
import { NoData, loadDataSet, type DataSet } from '../world/dataset.js';
import { WorldLink, type WorldMessage } from '../world/link.js';
import type { Options } from '../world/messages.js';
import { BlockTextures } from './blocktextures.js';
import type { Device } from './device.js';
import type { Frame, Renderer } from './frame.js';
import { Lightmap } from './lightmap.js';
import { Terrain } from './terrain.js';
import { Visibility } from './visibility.js';

/** Asked again this long after the server said that it has no data, ms. */
const AGAIN_MS = 15_000;

export interface SceneOptions {
  /** Passes left out, and the visibility graph off (debugging). */
  skip: ReadonlySet<string>;
  graph: boolean;
  /** Something the viewer should read while there is no picture; '' when that is over. */
  notice(text: string): void;
  /** Another version's data is in use. */
  loaded?(data: DataSet, scene: WorldScene): void;
  box?(box: BoxMessage): void;
  broken?(list: number[]): void;
  /** The session has to send the world again (link.ts): a new connection does that. */
  refresh?(): void;
}

export class WorldScene implements Renderer {
  readonly link: WorldLink;
  readonly lightmap: Lightmap;
  readonly visibility = new Visibility();
  /** Blocks near the bot or the camera: light, shapes, outlines, rays (world/box.ts). */
  box = new WorldBox([]);
  blocks: BlocksFile | null = null;
  textures: BlockTextures | null = null;
  /** What was chosen for the meshes and the textures (ui/quality.ts): a new version's begin with it. */
  readonly chosen: { world: Options; mipmaps: boolean } = { world: {}, mipmaps: true };
  private terrain: Terrain | null = null;
  /** The set that is loaded or on its way. */
  private set = '';
  private retry = 0;

  constructor(private device: Device, worker: Worker, private readonly options: SceneOptions) {
    this.lightmap = new Lightmap(device.gl);
    this.visibility.graph = options.graph;
    this.link = new WorldLink(worker, {
      meshes: (m) => { if (this.terrain) this.terrain.meshes(m); else this.link.recycle(m.words); },
      orders: (list) => this.terrain?.orders(list),
      links: (cx, cz, links, drawn) => this.visibility.links(cx, cz, links, drawn),
      drop: (cx, cz) => this.terrain?.drop(cx, cz),
      box: (m) => { this.box.set(m); options.box?.(m); },
      broken: (list) => options.broken?.(list),
      refresh: () => options.refresh?.(),
    });
  }

  // ---- the session

  /** The files to draw the session with. The world waits for them. */
  use(ref: AssetRef): void {
    if (ref.manifest === this.set) return;
    this.set = ref.manifest;
    this.link.hold();
    clearTimeout(this.retry);
    this.options.notice(`Loading the blocks of ${ref.id}…`);
    void this.load(ref);
  }

  private async load(ref: AssetRef): Promise<void> {
    try {
      const data = await loadDataSet(ref);
      if (this.set !== ref.manifest) return; // the session has moved on
      this.start(data);
      this.options.notice('');
      this.options.loaded?.(data, this);
    } catch (e) {
      if (this.set !== ref.manifest) return;
      const why = (e as Error).message;
      console.error('data set:', e);
      this.options.notice(e instanceof NoData ? `There is nothing to draw ${ref.id} with: ${why}` : `The blocks of ${ref.id} could not be loaded: ${why}`);
      this.retry = window.setTimeout(() => { if (this.set === ref.manifest) void this.load(ref); }, AGAIN_MS);
    }
  }

  private start(data: DataSet): void {
    this.terrain?.dispose();
    this.textures?.dispose();
    this.blocks = data.blocks;
    this.box = new WorldBox(data.blocks.shapes);
    this.textures = new BlockTextures(this.device, data.blocks.textures, data.pack);
    this.terrain = new Terrain(this.device, this.textures, this.lightmap, this.visibility, { opaqueAt: (x, y, z) => this.box.opaqueAt(x, y, z) }, {
      skip: this.options.skip, recycle: (words) => this.link.recycle(words), want: (w) => this.link.tell(w), forget: (list) => this.link.tell({ type: 'forget', list }), again: () => this.link.tell({ type: 'options', options: {} }),
    });
    this.shape();
    this.link.init(data, this.textures.layers, this.chosen.world);
    this.limit();
    this.textures.mipmaps(this.chosen.mipmaps);
  }

  /** What was chosen has changed: `world` has only what is another now. */
  choose(world: Options, mipmaps: boolean): void {
    Object.assign(this.chosen.world, world);
    this.chosen.mipmaps = mipmaps;
    this.textures?.mipmaps(mipmaps);
    if (Object.keys(world).length) this.link.tell({ type: 'options', options: world });
  }

  /** The bottom and the height of the world. */
  private shape(): void {
    const { info } = this.link;
    if (info) this.terrain?.configure(info.minY, info.height >> 4);
  }

  take(m: WorldMessage): void {
    this.link.take(m);
    if (m.type === 'world') { this.box.set(null); this.shape(); this.limit(); }
  }

  /** With a view distance of one's own nothing is meshed before the page says what it wants: else all columns are, that come before the first picture. */
  private limit(): void {
    if (Number.isFinite(this.visibility.farthest)) this.link.tell({ type: 'want', cx: 0, cz: 0, width: 0, data: new Uint8Array(0) });
  }

  /** The world is gone. */
  reset(): void {
    this.link.reset();
    this.box.set(null);
    this.terrain?.clear();
  }

  // ---- the picture

  /** How far a line gets before a block stops the camera (camera.ts). */
  readonly clear = (x: number, y: number, z: number, dx: number, dy: number, dz: number, reach: number): number => this.box.cast(x, y, z, dx, dy, dz, reach, true)?.t ?? reach;

  /** `middle`: where the box of blocks around is needed: at the bot's eye when the camera circles it. */
  look(cam: View, middle: View = cam): void { this.link.look(cam, middle); }

  prepare(f: Frame): void { if (this.terrain) this.terrain.prepare(f); else { this.lightmap.update(f); f.visible.count = 0; } }
  /** The blocks to draw for another frame than the one of {@link prepare}: a second, small picture, and then that one again. */
  glance(f: Frame): void { this.terrain?.glance(f); }
  draw(f: Frame): void { this.terrain?.draw(f); }
  drawTranslucent(f: Frame): void { this.terrain?.drawTranslucent(f); }

  // ---- for the statistics

  get count(): number { return this.terrain?.count ?? 0; }
  get drawn(): number { return this.terrain?.drawn ?? 0; }
  get quads(): number { return this.terrain?.quads ?? 0; }
  get sections(): number { return this.terrain?.sections ?? 0; }
  get gpuBytes(): number { return this.terrain?.gpuBytes ?? 0; }
  get uploadsAt(): number { return this.terrain?.uploadsAt ?? 0; }

  dispose(): void { this.terrain?.dispose(); this.textures?.dispose(); this.lightmap.dispose(); }
  restore(): void { this.device = this.device.again(); if (this.terrain) this.terrain.restore(); else this.lightmap.restore(this.device.gl); }
}
