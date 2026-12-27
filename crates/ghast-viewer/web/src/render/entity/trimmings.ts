/// <reference lib="dom" />
/** Armour trims: a grey picture whose shades become the colours of a material, made when somebody wears it. */
import { pixelsOf, type Library } from './library.js';
import type { Sheets, Tex } from './sheets.js';
import { plain } from './uses.js';

/** Paints the colours of `key` in the colours of `palette` (0xRRGGBB, as many); others stay. Changes `px`. */
export function repaint(px: Uint8ClampedArray, key: readonly number[], palette: readonly number[]): void {
  const to = new Map(key.map((k, i) => [k, palette[i]]));
  for (let i = 0; i < px.length; i += 4) {
    if (!px[i + 3]) continue;
    const c = to.get(px[i] << 16 | px[i + 1] << 8 | px[i + 2]);
    if (c !== undefined) { px[i] = c >> 16; px[i + 1] = (c >> 8) & 255; px[i + 2] = c & 255; }
  }
}

export class Trimmings {
  constructor(private readonly lib: Library, private readonly sheets: Sheets) {}

  /** The trim on armour of `asset` worn at `place` (`humanoid`, `humanoid_leggings`). */
  texture(pattern: string, material: string, place: string, asset: string): Tex | undefined {
    const { trims } = this.lib.data;
    if (!trims) return undefined;
    const index = trims.patterns[plain(pattern)]?.tex[place], name = plain(material), palette = trims.palettes[trims.darker[asset]?.[name] ?? name];
    if (index === undefined || !palette) return undefined;
    return this.sheets.keyed(`trim ${index} ${trims.darker[asset]?.[name] ?? name}`, () => {
      const t = this.lib.data.textures[index], tex = this.sheets.take(t.w, t.h);
      void this.lib.picture(index).then((img) => { const px = pixelsOf(img); repaint(px.data, trims.key, palette); this.sheets.fill(tex, px); }).catch(() => { /* no trim */ });
      return tex;
    });
  }
}
