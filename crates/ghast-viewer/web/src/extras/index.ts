/// <reference lib="dom" />
/**
 * The extras: things the game does not have, each switched on by itself in the settings (ui/choices.ts, `Extras` and what
 * the camera can do more). One that is off has no listeners, no meshes and no part in a frame, nor has the one that is on
 * by default (what the bot plans) while there is nothing to show.
 */
import { borderAt, sides } from '../border.js';
import type { CameraControl, View } from '../camera.js';
import { forward } from '../math.js';
import type { Crowd } from '../render/entity/crowd.js';
import type { Frame } from '../render/frame.js';
import type { WorldScene } from '../render/scene.js';
import type { Session } from '../session.js';
import { Reader, S } from '../shared/protocol.js';
import { S2 } from '../shared/protocol2.js';
import type { Settings, Store } from '../ui/choices.js';
import { button, el } from '../ui/dom.js';
import type { Key, Keys } from '../ui/keys.js';
import type { ReplayUi } from '../ui/replay.js';
import { versionNumber, type Ui } from '../ui/ui.js';
import type { DataSet } from '../world/dataset.js';
import { BlockBook, spawnRule } from './blocks.js';
import { Capture } from './capture.js';
import { GroundRenderer } from './ground.js';
import { ItemLog } from './itemlog.js';
import { ItemPanel } from './itempanel.js';
import { Labels } from './labels.js';
import { LineRenderer, LineSet } from './lines.js';
import { MapPanel } from './map.js';
import { MarkBar } from './markbar.js';
import { Marks } from './marks.js';
import { blockCard, chunkBorders, footing, groundMarks, hitboxes } from './overlays.js';
import { People, pick, rayAt, type Who } from './people.js';
import { Places } from './places.js';
import { DRAW, Plans } from './plans.js';
import { SecondView } from './second.js';
import { STYLE } from './style.js';
import { Trail } from './trail.js';

export interface ExtrasParts {
  gl: WebGL2RenderingContext; canvas: HTMLCanvasElement;
  settings: Settings; keys: Keys; camera: CameraControl; session: Session; store: Store; replay: ReplayUi;
  scene: WorldScene;
  /** What names and icons of items are made with. */
  ui: Pick<Ui, 'fonts' | 'icons'>;
  crowd(): Crowd;
  /** The frame that is being made or was made last. */
  frame: Frame;
  /** One of the others is not to be drawn: the camera sits in its head. */
  hide(id: number | null): void;
  /** Where the panels of this file go: an element in the page's corner. */
  side: HTMLElement;
  /** The person has hidden all that lies over the picture (F1). */
  hidden(): boolean;
  /** Draws the world of a frame, without what moves by itself. */
  second(f: Frame): void;
}

/** Seconds for a turn around the bot, by the option's value. */
const TURNS = [0, 180, 60, 20];
/** A click: the pointer stays where it is, and not for long. */
const STILL = 5, SHORT = 400;
/** How far a click reaches, blocks; as far as the list of who is around goes in length. */
const REACH = 128, LISTED = 24;

/** An extra while it is on. */
interface Running { off(): void; /** Before the session has a message, also while the tab is hidden and nothing is drawn. */ message?(type: number): void; /** Before anything is drawn. */ before?(f: Frame): void; /** After the world is drawn. */ draw?(f: Frame): void; /** Over the whole picture. */ over?(f: Frame): void; /** After everything. */ after?(f: Frame): void; clear?(): void }

export class Extras {
  readonly people: People;
  private readonly running = new Map<string, Running>();
  private readonly start: Record<string, (value: number) => Running | null>;
  private readonly plans = new Plans();
  private readonly marks = new Marks();
  private readonly places: Places;
  private book: BlockBook | null = null;
  private lineRenderer: LineRenderer | null = null;
  private styled = false;
  /** Who is followed. */
  private subject: { id: number; name: string } | null = null;
  /** The one the camera sits in the head of. */
  private inHead: number | null = null;
  /** What a click on the picture does; the first that takes it. */
  private readonly clicks: Array<(ray: [number, number, number], at: View) => boolean> = [];
  private stopClicks: (() => void) | null = null;

