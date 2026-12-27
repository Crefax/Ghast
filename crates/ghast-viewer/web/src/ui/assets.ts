/// <reference lib="dom" />
/**
 * The data of the 2D side: the files of the session's version that the manifest names (shared/data.ts), each loaded when
 * something first asks for it. Fonts, texts and sprites are asked for at once; items when there is one to draw.
 */
import type { AssetManifest, BlockTexture, BlocksFile } from '../shared/data.js';
import { ENTITY_PACKS, type EntitiesFile } from '../shared/entity-data.js';
import { GUI_ATLASES, IMAGE_PACKS, UNICODE_PACKS, type FontFile, type GuiFile, type LangFile } from '../shared/gui-data.js';
import type { ItemsFile } from '../shared/item-data.js';
import type { InlinePicture } from './text.js';
import type { Inline } from './components.js';
import { Font, browserGlyphs, type Fallback, type GlyphCanvas, type UnicodeSource } from './font.js';
import { Sprites } from './gui.js';
import type { ItemSource } from './icons.js';
import { pixels, type Bitmap } from './raster.js';
import type { Texels } from './solid.js';

type Files = AssetManifest['files'];
type FileKey = keyof Files;

/** What a browser does for it; the tests have their own. */
export interface Loader {
  bytes(url: string): Promise<ArrayBuffer>;
  /** The pixels of a PNG file. */
  png(data: ArrayBuffer): Promise<Bitmap>;
  /** For the characters the game's fonts do not have. */
  fallback: Fallback;
}

export function browserLoader(): Loader {
  const canvas = document.createElement('canvas'), glyphs = document.createElement('canvas');
  glyphs.width = 96; glyphs.height = 48;
  const pen = glyphs.getContext('2d', { willReadFrequently: true })!;
  pen.fillStyle = '#fff';
  return {
    async bytes(url) {
      const r = await fetch(url);
      if (!r.ok) throw new Error(`${url}: ${r.status}`);
      return r.arrayBuffer();
    },
    async png(data) {
      const image = await createImageBitmap(new Blob([data], { type: 'image/png' }), { premultiplyAlpha: 'none', colorSpaceConversion: 'none' });
      canvas.width = image.width; canvas.height = image.height;
      const ctx = canvas.getContext('2d', { willReadFrequently: true })!;
      ctx.clearRect(0, 0, image.width, image.height);
      ctx.drawImage(image, 0, 0);
      image.close();
      const { width, height, data: px } = ctx.getImageData(0, 0, canvas.width, canvas.height);
      canvas.width = canvas.height = 0;
      return { width, height, data: px as Uint8ClampedArray<ArrayBuffer> };
    },
    fallback: browserGlyphs(pen as unknown as GlyphCanvas),
  };
}

const texels = (b: Bitmap): Texels => ({ px: pixels(b), w: b.width, h: b.height });
/** Names of the default skins, in the order the game picks them by a player's id. */
const DEFAULT_SKINS = ['alex', 'ari', 'efe', 'kai', 'makena', 'noor', 'steve', 'sunny', 'zuri'];

type What = 'gui' | 'font' | 'item' | 'skin';

/** What did not come is asked for again after so many ms, and after twice as many every time it fails again, up to the longest. */
const PAUSE = 3000, LONGEST_PAUSE = 300_000;
const MISSING = new Error('not in this version');
/** Skins kept: more than the player list and the chat can show together. */
const SKINS = 256;

/** One version's files. Another version is another object. */
export class UiAssets implements ItemSource {
  /** Null: being loaded, or it could not be (said once on the console). */
  private readonly loaded = new Map<string, unknown>();
  /** How often in a row something did not come. */
  private readonly failures = new Map<string, number>();
  /** The served skins in `loaded`, the one asked for last at the end. */
  private readonly skins = new Set<string>();
  private readonly pictures = new Map<string, Texels | null>();
  private gone = false;

  /**
   * `base`: where the manifest's names are. `arrived` is told which file came: `font` and the like, `item` for what icons
   * need, `skin`.
   */
  constructor(private readonly files: Files, private readonly base: string, private readonly load: Loader, private readonly arrived: (what: What) => void) {}

  dispose(): void { this.gone = true; this.loaded.clear(); this.pictures.clear(); this.skins.clear(); }

