/**
 * The bot's session as the page knows it: the server's messages turned into plain state. No GL and no DOM here, so the
 * tests feed it frames and look at the result; the renderers and the panels read it in every frame. What is no state
 * (columns for the worker, one-off effects) goes to the `SessionSink`.
 */
import { HURT_TICKS, firstPerson, type EyeHeight, type FirstPerson } from './render/entity/anim.js';
import { PoseDelay, TickClock, type Onlooker, type PictureClock } from './clock.js';
import { STANDING_EYE, profileOf } from './profile.js';
import { EVENT, POSE, Reader, S, SELF, SKIN_FLAG, readExplosion, readJson, readParticles, type ExplosionMsg, type ParticleMsg } from './shared/protocol.js';
import type { AssetRef } from './shared/data.js';
import { S2, readBlocks2, readBorder, readCracks2, readLids, readPackedColumn, readTiles, readWorld, type BorderInfo, type WorldInfo } from './shared/protocol2.js';
import { Track } from './track.js';
import { PanelState, isPanelMessage } from './ui/state.js';
import { REVISION_1 } from './world/dataset.js';
import type { WorldMessage } from './world/link.js';
import type { OldMessage } from './world/revision1.js';

/** A block being broken: its state (revision 1 says it) and the stage 0..9. */
export interface Crack { x: number; y: number; z: number; state: number; stage: number }
/** A chest somebody has open. */
export interface Lid { x: number; y: number; z: number; viewers: number }

/** Entities are drawn this many ms behind the bot: servers move them every 2 or 3 ticks. */
export const ENTITY_BEHIND = 100;

const ABOUT_ENTITIES: ReadonlySet<number> = new Set([
  S.TIME, S.POSE, S.SPAWN, S.MOVES, S.REMOVE, S.EVENTS, S.ESTATE, S.SKIN, S.LOOKS, S.COLLECT, S.EQUIP, S.ENTITY, S2.SPAWN2, S2.META, S2.EQUIP2, S2.BLOCKEVENT,
]);

const LOADING_WORLD = 'Loading the world…', CONNECTING = 'Connecting…', NOT_IN_GAME = 'The bot is not in game';

export interface SessionSink {
  /** The page the server has now, by a hash (newbuild.ts); older servers do not say it. */
  build?(build: unknown): void;
  /** The files to draw this session with. */
  assets(ref: AssetRef): void;
  /** What the server says of the world (wire revision 2). */
  world(m: WorldMessage): void;
  /** The same in revision 1, to be converted (world/revision1.ts). */
  world1(m: OldMessage): void;
  /** Whether any of the world can be seen yet. */
  hasWorld(): boolean;
  /** The world is gone (another one, another connection, not in game): so is everything drawn of it. */
  reset(): void;
  /** Every message of a session that is about entities, for the crowd (render/entity/crowd.ts); `t`: the time of its tick; `still`: of a recording that stands still. */
  entity?(type: number, r: Reader, t: number, still: boolean): void;
  /** The bot has respawned and its world has stayed. */
  alive(): void;
  particles(list: ParticleMsg[]): void;
  explosion(e: ExplosionMsg): void;
  lightning(x: number, y: number, z: number): void;
  replay(cursor: number, duration: number, speed: number, start: number): void;
}

export class Session {
  // ---- the session
  account = ''; status = ''; inGame = false; viewDistance = 8;
  /** The message over the picture; '' when there is something to see. */
  notice = CONNECTING;
  /** What the picture still waits for, or why there will be none (render/scene.ts says so). */
  waitingFor = '';
  /** The wire revision of the stream: a recording may have an older one than the server. */
  revision: 1 | 2 = 1;
  /** The game version and the assets it is drawn with; revision 1 names neither for 1.8.9. */
  about: { game?: string; drawnWith?: string } = {};
  profile = profileOf();
  /** World y = page y + worldMinY: revision 1 has 256 rows of a taller world. 0 in revision 2. */
  worldMinY = 0;
  /** The world the bot is in (revision 2). */
  world: WorldInfo | null = null;
  /** Its border (border.ts: where it is at a tick); null: none that anybody could see. */
  border: BorderInfo | null = null;

  // ---- the bot
  readonly bot = new Track(100, 70, 50, POSE.GROUND);
  readonly ticks = new TickClock();
  readonly delay = new PoseDelay();
  /** Its skin (a served path, '' for the default one), and what is stepped per tick (render/frame.ts): ticks since it died (0: it lives), its first-person view and its eyes. */
  readonly self: { skin: string; slim: boolean; death: number; view: FirstPerson; eye: EyeHeight } = {
    skin: '', slim: false, death: 0, view: firstPerson(), eye: { now: STANDING_EYE, prev: STANDING_EYE },
  };
  private lastPoseFrame = -1;
  private lastPoseT = 0;

