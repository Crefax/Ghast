/// <reference lib="dom" />
/**
 * The 2D side on the page: the panels in their order, the keys and buttons that open the player list, the inventory and
 * the chat, and the data they are drawn with. It only shows: nothing here sends anything.
 */
import type { AssetManifest } from '../shared/data.js';
import type { Item } from '../shared/protocol2.js';
import { UiAssets, asBitmap, browserLoader, type Loader } from './assets.js';
import { drawFigure } from './figure.js';
import { Sprites, countsAnew, guiScale, type Box, type View } from './gui.js';
import { ItemIcons, type ItemSource } from './icons.js';
import { Layer } from './layer.js';
import { InfoCard, PositionCard, type BotInfo } from './panels/cards.js';
import { ChatPanel } from './panels/chat.js';
import { Crosshair, Hotbar } from './panels/hotbar.js';
import { ActionBarLine, HeldName, Titles } from './panels/messages.js';
import { PlayerList } from './panels/players.js';
import { ContainerScreen, Tooltip } from './panels/screen.js';
import { Sidebar } from './panels/sidebar.js';
import { StatusBars } from './panels/status.js';
import { BossBarList, EffectIcons } from './panels/top.js';
import { SLOT, type PanelState } from './state.js';
import { Switches, type Store } from './switches.js';
import { LINE, Fonts } from './text.js';
import { attackTicks } from './weapons.js';

/** What the page knows about the session, read in every frame. */
export interface UiSession {
  panels: PanelState;
  account: string;
  /** The session's version, `1.8.9` when the server names none. */
  game?: string;
  /** The files of its version, null until they are known. */
  manifest: AssetManifest | null;
  /** The client tick the bot last swung its arm in; every tick while it digs. */
  swungAt: number;
  /** The bot's skin as it is served. */
  skin?: string;
  slim?: boolean;
}

export interface UiFrame { tick: number; firstPerson: boolean; inGame: boolean }

export interface UiOptions {
  /** Where the canvases go: an element over the picture, over the whole page. */
  root: HTMLElement;
  /** Where the crosshair goes: beside the picture's canvas, so that it can invert it. */
  behind: HTMLElement;
  /** Where the buttons go; none are made without it. */
  chips?: HTMLElement | null;
  /** The page's own text and buttons in the upper corners. */
  corners?: HTMLElement[];
  query?: URLSearchParams;
  store: Store;
  /** For the cards of panels/cards.ts: asked once per tick, and only while one of them is shown. */
  info?(): BotInfo | null;
  /** Below the manifest's names. */
  base?: string;
  loader?: Loader;
}

const NO_SPRITES = new Sprites({ sprites: {} }, () => null);

/** The version as one number: the minor of 1.x, else the major. */
export function versionNumber(game = '1.8.9'): number {
  const [major, minor] = game.split('.').map(Number);
  return (major === 1 ? minor : major) || 8;
}

type Opened = 'players' | 'screen' | 'chat';

export class Ui {
  readonly fonts = new Fonts();
  readonly switches: Switches;
  readonly icons: ItemIcons;
  private readonly loader: Loader;
  private assets: UiAssets | null = null;
  private manifest: AssetManifest | null = null;
  /** The language file and the fonts the texts are made with now. */
  private textsOf: unknown[] = [];
  /** Another number when a picture with sprites arrived: what was drawn without it is drawn again. */
  private sheets = 0;
  private readonly chat = new ChatPanel();
  private readonly screen: ContainerScreen;
  private readonly layers: Layer[];
  private readonly back = document.createElement('div');
  private readonly log = document.createElement('div');
  private readonly buttons = new Map<Opened, HTMLButtonElement>();
  private readonly view: View;
  private session: UiSession | null = null;
  /** Something other than the session changed: sizes, keys, the pointer, data. */
  private dirty = true;
  private lastTick = -1;
  private lastChanges = -1;
  private lastShown = '';
  /** Tab is held. */
  private held = false;
  private readonly opened = { players: false, screen: false, chat: false };
  /** The container that was shut on the page although the bot still has it open. */
  private shut: number | null = null;
  private prevSwing = -100;
  private swing = -100;
  private readonly watch = new ResizeObserver(() => this.measure());
  /** The replay's controls, once they are there. */
  private bar: HTMLElement | null = null;