  constructor(private readonly p: ExtrasParts) {
    this.people = new People(p.crowd);
    this.places = new Places(p.store);
    this.start = {
      follow: () => this.follow(), trail: (v) => this.trail(v), plans: () => this.planned(), borders: () => this.borders(), spawnlight: (v) => this.spawnLight(v), hitboxes: () => this.boxes(),
      blockinfo: () => this.blockInfo(), map: () => this.map(), capture: (v) => this.capture(v), marks: () => this.bar(), second: () => this.secondView(),
      glide: () => this.glide(), lens: () => this.lens(), places: () => this.keep(), turntable: (v) => this.turntable(v), itemlog: () => this.items(),
    };
    p.camera.onLost = () => { this.say(`${this.subject?.name ?? 'It'} is gone: back to the bot`); this.release(); };
    p.settings.watch((id) => { if (id in this.start) this.apply(id); });
    for (const id of Object.keys(this.start)) this.apply(id);
  }

  private apply(id: string): void {
    this.running.get(id)?.off();
    this.running.delete(id);
    const v = this.p.settings.value(id);
    if (!v || (id === 'plans' && !this.plans.size)) return;
    this.style();
    const r = this.start[id](v);
    if (r) this.running.set(id, r);
  }

  // ---- called by the page

  private film: Capture | null = null;
  /** A film is being recorded: the page must not go away. */
  get filming(): boolean { return this.film?.filming === true; }

  /** Another version's data is in use. */
  use(set: DataSet): void { try { this.book = new BlockBook(set); } catch (e) { console.error('extras:', e); } }

  /** Every message of the session, before the session has it. */
  message(type: number, { buf, pos, end }: Reader): void {
    if (type === DRAW) { this.plans.handle(new Reader(buf, pos, end)); this.planning(); }
    if (this.running.size) for (const r of this.running.values()) r.message?.(type);
    const { replay } = this.p;
    if (replay.name && Marks.WANTS.has(type)) this.marks.see(type, new Reader(buf, pos, end), replay.head.now, replay.head.jumped);
  }

  /** The world is gone. */
  reset(): void { this.plans.clear(); this.planning(); for (const r of this.running.values()) r.clear?.(); }

  /** Everything is prepared, nothing drawn. */
  before(f: Frame): void { if (this.running.size) for (const r of this.running.values()) r.before?.(f); }

  /** Over the world, under the names. */
  draw(f: Frame): void { if (this.running.size && f.self) for (const r of this.running.values()) r.draw?.(f); }

  /** When all of the picture is there. */
  after(f: Frame): void {
    if (!this.running.size) return;
    const { side, hidden } = this.p, off = hidden();
    if (side.hidden !== off) side.hidden = off;
    for (const r of this.running.values()) r.over?.(f);
    for (const r of this.running.values()) r.after?.(f);
  }

  // ---- shared

  private style(): void { if (!this.styled) { this.styled = true; document.head.append(el('style', { textContent: STYLE })); } }
  private get lines(): LineRenderer { return (this.lineRenderer ??= new LineRenderer(this.p.gl)); }

  private toast: HTMLElement | null = null;
  private toastEnds = 0;
  /** A word to the person, for a moment. */
  say(text: string): void {
    this.style();
    if (!this.toast) { this.toast = el('div', { id: 'toast' }); this.toast.setAttribute('role', 'status'); document.body.append(this.toast); }
    this.toast.textContent = text;
    this.toast.hidden = false;
    clearTimeout(this.toastEnds);
    this.toastEnds = window.setTimeout(() => { this.toast!.hidden = true; }, 2200);
  }

  /** Lines that are made anew by `make` when `every` ms are over. */
  private lined(make: (set: LineSet, f: Frame) => void, every: number, width: number, through = 0): Running {
    const set = new LineSet();
    let at = -Infinity;
    return {
      draw: (f) => { if (f.now - at >= every) { at = f.now; make(set, f); } this.lines.draw(f, set, { width, through }); },
      off: () => this.lineRenderer?.forget(set), clear: () => { set.count = 0; set.version++; at = -Infinity; },
    };
  }

