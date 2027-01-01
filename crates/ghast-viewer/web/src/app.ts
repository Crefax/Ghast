/// <reference lib="dom" />
/**
 * The viewer page: wires the socket (net.ts), the session (session.ts), the world (render/scene.ts), the other renderers
 * (render/) and what stands around the picture (ui/). Everything here only draws: the page never sends input to the bot.
 */
import { CameraControl } from './camera.js';
import { Onlooker, PictureClock, Samples } from './clock.js';
import { Extras } from './extras/index.js';
import { insist } from './insist.js';
import { Net } from './net.js';
import { NewBuild } from './newbuild.js';
import { BorderWall } from './render/borderwall.js';
import { Clouds } from './render/clouds.js';
import { Device, Surface, reloadWhenLost } from './render/device.js';
import { EntityScene } from './render/entity/scene.js';
import { viewBlocks } from './render/env.js';
import { FrameBuilder, type Frame, type Renderer } from './render/frame.js';
import { GpuTimer } from './render/governor.js';
import { SHARED_UNITS } from './render/gl.js';
import { LightningRenderer } from './render/lightning.js';
import { Look } from './render/look.js';
import { Outline } from './render/outline.js';
import { Effects } from './render/particles/index.js';
import { loadPictures } from './render/pictures.js';
import { WorldScene } from './render/scene.js';
import { BlockSprites, ScreenFx } from './render/screenfx.js';
import { Sky } from './render/sky.js';
import { Weather, type WeatherColumns } from './render/weather.js';
import { Session } from './session.js';
import type { AssetRef } from './shared/data.js';
import { DebugOverlay } from './ui/debug.js';
import { BotInfoSource } from './ui/botinfo.js';
import { InfoPanel, byId, notice } from './ui/info.js';
import { LookOptions } from './ui/look-options.js';
import { Settings } from './ui/choices.js';
import { Help } from './ui/help.js';
import { Keys } from './ui/keys.js';
import { Options, UrlOptions, joinLists, stored } from './ui/options.js';
import { Quality } from './ui/quality.js';
import { ReplayUi, urlFor } from './ui/replay.js';
import { Ui, type UiFrame, type UiSession } from './ui/ui.js';
import { manifestOf } from './world/dataset.js';
import { Revision1 } from './world/revision1.js';

declare global { interface Window { __VIEWER: { worker: string; build?: string } } }

