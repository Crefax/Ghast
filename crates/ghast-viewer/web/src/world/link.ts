/// <reference lib="dom" />
/**
 * The page's side of the world worker (messages.ts): what the session says about the world goes out, meshes and all that
 * the page keeps of the world come back. Every world has a number, the epoch; answers about an earlier one are
 * dropped. While the data of the session's version is still loading, messages wait here; when it does not come for long,
 * they are dropped, and the world is asked for anew once it is there.
 */
import type { View } from '../camera.js';
import type { SectionChange, Tile, TileData, WorldInfo } from '../shared/protocol2.js';
import type { BoxMessage } from './box.js';
import type { DataSet } from './dataset.js';
import type { FromWorker, Options, ToWorker } from './messages.js';
import { HEAD, Head } from './schedule.js';
import type { ColumnData } from './store.js';

/** What the session knows of the world, in the terms of wire revision 2 (revision1.ts makes them of old recordings). */
export type WorldMessage =
  /** A world begins; columns in view in each direction. */
  | { type: 'world'; info: WorldInfo; view: number }
  | { type: 'chunk' | 'biomes'; cx: number; cz: number; deflated: boolean; body: ArrayBuffer }
  | { type: 'column'; column: ColumnData }
  | { type: 'unload'; cx: number; cz: number }
  | { type: 'changes'; changes: SectionChange[] }
  | { type: 'blocks'; list: number[] }
  | { type: 'tiles'; list: Array<{ x: number; y: number; z: number; data: TileData | null }> }
  | { type: 'done' };

/** A block entity as the worker lists it: with the server's state of its block. */
export type PlacedTile = Tile & { state: number };
export interface Heights { top: Int16Array; biomes: Uint16Array }
/** The ground by column "cx,cz"; `version` goes up with every change of it. */
export class Grounds extends Map<string, Heights> {
  version = 0;
  override set(key: string, ground: Heights): this { this.version++; return super.set(key, ground); }
  override delete(key: string): boolean { this.version++; return super.delete(key); }
  override clear(): void { this.version++; super.clear(); }
}
type Meshes = Extract<FromWorker, { type: 'meshes' }>;
export interface Answer { light: Uint8Array; states: Uint32Array }

export interface LinkSink {
  meshes(batch: Meshes): void;
  orders(list: Int32Array): void;
  links(cx: number, cz: number, links: Uint16Array, drawn: Uint8Array): void;
  drop(cx: number, cz: number): void;
  box(box: BoxMessage): void;
  /** Blocks that turned to air: x, y, z and the state before, in turn. */
  broken(list: number[]): void;
  /** The world has to come again from its beginning: too much of it came before the data was there. */
  refresh(): void;
}

/** So many messages, or bytes of columns, wait for the data of a version; a world in view has a fraction of it. */
const MOST_WAITING = 10_000, MOST_BYTES = 64 << 20;
/** (A column that is decoded, of an old recording, has no size to ask for.) */
const COLUMN_BYTES = 64 << 10;

/** The dimension's faces are shaded as in the Nether. */
export function isNether({ type, typeData }: WorldInfo): boolean {
  if (typeData?.cardinal_light !== undefined) return typeData.cardinal_light === 'nether';
  return String(typeData?.effects ?? type).endsWith('the_nether');
}

export class WorldLink {
  /** By column "cx,cz"; `tilesVersion` goes up with every change of them. */
  readonly tiles = new Map<string, PlacedTile[]>();
  tilesVersion = 0;
  readonly heights = new Grounds();
  /**
   * The blocks the entity renderer draws, by section "cx,sy,cz" (`sy` from the bottom of the world): cell `x | z << 4 | y << 8`
   * and the server's state, in turn.
   */
  readonly entityBlocks = new Map<string, Uint32Array>();
  /** Goes up when a mesh came that changes {@link entityBlocks}. */
  blocksVersion = 0;
  /** Sections meshed so far, the time that took, and the columns the worker holds. */
  stats = { meshed: 0, meshMs: 0, columns: 0 };
  /** The world that is shown; null before the first and after a reset. */
  info: WorldInfo | null = null;
  private epoch = 0;
  /** The worker has the data of the version. */
  private open = false;
  private readonly waiting: Array<[ToWorker, Transferable[]]> = [];
  private waitingBytes = 0;
  /** Too much has waited and is gone: what comes of this world is of no use any more, only the next one. */
  private lost = false;
  private family: DataSet['family'] = 'modern';
  private readonly looked = { x: NaN, y: NaN, z: NaN, bx: NaN, by: NaN, bz: NaN };