  /** The value once it is there; the first call starts `make`. */
  private once<T>(key: string, what: What, make: () => Promise<T>): T | null {
    if (this.loaded.has(key)) return this.loaded.get(key) as T | null;
    this.loaded.set(key, null);
    void make().then((v) => {
      // (a skin that was let go meanwhile)
      if (this.gone || !this.loaded.has(key)) return;
      this.failures.delete(key);
      this.loaded.set(key, v);
      this.arrived(what);
    }, (e: unknown) => this.failed(key, what, e, () => this.loaded.delete(key)));
    return null;
  }
  /** It did not come: after a pause `forget` lets the next one that needs it ask again, and everybody looks again. */
  private failed(key: string, what: What, e: unknown, forget: () => void): void {
    if (this.gone) return;
    const n = this.failures.get(key) ?? 0;
    if (!n) console.warn(`viewer: ${key}: ${(e as Error).message}`);
    this.failures.set(key, n + 1);
    if (e !== MISSING) setTimeout(() => { if (!this.gone) { forget(); this.arrived(what); } }, Math.min(PAUSE * 2 ** n, LONGEST_PAUSE));
  }
  private bytes(key: FileKey): Promise<ArrayBuffer> {
    const name = this.files[key];
    return name ? this.load.bytes(this.base + name) : Promise.reject(MISSING);
  }
  private json<T>(key: FileKey, what: 'gui' | 'font' | 'item'): T | null {
    return this.files[key] ? this.once(key, what, async () => JSON.parse(new TextDecoder().decode(await this.bytes(key))) as T) : null;
  }
  private png(key: FileKey, what: 'gui' | 'font'): Bitmap | null {
    return this.files[key] ? this.once(key, what, async () => this.load.png(await this.bytes(key))) : null;
  }

  // ---- sprites and fonts

  private sheet: Sprites | null = null;
  /** Null until the HUD's own picture is there too; the others come when something of them is drawn. */
  sprites(): Sprites | null {
    const file = this.json<GuiFile>('gui', 'gui'), hud = this.png('guiHud', 'gui');
    if (file && hud) this.sheet ??= new Sprites(file, n => this.png(GUI_ATLASES[n], 'gui'));
    return this.sheet;
  }

  lang(): LangFile | null { return this.json<LangFile>('lang', 'font'); }

  private made: Map<string, Font> | null = null;
  /** The fonts by id; null until the file and its picture are there. */
  fonts(whole: boolean): Map<string, Font> | null {
    const file = this.json<FontFile>('font', 'font'), image = this.png('fontImage', 'font');
    if (!file || !image) return null;
    if (!this.made) {
      const pages = file.unicode && this.pages(file, whole);
      this.made = new Map(Object.entries(file.fonts).map(([id, f]) => [id, new Font(f, image, pages, this.load.fallback)]));
    }
    return this.made;
  }

  private pages(file: FontFile, whole: boolean): UnicodeSource {
    const self = this, { pages } = file.unicode!;
    return {
      get sizes() { return self.once('unicodeSizes', 'font', async () => new Uint8Array(await self.bytes('unicodeSizes'))); },
      whole,
      page: (n) => {
        const at = pages[String(n)];
        if (!at) return 'none';
        const [pack, from, length] = at, data = this.once(UNICODE_PACKS[pack], 'font', () => this.bytes(UNICODE_PACKS[pack]));
        return data && this.once(`page ${n}`, 'font', () => this.load.png(data.slice(from, from + length)));
      },
    };
  }

  /** What a component names as a picture in its text. */
  inline(what: Inline, skinOf: (name?: string, id?: string) => Texels | null): readonly InlinePicture[] {
    if (what.kind === 'sprite') {
      const p = what.atlas === 'gui' ? this.sprites()?.picture(what.sprite) : null;
      if (p) return [p];
      const t = this.textureNamed(what.sprite);
      return t ? [{ image: asBitmap(t), x: 0, y: 0, w: t.w, h: t.h }] : [];
    }
    const s = skinOf(what.name, what.id);
    if (!s) return [];
    const image = asBitmap(s), k = s.w / 64, face = { image, x: 8 * k, y: 8 * k, w: 8 * k, h: 8 * k };
    return what.hat ? [face, { ...face, x: 40 * k }] : [face];
  }
  private textureNamed(name: string): Texels | null {
    const own = this.items()?.textures.find(t => t.name === name);
    if (own) return this.itemTexture(own, 0);
    const block = this.blocks()?.textures.find(t => t.name === name);
    return block ? this.blockTexture(block, 0) : null;
  }

  // ---- items

  items(): ItemsFile | null { return this.json<ItemsFile>('items', 'item'); }
  blocks(): BlocksFile | null { return this.json<BlocksFile>('blocks', 'item'); }
  entities(): EntitiesFile | null { return this.json<EntitiesFile>('entities', 'item'); }

