/**
 * The world worker without the worker: takes the page's messages (messages.ts), keeps the columns, their light and
 * what follows from them up to date, and sends meshes. worker.ts gives it a real port; the tests drive it as it is.
 */
import { StateFlag, type Biome } from '../shared/data.js';
import { decodeBiomes, decodeColumn2 } from '../shared/protocol2.js';
import { BoxFacts, BOX_X, BOX_Y, BOX_Z, fillBox } from './box.js';
import { biomeData, columnData } from './columns.js';
import { connect } from './connectivity.js';
import { Legacy18 } from './legacy18.js';
import { Light, Touched } from './light.js';
import { Mesher, NETHER_SHADES, SHADES } from './mesher.js';
import type { FromWorker, Options, ToWorker } from './messages.js';
import { Pad } from './pad.js';
import { Schedule, type Batch } from './schedule.js';
import { AIR, readStateTable, States } from './states.js';
import { cellOf, Has, Store, type ColumnData } from './store.js';
import { BiomeColors, biomesById, Tints } from './tint.js';

type Message<T extends FromWorker['type']> = Omit<Extract<FromWorker, { type: T }>, 'epoch'>;
type Outgoing = { [T in FromWorker['type']]: Message<T> }[FromWorker['type']];

/** Meshing goes on for this long before the worker looks at its messages again. */
const SLICE_MS = 8;
/** Without a new column for this long the rim is drawn, whether the server said so or not. */
const RIM_MS = 1000;
/** The box around the camera follows changes after this time, all of them at once. */
const BOX_MS = 100;
/** A column that comes again with no more changes than this is edited instead of replaced. */
const FEW_CHANGES = 512;

/** What depends on the version's data. */
interface World {
  states: States; store: Store; touched: Touched; light: Light; tints: Tints; mesher: Mesher; schedule: Schedule;
  legacy: Legacy18 | null; box: BoxFacts; biomes: Biome[]; colormaps: Uint8Array;
}

export interface Host {
  post(message: FromWorker, transfer: Transferable[]): void;
  /** Runs `task` after the messages that are waiting. */
  later(task: () => void): void;
  /** Runs `task` after `ms`; returns how to call it off. */
  after(ms: number, task: () => void): () => void;
}

export class Engine {
  private world: World | null = null;
  private epoch = 0;
  /** What the page has chosen; the rest is the version's default. */
  private readonly options: Options = {};
  private readonly camera = { x: 0, y: 64, z: 0 };
  private boxOn = false;
  private boxTimer: (() => void) | null = null;
  /** The middle the box should have, and that of the last one sent. */
  private readonly middle = { x: 0, y: 64, z: 0 };
  private readonly boxAt = { x: Infinity, y: 0, z: 0 };
  private rimTimer: (() => void) | null = null;
  private pumping = false;
  private meshMs = 0;
  private quiet = true;
  /** Messages are taken one after the other, also when one has to wait for its body to be inflated. */
  private chain: Promise<void> = Promise.resolve();

  constructor(private readonly host: Host) {}

  receive(m: ToWorker): Promise<void> {
    this.chain = this.chain.then(() => this.handle(m)).catch((e: unknown) => this.post({ type: 'error', message: String((e as Error)?.stack ?? e) }));
    return this.chain;
  }

  private post(message: Outgoing, transfer: Transferable[] = []): void { this.host.post({ ...message, epoch: this.epoch } as FromWorker, transfer); }

