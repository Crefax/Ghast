/// <reference lib="dom" />
/** Banners and shields: the cloth with its patterns, painted into one picture that is kept while somebody shows it. */
import type { Dye } from '../../shared/protocol2.js';
import { dyeRgb } from './facts.js';
import { pixelsOf, type Library } from './library.js';
import type { Sheets, Tex } from './sheets.js';
import { plain } from './uses.js';

export type Pattern = readonly [pattern: string, dye: Dye];
/** As many layers as the game draws. */
const MOST = 16;

/** Lays a picture over another one, multiplied with a colour. `cloth`: before 1.15 it is a mask, whose red says how much, and the colour goes on the ground's own shade. */
export function lay(ground: Uint8ClampedArray, over: Uint8ClampedArray, rgb: number, cloth?: Uint8ClampedArray): void {
  const c = [rgb >> 16, rgb >> 8 & 255, rgb & 255], from = cloth ?? over;
  for (let i = 0; i < ground.length; i += 4) {
    const a = cloth ? over[i + 3] && over[i] / 255 : over[i + 3] / 255;
    if (!a) continue;
    for (let k = 0; k < 3; k++) ground[i + k] = from[i + k] * c[k] / 255 * a + ground[i + k] * (1 - a);
    ground[i + 3] = Math.max(ground[i + 3], a * 255);
  }
}

export class Cloths {
  constructor(private readonly lib: Library, private readonly sheets: Sheets, private readonly era: number) {}

  banner(base: string, patterns: readonly Pattern[]): Tex | undefined { return this.paint('banner', ['entity/banner/banner_base', 'entity/banner_base'], base, patterns); }
  shield(base: string, patterns: readonly Pattern[]): Tex | undefined { return this.paint('shield', ['entity/shield/shield_base', 'entity/shield_base'], base, patterns); }

  private paint(kind: 'banner' | 'shield', grounds: readonly string[], base: string, patterns: readonly Pattern[]): Tex | undefined {
    const { lib } = this, ground = grounds.map((n) => lib.indexOf(n)).find((i) => i !== undefined);
    if (ground === undefined) return undefined;
    const layers: Array<[number, number]> = [];
    for (const [name, dye] of [['base', base], ...patterns.slice(0, MOST)] as Array<[string, string]>) {
      const index = lib.indexOf(`entity/${kind}/${plain(name)}`);
      if (index !== undefined) layers.push([index, dyeRgb(dye, this.era)]);
    }
    return this.sheets.keyed(`${kind} ${base} ${layers.join(' ')}`, () => {
      const t = lib.data.textures[ground], tex = this.sheets.take(t.w, t.h);
      void (async () => {
        const px = pixelsOf(await lib.picture(ground)), cloth = this.era < 15 ? px.data.slice() : undefined;
        for (const [index, rgb] of layers) lay(px.data, pixelsOf(await lib.picture(index)).data, rgb, cloth);
        this.sheets.fill(tex, px);
      })().catch((e) => console.warn('banner:', e));
      return tex;
    });
  }
}
