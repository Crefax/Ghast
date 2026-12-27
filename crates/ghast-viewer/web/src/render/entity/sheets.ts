/// <reference lib="dom" />
/**
 * The pictures of models on the GPU: texture arrays by size, so that models with different textures are drawn together.
 * A smaller picture lies in the corner of its layer. Layers are taken on first use, and an array grows when it is full.
 *
 * Pictures that come and go (skins, maps, composed banners) are kept by a key and give their layer back when many
 * others came after them, but never one of the last few pictures of the screen: a crowd makes the array grow for as
 * long as it lasts instead of loading the same skins over and over.
 */

/** A picture on a sheet. */
export interface Tex {
  /** Which array, and the layer in it. */
  sheet: number; layer: number;
  /** The part of the layer it covers. */
  u: number; v: number;
  /** Its pixels are there; before, nothing should be drawn with it. */
  ready: boolean;
  /** Has pixels between see-through and solid. */
  blended: boolean;
  /** Of an animated one: the layers of its frames. */
  frames?: number[];
  /** The last picture of the screen it was in (batch.ts), for those that come and go. */
  used: number;
}

/** Sizes of a layer. Skins have their own array, so that the ones that come and go are not between the others; the fifth is for lines of text. */
const SIZES = [[64, 64], [128, 128], [256, 256], [64, 64], [256, 16], [512, 512]] as const;
export const SKIN_SHEET = 3, LINE_SHEET = 4;
export const SHEETS = SIZES.length;
/** An array begins with as many layers as this has room for. */
const FIRST_BYTES = 1 << 20;

/** Pixels for a layer: a decoded picture, or RGBA bytes. */
export type Pixels = ImageBitmap | ImageData;

interface Sheet { w: number; h: number; texture: WebGLTexture | null; capacity: number; used: number; free: number[] }

/** The sheet a picture of this size goes to. */
export function sheetFor(w: number, h: number): number {
  const s = Math.max(w, h);
  return s <= 64 ? 0 : h <= 16 && w <= 256 ? LINE_SHEET : s <= 128 ? 1 : s <= 256 ? 2 : 5;
}

export class Sheets {
  private readonly sheets: Sheet[] = SIZES.map(([w, h]) => ({ w, h, texture: null, capacity: 0, used: 0, free: [] }));
  private readonly kept = new Map<string, Tex>();
  /** Pictures of the screen so far. */
  frame = 0;
  private blank: Tex | null = null;

  /** `maxLayers`: of the GPU. `keep`: how many keyed pictures stay when nobody looks at them. */
  constructor(private gl: WebGL2RenderingContext, private readonly maxLayers: number, private readonly keep = 192) {}

  /** Bytes on the GPU. */
  get bytes(): number { return this.sheets.reduce((n, s) => n + s.capacity * s.w * s.h * 4, 0); }

  /** A white picture, for what is only a colour. */
  get white(): Tex {
    if (!this.blank) this.fill(this.blank = this.take(1, 1), new ImageData(new Uint8ClampedArray(4).fill(255), 1, 1));
    return this.blank;
  }

  /** Once per picture of the screen, before anything asks for one. */
  tick(): void {
    this.frame++;
    if (this.kept.size <= this.keep || this.frame % 16) return;
    const old = [...this.kept].filter(([, t]) => t.used < this.frame - 8).sort((a, b) => a[1].used - b[1].used);
    for (const [key, t] of old.slice(0, this.kept.size - this.keep)) this.drop(key, t);
  }

  /** A layer for a picture of `w` × `h`; its pixels come with {@link fill}. */
  take(w: number, h: number, sheet = sheetFor(w, h)): Tex {
    const s = this.sheets[sheet];
    let layer = s.free.pop();
    if (layer === undefined) {
      if (s.used >= this.maxLayers) layer = 0; // (a wrong picture is better than none; a GPU has 256 at least, mostly 2048)
      else {
        if (s.used >= s.capacity) this.grow(sheet, Math.min(this.maxLayers, s.capacity * 2 || Math.max(1, Math.min(16, FIRST_BYTES / (s.w * s.h * 4)))));
        layer = s.used++;
      }
    }
    return { sheet, layer, u: Math.min(1, w / s.w), v: Math.min(1, h / s.h), ready: false, blended: false, used: this.frame };
  }