  constructor(private readonly o: UiOptions) {
    this.switches = new Switches(o.store, o.query);
    this.loader = o.loader ?? browserLoader();
    const of = (): UiAssets | null => this.assets;
    const source: ItemSource = {
      items: () => of()?.items() ?? null, blocks: () => of()?.blocks() ?? null, entities: () => of()?.entities() ?? null,
      itemTexture: (t, f) => of()?.itemTexture(t, f) ?? null, blockTexture: (t, f) => of()?.blockTexture(t, f) ?? null,
      entityTexture: n => of()?.entityTexture(n) ?? null, skin: p => of()?.skin(p) ?? null, glint: () => of()?.glint() ?? null,
    };
    this.icons = new ItemIcons(source, () => this.view.version);
    this.screen = new ContainerScreen((v, w, h, right, down) => {
      const s = this.session, id = this.idOf(v.account), skin = of()?.skin(s?.skin, id), slim = s?.skin ? !!s.slim : !!of()?.defaultSlim(id);
      const worn = [SLOT.FEET, SLOT.LEGS, SLOT.CHEST, SLOT.HEAD].map(n => v.state.slot(n));
      if (!skin) return null;
      const inHand = (it: Item | null, left: boolean) => (it ? this.icons.inHand(it, left, v.tick) : []);
      return drawFigure(source, { slim, skin, worn, held: [inHand(v.state.held, false), inHand(v.state.offHand, true)], right, down }, w, h, v.scale);
    });
    this.view = {
      state: null as unknown as PanelState, fonts: this.fonts, sprites: NO_SPRITES, icons: this.icons, switches: this.switches, tick: 0,
      w: 320, h: 240, scale: 1, bottom: 240, corners: [], version: 8, family: 'legacy', firstPerson: true, account: '', attack: 1,
      open: { chat: false, players: false, screen: false }, info: null, pointer: null, skins: 0,
      skin: (path, id) => { const t = of()?.skin(path, id); return t ? asBitmap(t) : null; },
    };
    const cross = new Layer(new Crosshair()), position = new PositionCard();
    this.layers = [cross, ...[
      position, new InfoCard(position),
      new Hotbar(), new StatusBars(), new EffectIcons(), new BossBarList(), new Sidebar(), new HeldName(), new ActionBarLine(), new Titles(), this.chat, new PlayerList(),
      this.screen, new Tooltip(this.screen),
    ].map(p => new Layer(p))];
    this.build(cross);
    this.listen();
    this.measure();
  }

  // ---- the page

  private build(cross: Layer): void {
    const { root, behind, chips } = this.o;
    cross.canvas.id = 'cross';
    behind.after(cross.canvas);
    this.back.id = 'gui-back';
    this.back.hidden = true;
    this.log.id = 'chat-log';
    this.log.hidden = true;
    this.log.setAttribute('role', 'log');
    this.log.setAttribute('aria-label', 'Chat');
    this.log.tabIndex = 0;
    for (const l of this.layers.slice(1)) {
      if (l.panel === this.screen) root.append(this.back);
      l.canvas.setAttribute('aria-hidden', 'true');
      root.append(l.canvas);
    }
    root.append(this.log);
    if (!chips) return;
    for (const [what, label, title] of [['players', 'Players', 'The player list (hold Tab)'], ['screen', 'Inventory', 'The bot\'s inventory, or what it has open (E)'], ['chat', 'Chat', 'The chat (T)']] as const) {
      const b = document.createElement('button');
      b.type = 'button';
      b.textContent = label;
      b.title = title;
      b.dataset.panel = what;
      b.addEventListener('click', (e) => { this.toggle(what); if (e.detail > 0) b.blur(); });
      chips.append(b);
      this.buttons.set(what, b);
    }
  }