  constructor(private readonly worker: Pick<Worker, 'postMessage' | 'onmessage'>, private readonly sink: LinkSink) {
    worker.onmessage = (e) => this.receive(e.data as FromWorker);
  }

  // ---- out

  /** Another version's data is on its way: messages wait for it. */
  hold(): void { this.open = false; }

  /** The data is here; what has waited follows it. `layers`: the number of each texture on the GPU. */
  init(d: DataSet, layers: Uint16Array, options?: Options): void {
    this.family = d.family;
    this.worker.postMessage({ type: 'init', id: d.id, family: d.family, blocks: d.blocks, states: d.states, biomes: d.biomes, colormaps: d.colormaps, layers, options } satisfies ToWorker);
    this.worker.postMessage({ type: 'box', on: true } satisfies ToWorker);
    this.looked.x = NaN;
    this.open = true;
    for (const [m, transfer] of this.waiting) this.worker.postMessage(this.fitted(m), transfer);
    this.dropWaiting();
    if (this.lost) this.sink.refresh();
  }

  private post(m: ToWorker, transfer: Transferable[] = []): void {
    if (this.lost) return;
    if (this.open) { this.worker.postMessage(this.fitted(m), transfer); return; }
    this.waiting.push([m, transfer]);
    this.waitingBytes += m.type === 'chunk' || m.type === 'biomes' ? m.body.byteLength : m.type === 'column' ? COLUMN_BYTES : 0;
    if (this.waiting.length > MOST_WAITING || this.waitingBytes > MOST_BYTES) { this.dropWaiting(); this.lost = true; }
  }

  private dropWaiting(): void { this.waiting.length = 0; this.waitingBytes = 0; }

  /** The overworld's biomes had the same borders at every height in 1.16.5: known only with the data. */
  private fitted(m: ToWorker): ToWorker {
    return m.type === 'world' && this.family === 'classic' && this.info?.type.startsWith('minecraft:overworld') ? { ...m, zoomFlat: true } : m;
  }

  take(m: WorldMessage): void {
    switch (m.type) {
      case 'world': {
        const { info } = m, { minY, height, zoomSeed } = info;
        this.forget();
        this.info = info;
        // (a world whose biomes nobody named has plains everywhere)
        const biomes = info.biomes.length ? info.biomes : this.family === 'legacy' ? undefined : [{ name: 'plains' }];
        this.post({ type: 'world', epoch: this.epoch, minY, height, sky: info.hasSkyLight, view: m.view, nether: isNether(info), zoomSeed, biomes });
        break;
      }
      case 'chunk': case 'biomes': this.post(m, [m.body]); break;
      default: this.post(m);
    }
  }

  /** The world is gone. */
  reset(): void {
    this.forget();
    if (this.open) this.post({ type: 'reset', epoch: this.epoch });
  }

  private forget(): void {
    this.dropWaiting();
    this.lost = false;
    this.epoch++;
    this.tilesVersion++;
    this.info = null;
    this.tiles.clear(); this.heights.clear(); this.entityBlocks.clear();
    // (a worker that could not read its data never answers)
    for (const resolve of this.questions.values()) resolve(null);
    this.questions.clear();
  }

  /** A batch's buffer goes back; the worker waits for it. */
  recycle(words: ArrayBuffer): void { if (this.open) this.worker.postMessage({ type: 'recycle', words } satisfies ToWorker, [words]); }

