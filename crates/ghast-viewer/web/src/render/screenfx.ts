/// <reference lib="dom" />
/**
 * What happens to the picture because of the bot itself: how wide it sees, how its view shakes, and what lies over the
 * screen: water, fire, frost, a portal, the block its head is in, dark corners in dark places.
 *
 * `ViewState` steps with the client ticks and has no GL; `ScreenFx` draws the overlays after the hand and before the HUD.
 */
import { clamp, mat4, perspective, type Mat4 } from '../math.js';
import type { VersionProfile } from '../profile.js';
import type { BlockTexture } from '../shared/data.js';
import { rotate, translate, type FirstPerson } from './entity/anim.js';
import type { Env, Medium, StatusEffects } from './env.js';
import type { Frame, Renderer } from './frame.js';
import { compile, uniforms, type Uniforms } from './gl.js';
import { pictureTexture, type Pictures } from './pictures.js';

/** What of the bot these effects go by. */
export interface Body {
  sprinting: boolean;
  flying: boolean;
  /** Ticks a bow is being drawn, −1 when none is. */
  drawing: number;
  effects: StatusEffects;
  /** Ticks since it died, 0 while it lives. */
  dead: number;
  onFire: boolean;
  /** Stands in a Nether portal. */
  inPortal: boolean;
  /** Ticks in powder snow; at 140 it is frozen. */
  frozen: number;
  /** Direction the last hit came from, degrees from where it looks. */
  hurtFrom: number;
  spectator: boolean;
  /** Texture of the block its eyes are in, '' when they are free. */
  headIn: string;
  /** A carved pumpkin on the head. */
  pumpkin: boolean;
  /** How strongly the picture warns of the world border, 0..1 (border.ts). */
  border: number;
}

export const body = (): Body => ({
  sprinting: false, flying: false, drawing: -1, effects: {}, dead: 0, onFire: false, inPortal: false, frozen: 0, hurtFrom: 0, spectator: false, headIn: '', pumpkin: false, border: 0,
});

/** What the dark corners take away of red, and of green and blue: near the world border these two go and the corners are red. */
export function cornerInk(dark: number, border: number, family: VersionProfile['family']): [number, number] {
  if (border <= 0) return [dark, dark];
  // (up to 1.16.5 the warning takes the place of the darkness)
  return family === 'modern' ? [dark * (1 - border), dark + (1 - dark) * border] : [0, border];
}

export interface ViewOptions { fov: number; fovEffects: boolean; bobbing: boolean; tilt: boolean; vignette: boolean; overlays: boolean }

/** What the bot's speed and bow make of the field of view, as a factor. */
export function fovFactor(b: Pick<Body, 'sprinting' | 'flying' | 'drawing' | 'effects'>): number {
  const { speed, slowness } = b.effects;
  // the walking speed over its default: sprinting adds 30 %, each level of speed 20 %, of slowness −15 %
  const walk = (b.sprinting ? 1.3 : 1) * (speed ? 1 + 0.2 * (speed.amp + 1) : 1) * (slowness ? Math.max(0, 1 - 0.15 * (slowness.amp + 1)) : 1);
  const drawn = b.drawing < 0 ? 0 : Math.min(1, b.drawing / 20) ** 2;
  return (b.flying ? 1.1 : 1) * ((walk + 1) / 2) * (1 - drawn * 0.15);
}

const GAP = 20;

export class ViewState {
  private tick = NaN;
  private fov = 1; private fovBefore = 1;
  private warp = 0; private warpBefore = 0;
  private dizzy = 0; private dizzyBefore = 0;
  /** How dark the corners are. */
  vignette = 0;

  /** Up to a client tick. */
  advance(tick: number, b: Body, brightness: number): void {
    const ticks = tick - this.tick, factor = fovFactor(b), dark = clamp(1 - brightness, 0, 1);
    this.tick = tick;
    if (!(ticks >= 0 && ticks <= GAP)) {
      this.fov = this.fovBefore = clamp(factor, 0.1, 1.5);
      this.warp = this.warpBefore = this.dizzy = this.dizzyBefore = 0;
      this.vignette = dark;
      return;
    }
    for (let n = 0; n < ticks; n++) {
      this.fovBefore = this.fov;
      this.fov = clamp(this.fov + (factor - this.fov) * 0.5, 0.1, 1.5);
      this.warpBefore = this.warp;
      this.warp = clamp(this.warp + (b.inPortal ? 0.0125 : -0.05), 0, 1);
      this.dizzyBefore = this.dizzy;
      this.dizzy = clamp(this.dizzy + ((b.effects.nausea?.left ?? 0) > 60 ? 1 / 150 : -0.05), 0, 1);
      this.vignette += (dark - this.vignette) * 0.01;
    }
  }