  private listen(): void {
    addEventListener('keydown', (e) => { if (this.key(e)) e.preventDefault(); });
    addEventListener('keyup', (e) => { if (e.code === 'Tab') this.hold(false); });
    addEventListener('blur', () => this.hold(false));
    addEventListener('resize', () => this.measure());
    this.watch.observe(this.o.root);
    for (const c of this.o.corners ?? []) this.watch.observe(c);
    // the pointer matters over the screen only: that is where there are slots
    const point = (e: PointerEvent | null) => {
      const css = this.view.scale / (window.devicePixelRatio || 1);
      this.view.pointer = e ? { x: e.clientX / css, y: e.clientY / css } : null;
      this.dirty = true;
    };
    this.back.addEventListener('pointermove', point);
    this.back.addEventListener('pointerleave', (e) => { if (e.pointerType === 'mouse') point(null); });
    this.back.addEventListener('pointerdown', (e) => {
      point(e);
      const b = this.screen.box(this.view), at = this.view.pointer!;
      if (!b || at.x < b.x || at.y < b.y || at.x > b.x + b.w || at.y > b.y + b.h) this.toggle('screen', false);
    });
    this.back.addEventListener('wheel', (e) => { e.preventDefault(); if (this.screen.scroll(Math.sign(e.deltaY), this.view)) this.dirty = true; }, { passive: false });
    this.log.addEventListener('wheel', (e) => { e.preventDefault(); this.scrollChat(-Math.sign(e.deltaY) * (e.shiftKey ? 1 : 3)); }, { passive: false });
    let from: number | null = null;
    this.log.addEventListener('pointerdown', (e) => { from = e.pointerType === 'touch' ? e.clientY : null; });
    this.log.addEventListener('pointermove', (e) => {
      if (from === null) return;
      const step = (LINE * this.view.scale) / (window.devicePixelRatio || 1), lines = Math.trunc((e.clientY - from) / step);
      if (lines) { from += lines * step; this.scrollChat(lines); }
    });
    for (const end of ['pointerup', 'pointercancel'] as const) this.log.addEventListener(end, () => { from = null; });
  }

  private scrollChat(lines: number): void { this.chat.scroll(lines, this.view); this.dirty = true; }

  /** Whether the key was one of ours. Nothing is when something on the page has the focus: it may want the key itself. */
  private key(e: KeyboardEvent): boolean {
    if (e.ctrlKey || e.metaKey || e.altKey || e.isComposing) return false;
    const on = document.activeElement, ours = !on || on === document.body || on === this.log;
    if (!ours) return false;
    switch (e.code) {
      case 'Tab': if (e.shiftKey || on === this.log) return false; this.hold(true); return true;
      case 'F1': if (!e.repeat) { this.switches.hideAll(); this.dirty = true; } return true;
      case 'KeyE': if (!e.repeat) this.toggle('screen'); return true;
      case 'KeyT': if (!e.repeat) this.toggle('chat'); return true;
      case 'Escape': if (!this.opened.screen && !this.opened.chat && !this.view.open.screen) return false; this.toggle('screen', false); this.toggle('chat', false); return true;
      case 'PageUp': case 'PageDown': if (!this.opened.chat) return false; this.scrollChat((e.code === 'PageUp' ? 1 : -1) * (this.chat.page(this.view) - 1)); return true;
      default: return false;
    }
  }

  private hold(down: boolean): void { if (this.held !== down) { this.held = down; this.dirty = true; } }

  toggle(what: Opened, on?: boolean): void {
    const now = what === 'screen' ? this.view.open.screen : this.opened[what], next = on ?? !now;
    this.opened[what] = next;
    if (what === 'screen') { this.shut = next ? null : this.session?.panels.window?.id ?? null; if (!next) this.view.pointer = null; }
    this.dirty = true;
  }

