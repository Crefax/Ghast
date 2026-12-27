/// <reference lib="dom" />
/**
 * The particles of the page: puts together what makes them (events.ts: what happens, beings.ts: entities, ambient.ts:
 * the world by itself), what they are (kinds.ts, matter.ts, sprites.ts, system.ts) and what draws them (renderer.ts).
 * All of it goes by the files of the session's version; until they are there, there are none.
 */
import { Ticker } from '../../clock.js';
import { insist } from '../../insist.js';
import { forward } from '../../math.js';
import type { Crack } from '../../session.js';
import type { AssetManifest } from '../../shared/data.js';
import type { ParticlesFile } from '../../shared/gui-data.js';
import { FX_EVENT, S, type ExplosionMsg, type ParticleMsg, type Reader } from '../../shared/protocol.js';
import { S2, readBlast, readBlockEvents, readParticles2, readWorldEvents } from '../../shared/protocol2.js';
import { UiAssets, browserLoader } from '../../ui/assets.js';
import type { WorldBox } from '../../world/box.js';
import type { DataSet } from '../../world/dataset.js';
import type { WorldLink } from '../../world/link.js';
import type { BlockTextures } from '../blocktextures.js';
import { BlockFacts } from '../entity/blockfacts.js';
import { eraOf } from '../entity/scene.js';
import type { Frame, Renderer } from '../frame.js';
import type { Precipitation } from '../weather.js';
import { Ambient } from './ambient.js';
import { Beings, type People } from './beings.js';
import { Events } from './events.js';
import { Matter } from './matter.js';
import { ParticleRenderer } from './renderer.js';
import { Sprites } from './sprites.js';
import { ParticleSystem } from './system.js';

/** What the particles need of the page around them. */
export interface Around {
  /** The world and the blocks around the camera. */
  scene: { readonly link: WorldLink; readonly box: WorldBox };
  /** The entities. */
  people(): People | null;
  session: {
    /** Blocks that are being broken. */
    readonly cracks: readonly Crack[];
    /** The client tick the bot last swung its arm in. */
    readonly swungAt: number;
    readonly revision: 1 | 2;
  };
  /** What falls on the ground of a block column. */
  climates(): { precipitation(biome: number, x: number, y: number, z: number): Precipitation };
}

/** The game's arm is this long, blocks, and blows come at least this often while it digs, ticks. */
const REACH = 6.5, BLOW = 4;

/** What belongs to one version. */
interface Version { events: Events; beings: Beings; ambient: Ambient; matter: Matter; pantry: UiAssets }

export class Effects implements Renderer {
  readonly system: ParticleSystem;
  private readonly renderer: ParticleRenderer;
  private readonly clock = new Ticker(3);
  private version: Version | null = null;
  /** The data set in use; its files are asked for until they come. */
  private wanted: DataSet | null = null;
  /** The numbers of the older versions' particles, for recordings of revision 1. */
  private ids: readonly string[] = [];
  /** The bot's client tick. */
  private tick = 0;

  /** `limit`: so many at once. */
  constructor(gl: WebGL2RenderingContext, limit: number, private readonly around: Around) {
    this.system = new ParticleSystem(limit);
    this.renderer = new ParticleRenderer(gl);
    this.system.whereIs = (id) => { const b = around.people()?.being(id); return b && { x: b.x, y: b.y + b.height * 0.5, z: b.z }; };
    this.system.playerNear = (x, y, z) => { for (const b of around.people()?.all() ?? []) if (b.player && Math.abs(b.x - x) < 2 && Math.abs(b.y - y) < 2 && Math.abs(b.z - z) < 2) return b.y; return undefined; };
  }

  // ---- for the page

  get level(): number { return this.system.level; }
  set level(v: number) { this.system.level = v; }
  get count(): number { return this.system.count; }
  get drawn(): number { return this.renderer.drawn; }
  /** What the last tick and the last picture cost the script, ms. */
  readonly cost = { tick: 0, draw: 0 };
  clear(): void { this.system.clear(); this.version?.events.clear(); this.version?.beings.clear(); }

  /** Another version's data set is in use, `textures` its blocks on the GPU. */
  async use(set: DataSet, { id, family, files }: AssetManifest, textures: BlockTextures | null): Promise<void> {
    const { scene } = this.around, { particles, particleAtlas } = files, needed = (): boolean => this.wanted === set;
    this.wanted = set;
    this.drop();
    if (!textures || !particles || !particleAtlas) return;
    const get = async (file: string): Promise<Response> => { const r = await fetch(`v2/${file}`); if (!r.ok) throw new Error(`${file}: HTTP ${r.status}`); return r; };
    const [file, picture] = await insist('particles', () => Promise.all([get(particles).then((r) => r.json() as Promise<ParticlesFile>), get(particleAtlas).then((r) => r.blob())]), needed);
    const image = await createImageBitmap(picture, { premultiplyAlpha: 'none', colorSpaceConversion: 'none' });
    if (!needed()) return;
    const { system, around } = this, box = (): WorldBox => scene.box, { heights } = scene.link;
    const biomeAt = (x: number, z: number): number => heights.get(`${x >> 4},${z >> 4}`)?.biomes[(x & 15) | (z & 15) << 4] ?? -1;
    // (items are loaded when the first one breaks or is eaten)
    const sprites = new Sprites(file), facts = new BlockFacts(set), pantry = new UiAssets(files, 'v2/', browserLoader(), () => { /* asked again anyway */ });
    const matter = new Matter(set, facts, textures.layers, sprites, pantry, biomeAt), events = new Events(system, box, matter), ambient = new Ambient(system, box, facts, matter, set.biomes, biomeAt);
    ambient.rainTop = (x, z) => {
      const column = heights.get(`${x >> 4},${z >> 4}`), i = (x & 15) | (z & 15) << 4;
      return column && around.climates().precipitation(column.biomes[i], x, column.top[i], z) === 'rain' ? column.top[i] : -1;
    };
    this.version = { events, ambient, matter, pantry, beings: new Beings(system, around.people, box, events, file.ids) };
    this.ids = file.ids ?? [];
    system.use(matter, eraOf(id));
    // what is mixed goes on almost to nothing before 26.x
    this.renderer.use(sprites, image, textures, family === 'modern' ? 0.1 : 0.004);
  }

