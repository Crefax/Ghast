/**
 * The look of the picture out of the session: asks env.ts for sky, air and light and screenfx.ts for the view, with what
 * the server said, the blocks around the camera and what the person at the page chose. frame.ts calls it once per picture;
 * the renderers read the results from the frame's `env` and from here. No GL.
 */
import { borderAt, sides, warning } from '../border.js';
import type { VersionProfile } from '../profile.js';
import type { Biome } from '../shared/data.js';
import { POSE } from '../shared/protocol.js';
import type { BorderInfo, BossBars,Effects, Inventory, Item, Status, WorldInfo } from '../shared/protocol2.js';
import type { LookOptions } from '../ui/look-options.js';
import { LAVA, WATER } from '../world/box.js';
import type { DataSet } from '../world/dataset.js';
import { readStateTable } from '../world/states.js';
import type { Mat4 } from '../math.js';
import type { FirstPerson } from './entity/anim.js';
import { Environment, viewBlocks, type AirInput, type Medium, type StatusEffects } from './env.js';
import type { Frame } from './frame.js';
import { Covers, Head, type Site } from './head.js';
import { reachOf } from './outline.js';
import { ViewState, body, shake, type Body, type ViewOptions } from './screenfx.js';
import { OVERWORLD, WorldLook, columnBiomes, flatGround, type Columns, type Dimension } from './world-look.js';

/** What of the session it reads (session.ts). */
export interface LookSession {
  profile: VersionProfile;
  /** World y = page y + worldMinY (0 in wire revision 2). */
  worldMinY: number;
  viewDistance: number;
  rain: number; thunder: number;
  /** The day clock (its days count for the moon, when the server sends them) and the age of the world, ticks. */
  timeOfDay(serverNow: number): number;
  worldAge(serverNow: number): number;
  self: { view: FirstPerson; death: number };
  border?: BorderInfo | null;
  /** The bot's status, effects, boss bars and things (ui/state.ts); revision 1 has none. */
  panels?: { status: Status | null; effects: Effects | null; bossBars: BossBars | null; held: Item | null; inventory?: Inventory | null };
}

/** The blocks around the camera (world/box.ts `WorldBox`), in page y. */
export interface Surroundings {
  lightAt(x: number, y: number, z: number, sky?: number): number;
  shapeAt(x: number, y: number, z: number): number;
}

/** A still fluid ends 1/9 of a block below the next one. */
const SURFACE = 8 / 9;

/** What a point is in: a fluid up to its surface, or with more of it above up to the next block. */
export function mediumAt(box: Pick<Surroundings, 'shapeAt'>, x: number, y: number, z: number): Medium {
  const s = box.shapeAt(x, y, z);
  if (s !== WATER && s !== LAVA) return 'air';
  return y - Math.floor(y) < SURFACE || box.shapeAt(x, y + 1, z) === s ? (s === WATER ? 'water' : 'lava') : 'air';
}

/** The effects at a client tick, by plain names, with the ticks they have left; `out` is used again. */
export function effectsAt(e: Effects | null, tick: number, out: StatusEffects): StatusEffects {
  for (const id in out) delete out[id];
  for (const [id, v] of Object.entries(e?.effects ?? {})) {
    const left = v.until === undefined ? Infinity : v.until - tick;
    if (left > 0) out[id.replace(/^minecraft:/, '')] = { amp: v.amp ?? 0, left };
  }
  return out;
}

/** (Of the messages of revision 1 only the number may be known.) */
const BOWS: ReadonlySet<string> = new Set(['minecraft:bow', '#261']);
const GAME_MODE = { CREATIVE: 1, SPECTATOR: 3 } as const;
/** The slot of the bot's own inventory with what is on its head, and what of it one looks through (before 1.13 every pumpkin has a face). */
const HELMET = 5, PUMPKINS: ReadonlySet<string> = new Set(['minecraft:carved_pumpkin', 'minecraft:pumpkin']);

export class Look {
  readonly environment = new Environment();
  readonly view = new ViewState();
  /** What of the bot changes the picture. The server does not say whether it burns, stands in a portal or where a hit came from: those stay off. */
  readonly body: Body = body();
  /** What screenfx.ts is to draw. */
  readonly shown: ViewOptions = { fov: 70, fovEffects: true, bobbing: true, tilt: true, vignette: true, overlays: true };
  /** How far the bot reaches, blocks; 0: nothing gets an outline. */
  reach = reachOf(false);
  /** Blocks the picture reaches at most, and whether fog hides where it ends (ui/quality.ts). */
  farthest = Infinity;
  fog = true;
  private readonly head = new Head();
  private readonly input: AirInput;
  private readonly effects: StatusEffects = {};
  private readonly sides = sides();
  private own: readonly Biome[] = [];
  private made: { info: WorldInfo | null; profile: VersionProfile; own: readonly Biome[]; up: number } | null = null;

  /** `info`: the world that is shown; `box`: the blocks around the camera, null while there are none; `columns`: world/link.ts `heights`. */
  constructor(private readonly session: LookSession, readonly options: LookOptions, private readonly info: () => WorldInfo | null, private readonly box: () => Surroundings | null, private readonly columns: Columns) {
    this.input = {
      look: this.environment.env.look, clock: 0, gameTime: 0, tick: 0, partial: 0, rain: 0, thunder: 0, flash: 0, view: 128, camera: { x: 0, y: 0, z: 0, yaw: 0, pitch: 0 }, feetY: 0,
      medium: 'air', light: 0xf0, biomes: columnBiomes(columns), effects: this.effects, boss: { darken: false, fog: false }, options: options.air(session.profile),
    };
  }