  /** The page's size and what of it is taken. */
  private measure(): void {
    const { view: v, o } = this, dpr = window.devicePixelRatio || 1, w = Math.max(1, Math.round(o.root.clientWidth * dpr)), h = Math.max(1, Math.round(o.root.clientHeight * dpr));
    v.scale = guiScale(w, h, this.switches.value('scale'));
    v.w = Math.ceil(w / v.scale); v.h = Math.ceil(h / v.scale);
    const css = v.scale / dpr, box = (e: Element): Box => { const r = e.getBoundingClientRect(); return { x: r.left / css, y: r.top / css, w: r.width / css, h: r.height / css }; };
    v.corners = (o.corners ?? []).map(box).filter(b => b.w > 0 && b.h > 0);
    // over the replay's controls, and over a phone's own bar
    const inset = parseFloat(getComputedStyle(o.root).paddingBottom) || 0;
    v.bottom = Math.floor(Math.min(h / v.scale - inset / css, this.bar ? box(this.bar).y - 2 : Infinity));
    this.dirty = true;
  }

  // ---- the data

  /** Which data set is drawn with. */
  private use(manifest: AssetManifest | null): void {
    if (manifest === this.manifest) return;
    this.manifest = manifest;
    this.assets?.dispose();
    this.textsOf = [];
    this.assets = manifest && new UiAssets(manifest.files, this.o.base ?? 'v2/', this.loader, (what) => {
      if (what === 'gui') this.sheets++;
      if (what === 'item') this.icons.arrived();
      if (what === 'skin' || what === 'item') this.view.skins++;
      if (what === 'font') this.fonts.refresh();
      this.dirty = true;
    });
    this.icons.arrived();
    this.dirty = true;
  }

  /** Fonts and texts once their files are there. */
  private texts(): boolean {
    const a = this.assets, lang = a?.lang() ?? null, fonts = a?.fonts(this.view.version >= 13) ?? null;
    if (!a || !fonts) return false;
    if (this.textsOf[0] !== fonts || this.textsOf[1] !== lang) {
      this.textsOf = [fonts, lang];
      this.fonts.set(fonts, key => (lang && Object.hasOwn(lang, key) ? lang[key] : undefined), what => a.inline(what, (name, id) => a.skin(this.skinOf(name, id), id)));
    }
    return true;
  }

  private player(name: string | undefined, id: string | undefined) {
    const all = this.session?.panels.tabList?.players;
    if (!all) return undefined;
    return id !== undefined && Object.hasOwn(all, id) ? ([id, all[id]] as const) : name === undefined ? undefined : Object.entries(all).find(([, p]) => p.name === name);
  }
  private skinOf(name?: string, id?: string): string | undefined { return this.player(name, id)?.[1].skin; }
  private idOf(name: string): string { return this.player(name, undefined)?.[0] ?? ''; }

  // ---- every frame