  /** The first picture of a chain of mipmaps; the pack itself is let go again, the browser's cache has it. */
  private texture(pack: 'itemPack' | 'blockPack', t: BlockTexture, frame: number): Texels | null {
    const key = `${pack} ${t.at} ${frame}`, known = this.pictures.get(key);
    if (known) return known;
    const data = this.pack(pack);
    if (!data) return null;
    let chain = 0;
    for (let s = t.size; s >= 1; s >>= 1) chain += 4 * s * s;
    const from = t.at + frame * chain, out = { px: new Uint32Array(data.slice(from, from + 4 * t.size * t.size)), w: t.size, h: t.size };
    this.pictures.set(key, out);
    return out;
  }
  private readonly packs = new Map<string, { data: ArrayBuffer | null; timer: number }>();
  private pack(key: 'itemPack' | 'blockPack'): ArrayBuffer | null {
    let p = this.packs.get(key);
    if (!p && this.files[key]) {
      p = { data: null, timer: 0 };
      this.packs.set(key, p);
      const mine = p;
      void this.bytes(key).then((data) => {
        if (this.gone) return;
        this.failures.delete(key);
        mine.data = data;
        mine.timer = Number(setTimeout(() => this.packs.delete(key), 20_000));
        this.arrived('item');
      }, (e: unknown) => this.failed(key, 'item', e, () => this.packs.delete(key)));
    }
    return p?.data ?? null;
  }
  itemTexture(t: BlockTexture, frame: number): Texels | null { return this.texture('itemPack', t, frame); }
  blockTexture(t: BlockTexture, frame: number): Texels | null { return this.texture('blockPack', t, frame); }

  entityTexture(index: number): Texels | null {
    const t = this.entities()?.textures[index];
    if (!t) return null;
    const pack = ENTITY_PACKS[t.pack], data = this.once(pack, 'item', () => this.bytes(pack));
    return data && this.once(`entity ${index}`, 'item', async () => {
      const b = await this.load.png(data.slice(t.at, t.at + t.len));
      return { px: pixels(b).slice(0, b.width * Math.min(b.height, t.h)), w: b.width, h: Math.min(b.height, t.h) };
    });
  }

  glint(): Texels | null {
    const i = this.json<GuiFile>('gui', 'gui')?.images.glint_item;
    if (!i) return null;
    const pack = IMAGE_PACKS[i.pack ?? 0], data = this.once(pack, 'item', () => this.bytes(pack));
    return data && this.once('glint', 'item', async () => texels(await this.load.png(data.slice(i.at, i.at + i.len))));
  }

  // ---- skins

  /** A served skin (`skins/<sha>.png`), else the default one of a player's id. */
  skin(path: string | undefined, id = ''): Texels | null {
    const own = path && /^skins\/[0-9a-f]+\.png$/.test(path) ? this.served(path) : null;
    return own ?? this.defaultSkin(id);
  }
  private served(path: string): Texels | null {
    this.skins.delete(path);
    this.skins.add(path);
    if (this.skins.size > SKINS) { const [oldest] = this.skins; this.skins.delete(oldest); this.loaded.delete(oldest); this.failures.delete(oldest); }
    return this.once(path, 'skin', async () => texels(await this.load.png(await this.load.bytes(path))));
  }

  private defaultSkin(id: string): Texels | null {
    const { name } = this.standard(id), at = this.entities()?.textures.findIndex(t => t.name === name) ?? -1;
    return at >= 0 ? this.entityTexture(at) : null;
  }
  private standard(id: string): DefaultSkin { return defaultSkin(id, !!this.entities()?.textures.some(t => t.name === 'entity/player/wide/steve')); }
  /** Whether a player without an own skin has the thin arms. */
  defaultSlim(id: string): boolean { return this.standard(id).slim; }
}

export interface DefaultSkin { /** Its texture. */ name: string; slim: boolean }

/** The skin a player without one has, by the UUID: one of nine with thin or wide arms (`modern`), before 1.19.3 Alex or Steve. Without a UUID Steve. */
export function defaultSkin(id: string, modern: boolean): DefaultSkin {
  const h = uuidHash(id), slim = h !== null && (modern ? h < 9 : (h & 1) === 1);
  if (!modern) return { name: slim ? 'entity/alex' : 'entity/steve', slim };
  return { name: `entity/player/${slim ? 'slim' : 'wide'}/${h === null ? 'steve' : DEFAULT_SKINS[h % 9]}`, slim };
}

/** The hash of a UUID as the game counts it, modulo 18 (the number of default skins); null: it is none. */
export function uuidHash(id: string): number | null {
  const hex = id.replace(/-/g, '');
  if (!/^[0-9a-f]{32}$/i.test(hex)) return null;
  let h = 0;
  for (let i = 0; i < 4; i++) h ^= parseInt(hex.slice(i * 8, i * 8 + 8), 16);
  return ((h % 18) + 18) % 18;
}

/** Pictures by their pixels, so that the same one is not wrapped again and again. */
const wrapped = new WeakMap<Uint32Array, Bitmap>();
export function asBitmap(t: Texels): Bitmap {
  let b = wrapped.get(t.px);
  if (!b) { b = { width: t.w, height: t.h, data: new Uint8ClampedArray(t.px.buffer as ArrayBuffer, t.px.byteOffset, t.w * t.h * 4) }; wrapped.set(t.px, b); }
  return b;
}