  /** What the page wants meshed, what it has thrown away, and the like: only while the worker listens. */
  tell(m: Extract<ToWorker, { type: 'want' | 'forget' | 'options' }>): void { if (this.open) this.worker.postMessage(m); }

  /** Where the picture is taken from, and the middle of the box around it (box.ts). */
  look(cam: Pick<View, 'x' | 'y' | 'z'>, middle: Pick<View, 'x' | 'y' | 'z'> = cam): void {
    const l = this.looked, f = Math.floor;
    if (!this.open || (l.x === f(cam.x) && l.y === f(cam.y) && l.z === f(cam.z) && l.bx === f(middle.x) && l.by === f(middle.y) && l.bz === f(middle.z))) return;
    l.x = f(cam.x); l.y = f(cam.y); l.z = f(cam.z); l.bx = f(middle.x); l.by = f(middle.y); l.bz = f(middle.z);
    this.worker.postMessage({ type: 'camera', x: cam.x, y: cam.y, z: cam.z, box: [middle.x, middle.y, middle.z] } satisfies ToWorker);
  }

  private asked = 0;
  private readonly questions = new Map<number, (a: Answer | null) => void>();

  /** Light (sky << 4 | block) and the server's states at places, x, y, z in turn; `at` goes to the worker. Null: that world is gone, or there is none yet. */
  ask(at: Int32Array): Promise<Answer | null> {
    if (!this.open || !this.info) return Promise.resolve(null);
    const id = this.asked++;
    this.worker.postMessage({ type: 'ask', id, at } satisfies ToWorker, [at.buffer]);
    return new Promise((resolve) => { this.questions.set(id, resolve); });
  }

  // ---- in

  private receive(m: FromWorker): void {
    if (m.type === 'error') { console.error('world worker:', m.message); return; }
    if (m.type === 'answer') {
      this.questions.get(m.id)?.(m.epoch === this.epoch ? { light: m.light, states: m.states } : null);
      this.questions.delete(m.id);
      return;
    }
    if (m.epoch !== this.epoch) {
      // (also what nobody wants any more: the worker counts its buffers)
      if (m.type === 'meshes') this.recycle(m.words);
      return;
    }
    switch (m.type) {
      case 'meshes': this.entities(m); this.sink.meshes(m); break;
      case 'orders': this.sink.orders(m.list); break;
      case 'links': this.sink.links(m.cx, m.cz, m.links, m.drawn); break;
      case 'drop': {
        const column = `${m.cx},${m.cz}`;
        if (this.tiles.delete(column)) this.tilesVersion++;
        this.heights.delete(column);
        for (let sy = 0; sy < (this.info?.height ?? 0) >> 4; sy++) if (this.entityBlocks.delete(`${m.cx},${sy},${m.cz}`)) this.blocksVersion++;
        this.sink.drop(m.cx, m.cz);
        break;
      }
      case 'tiles':
        this.tilesVersion++;
        if (m.tiles.length) this.tiles.set(`${m.cx},${m.cz}`, m.tiles); else this.tiles.delete(`${m.cx},${m.cz}`);
        break;
      case 'heights': this.heights.set(`${m.cx},${m.cz}`, { top: m.top, biomes: m.biomes }); break;
      case 'box': this.sink.box(m); break;
      case 'broken': this.sink.broken(m.list); break;
      case 'stats': this.stats = { meshed: m.meshed, meshMs: m.meshMs, columns: m.columns }; break;
    }
  }

  /** The entity-drawn blocks of the batch's sections (their lists go back with the buffer). */
  private entities({ words, heads, count }: Meshes): void {
    for (let i = 0; i < count; i++) {
      const h = i * HEAD, key = `${heads[h + Head.cx]},${heads[h + Head.sy]},${heads[h + Head.cz]}`, n = heads[h + Head.entityCount];
      if (n) this.entityBlocks.set(key, new Uint32Array(words, heads[h + Head.entities] * 4, n * 2).slice());
      if (n || this.entityBlocks.delete(key)) this.blocksVersion++;
    }
  }
}