  private async handle(m: ToWorker): Promise<void> {
    if (m.type === 'init') { this.init(m); return; }
    if (m.type === 'box') { this.boxOn = m.on; this.boxSoon(0); return; }
    if (m.type === 'camera') {
      Object.assign(this.camera, { x: m.x, y: m.y, z: m.z });
      [this.middle.x, this.middle.y, this.middle.z] = m.box ?? [m.x, m.y, m.z];
    }
    if (m.type === 'options') Object.assign(this.options, m.options);
    const w = this.world;
    if (!w) return;
    switch (m.type) {
      case 'options': this.applyOptions(w); break;
      case 'world':
        this.epoch = m.epoch;
        w.store.configure({ minY: m.minY, rows: m.height >> 4, sky: m.sky, zoomSeed: m.zoomSeed, zoomFlat: m.zoomFlat }, m.view);
        w.mesher.setShades(m.nether && w.states.rules.family !== 'legacy' ? NETHER_SHADES : SHADES);
        w.tints.setColors(new BiomeColors(biomesById(w.biomes, m.biomes), w.colormaps, w.legacy !== null));
        this.forget(w);
        break;
      case 'reset': {
        this.epoch = m.epoch;
        const { minY, rows, sky, zoom, size } = w.store;
        w.store.configure({ minY, rows, sky }, (size >> 1) - 2);
        w.store.zoom = zoom;
        this.forget(w);
        break;
      }
      case 'chunk': this.column(w, columnData(decodeColumn2(m.cx, m.cz, await body(m)), w.store.minY)); break;
      case 'column': this.column(w, m.column); break;
      case 'biomes': {
        const slot = w.store.column(m.cx, m.cz), biomes = biomeData(decodeBiomes(await body(m)));
        if (slot < 0) break;
        this.biomes(w, slot, biomes);
        this.heights(w, slot);
        break;
      }
      case 'unload': this.unload(w, m.cx, m.cz); break;
      case 'changes': {
        const list: number[] = [];
        for (const c of m.changes) for (let i = 0; i < c.at.length; i++) list.push(c.cx * 16 + (c.at[i] & 15), c.sy * 16 + (c.at[i] >> 8), c.cz * 16 + (c.at[i] >> 4 & 15), c.states[i]);
        this.blocks(w, list);
        break;
      }
      case 'blocks': this.blocks(w, m.list); break;
      case 'tiles': this.tiles(w, m.list); break;
      case 'done': w.schedule.openRim(); break;
      case 'camera': {
        const list = w.schedule.look(m.x, m.y, m.z);
        if (list) this.post({ type: 'orders', list }, [list.buffer]);
        const { middle: a, boxAt: b } = this;
        if (Math.abs(a.x - b.x) > 4 || Math.abs(a.y - b.y) > 4 || Math.abs(a.z - b.z) > 4) this.boxSoon(0);
        break;
      }
      case 'want': w.schedule.setWant(m.cx, m.cz, m.width, m.data); break;
      case 'forget': w.schedule.forget(m.list); break;
      case 'recycle': w.schedule.recycle(m.words); break;
      case 'ask': this.answer(w, m.id, m.at); break;
    }
    this.pump();
  }

  private init(m: Extract<ToWorker, { type: 'init' }>): void {
    const states = new States(m.blocks, readStateTable(m.states), m.id, m.family, m.layers), store = new Store(states);
    const legacy = m.family === 'legacy' ? new Legacy18(states, !m.id.startsWith('1.8')) : null, colormaps = new Uint8Array(m.colormaps);
    const touched = new Touched(store), tints = new Tints(store, new BiomeColors(biomesById(m.biomes), colormaps, legacy !== null)), mesher = new Mesher(states, tints, legacy);
    const schedule = new Schedule(store, mesher, new Pad(states));
    this.world = { states, store, touched, light: new Light(store, touched), tints, mesher, schedule, legacy, box: new BoxFacts(states), biomes: m.biomes, colormaps };
    Object.assign(this.options, m.options);
    store.onRenumber = moved => schedule.renumber(moved);
    store.onEvict = (cx, cz) => this.dropped(cx, cz);
    store.configure({ minY: 0, rows: 16, sky: true }, 8);
    schedule.reset();
    schedule.look(this.camera.x, this.camera.y, this.camera.z);
    this.applyOptions(this.world);
    this.post({ type: 'ready' });
  }

  private applyOptions(w: World): void {
    const { smooth = true, fancyLeaves = true, blend = w.legacy ? 1 : 2 } = this.options;
    w.mesher.options.smooth = smooth;
    w.states.setLeaves(fancyLeaves);
    w.tints.setRadius(blend);
    w.schedule.everything();
  }