  /** The biomes of the version's own files (`DataSet.biomes`). */
  biomes(own: readonly Biome[]): void { this.own = own; }
  /** The version's own files, and the world that is drawn with them. */
  use(set: Pick<DataSet, 'biomes' | 'blocks' | 'states' | 'family'>, site: Site): void {
    this.biomes(set.biomes);
    this.head.use(new Covers(set.blocks, readStateTable(set.states), set.family), site);
  }

  /** The world's lasting part, anew when the bot is in another one. */
  private world(): WorldLook {
    const { session: { profile, worldMinY: up }, own, made } = this, info = this.info();
    if (made && made.info === info && made.profile === profile && made.own === own && made.up === up) return this.input.look;
    this.made = { info, profile, own, up };
    const d: Dimension = info ?? OVERWORLD;
    return (this.input.look = new WorldLook(profile, up ? { ...d, minY: d.minY + up } : d, own, info?.biomes.length ? info.biomes : undefined));
  }

  /** Fills the frame's `env` and `fov`, once its time, camera and `self` are known. `flash`: a strike of lightning, 0..1. */
  compute(f: Frame, flash: number): void {
    const { session: s, options: o, input: i, box: around, environment } = this, { panels } = s, box = around(), { x, y, z, yaw, pitch } = f.cam;
    effectsAt(panels?.effects ?? null, f.tick, this.effects);
    i.boss.darken = i.boss.fog = false;
    for (const b of Object.values(panels?.bossBars?.bars ?? {})) { i.boss.darken ||= b.darken === true; i.boss.fog ||= b.fog === true; }
    const look = this.world();
    if (look.flat === undefined && f.tick % 10 === 0) look.flat = flatGround(this.columns, x, z, look.minY - s.worldMinY);
    i.clock = s.timeOfDay(f.serverNow); i.gameTime = s.worldAge(f.serverNow);
    i.tick = f.tick; i.partial = f.partial;
    i.rain = s.rain; i.thunder = s.thunder;
    i.flash = o.on('flashes') ? flash : 0;
    i.view = Math.min(viewBlocks(s.viewDistance), this.farthest);
    i.camera.x = x; i.camera.y = y + s.worldMinY; i.camera.z = z; i.camera.yaw = yaw; i.camera.pitch = pitch;
    i.feetY = (f.self && f.mode !== 'free' ? f.self.pose.y : y) + s.worldMinY;
    const { head } = this, spectator = panels?.status?.gameMode === GAME_MODE.SPECTATOR;
    head.update(f.tick, f.cam, f.self && f.mode === 'fp' && !spectator ? f.eye : null, s.profile.family);
    i.medium = head.snow ? 'powder_snow' : box ? mediumAt(box, x, y, z) : 'air';
    this.body.headIn = head.texture;
    const sky = look.dimension.hasSkyLight ? 15 : 0;
    i.light = box ? box.lightAt(x, y, z, sky) : sky << 4;
    i.options = o.air(s.profile);
    i.options.fog = this.fog;
    environment.compute(i);
    this.stepBody(f);
    this.view.advance(f.tick, this.body, environment.env.brightness);
    const own = f.mode === 'fp';
    f.fov = (this.view.fovAt(f.partial, o.value('fov'), own && o.on('fovfx'), environment.env.medium, own ? this.body.dead : 0, s.profile.family) * Math.PI) / 180;
  }

  private stepBody(f: Frame): void {
    const { session: s, body: b, shown, options: o } = this, flags = f.self?.pose.flags ?? 0, status = s.panels?.status;
    b.sprinting = (flags & POSE.SPRINT) !== 0;
    b.flying = (flags & POSE.FLYING) !== 0;
    b.drawing = BOWS.has(s.panels?.held?.id ?? '') ? s.self.view.use : -1;
    b.effects = this.effects;
    b.dead = s.self.death;
    b.frozen = status?.frozen ?? 0;
    b.pumpkin = PUMPKINS.has(s.panels?.inventory?.slots?.[HELMET]?.id ?? '');
    b.spectator = status?.gameMode === GAME_MODE.SPECTATOR;
    b.border = s.border && f.self ? warning(s.border, borderAt(s.border, f.tick + f.partial, this.sides), f.self.pose.x, f.self.pose.z, s.profile.family === 'modern') : 0;
    this.reach = b.spectator || !o.on('outline') ? 0 : reachOf(status?.gameMode === GAME_MODE.CREATIVE);
    shown.fov = o.value('fov'); shown.fovEffects = o.on('fovfx'); shown.bobbing = o.on('bobbing'); shown.tilt = o.on('tilt');
    shown.vignette = o.on('vignette'); shown.overlays = o.on('overlays');
  }

  /** What stands before the camera's rotation in the first person; `partial`: of the session's first-person view. */
  shake(out: Mat4, f: Frame, partial: number): Mat4 {
    shake(out, this.session.self.view, partial, this.shown, this.body, this.session.profile);
    this.view.spin(out, f.tick, f.partial);
    return out;
  }

  /** How far the picture has to reach, blocks: the clouds of 26.x are the farthest. */
  get depth(): number { const { env } = this.environment; return Math.max(env.air.viewEnd * 4, env.clouds.mode === 'off' ? 0 : env.clouds.end + 64, 512); }
}
