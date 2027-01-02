/// <reference lib="dom" />
/**
 * The world border as a wall in the world: seen from inside and outside, only from near, the clearer the nearer, with the
 * version's own pattern running over it. Its light is added to what is behind it, and like the game's it has no fog.
 * Where the game has no picture of it, from farther off and not out of the bot's eyes, the pattern gives way to a faint
 * even tint with lines at the corners, so that one can look at what is inside.
 */
import { borderAt, borderColor, inside, sides, type Sides } from '../border.js';
import type { VersionProfile } from '../profile.js';
import type { BorderInfo } from '../shared/protocol2.js';
import type { Frame, Renderer } from './frame.js';
import { compile, uniforms, type Uniforms } from './gl.js';
import { pictureTexture, type Pictures } from './pictures.js';

/** Up to 1.16.5 the wall stands on 0 and is as high as the world was; from 26 on it goes as far up and down as one sees. */
const OLD_TOP = 256, UP = 1024;
/** So far it is seen by a camera that is not in the bot's head, blocks: the bot's own view would end within an island. */
const FAR = 512;
/** So far inside the border the wall stands: the sides of the blocks there lie in it. */
const IN = 0.01;
/** A pattern is two blocks wide and runs over the wall in three seconds. */
const PATTERN = 2, RUNS = 3000;
/** Up to 1.16.5 what is fainter than this is not drawn at all. */
const FAINT = 0.1;

/** From here on the pattern fades, and there it is gone, blocks from the camera: not in the bot's own view. */
const CALM = [16, 40] as const;

/** Floats of a corner: place (relative to the camera), texture, and how far the two ends of its side are. */
export const CORNER = 7;
/** Six corners for each of four walls. */
export const WALLS = 4 * 6 * CORNER;

/** How far the wall is seen in a picture, for a view of `view` blocks. */
export const reachOf = (mode: Frame['mode'], view: number): number => (mode === 'fp' ? view : Math.max(view, FAR));

/** How clear the wall is for a camera at a place, 0..1; 0: there is nothing to draw. */
export function strength(s: Sides, x: number, z: number, reach: number): number {
  const d = inside(s, x, z);
  return d >= reach || d < -reach ? 0 : Math.min(1, (1 - d / reach) ** 4);
}

/** The walls near a camera as triangles; how many floats they are. Everything big is taken off in doubles, so that they stand still far out. */
export function wallCorners(out: Float32Array, s: Sides, cam: { x: number; y: number; z: number }, reach: number, family: VersionProfile['family']): number {
  const modern = family === 'modern', bottom = modern ? -UP : -cam.y, height = modern ? 2 * UP : OLD_TOP, top = bottom + height;
  // (the pattern belongs to the world, not to the camera)
  const v0 = -(((cam.y + top) / PATTERN) % 1), v1 = v0 + height / PATTERN;
  const inset = Math.min(IN, (s.x1 - s.x0) / 4, (s.z1 - s.z0) / 4);
  let n = 0;
  for (let side = 0; side < 4; side++) {
    const alongX = side < 2, low = side % 2 === 0;
    const [here, there, from, to] = alongX ? [cam.z, cam.x, s.x0, s.x1] : [cam.x, cam.z, s.z0, s.z1];
    const at = alongX ? (low ? s.z0 + inset : s.z1 - inset) : low ? s.x0 + inset : s.x1 - inset;
    if ((low ? here - at : at - here) >= reach) continue;
    const a = Math.max(Math.floor(there - reach), from + inset), b = Math.min(Math.ceil(there + reach), to - inset);
    if (!(b > a)) continue;
    const u0 = (((a / PATTERN) % 1) + 1) % 1, u1 = u0 + (b - a) / PATTERN;
    for (const [end, up] of [[0, 0], [1, 0], [1, 1], [0, 0], [1, 1], [0, 1]]) {
      const along = (end ? b : a) - there, across = at - here;
      out[n++] = alongX ? along : across; out[n++] = up ? top : bottom; out[n++] = alongX ? across : along;
      out[n++] = end ? u1 : u0; out[n++] = up ? v0 : v1;
      out[n++] = (end ? b : a) - from - inset; out[n++] = to - inset - (end ? b : a);
    }
  }
  return n;
}

/** Stripes of our own, 16 x 16, until there is the version's picture, or when it has none. */
export function stripes(): Uint8Array {
  const out = new Uint8Array(16 * 16 * 4).fill(255);
  for (let y = 0; y < 16; y++) for (let x = 0; x < 16; x++) out[(y * 16 + x) * 4 + 3] = (x + y) % 8 < 3 ? 190 : 60;
  return out;
}