  private drop(): void {
    this.version?.pantry.dispose();
    this.version = null;
    this.system.use(null, this.system.era);
    this.renderer.dispose();
  }

  // ---- the session

  /** Every message of the session, before the session has it. */
  message(type: number, r: Reader): void {
    const v = this.version, at = r.pos;
    if (!v || !this.level) return;
    switch (type) {
      case S2.PARTICLES2: for (const p of readParticles2(r)) v.events.spray(p); break;
      case S2.WORLDEVENT: for (const e of readWorldEvents(r)) v.events.levelEvent(e.event, e.x, e.y, e.z, e.data); break;
      case S2.BLAST: v.events.blast(readBlast(r)); break;
      case S2.BLOCKEVENT: for (const e of readBlockEvents(r)) v.events.blockEvent(e.x, e.y, e.z, e.a, e.b); break;
      case S.EVENTS: for (let n = r.u16(); n > 0; n--) v.beings.event(r.u32(), r.u8()); break;
      case S.REMOVE: for (let n = r.u16(); n > 0; n--) v.beings.removed(r.u32()); break;
    }
    r.pos = at;
  }

  /** PARTICLES of revision 1: by numbers, and level events from 2000 on among them. */
  old(list: readonly ParticleMsg[]): void {
    const v = this.version;
    if (!v) return;
    for (const { id, x, y, z, ox, oy, oz, speed, count, data } of list) {
      if (id >= FX_EVENT) { v.events.levelEvent(2000 + id - FX_EVENT, Math.floor(x), Math.floor(y), Math.floor(z), data); continue; }
      const name = this.ids[id];
      if (name) v.events.spray({ name, x, y, z, spread: [ox, oy, oz], speed: [speed, speed, speed], count, even: 0, data: name === 'item' ? { item: { id: `#${data >> 4}`, damage: data & 15 } } : name === 'block' ? { block: data } : {} });
    }
  }
  oldBlast({ x, y, z, radius, blocks }: ExplosionMsg): void {
    this.version?.events.blast({ x, y, z, radius, blocks: blocks.length, particle: radius >= 2 ? 'explosion_emitter' : 'explosion', offsets: Int8Array.from(blocks.flat()) });
  }

  /**
   * Blocks that turned to air: x, y, z and the state before, in turn. The server only tells of those that others broke, so
   * pieces fly where the bot has just struck (in revision 1, which tells of none, everywhere).
   */
  broken(list: readonly number[]): void {
    const { version: v, around: { session } } = this;
    if (!v || !this.level) return;
    for (let i = 0; i + 3 < list.length; i += 4) {
      const [x, y, z, state] = [list[i], list[i + 1], list[i + 2], list[i + 3]];
      if (session.revision === 1 || (this.strikes && Math.hypot(x + 0.5 - this.eye.x, y + 0.5 - this.eye.y, z + 0.5 - this.eye.z) < REACH)) v.events.breaks(x, y, z, state);
    }
  }

  private readonly eye = { x: 0, y: 0, z: 0, yaw: 0, pitch: 0 };
  /** The bot swung its arm lately: ten ticks for a block that takes a while to be gone. */
  private get strikes(): boolean { return this.tick - this.around.session.swungAt <= 10; }

  // ---- the picture

  prepare(f: Frame): void {
    if (!f.self) return;
    this.tick = f.tick;
    Object.assign(this.eye, f.eye);
    this.clock.step(f.dt, () => this.step(f));
  }

  private step(f: Frame): void {
    const { system, version: v, around: { scene } } = this, { x, y, z } = f.cam, start = performance.now();
    system.box = scene.box;
    system.camera.x = x; system.camera.y = y; system.camera.z = z;
    // first those that are there: new ones are drawn as they are made
    system.tick();
    if (v && system.level) {
      const { ambient, events, beings, matter } = v, { link } = scene;
      ambient.world(link.info); matter.world(link.info);
      ambient.rain = f.env.rain;
      ambient.tick();
      ambient.steadily(link.entityBlocks, link.blocksVersion, link.info?.minY ?? 0, f.self!.pose);
      beings.tick();
      this.digs(events, scene.box);
      events.tick();
    }
    this.cost.tick = performance.now() - start;
  }

  /** The block the bot digs at: a piece a tick, off the side it looks at. */
  private digs(events: Events, box: WorldBox): void {
    const { cracks, swungAt } = this.around.session, { eye } = this;
    if (!cracks.length || this.tick - swungAt > BLOW) return;
    const [dx, dy, dz] = forward(eye.yaw, eye.pitch), hit = box.cast(eye.x, eye.y, eye.z, dx, dy, dz, REACH);
    if (hit && hit.side >= 0 && cracks.some((c) => c.x === hit.x && c.y === hit.y && c.z === hit.z)) events.hit(hit.x, hit.y, hit.z, hit.side);
  }

  /** Blended, depth tested and written. */
  draw(f: Frame): void { this.renderer.draw(f, this.system, this.clock.partial); this.cost.draw = this.renderer.cost; }

  dispose(): void { this.drop(); }
  restore(gl: WebGL2RenderingContext): void { this.renderer.restore(gl); }
}