  /** The field of view of the world, degrees: `base` with speed, water and death. */
  fovAt(partial: number, base: number, effects: boolean, medium: Medium, dead: number, family: VersionProfile['family']): number {
    if (!effects) return base;
    return Math.min(135, base * (this.fovBefore + (this.fov - this.fovBefore) * partial)) * fluidAndDeath(partial, medium, dead, family);
  }

  /** How far the portal has come, 0..1. */
  portalAt(partial: number): number { return this.warpBefore + (this.warp - this.warpBefore) * partial; }

  /** The picture of a dizzy bot, or one in a portal, is squeezed along a line that turns: `m` is what comes before the camera's rotation ({@link shake}). */
  spin(m: Mat4, tick: number, partial: number): void {
    const portal = this.portalAt(partial), nausea = this.dizzyBefore + (this.dizzy - this.dizzyBefore) * partial, s = Math.max(portal, nausea);
    if (s <= 0) return;
    const squeeze = (5 / (s * s + 5) - s * 0.04) ** 2, turn = (tick + partial) * (nausea >= portal ? 7 : 20);
    rotate(m, turn, 0, Math.SQRT1_2, Math.SQRT1_2);
    for (let i = 0; i < 4; i++) m[i] /= squeeze;
    rotate(m, -turn, 0, Math.SQRT1_2, Math.SQRT1_2);
  }
}

/** Under water one sees less wide (up to 1.12.2 in lava not), and a dead bot's picture closes in. */
export function fluidAndDeath(partial: number, medium: Medium, dead: number, family: VersionProfile['family']): number {
  const wet = medium === 'water' || (medium === 'lava' && family !== 'legacy') ? 60 / 70 : 1;
  return dead > 0 ? wet / ((1 - 500 / (Math.min(dead + partial, 20) + 500)) * 2 + 1) : wet;
}

/**
 * View bobbing, the tilt of a hit and the fall of a dead bot, in front of the camera's rotation. The same for the
 * world and the hand.
 */
export function shake(out: Mat4, f: FirstPerson, partial: number, o: Pick<ViewOptions, 'bobbing' | 'tilt'>, b: Pick<Body, 'dead' | 'hurtFrom'>, profile: VersionProfile): Mat4 {
  out.fill(0);
  out[0] = out[5] = out[10] = out[15] = 1;
  if (b.dead > 0) rotate(out, 40 - 8000 / (Math.min(b.dead + partial, 20) + 200), 0, 0, 1);
  const hurt = (f.hurt - partial) / 10;
  if (o.tilt && hurt > 0) {
    rotate(out, -b.hurtFrom, 0, 1, 0);
    rotate(out, -Math.sin(hurt ** 4 * Math.PI) * 14, 0, 0, 1);
    rotate(out, b.hurtFrom, 0, 1, 0);
  }
  if (!o.bobbing) return out;
  const way = -(f.walked + (f.walked - f.prevWalked) * partial) * Math.PI, bob = f.prevBob + (f.bob - f.prevBob) * partial;
  translate(out, Math.sin(way) * bob * 0.5, -Math.abs(Math.cos(way) * bob), 0);
  rotate(out, Math.sin(way) * bob * 3, 0, 0, 1);
  rotate(out, Math.abs(Math.cos(way - 0.2) * bob) * 5, 1, 0, 0);
  if (profile.fallTilts) rotate(out, f.prevTilt + (f.tilt - f.prevTilt) * partial, 1, 0, 0);
  return out;
}

// ---- over the screen ---------------------------------------------------------------------------------------

/** A picture that can lie over the screen, animated ones as a strip of `frames` from the top; `at` is the frame at a tick. */
export interface Sprite { texture: WebGLTexture; frames: number; at(tick: number): number }
/** Which frame of a block texture is shown at a tick. */
export function frameAt(t: Pick<BlockTexture, 'frames'>, tick: number): number {
  const { frames } = t;
  if (!frames?.length) return 0;
  let left = tick % frames.reduce((n, f) => n + f[1], 0);
  for (const [frame, ticks] of frames) { left -= ticks; if (left < 0) return frame; }
  return 0;
}

/** The frames of a block texture below each other, without their mipmaps, out of the block pack (shared/data.ts). */
export function stripOf({ size, at, count = 1 }: Pick<BlockTexture, 'size' | 'at' | 'count'>, pack: Uint8Array): Uint8Array {
  const bytes = size * size * 4, chain = (4 * (4 * size * size - 1)) / 3, out = new Uint8Array(bytes * count);
  for (let f = 0; f < count; f++) out.set(pack.subarray(at + f * chain, at + f * chain + bytes), f * bytes);
  return out;
}

