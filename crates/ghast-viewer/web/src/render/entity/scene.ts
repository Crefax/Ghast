/// <reference lib="dom" />
/**
 * All entities and all blocks that are models in the picture, drawn like the game does: the crowd's state (crowd.ts) and
 * the world's block entities (fixtures.ts) through the files of the session's version (cast.ts) into one batch. The files
 * come with a version's data set; until they are there nothing is drawn, and what they do not know is a box.
 */
import type { Onlooker } from '../../clock.js';
import { insist } from '../../insist.js';
import { boxVisible } from '../../math.js';
import type { AssetManifest } from '../../shared/data.js';
import type { EntitiesFile } from '../../shared/entity-data.js';
import type { ItemsFile } from '../../shared/item-data.js';
import type { Reader } from '../../shared/protocol.js';
import { S2, readBlockEvents, type Text } from '../../shared/protocol2.js';
import { colorOf } from '../../ui/components.js';
import { tagName, tagScore, tagVisible } from '../../ui/nametag.js';
import type { PanelState } from '../../ui/state.js';
import type { Fonts } from '../../ui/text.js';
import type { WorldBox } from '../../world/box.js';
import type { DataSet } from '../../world/dataset.js';
import { isNether } from '../../world/link.js';
import type { BlockTextures } from '../blocktextures.js';
import type { Device } from '../device.js';
import type { Frame, Renderer } from '../frame.js';
import { GLINT, rgba } from './batch.js';
import type { Being } from './being.js';
import { Cast, NO_ENTITIES, type Parts } from './cast.js';
import { Crowd, PICKUP_TICKS } from './crowd.js';
import { FirstHand } from './firsthand.js';
import type { Lids, Site } from './fixtures.js';
import { identity, mat34, scale, translate } from './m34.js';
import { Outlines } from './silhouette.js';
import type { Eye } from './things.js';

/** What the scene needs of the page around it. */
export interface Around {
  site: Site;
  /** The page's fonts, null until they are loaded. */
  fonts(): Fonts | null;
  /** Teams, scores and the bot's own mode. */
  panels(): PanelState | null;
  lids(): Lids;
  /** Blocks near the bot and the camera, for shadows. */
  box(): WorldBox | null;
  /** Whether a place is not behind rock. */
  sees(x: number, y: number, z: number): boolean;
  /** The bot's name. */
  bot(): string;
  /** Whether anybody sees what happens. */
  onlooker: Pick<Onlooker, 'away'>;
}

/**
 * Whether any of an entity at a camera-relative place can be in the picture. Models reach over their hitbox (heads, wings,
 * things in the hand), so it gets a block on every side, and small ones a box of 4 × 4 × 4.
 */
export function visible(planes: Float32Array, b: Being, x: number, y: number, z: number): boolean {
  if (b.kin === 'ender_dragon' || b.kin === 'fishing_bobber' || b.meta.beam_target) return true;
  let r = Math.max(2, b.width / 2 + 1), up = Math.max(3, b.height + 1);
  // displays say how far they reach, or can be anywhere
  if (b.kin.endsWith('_display')) {
    if (!b.width || !b.height) return true;
    r = b.width; up = b.height;
  }
  // (four blocks each way, from its lower left middle)
  if (b.kin === 'painting') return boxVisible(planes, x - 4, y - 4, z - 4, x + 4, y + 4, z + 4);
  const k = b.scale;
  // (a ghast's arms hang under it)
  return boxVisible(planes, x - r * k, y - 1 - b.height / 2, z - r * k, x + r * k, y + up * k, z + r * k);
}

/** The minor of 1.x, else the major: `1.16.5` is 16, `26.4.1` is 26. */
export function eraOf(id: string): number { const [major, minor] = id.split('.').map(Number); return major === 1 ? minor : major; }