  // ---- the world (its blocks are the worker's)
  private time = { at: 0, tod: 6000, age: 0 };
  /** Rain and thunder strength 0..1 as the server says (render/env.ts eases them). */
  rain = 0; thunder = 0;
  readonly cracks: Crack[] = [];
  /** By "x,y,z". */
  readonly lids = new Map<string, Lid>();

  // ---- the 2D side
  /** Health, items, the open window, lists, chat: everything that is about the bot and not its world. */
  readonly panels = new PanelState();
  /** The client tick the bot last swung its arm in; every tick while it digs. */
  swungAt = -100;

  constructor(private readonly clock: PictureClock, private readonly sink: SessionSink, private readonly onlooker: Pick<Onlooker, 'away' | 'pose'> = { away: false, pose: () => { /* nobody asks */ } }) {}

  /** Ticks into the day; a negative time from the server stands still. */
  timeOfDay(serverNow: number): number { return this.time.tod >= 0 ? this.time.tod + (serverNow - this.time.at) / 50 : -this.time.tod; }

  /** The age of the world in ticks. */
  worldAge(serverNow: number): number { return this.time.age + (serverNow - this.time.at) / 50; }

  /** What to write over the picture. */
  get message(): string {
    if (this.notice !== LOADING_WORLD) return this.notice;
    // (asked in every frame: a recording that stands still sends no other pose once the world is there)
    return this.bot.newest() && this.sink.hasWorld() ? '' : this.waitingFor || this.notice;
  }

  connected(): void { this.notice = LOADING_WORLD; }
  disconnected(why?: string): void { this.notice = why ? `Connection closed: ${why}` : 'Connection lost, reconnecting…'; }

  private clear(): void {
    this.cracks.length = 0;
    this.lids.clear();
    this.bot.clear();
    this.world = null;
    this.border = null;
    this.self.death = 0;
    this.swungAt = -100;
    this.sink.reset();
  }