  /** `take` is asked about clicks on the picture until the returned function is called; `first`: before the others. */
  private onClick(take: (ray: [number, number, number], at: View) => boolean, first = false): () => void {
    const { canvas, frame: f } = this.p;
    if (!this.stopClicks) {
      let from: { x: number; y: number; at: number; id: number } | null = null;
      const down = (e: PointerEvent): void => { from = e.isPrimary && e.button === 0 ? { x: e.clientX, y: e.clientY, at: e.timeStamp, id: e.pointerId } : null; };
      const up = (e: PointerEvent): void => {
        if (!from || from.id !== e.pointerId || e.timeStamp - from.at > SHORT || Math.hypot(e.clientX - from.x, e.clientY - from.y) > STILL || !f.self) return;
        const r = canvas.getBoundingClientRect(), ray = rayAt(f.cam, f.fov, f.width / f.height, ((e.clientX - r.left) / r.width) * 2 - 1, 1 - ((e.clientY - r.top) / r.height) * 2);
        this.clicks.some(c => c(ray, f.cam));
      };
      canvas.addEventListener('pointerdown', down); canvas.addEventListener('pointerup', up);
      this.stopClicks = () => { canvas.removeEventListener('pointerdown', down); canvas.removeEventListener('pointerup', up); };
    }
    if (first) this.clicks.unshift(take); else this.clicks.push(take);
    return () => {
      this.clicks.splice(this.clicks.indexOf(take), 1);
      if (!this.clicks.length) { this.stopClicks?.(); this.stopClicks = null; }
    };
  }

  /** How far a ray gets before a block, as far as the page knows the blocks. */
  private wall(at: View, [dx, dy, dz]: readonly number[]): number { return this.p.scene.box.cast(at.x, at.y, at.z, dx, dy, dz, REACH)?.t ?? REACH; }

  // ---- following somebody

  private follow(): Running {
    const { keys, side, camera, hide } = this.p, list = el('div', { className: 'side-list' }), head = el('div', { className: 'side-row' }), rows = new Map<number, HTMLButtonElement>();
    const now = el('span'), back = button('Back (B)', 'Back to the bot', () => this.release());
    head.append(now, back);
    head.hidden = true;
    side.append(head, list);
    let shown = true, at = -Infinity;
    const take = keys.add(
      { code: 'KeyL', name: 'L', does: 'Shows and hides the list of who is around', press: () => { shown = !shown; list.hidden = !shown; } },
      { code: 'KeyB', name: 'B', does: 'Back to the bot', when: () => !!this.subject, press: () => this.release() },
    );
    const unclick = this.onClick((ray, from) => {
      const w = pick(this.people.all(), from, ray, this.wall(from, ray));
      if (w) this.look(w);
      return !!w;
    }, true);
    const refresh = (f: Frame): void => {
      const me = f.self!.pose, far = (w: Who): number => Math.hypot(w.x - me.x, w.y - me.y, w.z - me.z);
      const who = [...this.people.all()].filter(w => w.alive).map(w => ({ w, d: far(w) })).sort((a, b) => Number(b.w.player) - Number(a.w.player) || a.d - b.d).slice(0, LISTED);
      const gone = new Set(rows.keys());
      who.forEach(({ w, d }, i) => {
        gone.delete(w.id);
        let b = rows.get(w.id);
        if (!b) { b = button('', '', () => { const n = this.people.get(w.id); if (n) this.look(n); }); b.append(el('span'), el('small')); rows.set(w.id, b); }
        const text = `${Math.round(d)} m`;
        if (b.children[0].textContent !== w.name) b.children[0].textContent = w.name;
        if (b.children[1].textContent !== text) b.children[1].textContent = text;
        b.classList.toggle('player', w.player); b.classList.toggle('on', this.subject?.id === w.id);
        if (list.children[i] !== b) list.insertBefore(b, list.children[i] ?? null);
      });
      for (const id of gone) { rows.get(id)!.remove(); rows.delete(id); }
      list.classList.toggle('empty', !who.length);
    };
    return {
      // (the free camera asks nobody for eyes: the one it was in the head of is seen again)
      before: () => { if (this.inHead !== null && camera.mode !== 'fp') hide(this.inHead = null); },
      after: (f) => {
        const name = this.subject ? `Following ${this.subject.name}` : '';
        if (now.textContent !== name) { now.textContent = name; head.hidden = !name; }
        if (f.self && shown && f.now - at > 500) { at = f.now; refresh(f); }
      },
      off: () => { take(); unclick(); head.remove(); list.remove(); this.release(); },
    };
  }

  /** Through its eyes, or around it. */
  look(w: Who): void {
    const { camera, frame, hide } = this.p;
    this.subject = { id: w.id, name: w.name };
    camera.follow(() => { const e = this.people.eyes(w.id, frame); hide(this.inHead = e && camera.mode === 'fp' ? w.id : null); return e; });
    if (camera.mode === 'free') camera.setMode('tp');
  }
  private release(): void { if (this.p.camera.subject) this.p.camera.follow(null); this.subject = null; this.p.hide(this.inHead = null); }

  // ---- in the world