/** Block textures of the session's version as pictures of their own, made when they are first asked for. */
export class BlockSprites {
  private readonly made = new Map<string, Sprite | null>();

  constructor(private readonly gl: WebGL2RenderingContext, private readonly textures: readonly BlockTexture[], private readonly pack: Uint8Array) {}

  /** By name: `block/fire_1`, `blocks/portal`, …; null when the version has none. */
  get(name: string): Sprite | null {
    let s = this.made.get(name);
    if (s !== undefined) return s;
    const { gl } = this, t = this.textures.find(x => x.name === name);
    s = null;
    if (t) {
      const frames = t.count ?? 1, texture = gl.createTexture()!;
      gl.bindTexture(gl.TEXTURE_2D, texture);
      gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, t.size, t.size * frames, 0, gl.RGBA, gl.UNSIGNED_BYTE, stripOf(t, this.pack));
      for (const k of [gl.TEXTURE_MIN_FILTER, gl.TEXTURE_MAG_FILTER]) gl.texParameteri(gl.TEXTURE_2D, k, gl.NEAREST);
      for (const k of [gl.TEXTURE_WRAP_S, gl.TEXTURE_WRAP_T]) gl.texParameteri(gl.TEXTURE_2D, k, gl.CLAMP_TO_EDGE);
      s = { texture, frames, at: tick => frameAt(t, tick) };
    }
    this.made.set(name, s);
    return s;
  }

  dispose(): void { for (const s of this.made.values()) if (s) this.gl.deleteTexture(s.texture); this.made.clear(); }
}

const USED = ['underwater', 'vignette', 'powder_snow', 'pumpkin'] as const;
/** Block textures by what they are for, the newer names first. */
const FIRE = ['block/fire_1', 'blocks/fire_layer_1'], PORTAL = ['block/nether_portal', 'blocks/portal'];

const VS = `#version 300 es
precision highp float;
uniform mat4 u_matrix;
uniform vec4 u_rect;   // x0, y0, x1, y1
uniform float u_z;
uniform vec4 u_uv;     // at (x0, y0) and at (x1, y1)
out vec2 v_uv;
void main() {
  vec2 k = vec2(gl_VertexID & 1, gl_VertexID >> 1);
  gl_Position = u_matrix * vec4(mix(u_rect.xy, u_rect.zw, k), u_z, 1.0);
  v_uv = mix(u_uv.xy, u_uv.zw, k);
}`;
const FS = `#version 300 es
precision highp float;
uniform sampler2D u_texture;
uniform vec4 u_color;
in vec2 v_uv;
out vec4 o_color;
void main() { o_color = texture(u_texture, v_uv) * u_color; }`;

export class ScreenFx implements Renderer {
  private readonly program: WebGLProgram;
  private readonly u: Uniforms;
  private readonly vao: WebGLVertexArrayObject;
  private readonly images: Partial<Record<(typeof USED)[number], WebGLTexture>> = {};
  private sprites: BlockSprites | null = null;
  private readonly projection = mat4();
  private readonly matrix = mat4();
  private readonly flat = mat4();

  /** `look`: what the bot is like and what the page chose (look.ts). */
  constructor(private readonly gl: WebGL2RenderingContext, private readonly look: { readonly view: ViewState; readonly body: Body; readonly shown: ViewOptions }) {
    this.program = compile(gl, VS, FS);
    this.u = uniforms(gl, this.program, ['u_matrix', 'u_rect', 'u_z', 'u_uv', 'u_texture', 'u_color']);
    this.vao = gl.createVertexArray()!;
  }

  /** The pictures of a version, instead of the ones before. */
  use(p: Pictures): void {
    for (const name of USED) {
      if (this.images[name]) this.gl.deleteTexture(this.images[name]);
      this.images[name] = pictureTexture(this.gl, p[name], name === 'underwater', name === 'vignette' || name === 'pumpkin') ?? undefined;
    }
  }

  /** The same for fire, portal and the block the head is in. */
  useBlocks(sprites: BlockSprites | null): void { this.sprites?.dispose(); this.sprites = sprites; }

  prepare(): void { /* ViewState.advance goes with the camera, before the picture */ }

