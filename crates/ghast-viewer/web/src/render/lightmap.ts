/// <reference lib="dom" />
/**
 * The colour of every pair of light levels: a 16 x 16 texture, block light along x and sky light along y, as the game
 * has one. Every vertex looks its light up in it, so what a dimension, the time of day, a lightning strike or the
 * brightness setting do to the light is said once, in a `LightFormula`.
 */
import type { Env } from './env.js';
import type { Frame } from './frame.js';

/** Fills `out` (RGBA, 0..255, by `(sky * 16 + block) * 4`) for a picture. */
export type LightFormula = (out: Uint8Array, f: Pick<Frame, 'env' | 'tick'>) => void;

/** Vanilla's curve: how bright a level (0..1) is. */
const curve = (level: number): number => level / (4 - 3 * level);

/** The light of gl.ts `LIGHT`: warm block light, sky light with the daylight, the gamma setting. */
export const plainLight: LightFormula = (out, { env }) => {
  const { daylight, gamma }: Pick<Env, 'daylight' | 'gamma'> = env, day = daylight * 0.95 + 0.05;
  for (let sky = 0, i = 0; sky < 16; sky++) {
    const s = curve(sky / 15) * day;
    for (let block = 0; block < 16; block++, i += 4) {
      const b = curve(block / 15);
      for (let c = 0; c < 3; c++) {
        const night = c === 0 ? 0.55 : c === 1 ? 0.6 : 0.85, warm = c === 0 ? 1 : c === 1 ? 0.88 : 0.75;
        const v = Math.min(1, Math.max(s * (night + (1 - night) * daylight), b * warm, 0.045)), dark = (1 - v) ** 4;
        out[i + c] = Math.round((v + (1 - dark - v) * gamma) * 255);
      }
      out[i + 3] = 255;
    }
  }
};

export class Lightmap {
  private texture: WebGLTexture | null = null;
  private readonly now = new Uint8Array(1024);
  private readonly shown = new Uint8Array(1024);
  private fresh = true;

  constructor(private gl: WebGL2RenderingContext, public formula: LightFormula = plainLight) { this.restore(gl); }

  /**
   * GLSL for a vertex shader: `lightColor` takes (block, sky) as 0..1 for the levels 0..15. Between levels the colours
   * are mixed.
   */
  static readonly GLSL = `
uniform sampler2D u_lightmap;
vec3 lightColor(vec2 light) { return textureLod(u_lightmap, (light * 15.0 + 0.5) / 16.0, 0.0).rgb; }
`;

  /** The colours of this picture; they go to the GPU only when they differ from the last ones. */
  update(f: Pick<Frame, 'env' | 'tick'>): void {
    const { gl, now, shown } = this;
    this.formula(now, f);
    if (!this.fresh && now.every((v, i) => v === shown[i])) return;
    shown.set(now);
    this.fresh = false;
    gl.bindTexture(gl.TEXTURE_2D, this.texture);
    gl.texSubImage2D(gl.TEXTURE_2D, 0, 0, 0, 16, 16, gl.RGBA, gl.UNSIGNED_BYTE, now);
  }

  /** The colour of a pair of levels in this picture, 0..255 each, for what is lit without a shader. */
  color(sky: number, block: number, out: [number, number, number] = [0, 0, 0]): [number, number, number] {
    const i = (sky * 16 + block) * 4;
    out[0] = this.now[i]; out[1] = this.now[i + 1]; out[2] = this.now[i + 2];
    return out;
  }

  bind(unit: number): void {
    const { gl } = this;
    gl.activeTexture(gl.TEXTURE0 + unit);
    gl.bindTexture(gl.TEXTURE_2D, this.texture);
  }

  restore(gl: WebGL2RenderingContext): void {
    this.gl = gl;
    this.texture = gl.createTexture();
    gl.bindTexture(gl.TEXTURE_2D, this.texture);
    gl.texStorage2D(gl.TEXTURE_2D, 1, gl.RGBA8, 16, 16);
    for (const side of [gl.TEXTURE_WRAP_S, gl.TEXTURE_WRAP_T]) gl.texParameteri(gl.TEXTURE_2D, side, gl.CLAMP_TO_EDGE);
    for (const filter of [gl.TEXTURE_MIN_FILTER, gl.TEXTURE_MAG_FILTER]) gl.texParameteri(gl.TEXTURE_2D, filter, gl.LINEAR);
    this.fresh = true;
  }

  dispose(): void { this.gl.deleteTexture(this.texture); }
}