  private trail(minutes: number): Running {
    const { session } = this.p, trail = new Trail(), keep = minutes * 60_000;
    const r = this.lined((set, f) => trail.lines(set, f.serverNow, keep, f.self!.pose), 100, 3, 0.25);
    return {
      ...r,
      // (every place the server told, not the one of every picture: there may be few of those, and none in a hidden tab)
      message: (type) => { if (type === S.POSE) trail.take(session.bot.samples, keep); },
      draw: (f) => { trail.take(session.bot.samples, keep); r.draw!(f); },
      clear: () => { trail.clear(); r.clear!(); },
    };
  }

  private planned(): Running {
    const labels = new Labels(), { session, canvas } = this.p;
    let seen = -1;
    // (right over the picture: the HUD and the buttons come after it in the page and lie over the labels)
    canvas.after(labels.box);
    const r = this.lined((set, f) => {
      if (seen === this.plans.version) return;
      seen = this.plans.version;
      labels.set(this.plans.lines(set, session.worldMinY, f.cam));
    }, 100, 3, 0.3);
    return {
      ...r,
      after: (f) => labels.update(f, this.p.hidden()),
      // (the labels too: nothing is drawn while the bot is not in game)
      clear: () => { seen = -1; labels.clear(); r.clear!(); }, off: () => { labels.box.remove(); r.off(); },
    };
  }
  /** It is on by default, and there is nothing of it on the page before the bot's program draws something. */
  private planning(): void { if (this.plans.size > 0 !== this.running.has('plans')) this.apply('plans'); }

  private borders(): Running {
    const { session, scene } = this.p;
    return this.lined((set, f) => {
      const info = scene.link.info ?? session.world, bottom = info?.minY ?? 0;
      chunkBorders(set, f.cam.x, f.cam.y, f.cam.z, bottom, bottom + (info?.height ?? 256));
    }, 100, 1.5);
  }

  private boxes(): Running { return this.lined((set, f) => hitboxes(set, this.people.all(), f.cam, 64, this.inHead), 0, 1.5); }

  private spawnLight(value: number): Running | null {
    const { gl, scene, session } = this.p;
    const ground = new GroundRenderer(gl);
    let at = -Infinity, waits = false, over = false;
    const ask = async (f: Frame): Promise<void> => {
      const { book } = this, { info } = scene.link;
      if (!book || !info) return;
      const { x, y, z } = f.mode === 'free' ? f.cam : f.self!.pose, places = footing(scene.box, x, y, z, 19, 10), n = places.length / 3, both = new Int32Array(n * 6);
      // the ground, then the open block over it
      for (let i = 0; i < n; i++) for (let k = 0; k < 2; k++) { both[i * 6 + k * 3] = places[i * 3]; both[i * 6 + k * 3 + 1] = places[i * 3 + 1] - 1 + k; both[i * 6 + k * 3 + 2] = places[i * 3 + 2]; }
      waits = true;
      const a = n ? await scene.link.ask(both) : null;
      waits = false;
      if (over || (n && !a)) return;
      const light = Uint8Array.from({ length: n }, (_, i) => a!.light[i * 2 + 1]);
      ground.set(groundMarks(places, light, a?.states ?? [], book, spawnRule(versionNumber(session.about.game), info), value > 1));
    };
    return {
      draw: (f) => { if (!waits && f.now - at > 500) { at = f.now; void ask(f); } ground.draw(f); },
      clear: () => ground.set({ at: new Int32Array(0), spawn: [], count: 0 }), off: () => { over = true; ground.dispose(); },
    };
  }