const VS = `#version 300 es
precision highp float;
layout(location=0) in vec3 a_pos;
layout(location=1) in vec2 a_uv;
layout(location=2) in vec2 a_ends;
uniform mat4 u_viewProj;
uniform float u_run;
out vec2 v_uv;
out vec2 v_ends;
out vec3 v_pos;
void main() {
  gl_Position = u_viewProj * vec4(a_pos, 1.0);
  v_uv = a_uv + u_run;
  v_ends = a_ends;
  v_pos = a_pos;
}`;
const FS = `#version 300 es
precision highp float;
uniform sampler2D u_texture;
uniform vec4 u_color;
uniform float u_faint;
uniform bool u_calm;
in vec2 v_uv;
in vec2 v_ends;
in vec3 v_pos;
out vec4 o_color;
void main() {
  o_color = texture(u_texture, v_uv) * u_color;
  if (o_color.a <= u_faint) o_color.a = 0.0;
  // (two pixels wide, wherever the corner is)
  float end = min(v_ends.x, v_ends.y), line = 1.0 - smoothstep(1.0, 2.0, end / max(fwidth(end), 1e-6));
  if (u_calm) {
    float calm = smoothstep(${CALM[0].toFixed(1)}, ${CALM[1].toFixed(1)}, length(v_pos));
    // (as long as it is seen at all it is seen well)
    o_color = mix(o_color, vec4(u_color.rgb, max(0.07, line * 0.7) * min(1.0, u_color.a * 5.0)), calm);
  }
  if (o_color.a <= 0.0) discard;
}`;

export class BorderWall implements Renderer {
  private readonly program: WebGLProgram;
  private readonly u: Uniforms;
  private readonly vao: WebGLVertexArrayObject;
  private readonly buffer: WebGLBuffer;
  private texture: WebGLTexture | null = null;
  private readonly corners = new Float32Array(WALLS);
  private readonly sides = sides();

  /** `border`: what the server says of it, null without one; `view`: how far the picture reaches, blocks. */
  constructor(private readonly gl: WebGL2RenderingContext, private readonly border: () => BorderInfo | null, private readonly view: () => number) {
    this.program = compile(gl, VS, FS);
    this.u = uniforms(gl, this.program, ['u_viewProj', 'u_run', 'u_texture', 'u_color', 'u_faint', 'u_calm']);
    this.vao = gl.createVertexArray()!;
    this.buffer = gl.createBuffer()!;
    gl.bindVertexArray(this.vao);
    gl.bindBuffer(gl.ARRAY_BUFFER, this.buffer);
    gl.bufferData(gl.ARRAY_BUFFER, this.corners.byteLength, gl.STREAM_DRAW);
    [3, 2, 2].forEach((size, i) => { gl.enableVertexAttribArray(i); gl.vertexAttribPointer(i, size, gl.FLOAT, false, CORNER * 4, [0, 12, 20][i]); });
    gl.bindVertexArray(null);
    this.use({});
  }

  /** The pattern of a version, instead of the one before. */
  use(p: Pictures): void {
    const { gl } = this;
    if (this.texture) gl.deleteTexture(this.texture);
    this.texture = pictureTexture(gl, p.forcefield, true);
    if (!this.texture) {
      gl.bindTexture(gl.TEXTURE_2D, this.texture = gl.createTexture());
      gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, 16, 16, 0, gl.RGBA, gl.UNSIGNED_BYTE, stripes());
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.NEAREST);
    }
    // (the wall is seen from far and from the side)
    gl.generateMipmap(gl.TEXTURE_2D);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR_MIPMAP_LINEAR);
  }

  prepare(): void { /* draw() has all it needs: the small second picture has a camera of its own */ }

  draw(f: Frame): void {
    const b = this.border();
    if (!b || !f.self) return;
    const s = borderAt(b, f.tick + f.partial, this.sides), reach = reachOf(f.mode, this.view()), alpha = strength(s, f.cam.x, f.cam.z, reach);
    if (alpha <= 0) return;
    const { gl, u } = this, { family } = f.env.look.profile, n = wallCorners(this.corners, s, f.cam, reach, family), color = borderColor(s.way);
    if (!n) return;
    gl.useProgram(this.program);
    gl.uniformMatrix4fv(u.u_viewProj, false, f.viewProj);
    // (the session's clock: in a recording that stands still the pattern does too)
    gl.uniform1f(u.u_run, (f.serverNow % RUNS) / RUNS);
    gl.uniform4f(u.u_color, (color >> 16) / 255, ((color >> 8) & 255) / 255, (color & 255) / 255, alpha);
    gl.uniform1f(u.u_faint, family === 'modern' ? 0 : FAINT);
    gl.uniform1i(u.u_calm, f.mode === 'fp' ? 0 : 1);
    gl.uniform1i(u.u_texture, 0);
    gl.activeTexture(gl.TEXTURE0);
    gl.bindTexture(gl.TEXTURE_2D, this.texture);
    gl.enable(gl.BLEND);
    gl.blendFunc(gl.SRC_ALPHA, gl.ONE);
    gl.depthMask(false);
    gl.disable(gl.CULL_FACE);
    gl.enable(gl.POLYGON_OFFSET_FILL);
    gl.polygonOffset(-3, -3);
    gl.bindVertexArray(this.vao);
    gl.bindBuffer(gl.ARRAY_BUFFER, this.buffer);
    gl.bufferSubData(gl.ARRAY_BUFFER, 0, this.corners, 0, n);
    gl.drawArrays(gl.TRIANGLES, 0, n / CORNER);
    gl.bindVertexArray(null);
    gl.polygonOffset(0, 0);
    gl.disable(gl.POLYGON_OFFSET_FILL);
    gl.depthMask(true);
    gl.disable(gl.BLEND);
  }

  dispose(): void {
    const { gl } = this;
    gl.deleteProgram(this.program);
    gl.deleteVertexArray(this.vao);
    gl.deleteBuffer(this.buffer);
    if (this.texture) gl.deleteTexture(this.texture);
  }
}