/** Vanilla's two lights; in the Nether (from 1.16 on) the second one shines from below. */
const LIGHTS = { above: [-0.16169, 0.80845, 0.56592], below: [-0.16169, -0.80845, 0.56592] } as const;
/** The game mode of who only looks. */
const SPECTATOR = 3;
/** As far as names are read, blocks; of one who sneaks, and scores. */
const NAMES = 64, SNEAKING = 32, SCORES = 10;
/** A line of the font with the room the game leaves above it, blocks. */
const LINE = 9 * 1.15 * 0.025;

export class EntityScene implements Renderer {
  readonly crowd: Crowd;
  private cast: Cast | null = null;
  /** Makes what is on the GPU, for {@link restore}. */
  private again: (() => void) | null = null;
  /** The data set in use; its files are asked for until they come. */
  private wanted: DataSet | null = null;
  private endSky: ImageBitmap | null = null;
  private ticked = NaN;
  /** The player list and the account the bot's UUID was looked up with. */
  private listed = -1; private account = '';
  private readonly eye: Eye = { x: 0, y: 0, z: 0, yaw: 0, pitch: 0 };
  private readonly m = mat34();
  private readonly firstHand = new FirstHand();
  /** Who glows in this picture, and what draws the outline; made when it is needed first. */
  private readonly glowing: Being[] = [];
  private outliner: Outlines | null = null;
  /** An entity that is left out: the camera looks out of its eyes. */
  hidden: number | null = null;
  /** Players' names as their teams write them, for as long as neither changes. */
  private readonly tags = new WeakMap<Being, { of: string; teams: number; key: string; runs: ReturnType<typeof tagName> }>();
  /** Whether what glows has its outline. */
  outlines = true;
  /** Whether they have shadows, and how far they are drawn, as a share of the view (ui/quality.ts). */
  shadows = true;
  range = 1;
  /** Milliseconds of script for the last picture, for the statistics. */
  cost = 0;

  constructor(private device: Device, private readonly around: Around) { this.crowd = new Crowd((at) => around.site.ask(at), around.onlooker); }

  // ---- the session

  /** One message that is about entities or blocks that are models. */
  handle(type: number, r: Reader, t: number, still: boolean): void {
    if (type !== S2.BLOCKEVENT) this.crowd.handle(type, r, t, still);
    else if (!this.around.onlooker.away) for (const e of readBlockEvents(r)) this.cast?.fixtures.event(e.x, e.y, e.z, e.a, e.b);
  }

  /** The world is gone. */
  clear(): void { this.crowd.clear(); this.cast?.fixtures.clear(); }

  /** Another version's data set is in use, `blocks` its textures on the GPU. */
  async use(set: DataSet, { files }: AssetManifest, blocks: BlockTextures | null): Promise<void> {
    const era = eraOf(set.id), needed = (): boolean => this.wanted === set;
    this.wanted = set;
    this.again = null;
    this.forget();
    this.crowd.use(era, null);
    const get = async (file: string): Promise<Response> => { const r = await fetch(`v2/${file}`); if (!r.ok) throw new Error(`${file}: HTTP ${r.status}`); return r; };
    const json = <T>(file: string): Promise<T> => insist('entities', async () => await (await get(file)).json() as T, needed), bytes = (file: string): Promise<ArrayBuffer> => insist('entities', async () => (await get(file)).arrayBuffer(), needed);
    const items = files.items && files.itemPack ? Promise.all([json<ItemsFile>(files.items), bytes(files.itemPack)]) : null;
    // (a jar that is not the original one has no entity files: boxes then)
    const entities = files.entities ? await json<EntitiesFile>(files.entities) : NO_ENTITIES;
    if (!needed()) return;
    this.show(set, era, blocks, entities, async (pack) => { const file = files[pack]; if (!file) throw new Error(`no ${pack}`); return bytes(file); });
    if (!items) return;
    const [file, pack] = await items;
    if (needed()) this.addItems(file, pack);
  }

  /** The sky of the End, which one sees through its portals too. */
  useEndSky(img: ImageBitmap): void { this.endSky = img; this.cast?.voids.picture(0, img); }