  draw(f: Frame): void {
    if (f.mode !== 'fp' || !f.self) return;
    const { gl, look: { view, body: b, shown: o } } = this, { env } = f, { profile } = env.look;
    gl.useProgram(this.program);
    gl.uniform1i(this.u.u_texture, 0);
    gl.activeTexture(gl.TEXTURE0);
    gl.bindVertexArray(this.vao);
    gl.disable(gl.DEPTH_TEST);
    gl.disable(gl.CULL_FACE);
    gl.enable(gl.BLEND);
    gl.blendFunc(gl.SRC_ALPHA, gl.ONE_MINUS_SRC_ALPHA);
    if (o.overlays) this.near(f, env, b, profile);
    if (o.vignette) {
      const [red, rest] = cornerInk(clamp(view.vignette, 0, 1), b.border, profile.family);
      gl.blendFunc(gl.ZERO, gl.ONE_MINUS_SRC_COLOR);
      this.over(this.images.vignette, red, rest, rest, 1);
      gl.blendFunc(gl.SRC_ALPHA, gl.ONE_MINUS_SRC_ALPHA);
    }
    if (o.overlays) {
      if (b.pumpkin) this.over(this.images.pumpkin, 1, 1, 1, 1);
      if (b.frozen > 0) this.over(this.images.powder_snow, 1, 1, 1, Math.min(1, b.frozen / 140));
      const portal = view.portalAt(f.partial);
      if (portal > 0 && !b.effects.nausea) {
        const s = this.sprite(PORTAL);
        if (s) this.over(s.texture, 1, 1, 1, portal < 1 ? portal ** 4 * 0.8 + 0.2 : 1, s.at(f.tick), s.frames);
      }
    }
    gl.disable(gl.BLEND);
    gl.enable(gl.DEPTH_TEST);
    gl.bindVertexArray(null);
  }

  /** What is half a block before the eyes. */
  private near(f: Frame, env: Env, b: Body, profile: VersionProfile): void {
    perspective(this.projection, (70 * fluidAndDeath(f.partial, env.medium, b.dead, profile.family) * Math.PI) / 180, f.width / f.height, 0.05, 10);
    if (b.headIn) { const s = this.sprite([b.headIn]); if (s) this.quad(s.texture, this.projection, [-1, -1, 1, 1], strip([1, 1, 0, 0], s.at(f.tick), s.frames), 0.1, 0.1, 0.1, 1); }
    if (b.spectator) return;
    const water = this.images.underwater;
    if (env.medium === 'water' && water) {
      // the picture moves against the look
      const u = -(180 - f.cam.yaw * (180 / Math.PI)) / 64, v = -(f.cam.pitch * (180 / Math.PI)) / 64, l = env.brightness;
      this.quad(water, this.projection, [-1, -1, 1, 1], [u + 4, v + 4, u, v], l, l, l, profile.waterOverlay);
    }
    const fire = b.onFire ? this.sprite(FIRE) : null;
    if (fire) for (const side of [1, -1]) {
      this.matrix.set(this.projection);
      translate(this.matrix, side * 0.24, -0.3, 0);
      rotate(this.matrix, side * -10, 0, 1, 0);
      this.quad(fire.texture, this.matrix, [-0.5, -0.5, 0.5, 0.5], strip([1, 1, 0, 0], fire.at(f.tick), fire.frames), 1, 1, 1, 0.9);
    }
  }

  private sprite(names: readonly string[]): Sprite | null { for (const n of names) { const s = this.sprites?.get(n); if (s) return s; } return null; }

  /** Over the whole screen. */
  private over(texture: WebGLTexture | undefined, r: number, g: number, b: number, a: number, frame = 0, frames = 1): void {
    if (texture) this.quad(texture, this.flat, [-1, -1, 1, 1], strip([0, 1, 1, 0], frame, frames), r, g, b, a, 0);
  }

  private quad(texture: WebGLTexture, m: Mat4, rect: readonly number[], uv: readonly number[], r: number, g: number, b: number, a: number, z = -0.5): void {
    const { gl, u } = this;
    gl.bindTexture(gl.TEXTURE_2D, texture);
    gl.uniformMatrix4fv(u.u_matrix, false, m);
    gl.uniform4f(u.u_rect, rect[0], rect[1], rect[2], rect[3]);
    gl.uniform4f(u.u_uv, uv[0], uv[1], uv[2], uv[3]);
    gl.uniform1f(u.u_z, z);
    gl.uniform4f(u.u_color, r, g, b, a);
    gl.drawArrays(gl.TRIANGLE_STRIP, 0, 4);
  }

  dispose(): void {
    this.gl.deleteProgram(this.program);
    this.gl.deleteVertexArray(this.vao);
    this.use({});
    this.useBlocks(null);
  }
}

/** Texture places of one frame of a strip, a hair within it: at its very edge the next frame would show. */
const strip = (uv: readonly [number, number, number, number], frame: number, frames: number): number[] => {
  const v = (at: number): number => (frames === 1 ? at : (frame + 0.001 + at * 0.998) / frames);
  return [uv[0], v(uv[1]), uv[2], v(uv[3])];
};