  /** A new world: the store is empty, and nothing that was under way is sent any more. */
  private forget(w: World): void {
    w.touched.clear();
    w.tints.forget();
    w.schedule.reset();
    this.boxAt.x = Infinity;
    this.quiet = true;
    this.rimTimer?.();
    this.rimTimer = null;
    this.post({ type: 'reset' });
  }

  // ---- columns ------------------------------------------------------------------------------------------------

  private column(w: World, data: ColumnData): void {
    const { store, light, schedule } = w, old = store.column(data.cx, data.cz);
    if (old >= 0) {
      const few = this.changesTo(w, old, data);
      if (few) {
        this.biomes(w, old, data.biomes);
        this.blocks(w, few);
        // (what is not in the new column is gone, also when its block is the same)
        const tiles = new Map<string, { x: number; y: number; z: number; data: ColumnTile | null }>();
        for (const { x, y, z } of store.tiles[old]?.values() ?? []) tiles.set(`${x},${y},${z}`, { x, y, z, data: null });
        for (const t of data.tiles ?? []) tiles.set(`${t.x},${t.y},${t.z}`, t);
        this.tiles(w, [...tiles.values()]);
        this.heights(w, old);
        return;
      }
      light.withdraw(old);
    }
    const slot = store.load(data);
    this.pots(w, slot);
    light.add(slot);
    for (let sy = 0; sy < store.rows; sy++) connect(store, slot * store.rows + sy);
    schedule.loaded(slot);
    // light that reached beyond the column: what is drawn there is drawn again anyway
    w.touched.drain(() => {});
    w.tints.forget();
    this.links(w, slot);
    if (old >= 0 || store.tiles[slot]) this.sendTiles(w, slot);
    this.heights(w, slot);
    this.boxIfNear(data.cx * 16 + 8, data.cz * 16 + 8, 8);
    this.rimTimer?.();
    this.rimTimer = this.host.after(RIM_MS, () => { this.rimTimer = null; w.schedule.openRim(); this.pump(); });
  }

  /** Other biomes for a column: its colours change, and those of the columns around, into which they blend. */
  private biomes({ store, tints, schedule }: World, slot: number, biomes: ColumnData['biomes']): void {
    if (store.hasBiomes(slot, biomes)) return;
    store.setBiomes(slot, biomes);
    tints.forget();
    for (let dz = -1; dz <= 1; dz++) for (let dx = -1; dx <= 1; dx++) { const s = store.column(store.cx[slot] + dx, store.cz[slot] + dz); if (s >= 0) schedule.again(s); }
  }

  /** The blocks in which a column that comes again differs from the one that is here, or null when they are many. */
  private changesTo(w: World, slot: number, data: ColumnData): number[] | null {
    const { store, states } = w, out: number[] = [];
    for (let sy = 0; sy < store.rows; sy++) {
      const s = slot * store.rows + sy, d = data.sections[sy], have = store.palette[s], cells = store.cells[s];
      const palette = d ? Array.from(d.palette) : [0], next = d?.cells;
      if (!next && store.isUniform(s) && states.native[have[0]] === palette[0]) continue;
      for (let c = 0; c < 4096; c++) {
        const n = palette[next ? next[c] : 0];
        if (states.native[have[cells[c]]] === n) continue;
        if (out.length === FEW_CHANGES * 4) return null;
        out.push(data.cx * 16 + (c & 15), store.minY + sy * 16 + (c >> 8), data.cz * 16 + (c >> 4 & 15), n);
      }
    }
    return out;
  }

  private unload(w: World, cx: number, cz: number): void {
    const slot = w.store.column(cx, cz);
    if (slot < 0) return;
    w.schedule.unloaded(slot);
    w.store.unload(cx, cz);
    w.tints.forget();
    this.dropped(cx, cz);
  }

  private dropped(cx: number, cz: number): void { this.post({ type: 'drop', cx, cz }); }

  private links(w: World, slot: number): void {
    const { rows, links, has, cx, cz } = w.store, at = slot * rows;
    const l = links.slice(at, at + rows), drawn = has.slice(at, at + rows).map(h => h & Has.Drawn);
    this.post({ type: 'links', cx: cx[slot], cz: cz[slot], links: l, drawn }, [l.buffer, drawn.buffer]);
  }