  /** Called for every picture; costs a few comparisons while nothing changed. */
  draw(f: UiFrame, s: UiSession): void {
    this.use(s.manifest);
    const { panels } = s, shown = `${f.firstPerson},${f.inGame},${s.account}`;
    if (!this.dirty && f.tick === this.lastTick && panels.changes === this.lastChanges && shown === this.lastShown) return;
    const { view: v } = this;
    this.session = s;
    // (the look goes with the pictures: an old recording is drawn with 1.8.9's, whatever its version was)
    v.state = panels; v.version = versionNumber(s.manifest?.id ?? s.game); v.family = v.version < 13 ? 'legacy' : v.version < 20 ? 'classic' : 'modern';
    v.account = s.account; v.firstPerson = f.firstPerson;
    const stepped = f.tick !== this.lastTick;
    v.tick = this.fonts.tick = f.tick;
    v.attack = this.attack(f.tick, s);
    if (!this.switches.on('info') && !this.switches.on('position')) v.info = null; else if (stepped || !v.info) v.info = this.o.info?.() ?? null;
    this.windows(panels);
    this.lastTick = f.tick; this.lastChanges = panels.changes; this.lastShown = shown; this.dirty = false;
    v.sprites = this.assets?.sprites() ?? NO_SPRITES;
    if (!this.bar && (this.bar = document.getElementById('rec-bar'))) { this.watch.observe(this.bar); this.measure(); }
    const ready = f.inGame && this.texts() && v.sprites !== NO_SPRITES;
    if (stepped && ready) for (const l of this.layers) l.panel.tick?.(v);
    const visible = ready && !this.switches.hidden, common = `${v.scale},${v.w},${v.h},${v.bottom},${v.version},${this.fonts.version},${this.icons.version},${this.sheets},${this.switches.version}`;
    for (const l of this.layers) {
      // F1 takes the HUD away, not what was opened
      const asked = l.panel === this.screen || l.panel.name === 'tooltip' || (l.panel === this.chat && v.open.chat);
      if (l.update(v, common, visible || (ready && asked)) && l.panel === this.chat) this.chatText();
      if (l.late) this.dirty = true;
    }
    const back = !(ready && v.open.screen && this.screen.box(v));
    if (this.back.hidden !== back) this.back.hidden = back;
    if (this.log.hidden !== !(ready && v.open.chat)) { this.log.hidden = !(ready && v.open.chat); this.chatText(); }
  }

  /** What is open: by hand, or because the bot opened it. */
  private windows(panels: PanelState): void {
    const { open } = this.view, id = panels.window?.id ?? null;
    if (id !== this.shut) this.shut = null;
    open.players = this.held || this.opened.players;
    open.chat = this.opened.chat;
    open.screen = this.opened.screen || (id !== null && this.shut === null && this.switches.on('containers'));
    for (const [what, b] of this.buttons) {
      const on = String(open[what]);
      if (b.getAttribute('aria-pressed') !== on) { b.setAttribute('aria-pressed', on); b.classList.toggle('on', open[what]); }
    }
  }

  /** How far the attack has recovered: the arm that swings once hits, the one that swings in every tick digs. */
  private attack(tick: number, s: UiSession): number {
    if (s.swungAt !== this.swing) { this.prevSwing = this.swing; this.swing = s.swungAt; }
    if (this.swing - this.prevSwing <= 2 || countsAnew(tick, this.swing)) return 1;
    return Math.min(1, Math.max(0, tick - this.swing) / attackTicks(s.panels.held, this.view.version));
  }

  /** The open chat's text over its picture, invisible: to be selected and read aloud. */
  private chatText(): void {
    const { log, view: v } = this, css = v.scale / (window.devicePixelRatio || 1), lines = this.chat.text(v), box = v.open.chat ? this.chat.box(v) : null;
    if (!box) { log.replaceChildren(); return; }
    Object.assign(log.style, { left: `${box.x * css}px`, top: `${box.y * css}px`, width: `${box.w * css}px`, height: `${box.h * css}px`, fontSize: `${8 * css}px`, lineHeight: `${LINE * css}px` });
    const rows = lines.map((l) => {
      const e = document.createElement('div');
      e.textContent = l.text;
      e.style.left = `${(l.x - box.x) * css}px`; e.style.top = `${(l.y - box.y) * css}px`;
      return e;
    });
    log.replaceChildren(...rows);
    // as wide as the letters under it
    const wide = rows.map(e => e.offsetWidth);
    rows.forEach((e, i) => { if (wide[i] > 0 && lines[i].w > 0) e.style.transform = `scaleX(${(lines[i].w * css) / wide[i]})`; });
  }

  /** For the statistics: how often each panel was drawn, and how long that took on average (ms). */
  get stats(): Record<string, { draws: number; ms: number }> {
    return Object.fromEntries(this.layers.map(l => [l.panel.name, { draws: l.draws, ms: l.draws ? l.ms / l.draws : 0 }]));
  }

  /** An option was changed elsewhere (a settings dialog). */
  changed(): void { this.measure(); }
}