  fill(tex: Tex, pixels: Pixels, layer = tex.layer): void {
    const { gl } = this;
    gl.activeTexture(gl.TEXTURE0);
    gl.bindTexture(gl.TEXTURE_2D_ARRAY, this.sheets[tex.sheet].texture);
    for (const p of [gl.UNPACK_PREMULTIPLY_ALPHA_WEBGL, gl.UNPACK_FLIP_Y_WEBGL]) gl.pixelStorei(p, false);
    for (const p of [gl.UNPACK_IMAGE_HEIGHT, gl.UNPACK_ROW_LENGTH]) gl.pixelStorei(p, 0);
    gl.texSubImage3D(gl.TEXTURE_2D_ARRAY, 0, 0, 0, layer, pixels.width, pixels.height, 1, gl.RGBA, gl.UNSIGNED_BYTE, pixels as TexImageSource);
    tex.ready = true;
  }

  /** The picture kept under `key`; `make` is asked for it when there is none. */
  keyed(key: string, make: (sheets: Sheets) => Tex): Tex {
    let tex = this.kept.get(key);
    if (!tex) this.kept.set(key, tex = make(this));
    tex.used = this.frame;
    return tex;
  }

  /** Whether a picture that was loading is still wanted. */
  holds(key: string, tex: Tex): boolean { return this.kept.get(key) === tex; }

  private drop(key: string, tex: Tex): void {
    this.kept.delete(key);
    this.sheets[tex.sheet].free.push(tex.layer);
    tex.ready = false;
  }

  private grow(index: number, capacity: number): void {
    const { gl } = this, s = this.sheets[index], next = gl.createTexture();
    gl.activeTexture(gl.TEXTURE0);
    gl.bindTexture(gl.TEXTURE_2D_ARRAY, next);
    gl.texStorage3D(gl.TEXTURE_2D_ARRAY, 1, gl.RGBA8, s.w, s.h, capacity);
    for (const f of [gl.TEXTURE_MIN_FILTER, gl.TEXTURE_MAG_FILTER]) gl.texParameteri(gl.TEXTURE_2D_ARRAY, f, gl.NEAREST);
    for (const w of [gl.TEXTURE_WRAP_S, gl.TEXTURE_WRAP_T]) gl.texParameteri(gl.TEXTURE_2D_ARRAY, w, gl.CLAMP_TO_EDGE);
    if (s.texture) {
      const from = gl.createFramebuffer();
      gl.bindFramebuffer(gl.READ_FRAMEBUFFER, from);
      for (let i = 0; i < s.used; i++) {
        gl.framebufferTextureLayer(gl.READ_FRAMEBUFFER, gl.COLOR_ATTACHMENT0, s.texture, 0, i);
        gl.copyTexSubImage3D(gl.TEXTURE_2D_ARRAY, 0, 0, 0, i, 0, 0, s.w, s.h);
      }
      gl.bindFramebuffer(gl.READ_FRAMEBUFFER, null);
      gl.deleteFramebuffer(from);
      gl.deleteTexture(s.texture);
    }
    s.texture = next; s.capacity = capacity;
  }

  bind(unit: number, sheet: number): void {
    const { gl } = this;
    gl.activeTexture(gl.TEXTURE0 + unit);
    gl.bindTexture(gl.TEXTURE_2D_ARRAY, this.sheets[sheet].texture);
  }

  dispose(): void {
    for (const s of this.sheets) { if (s.texture) this.gl.deleteTexture(s.texture); s.texture = null; s.capacity = s.used = 0; s.free.length = 0; }
    this.kept.clear();
    this.blank = null;
  }
}