  private heights(w: World, slot: number): void {
    const { store } = w, cx = store.cx[slot], cz = store.cz[slot], top = store.top.slice(slot * 256, slot * 256 + 256), biomes = new Uint16Array(256);
    for (let i = 0; i < 256; i++) biomes[i] = store.biomeAt(cx * 16 + (i & 15), top[i] - store.minY, cz * 16 + (i >> 4));
    this.post({ type: 'heights', cx, cz, top, biomes }, [top.buffer, biomes.buffer]);
  }

  // ---- edits ------------------------------------------------------------------------------------------------------

  private blocks(w: World, list: ArrayLike<number>): void {
    const { store, states, touched } = w, opened = new Set<number>(), columns = new Set<number>(), tops = new Set<number>(), tiles = new Set<number>(), broken: number[] = [], { behind } = w.schedule;
    let near = false;
    for (let i = 0; i + 3 < list.length; i += 4) {
      const x = list[i], y = list[i + 1], z = list[i + 2], s = store.section(x, y, z);
      if (s < 0) continue;
      const cell = cellOf(x, y - store.minY, z), state = states.id(list[i + 3]), slot = Math.floor(s / store.rows), had = store.has[s], before = store.set(s, cell, state);
      if (before === state) continue;
      if ((had ^ store.has[s]) & Has.Drawn) columns.add(slot);
      // a changed block has lost what its block entity knew; what the new one knows comes after
      if (store.setTile(x, y, z, null)) tiles.add(slot);
      touched.mark(s, cell);
      w.light.change(s, cell, before, state);
      if ((states.flags[before] ^ states.flags[state]) & StateFlag.Opaque) opened.add(s);
      if (store.updateTop(slot, x, y, z)) tops.add(slot);
      if (state === AIR && !states.info(before)?.fluid && !/(^|_)fire$/.test(states.info(before)?.name ?? '')) broken.push(x, y, z, states.native[before]);
      near ||= this.inBox(x, y, z);
    }
    this.sendEdit(w, opened, columns);
    for (const slot of tops) this.heights(w, slot);
    for (const slot of tiles) this.sendTiles(w, slot);
    // a burst of them (an explosion, a big change) breaks quietly, and so does what the page will only see later
    if (this.boxOn && broken.length && broken.length <= 16 && !behind) this.post({ type: 'broken', list: broken });
    if (near) this.boxSoon(BOX_MS);
  }

  /** The sections an edit touched, on the screen in one go. `opened`: sections that gained or lost opaque blocks; `columns`: with news for `links`. */
  private sendEdit(w: World, opened: Iterable<number> = [], columns = new Set<number>()): void {
    const { store } = w, dirty = new Set<number>();
    for (const s of opened) { const before = store.links[s]; if (connect(store, s) !== before) columns.add(Math.floor(s / store.rows)); }
    w.touched.drain(s => dirty.add(s));
    for (const slot of columns) this.links(w, slot);
    const t = performance.now(), batch = w.schedule.edited(dirty);
    this.meshMs += performance.now() - t;
    this.send(batch);
  }

  // ---- block entities ----------------------------------------------------------------------------------------------

  private tiles(w: World, list: Array<{ x: number; y: number; z: number; data: ColumnTile | null }>): void {
    const slots = new Set<number>();
    for (const t of list) {
      if (!w.store.setTile(t.x, t.y, t.z, t.data)) continue;
      slots.add(w.store.column(t.x >> 4, t.z >> 4));
      this.pot(w, t.x, t.y, t.z, t.data);
    }
    this.sendEdit(w);
    for (const slot of slots) this.sendTiles(w, slot);
  }

  private pots(w: World, slot: number): void {
    if (w.legacy) for (const t of w.store.tiles[slot]?.values() ?? []) this.pot(w, t.x, t.y, t.z, t.data);
  }