  /** The same with the files at hand. */
  show(set: DataSet, era: number, blocks: BlockTextures | null, entities: EntitiesFile, load: Parts['load']): void {
    this.again = () => this.show(set, era, blocks, entities, load);
    this.forget();
    const { device, around, crowd } = this;
    this.cast = new Cast({ device, set, blocks, entities, era, load, fonts: around.fonts, site: around.site, spawn: (type) => crowd.actor(type), players: () => crowd.players() });
    if (this.endSky) this.cast.voids.picture(0, this.endSky);
    crowd.use(era, entities, this.cast.facts);
  }
  addItems(file: ItemsFile, pack: ArrayBuffer): void {
    const again = this.again;
    this.cast?.addItems(file, pack);
    this.again = () => { again?.(); this.cast?.addItems(file, pack); };
    // (what they wear is known better now)
    for (const b of this.crowd.all()) b.outfit = null;
  }

  private forget(): void { this.cast?.dispose(); this.cast = null; }

  // ---- the picture

  prepare(f: Frame): void {
    const { cast, crowd, around } = this, { info } = around.site, panels = around.panels();
    cast?.tick(f.tick);
    if (!f.self) return;
    crowd.thunder = f.env.thunder > 0.5;
    crowd.step(f.serverNow - f.delay, f.now, f.tick, f.self.pose);
    if (cast && f.tick !== this.ticked) {
      const list = panels?.tabList?.players, bot = around.bot();
      if (list && (panels.seen.tabList !== this.listed || bot !== this.account)) {
        this.listed = panels.seen.tabList; this.account = bot;
        crowd.identify(Object.entries(list).find(([, p]) => p.name === bot)?.[0] ?? '');
      }
      for (const b of crowd.players()) b.view.spectator = b === crowd.self ? panels?.status?.gameMode === SPECTATOR : !!list && Object.hasOwn(list, b.uuid) && list[b.uuid].mode === SPECTATOR;
      const steps = this.ticked === this.ticked ? Math.min(10, f.tick - this.ticked) : 1;
      for (let i = 0; i < steps; i++) { cast.fixtures.tick(around.lids()); this.firstHand.tick(crowd.self); }
    }
    this.ticked = f.tick;
    if (cast?.stacks && info) cast.stacks.world = { dimension: info.type.replace(/^minecraft:/, ''), time: (f.env.sunAngle / (2 * Math.PI) % 1 + 1) % 1 };
  }

  draw(f: Frame): void {
    const { cast, crowd, around, eye } = this;
    if (!cast || !f.self) return;
    const start = performance.now(), { cam, partial: pt } = f, { batch, bodies, things, fixtures } = cast, far = f.env.air.viewEnd * this.range, { info } = around.site, box = around.box(), find = (id: number): Being | undefined => crowd.being(id);
    eye.x = cam.x; eye.y = cam.y; eye.z = cam.z; eye.yaw = cam.yaw; eye.pitch = cam.pitch; eye.first = this.isBot(f);
    this.glowing.length = 0;
    batch.begin();
    batch.light1.splice(0, 3, ...LIGHTS[crowd.era >= 16 && info && isNether(info) ? 'below' : 'above']);
    const one = (b: Being): void => {
      const x = b.x - cam.x, y = b.y - cam.y, z = b.z - cam.z;
      if (x * x + z * z > (far + b.width) ** 2 || !visible(f.planes, b, x, y, z)) return;
      if (!things.draw(b, pt, x, y, z, eye, find) && !bodies.draw(b, pt, x, y, z)) this.unknown(b, x, y, z);
      if (this.outlines && b.glowing) this.glowing.push(b);
      if (box && this.shadows && x * x + y * y + z * z < 256) things.shadow(b, eye, box, pt);
      if (b.burning && !b.invisible) things.flames(b, eye, cast.fire);
    };
    for (const { being: b } of crowd.members.values()) {
      if (b.id !== this.hidden) one(b);
      const to = typeof b.meta.leash_holder === 'number' ? find(b.meta.leash_holder) : undefined;
      if (to) things.leash(b, to, eye, pt);
      if (b.aims) things.guardianBeam(b, eye, b.aims, b.view.aim);
      if (b.kin === 'ender_dragon') { if (b.death) things.rays(b, eye, pt); else this.heal(b, eye, pt); }
    }
    if (!eye.first) one(crowd.self);
    this.pickups(eye, pt);
    fixtures.draw(eye, pt, f.planes, (x, y, z) => around.sees(x, y, z));
    this.cost = performance.now() - start;
    batch.draw(f);
    cast.voids.draw(f, fixtures.portals, crowd.clock + pt);
  }

