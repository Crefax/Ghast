/// <reference lib="dom" />
/** Skins and capes of players as pictures on the sheets, loaded when somebody with them is first seen. */
import { insist } from '../../insist.js';
import { decode, pixelsOf, type Library } from './library.js';
import { SKIN_SHEET, type Sheets, type Tex } from './sheets.js';
import { SKIN_PATH, normalizeSkin } from './skins.js';

/** Default skins by the names of the versions. */
const DEFAULTS = { wide: ['entity/player/wide/steve', 'entity/steve'], slim: ['entity/player/slim/alex', 'entity/alex'] };

export class Skins {
  private readonly standard: { wide?: Tex; slim?: Tex } = {};

  constructor(private readonly lib: Library, private readonly sheets: Sheets) {}

  /** The skin at a served path; a default one while it loads, or when there is none: the texture `standard`, else the one with such arms. */
  skin(path: string | undefined, slim = false, standard?: string): Tex | undefined {
    const t = path && SKIN_PATH.test(path) ? this.load(path, false) : null;
    return t?.ready ? t : (standard && this.lib.named(standard)) || this.default(slim);
  }

  /** A skin that is on its way. */
  waits(path: string): boolean { return SKIN_PATH.test(path) && !this.gone.has(path) && !this.load(path, false).ready; }
  private readonly gone = new Set<string>();

  cape(path: string): Tex | null { return SKIN_PATH.test(path) ? this.load(path, true) : null; }

  private default(slim: boolean): Tex | undefined {
    const key = slim ? 'slim' : 'wide';
    if (!this.standard[key]) for (const n of DEFAULTS[key]) if (this.lib.indexOf(n) !== undefined) { this.standard[key] = this.lib.named(n); break; }
    return this.standard[key];
  }

  private load(path: string, cape: boolean): Tex {
    return this.sheets.keyed(path, () => {
      const tex = this.sheets.take(64, cape ? 32 : 64, SKIN_SHEET);
      void this.fetch(path, cape, tex).catch(() => { /* the default stays */ }).then(() => { if (!tex.ready) this.gone.add(path); });
      return tex;
    });
  }

  private async fetch(path: string, cape: boolean, tex: Tex): Promise<void> {
    // (no answer, or a server in trouble: another time; it can also say that there is none)
    const bytes = await insist('', async () => {
      const res = await fetch(path);
      if (res.status >= 500) throw new Error(`${path}: HTTP ${res.status}`);
      return res.ok ? res.arrayBuffer() : null;
    }, () => this.sheets.holds(path, tex));
    if (!bytes) return;
    const img = pixelsOf(await decode(bytes));
    if (img.width !== 64 || (img.height !== 64 && img.height !== 32)) return;
    const px = cape ? img : new ImageData(normalizeSkin(img.data, img.width, img.height), 64, 64);
    // nearly all skins are cut out: only a real half see-through one is worth blending
    for (let i = 3; i < px.data.length && !tex.blended; i += 4) if (px.data[i] > 25 && px.data[i] < 230) tex.blended = true;
    if (this.sheets.holds(path, tex)) this.sheets.fill(tex, px);
  }
}