  /** Before 1.13 only the block entity knows what stands in a flower pot: it becomes a state of its own. */
  private pot(w: World, x: number, y: number, z: number, data: ColumnTile | null): void {
    if (!w.legacy || (data && data.kind !== 'pot')) return;
    const s = w.store.section(x, y, z), cell = cellOf(x, y - w.store.minY, z);
    if (s < 0) return;
    const now = w.store.palette[s][w.store.cells[s][cell]], empty = w.states.id(w.states.native[now]);
    const state = data ? w.legacy.pot(empty, data.contents) : empty;
    if (w.store.set(s, cell, state) !== state) w.touched.mark(s, cell);
  }

  private sendTiles(w: World, slot: number): void {
    const { store, states } = w, list = [...store.tiles[slot]?.values() ?? []];
    this.post({ type: 'tiles', cx: store.cx[slot], cz: store.cz[slot], tiles: list.map(t => ({ ...t, state: states.native[store.state(t.x, t.y, t.z)] })) });
  }

  // ---- questions --------------------------------------------------------------------------------------------------------

  private answer(w: World, id: number, at: Int32Array): void {
    const n = at.length / 3, light = new Uint8Array(n), states = new Uint32Array(n);
    for (let i = 0; i < n; i++) {
      light[i] = w.store.lightAt(at[i * 3], at[i * 3 + 1], at[i * 3 + 2]);
      states[i] = w.states.native[w.store.state(at[i * 3], at[i * 3 + 1], at[i * 3 + 2])];
    }
    this.post({ type: 'answer', id, light, states }, [light.buffer, states.buffer]);
  }

  private inBox(x: number, y: number, z: number, more = 0): boolean {
    const b = this.middle;
    return Math.abs(x - b.x) <= BOX_X / 2 + more && Math.abs(z - b.z) <= BOX_Z / 2 + more && (more > 0 || Math.abs(y - b.y) <= BOX_Y / 2 + 2);
  }
  private boxIfNear(x: number, z: number, more: number): void { if (this.inBox(x, 0, z, more)) this.boxSoon(BOX_MS); }

  /** Sends the box after `ms`; what changes until then goes with it. */
  private boxSoon(ms: number): void {
    if (!this.boxOn || (this.boxTimer && ms)) return;
    this.boxTimer?.();
    this.boxTimer = this.host.after(ms, () => {
      this.boxTimer = null;
      const w = this.world;
      if (!w || !this.boxOn) return;
      Object.assign(this.boxAt, this.middle);
      const box = fillBox(w.store, w.box, this.middle.x, this.middle.y, this.middle.z);
      this.post(box, [box.light.buffer, box.shape.buffer, box.outline.buffer, box.camera.buffer, box.shifts.buffer, box.states.buffer]);
    });
  }

  // ---- meshing ------------------------------------------------------------------------------------------------------------

  /** Meshes in slices as long as there is something to do and a buffer to put it in. */
  private pump(): void {
    if (this.pumping || !this.world?.schedule.busy) return;
    this.pumping = true;
    this.quiet = false;
    this.host.later(() => {
      this.pumping = false;
      const w = this.world;
      if (!w) return;
      const t = performance.now();
      try { this.send(w.schedule.batch(SLICE_MS)); } catch (e) { this.post({ type: 'error', message: String((e as Error)?.stack ?? e) }); }
      this.meshMs += performance.now() - t;
      this.pump();
      if (!this.pumping && !this.quiet) {
        this.quiet = true;
        this.post({ type: 'stats', columns: w.store.columns, meshed: w.schedule.meshes, meshMs: Math.round(this.meshMs) });
      }
    });
  }

  private send(batch: Batch | null): void { if (batch) this.post({ type: 'meshes', ...batch }, [batch.words, batch.heads.buffer]); }
}

type ColumnTile = NonNullable<ColumnData['tiles']>[number]['data'];

async function body(m: { deflated: boolean; body: ArrayBuffer | Uint8Array }): Promise<Uint8Array> {
  const bytes = m.body instanceof Uint8Array ? m.body : new Uint8Array(m.body);
  if (!m.deflated) return bytes;
  const stream = new Blob([bytes as BlobPart]).stream().pipeThrough(new DecompressionStream('deflate-raw'));
  return new Uint8Array(await new Response(stream).arrayBuffer());
}