  /** The camera looks out of the bot's own eyes. */
  private isBot(f: Frame): boolean { return f.mode === 'fp' && this.hidden === null; }

  /** The nearest crystal's beam to a dragon. */
  private heal(b: Being, eye: Eye, pt: number): void {
    let best: Being | null = null, near = 32 * 32;
    for (const { being: c } of this.crowd.members.values()) if (c.kin === 'end_crystal') { const d = (c.x - b.x) ** 2 + (c.y - b.y) ** 2 + (c.z - b.z) ** 2; if (d < near) { near = d; best = c; } }
    if (best) this.cast!.things.healing(b, best, eye, pt);
  }

  /** What was picked up flies to who took it. */
  private pickups(eye: Eye, pt: number): void {
    const { crowd } = this, { things } = this.cast!;
    for (let i = crowd.pickups.length - 1; i >= 0; i--) {
      const p = crowd.pickups[i], t = (crowd.tick - p.at + pt) / PICKUP_TICKS, to = crowd.being(p.to), k = t * t;
      if (t >= 1 || !to) { crowd.pickups.splice(i, 1); continue; }
      const [x, y, z] = p.from, up = to.y + to.height * 0.45;
      things.draw(p.being, pt, x + (to.x - x) * k - eye.x, y + (up - y) * k - eye.y, z + (to.z - z) * k - eye.z, eye, (id) => crowd.being(id));
    }
  }

  /** Something nobody has a model of: a plain box as large as it is. */
  private unknown(b: Being, x: number, y: number, z: number): void {
    const { batch, hand } = this.cast!, w = b.width || 0.5, h = b.height || 0.5;
    if (b.invisible) return;
    batch.block = b.block; batch.sky = b.sky; batch.glint = GLINT.NONE; batch.tint = rgba(b.player ? 0x4f7fbf : 0x9a9a9a); batch.overlay = b.hurt > 0 ? rgba(0xff0000, 0.3) : 0;
    batch.put(hand.box(), batch.at(scale(translate(identity(this.m), x - w / 2, y, z - w / 2), w, h, w)), batch.sheets.white, 'cutout_cull');
    batch.plain();
  }

  // ---- names

  /** The names over heads: drawn after the world, water included. */
  readonly names: Renderer = {
    prepare: () => { /* nothing */ },
    draw: (f) => {
      if (!this.cast || !f.self) return;
      if (this.glowing.length) this.drawOutlines(f, this.cast);
      this.drawNames(f, this.cast);
    },
    dispose: () => { /* the scene's */ },
    restore: () => { /* the scene's */ },
  };

  /** The bot's own hands, over everything. */
  readonly hand: Renderer = {
    prepare: () => { /* nothing */ },
    draw: (f) => { if (this.cast && f.self && this.isBot(f)) this.firstHand.draw(f, this.crowd.self, this.cast, this.device.gl); },
    dispose: () => { /* the scene's */ },
    restore: () => { /* the scene's */ },
  };