async function main(): Promise<void> {
  const url = new UrlOptions(), canvas = byId<HTMLCanvasElement>('view');
  const touch = matchMedia('(pointer: coarse)').matches, settings = new Settings(stored, url.q, touch);
  const gl = canvas.getContext('webgl2', { antialias: settings.on('antialias'), alpha: false, powerPreference: 'high-performance', preserveDrawingBuffer: false });
  if (!gl) { notice('This browser does not support WebGL2'); return; }
  if (!('DecompressionStream' in window)) { notice('This browser is too old (on iPhone: iOS 16.4 or later is needed)'); return; }
  const device = new Device(gl, { multiDraw: url.multiDraw });

  // ---- the world, the session: messages in, state out
  const onlooker = new Onlooker(), clock = new PictureClock((at) => net.serverNow(at));
  const scene = new WorldScene(device, new Worker(window.__VIEWER.worker, { name: 'world' }), {
    skip: url.skip, graph: url.graph,
    notice: (text) => { session.waitingFor = text; },
    broken: (l) => { if (!onlooker.away) particles.broken(l); },
    refresh: () => net.reconnect(),
    loaded: (set) => {
      extras.use(set);
      look.use(set, scene);
      screen.useBlocks(new BlockSprites(gl, set.blocks.textures, new Uint8Array(set.pack)));
      if (!assets) return;
      void pictures(assets);
      screenData(assets);
      void manifestOf(assets).then((m) => entities.use(set, m, scene.textures)).catch((e) => console.error('entities:', e));
      void manifestOf(assets).then((m) => particles.use(set, m, scene.textures)).catch((e) => console.error('particles:', e));
    },
  });
  /** Recordings of wire revision 1, in the terms of revision 2. */
  const old = new Revision1((m) => scene.take(m));
  let assets: AssetRef | null = null;
  const entities = new EntityScene(device, {
    site: scene.link, fonts: () => ui.fonts, panels: () => session.panels, lids: () => session.lids, box: () => scene.box,
    sees: (x, y, z) => scene.visibility.sees(x, y, z), bot: () => session.account, onlooker,
  });
  const session = new Session(clock, {
    build: (b) => newBuild.said(b),
    assets: (ref) => { assets = ref; scene.use(ref); screenData(ref); },
    world: (m) => scene.take(m),
    world1: (m) => { void old.take(m, session.viewDistance); },
    hasWorld: () => scene.count > 0,
    reset: () => { old.reset(); scene.reset(); entities.clear(); particles.clear(); bolts.lightning.clear(); extras.reset(); },
    entity: (type, r, t, still) => entities.handle(type, r, t, still),
    alive: () => entities.crowd.revive(),
    particles: (list) => { if (!onlooker.away) particles.old(list); },
    explosion: (e) => { if (!onlooker.away) particles.oldBlast(e); },
    lightning: (x, y, z) => { if (!onlooker.away) bolts.lightning.add(x, y, z); },
    replay: (cursor, duration, speed, start) => replay.update(cursor, duration, speed, start),
  }, onlooker);
  const net = new Net(`${location.protocol === 'https:' ? 'wss' : 'ws'}://${location.host}${location.pathname.replace(/[^/]*$/, '')}ws?${url.socket}`,
    (type, r, frameAt) => { extras.message(type, r); if (!onlooker.away) particles.message(type, r); session.handle(type, r, frameAt); },
    (ok, why) => { if (ok) { session.connected(); replay.resume(url.start); } else session.disconnected(why); });

  // ---- the renderers
  const { lightmap } = scene, { names, hand } = entities, columns = scene.link.heights as unknown as WeatherColumns;
  const particles: Effects = new Effects(gl, touch ? 1500 : 4000, { scene, people: () => entities.crowd, session, climates: () => look.environment.env.look });
  const look = new Look(session, new LookOptions(stored, url.q, touch), () => scene.link.info ?? session.world, () => scene.box, columns);
  lightmap.formula = (out, f) => { out.set(f.env.tones); };
  const sky = new Sky(gl), clouds = new Clouds(gl), bolts = new LightningRenderer(gl), weather = new Weather(gl, columns);
  weather.light = (x, y, z) => scene.box.lightAt(x, y, z);
  const outline = new Outline(gl, () => scene.box, () => look.reach), screen = new ScreenFx(gl, look);
  const wall = new BorderWall(gl, () => session.border, () => Math.min(viewBlocks(session.viewDistance), look.farthest));
  /** The pictures of sky, weather and overlays that are in use: those of this manifest. */
  let drawnWith: AssetRef | null = null;
  async function pictures(ref: AssetRef): Promise<void> {
    if (ref.manifest === drawnWith?.manifest) return;
    drawnWith = ref;
    const needed = (): boolean => ref === drawnWith;
    try {
      const p = await insist('pictures', () => loadPictures(ref, 0), needed);
      if (!needed()) return;
      if (p.end_sky) entities.useEndSky(p.end_sky);
      if (p.sun) for (const r of [sky, clouds, weather]) r.use(p);
      const q = await insist('pictures', () => loadPictures(ref, 1), needed);
      if (needed()) for (const r of [screen, wall]) r.use(q);
    } catch (e) { console.warn('pictures:', e); }
  }
  const renderers: Renderer[] = [sky, scene, entities, clouds, particles, bolts, weather, wall, names, hand, outline, screen];
  /** Script time of the terrain passes, for the statistics. */
  const passes = { opaque: 0, translucent: 0, frames: 0 };
  const timed = (pass: 'opaque' | 'translucent', draw: () => void) => { const t = performance.now(); draw(); passes[pass] += performance.now() - t; };
  /** The order of the picture: water and glass after everything that can be behind them, names and the hand over all. `small`: the second one in the corner (extras/second.ts), with less in it. */
  function draw(f: Frame, small = false): void {
    sky.draw(f);
    if (!f.self) return;
    // what many programs read, for the whole picture
    lightmap.bind(SHARED_UNITS.u_lightmap);
    sky.bindPicture(SHARED_UNITS.u_sky);
    gl!.activeTexture(gl!.TEXTURE0);
    timed('opaque', () => scene.draw(f));
    entities.draw(f);
    if (!small) outline.draw(f);
    clouds.draw(f);
    if (!small) particles.draw(f);
    timed('translucent', () => scene.drawTranslucent(f));
    const walled = look.options.on('worldborder');
    if (small) { if (walled) wall.draw(f); hand.draw(f); return; }
    bolts.draw(f);
    if (look.options.on('weather')) weather.draw(f);
    if (walled) wall.draw(f);
    extras.draw(f);
    names.draw(f);
    hand.draw(f);
    screen.draw(f);
  }

  // ---- the camera and the page around the picture
  const camera = new CameraControl(canvas, url.mode), builder = new FrameBuilder(session, camera, look);
  camera.clear = scene.clear;
  const replay = new ReplayUi((b, long) => { net.send(b); if (long) net.wait(); }, url.replay, clock, url.speed), info = new InfoPanel(session);
  // the 2D side, and what it looks at: the same two objects for every picture
  const around = new BotInfoSource(scene);
  const ui = new Ui({
    root: byId('gui'), behind: canvas, chips: byId('panels'), corners: ['top', 'debug', 'side', 'modes', 'panels'].map(id => byId(id)), query: url.q, store: stored,
    info: () => { const f = builder.frame; return f.self && around.get(f.self.pose, f.eye, session.worldMinY, session.panels.status?.gameMode ?? 0, f.now); },
  });
  const shown: UiFrame = { tick: 0, firstPerson: true, inGame: false }, bot: UiSession = { panels: session.panels, account: '', manifest: null, swungAt: 0 };
  /** The files of the session's version, for the 2D side too. (where there are none yet, the scene asks again) */
  function screenData(ref: AssetRef): void {
    void manifestOf(ref).then((m) => { if (ref.manifest === assets?.manifest) bot.manifest = m; }).catch(() => { /* the scene says it over the picture */ });
  }
  function screens(f: Frame): void {
    const { self } = session;
    shown.tick = f.tick; shown.firstPerson = f.mode === 'fp'; shown.inGame = session.inGame && !!f.self;
    bot.account = session.account; bot.game = session.about.game; bot.swungAt = session.swungAt; bot.skin = self.skin; bot.slim = self.slim;
    ui.draw(shown, bot);
  }
  joinLists(settings, look.options, ui);
  const quality = new Quality(settings, { scene, particles, look, entities }), keys = new Keys();
  const options = new Options({ url, settings, camera, keys, view: () => (builder.frame.self ? builder.frame.cam : undefined), loaded: () => session.viewDistance, lowered: () => quality.lowered });
  new Help(keys);
  const extras = new Extras({
    gl, canvas, settings, keys, camera, session, store: stored, replay, scene, ui, crowd: () => entities.crowd, frame: builder.frame,
    hide: (id) => { entities.hidden = id; }, side: byId('side'), hidden: () => ui.switches.hidden,
    second: (f) => draw(f, true),
  });
  const surface = new Surface(canvas), gpu = new GpuTimer(gl), script = new Samples();
  const debug = new DebugOverlay({ net, session, camera, builder, scene, entities, particles, lightning: bolts.lightning, script, passes, gpu }, url.debug);

  let stopped = false;
  /** Where the page is, for the one that loads in its stead. (a free camera that has no place yet is over 0, 0: then it gets what this page was given) */
  function here(): string {
    const { mode } = camera, { x, y, z, yaw, pitch } = builder.frame.cam, { place } = replay;
    return urlFor({ mode, ...(mode !== 'free' ? { cam: null } : (x || z) && { cam: [x, y, z, yaw, pitch].join() }), ...(place && { t: String(Math.round(place.t)), speed: String(place.speed) }) });
  }
  const loadAt = (url: string): void => { history.replaceState(null, '', url); location.reload(); };
  const newBuild = new NewBuild(window.__VIEWER.build, () => extras.filming, () => loadAt(here()));
  let lostAt = '';
  reloadWhenLost(canvas, () => { stopped = true; lostAt = here(); }, notice, () => loadAt(lostAt), () => {
    if (!renderers.every(r => r.restore)) return false; // not all of them can: the page loads again
    for (const r of renderers) r.restore!(gl);
    stopped = false;
    requestAnimationFrame(frame);
    return true;
  });
  function frame(now: number): void {
    if (stopped) return;
    requestAnimationFrame(frame);
    onlooker.picture();
    newBuild.frame(now);
    if (!quality.due(now)) return;
    const start = performance.now();
    passes.frames++;
    surface.resize(quality.scale);
    const f = builder.build(now, clock.serverNow(), canvas.width, canvas.height, bolts.flash);
    // (the third person's rays start at the bot's eye)
    if (f.self) scene.look(f.cam, f.mode === 'tp' ? f.eye : f.cam);
    for (const r of renderers) r.prepare(f);
    extras.before(f);
    draw(f);
    gpu.frameDrawn();
    quality.step(now, gpu.cost, script.mean(30), scene.uploadsAt < now - 1500);
    screens(f);
    info.update(f);
    debug.update(f);
    options.update(now);
    extras.after(f);
    script.push(performance.now() - start);
  }

  net.connect();
  requestAnimationFrame(frame);
}

void main().catch((e) => { notice(`The viewer could not start: ${(e as Error).message}`); console.error(e); });