  /** One message; `frameAt` is when its frame came in (messages of one frame belong to one tick). */
  handle(type: number, r: Reader, frameAt: number): void {
    // (the moves of a tick come in one frame with its pose)
    if (this.sink.entity && ABOUT_ENTITIES.has(type)) this.sink.entity(type, new Reader(r.buf, r.pos, r.end), this.lastPoseFrame === frameAt ? this.lastPoseT : this.clock.serverNow(), this.clock.still);
    if (isPanelMessage(type)) {
      const before = this.panels.status?.health ?? 1;
      this.panels.handle(type, new Reader(r.buf, r.pos, r.end));
      // (nothing else tells of a respawn in the same dimension: the world stays. The change counts: a death may be told before the health of its tick)
      if (before <= 0 && (this.panels.status?.health ?? 0) > 0) { this.self.death = 0; this.sink.alive(); }
    }
    switch (type) {
      case S.HELLO: {
        const h = readJson(r);
        this.sink.build?.(h.build);
        this.account = h.account;
        this.viewDistance = h.viewDistance ?? 8;
        this.revision = h.protocol === 2 ? 2 : 1;
        this.setGame(h);
        this.worldMinY = h.worldMinY ?? 0;
        // the first message of a connection: its stream does not know what an earlier one left here
        this.panels.reset();
        this.clear();
        if (this.revision === 1) this.sink.assets(REVISION_1); else if (h.assets) this.sink.assets(h.assets);
        break;
      }
      case S.STATE: {
        const st = readJson(r), was = this.inGame;
        this.inGame = !!st.inGame;
        this.status = st.status ?? '';
        this.account = st.account || this.account;
        if (st.game) { this.setGame(st); this.worldMinY = st.worldMinY ?? this.worldMinY; }
        // (HELLO has none when the bot was not in game yet)
        if (st.assets && this.revision === 2) this.sink.assets(st.assets);
        if (!this.inGame) { this.notice = st.message || NOT_IN_GAME; this.clear(); }
        // back in game: the not-in-game message (any text the server sent) or a connection notice gives way
        else if (!was || this.notice === CONNECTING || this.notice.startsWith('Connection')) this.notice = LOADING_WORLD;
        break;
      }
      case S.RESET: this.clear(); break;
      case S.REPLAY: this.sink.replay(r.f64(), r.f64(), r.f32(), r.f64()); break;

      case S.CHUNK: {
        const cx = r.i32(), cz = r.i32(), deflated = r.u8() === 1;
        this.sink.world1({ type: 'chunk', cx, cz, deflated, body: r.rest().slice().buffer as ArrayBuffer });
        break;
      }
      case S.UNLOAD: {
        const cx = r.i32(), cz = r.i32();
        // an open chest leaves with its column
        for (const [k, l] of this.lids) if (Math.floor(l.x / 16) === cx && Math.floor(l.z / 16) === cz) this.lids.delete(k);
        if (this.revision === 2) this.sink.world({ type: 'unload', cx, cz }); else this.sink.world1({ type: 'unload', cx, cz });
        break;
      }
      case S.BLOCKS: {
        const list: number[] = [];
        for (let n = r.u16(); n > 0; n--) list.push(r.i32(), r.u8(), r.i32(), r.u16());
        this.sink.world1({ type: 'blocks', list });
        break;
      }

      case S2.WORLD: this.world = readWorld(r); this.sink.world({ type: 'world', info: this.world, view: this.viewDistance }); break;
      case S2.BORDER: this.border = readBorder(r); break;
      case S2.COLUMN: case S2.BIOMES: {
        const { cx, cz, deflated, body } = readPackedColumn(r);
        this.sink.world({ type: type === S2.COLUMN ? 'chunk' : 'biomes', cx, cz, deflated, body: body.slice().buffer as ArrayBuffer });
        break;
      }
      case S2.BLOCKS2: this.sink.world({ type: 'changes', changes: readBlocks2(r) }); break;
      case S2.TILES: this.sink.world({ type: 'tiles', list: readTiles(r) }); break;
      case S2.COLUMNS_DONE: this.sink.world({ type: 'done' }); break;
      case S2.CRACKS2:
        this.cracks.length = 0;
        // (no state: the worker knows the block)
        for (const c of readCracks2(r)) this.cracks.push({ ...c, state: 0 });
        break;
      case S2.LIDS: for (const { x, y, z, viewers } of readLids(r)) this.lid(x, y, z, viewers); break;
      case S.CRACKS: {
        this.cracks.length = 0;
        for (let n = r.u16(); n > 0; n--) this.cracks.push({ x: r.i32(), y: r.u8(), z: r.i32(), state: r.u16(), stage: r.u8() });
        break;
      }
      case S.CHESTS: for (let n = r.u16(); n > 0; n--) this.lid(r.i32(), r.u8(), r.i32(), r.u8()); break;

      case S.POSE: this.pose(r, frameAt); break;
      // (of the others the crowd keeps it: the sink's `entity`)
      case S.EVENTS:
        for (let n = r.u16(); n > 0; n--) {
          const id = r.u32(), ev = r.u8();
          if (id !== SELF) continue;
          if (ev === EVENT.HURT) { if (!this.onlooker.away) this.self.view.hurt = HURT_TICKS; }
          else if (ev === EVENT.DEATH && !this.self.death) this.self.death = 1;
        }
        break;
      case S.SKIN: {
        const id = r.u32(), flags = r.u8(), skin = r.str();
        if (id === SELF) { this.self.skin = skin; this.self.slim = (flags & SKIN_FLAG.SLIM) !== 0; }
        break;
      }

      case S.TIME: { const at = this.clock.from(r.f64()), age = r.f64(); this.time = { at, tod: r.f64(), age }; break; }
      case S.WEATHER: this.rain = r.f32(); this.thunder = r.f32(); break;
      case S.PARTICLES: this.sink.particles(readParticles(r)); break;
      case S.EXPLOSION: this.sink.explosion(readExplosion(r)); break;
      case S.LIGHTNING: this.sink.lightning(r.f64(), r.f64(), r.f64()); break;
    }
  }

  private setGame(j: { game?: string; drawnWith?: string }): void { this.about = { game: j.game, drawnWith: j.drawnWith }; this.profile = profileOf(j.game); }

  private pose(r: Reader, frameAt: number): void {
    const { still } = this.clock, t = this.clock.from(r.f64()), tick = r.u32();
    const x = r.f64(), y = r.f64(), z = r.f64(), yaw = r.f32(), pitch = r.f32(), flags = r.u8();
    this.ticks.pose(t, tick, still);
    // (no way from the pose before: no time goes by to get there)
    if (still) this.bot.clear();
    this.bot.push({ t, x, y, z, yaw, pitch, headYaw: yaw, flags });
    if (flags & POSE.SWING) this.swungAt = tick;
    this.lastPoseFrame = frameAt; this.lastPoseT = t;
    if (!still) { const lag = this.clock.serverNow(frameAt) - t; this.delay.arrived(lag); this.onlooker.pose(lag); }
    if (this.notice === LOADING_WORLD && this.sink.hasWorld()) this.notice = '';
  }

  private lid(x: number, y: number, z: number, viewers: number): void {
    const k = `${x},${y},${z}`;
    if (viewers) this.lids.set(k, { x, y, z, viewers }); else this.lids.delete(k);
  }
}