  private blockInfo(): Running | null {
    const { scene, side, session } = this.p;
    const card = el('div', { className: 'side-card', hidden: true }), title = el('b'), text = el('div'), frame = new LineSet();
    card.append(title, text);
    side.append(card);
    let pinned: { x: number; y: number; z: number } | null = null, at = -Infinity, shown = '', key = '';
    const cast = (from: View, ray: readonly number[]) => scene.box.cast(from.x, from.y, from.z, ray[0], ray[1], ray[2], REACH);
    const unclick = this.onClick((ray, from) => {
      const hit = cast(from, ray), same = hit && pinned && hit.x === pinned.x && hit.y === pinned.y && hit.z === pinned.z;
      pinned = hit && !same ? { x: hit.x, y: hit.y, z: hit.z } : null;
      return true;
    });
    const none = (): void => { card.hidden = true; frame.count = 0; frame.version++; shown = ''; key = ''; };
    const read = async (b: { x: number; y: number; z: number }): Promise<void> => {
      const { info, heights } = scene.link, next = scene.box.outlineOf(b.x, b.y, b.z), k = `${b.x},${b.y},${b.z},${next}`;
      if (k !== key) {
        key = k;
        frame.begin(b.x, b.y, b.z);
        for (const s of next) frame.box(b.x + s[0], b.y + s[1], b.z + s[2], b.x + s[3], b.y + s[4], b.z + s[5], 0xffd84a);
      }
      // the light is that of the open block before it, where it is seen; the block's own for one that lets light in
      const a = await scene.link.ask(Int32Array.of(b.x, b.y, b.z, b.x, b.y + 1, b.z));
      if (!a || k !== key || !this.book) return;
      const biome = heights.get(`${b.x >> 4},${b.z >> 4}`)?.biomes[(b.x & 15) + 16 * (b.z & 15)], c = blockCard(this.book, a.states[0], scene.box.opaqueAt(b.x, b.y, b.z) ? a.light[1] : a.light[0], { x: b.x, y: b.y + session.worldMinY, z: b.z }, biome === undefined ? undefined : info?.biomes[biome]?.name);
      const all = [c.title, ...c.lines].join('\n');
      if (all === shown) return;
      shown = all;
      title.textContent = c.title; text.textContent = c.lines.join('\n');
      card.hidden = false;
    };
    return {
      draw: (f) => {
        if (f.now - at > 150) {
          at = f.now;
          // (around the bot the middle of the picture is the bot)
          const from = this.p.camera.mode === 'free' ? f.cam : f.eye, b = pinned ?? cast(from, forward(from.yaw, from.pitch));
          if (b) void read(b); else none();
        }
        this.lines.draw(f, frame, { width: 2, through: 0.3 });
      },
      clear: () => { pinned = null; none(); }, off: () => { unclick(); card.remove(); this.lineRenderer?.forget(frame); },
    };
  }

  // ---- on the page

  private map(): Running | null {
    const { scene, side, keys, session, camera } = this.p;
    const map = new MapPanel({ link: scene.link, book: () => this.book, people: () => this.people.all(), resized: () => { /* the side's own size does not change */ } });
    side.prepend(map.corner);
    const take = keys.add(
      { code: 'KeyM', name: 'M', does: 'The large map', press: () => map.toggle() },
      { code: 'Escape', name: '', does: '', when: () => map.open, press: () => map.toggle(false) },
    );
    const at: View = { x: 0, y: 0, z: 0, yaw: 0, pitch: 0 }, edge = sides();
    return {
      after: (f) => {
        if (!f.self) return;
        Object.assign(at, { x: f.self.pose.x, y: f.self.pose.y, z: f.self.pose.z, yaw: f.self.pose.yaw });
        map.update({ now: f.now, bot: at, cam: camera.mode === 'free' ? f.cam : null, view: session.viewDistance, below: session.worldMinY, border: session.border && borderAt(session.border, f.tick + f.partial, edge) });
      },
      clear: () => map.clear(), off: () => { take(); map.dispose(); },
    };
  }

  private secondView(): Running | null {
    const { gl, camera, scene, second, hidden, side, hide } = this.p;
    // (the element is a hole in the page: what one sees in it is the picture behind)
    const place = button('', 'Click: the small view becomes the large one', () => { camera.setMode(camera.mode === 'fp' ? 'tp' : 'fp'); place.blur(); });
    place.className = 'side-second';
    place.setAttribute('aria-label', place.title);
    side.prepend(place);
    // (it is always of the bot, also while the large one is of somebody else)
    const v = new SecondView(gl, place, camera, (s) => { hide(null); scene.glance(s); second(s); hide(this.inHead); });
    return {
      before: (f) => { if (!hidden() && v.before(f)) scene.glance(f); },
      over: (f) => { if (!hidden()) v.after(f); }, off: () => { place.remove(); v.dispose(); },
    };
  }

  private items(): Running {
    const { side, session, replay, ui } = this.p, log = new ItemLog(session.panels), now = (): number => (replay.name ? replay.head.now : performance.now());
    const panel = new ItemPanel(log, () => ({ fonts: ui.fonts, icons: ui.icons, version: versionNumber(session.about.game) }), now, () => (session.inGame && session.revision === 1 ?'Not in this old recording: it knows only the hotbar' : ''));
    let timer = 0;
    const look = (): boolean => log.look(now(), !session.inGame || session.revision === 1 || (!!replay.name && replay.head.jumped), !!replay.name && replay.head.speed === 0);
    // (after the last message for a while nothing else says that it has come to rest)
    const later = (): void => { timer ||= window.setTimeout(() => { timer = 0; if (look()) later(); }, 300); };
    side.append(panel.box);
    later();
    return {
      message: (type) => { if (look() || type === S2.INVENTORY2 || type === S2.WINDOW || type === S2.STATUS) later(); },
      after: (f) => { if (!side.hidden) panel.update(f.now); },
      off: () => { clearTimeout(timer); panel.box.remove(); },
    };
  }