  /** Around what glows, over everything but names: in the colour of its team. */
  private drawOutlines(f: Frame, { batch, things, bodies }: Cast): void {
    const { crowd, eye } = this, panels = this.around.panels(), teams = panels?.teams?.teams, pt = f.partial;
    (this.outliner ??= new Outlines(this.device.gl)).draw(() => {
      batch.begin(false);
      for (const b of this.glowing) {
        const team = panels?.teamOf(b.player && b.meta.name ? b.meta.name : b.uuid), own = b.meta.glow_color_override, color = team !== undefined && teams && Object.hasOwn(teams, team) ? teams[team].color : undefined;
        batch.shape = rgba(typeof own === 'number' && own !== -1 ? own & 0xffffff : colorOf(color) ?? 0xffffff);
        const x = b.x - eye.x, y = b.y - eye.y, z = b.z - eye.z;
        if (!things.draw(b, pt, x, y, z, eye, (id) => crowd.being(id))) bodies.draw(b, pt, x, y, z);
      }
      batch.shape = 0;
      batch.draw(f);
    });
  }

  private drawNames(f: Frame, cast: Cast): void {
    const { around, crowd } = this, panels = around.panels(), fonts = around.fonts(), { batch, labels } = cast, { cam } = f;
    if (!fonts) return;
    batch.begin(false);
    for (const { being: b } of crowd.members.values()) {
      const x = b.x - cam.x, y = b.y - cam.y, z = b.z - cam.z, far = x * x + y * y + z * z, sneaks = b.is('sneaking');
      if (far > (sneaks ? SNEAKING : NAMES) ** 2 || b.ridden || b.id === this.hidden || !visible(f.planes, b, x, y, z)) continue;
      const source = panels && { state: panels, fonts };
      let text: Text | undefined, own = '';
      if (b.player && b.kin !== 'mannequin') {
        own = b.meta.name ?? '';
        if (!own || (source && !tagVisible(source.state, own, around.bot(), b.invisible)) || (!source && b.invisible)) continue;
      } else {
        text = b.meta.custom_name;
        if (!text || b.meta.custom_name_visible !== true || (b.invisible && b.kin !== 'armor_stand') || (source && !tagVisible(source.state, b.uuid, around.bot(), b.invisible && b.kin !== 'armor_stand'))) continue;
      }
      batch.block = Math.max(b.block, 2); batch.sky = b.sky;
      const size = crowd.era < 13 ? 0.02666667 : 0.025;
      let up = b.height * b.scale + 0.5;
      const show = (key: string, runs: () => ReturnType<typeof tagName>): void => {
        const l = labels.get(key, (g) => g.wrap(runs(), Infinity, 1));
        if (l) { batch.far = far; labels.name(batch, l, x, y + up, z, cam.yaw, cam.pitch, !sneaks, size); }
      };
      if (own && source) {
        const score = far < SCORES * SCORES ? tagScore(source, own) : null;
        if (score) { show(`score ${JSON.stringify(score)}`, () => score); up += LINE; }
        const teams = source.state.seen.teams;
        let tag = this.tags.get(b);
        if (tag?.of !== own || tag.teams !== teams) { const runs = tagName(source, own); this.tags.set(b, tag = { of: own, teams, key: `name ${JSON.stringify(runs)}`, runs }); }
        const { key, runs } = tag;
        show(key, () => runs);
      } else show(`name ${JSON.stringify(own || text)}`, () => fonts.runs(own || text));
    }
    batch.draw(f);
  }

  // ---- for the statistics

  /** Of the last picture, and what lies on the GPU. */
  get stats(): Record<'draws' | 'instances' | 'ms' | 'bytes' | 'blocks', number> {
    const s = this.cast?.batch.stats;
    return { draws: s?.draws ?? 0, instances: s?.instances ?? 0, ms: this.cost, bytes: this.cast?.bytes ?? 0, blocks: this.cast?.fixtures.drawn ?? 0 };
  }

  /** Who is there, for tools. */
  list(): unknown[] {
    return [...this.crowd.members.values()].map(({ being: b }) => ({ id: b.id, name: b.type, x: b.x, y: b.y, z: b.z, yaw: b.yaw, head: b.headYaw, meta: b.meta, gear: b.gear, death: b.death, data: b.data }));
  }

  dispose(): void { this.forget(); this.outliner?.dispose(); this.outliner = null; }
  restore(): void { this.device = this.device.again(); this.cast = null; this.outliner = null; this.again?.(); }
}