  private capture(value: number): Running {
    const { canvas, keys, side } = this.p, hud = value === 1;
    const cap = new Capture(canvas, () => Array.from(document.querySelectorAll<HTMLCanvasElement>('#cross, #gui canvas')),(t) => this.say(t)), row = el('div', { className: 'side-row' });
    this.film = cap;
    const film = button('Film', 'Starts and ends a film (R)', () => cap.toggle(hud));
    row.append(button('Picture', 'Saves a picture (F2)', () => cap.picture(hud)), ...(Capture.films ? [film] : []));
    side.append(row);
    const list: Key[] = [
      { code: 'F2', shift: false, name: 'F2', does: `Saves a picture ${hud ? 'with' : 'without'} the HUD`, press: () => cap.picture(hud) },
      { code: 'F2', shift: true, name: 'Shift F2', does: `Saves a picture ${hud ? 'without' : 'with'} the HUD`, press: () => cap.picture(!hud) },
      ...(Capture.films ? [{ code: 'KeyR', name: 'R', does: 'Starts and ends a film', press: () => cap.toggle(hud) }] : []),
    ];
    const take = keys.add(...list);
    return {
      after: () => {
        const now = performance.now(), s = Math.floor(cap.length(now) / 1000), text = cap.filming ? `Stop ${Math.floor(s / 60)}:${String(s % 60).padStart(2, '0')}` : 'Film';
        if (film.textContent !== text) { film.textContent = text; film.classList.toggle('filming', cap.filming); }
        cap.frame(now);
      },
      off: () => { take(); row.remove(); cap.dispose(); },
    };
  }

  private bar(): Running | null {
    const { replay, keys } = this.p;
    if (!replay.name) return null; // (the live view has no time bar)
    const bar = new MarkBar(replay, this.marks, (t) => this.say(t)), take = keys.add(...bar.keys);
    return { after: () => bar.update(), off: () => { take(); bar.dispose(); } };
  }

  // ---- the camera

  private glide(): Running {
    const { camera } = this.p;
    camera.setGlide(true);
    camera.onSpeed = (v) => this.say(`${v < 10 ? v.toFixed(1) : Math.round(v)} blocks a second`);
    return { off: () => camera.setGlide(false) };
  }

  private lens(): Running {
    const { camera: { lens }, keys } = this.p;
    const take = keys.add({ code: 'KeyC', name: 'C (hold)', does: 'Looks closer; the wheel makes it stronger', press: () => { lens.on = true; }, release: () => { lens.on = false; } });
    return { off: () => { take(); lens.on = false; } };
  }

  private keep(): Running {
    const { keys, camera, frame, session, scene } = this.p, digits = Array.from({ length: 9 }, (_, i) => `Digit${i + 1}`), free = (): boolean => camera.mode === 'free';
    const world = (): string => `${session.account}|${(scene.link.info ?? session.world)?.type ?? ''}`, number = (e: KeyboardEvent): number => Number(e.code.slice(-1));
    const save = (n: number): void => { const { cam } = frame; this.places.set(world(), n, { ...cam, y: cam.y + session.worldMinY }); this.say(`Place ${n} saved`); };
    const take = keys.add(
      { code: digits, shift: false, name: '1 … 9', does: 'In the free camera: goes to the place, or saves it when there is none', when: free, press: (e) => {
        const n = number(e), v = this.places.get(world(), n);
        if (v) camera.place({ ...v, y: v.y - session.worldMinY }); else save(n);
      } },
      { code: digits, shift: true, name: 'Shift 1 … 9', does: 'In the free camera: saves the place', when: free, press: (e) => save(number(e)) },
    );
    return { off: take };
  }

  private turntable(value: number): Running {
    const { camera } = this.p;
    camera.turning = (2 * Math.PI) / TURNS[value];
    if (camera.mode !== 'tp') camera.setMode('tp');
    return { off: () => { camera.turning = 0; } };
  }
}
