/// <reference lib="dom" />
/**
 * The sky, drawn first of all: the fog's colour, the coloured disc overhead that fades into it, the glow of the sunrise,
 * sun, moon and stars, and what covers them below the horizon; the End's tiles and flashes; nothing in the Nether.
 *
 * The directions are worked out from the shapes the game draws: the disc is a flat plane 16 blocks above the eye, so it
 * fades by 16 / sin(height) blocks of distance.
 */
import { mat4, multiply, type Mat4 } from '../math.js';
import { JavaRandom } from '../world/rng.js';
import { AIR_FRAGMENT, Air, joinAir } from './air.js';
import type { Env } from './env.js';
import type { Frame, Renderer } from './frame.js';
import { compile, uniforms, type Uniforms } from './gl.js';
import { pictureTexture, type Pictures } from './pictures.js';

const USED = ['sun', 'moon', 'end_sky', 'end_flash'] as const;

// ---- whole-picture passes

const SCREEN_VS = `#version 300 es
precision highp float;
uniform mat4 u_invViewProj;
out vec3 v_dir;
void main() {
  vec2 p = vec2(gl_VertexID == 1 ? 3.0 : -1.0, gl_VertexID == 2 ? 3.0 : -1.0);
  gl_Position = vec4(p, 0.9999, 1.0);
  vec4 w = u_invViewProj * vec4(p, 1.0, 1.0);
  v_dir = w.xyz / w.w;
}`;

const SCREEN_FS = `#version 300 es
precision highp float;
${AIR_FRAGMENT}
uniform int u_part;     // 0 the disc overhead, 1 the cover below the horizon, 2 the dark floor
uniform vec3 u_color;
uniform vec2 u_fade;    // where the sky's own fog starts and ends
uniform vec2 u_shape;   // part 0: 1 = distances run straight over an octagon; part 1: degrees; part 2: blocks below the eye
in vec3 v_dir;
out vec4 o_color;
const float OCTAGON = 0.7853981634;
vec3 faded(float d) {
  float amount = air_shape.x > 0.0 ? airAmount(vec2(d)) : clamp((d - u_fade.x) / max(u_fade.y - u_fade.x, 1e-4), 0.0, 1.0);
  return mix(u_color, air_color.rgb, amount);
}
void main() {
  vec3 d = normalize(v_dir);
  if (u_part == 1) {
    float k = clamp((degrees(asin(clamp(d.y, -1.0, 1.0))) - u_shape.x) / (u_shape.y - u_shape.x), 0.0, 1.0);
    o_color = vec4(air_color.rgb, k * k * (3.0 - 2.0 * k));
    return;
  }
  if (u_part == 2) {
    if (d.y >= 0.0) discard;
    o_color = vec4(faded(u_shape.x / max(-d.y, 1e-5)), 1.0);
    return;
  }
  if (d.y <= 0.0) discard;
  float far = 16.0 / max(d.y, 1e-5);
  if (u_shape.x > 0.5) {
    // the disc is eight triangles 512 blocks wide, and the distance is right only at their corners
    float side = mod(atan(d.z, d.x), OCTAGON) - OCTAGON * 0.5;
    far = 16.0 + 496.25 * far * length(d.xz) * cos(side) / (512.0 * cos(OCTAGON * 0.5));
  }
  o_color = vec4(faded(far), 1.0);
}`;

// ---- shapes a hundred blocks away

const SHAPE_VS = `#version 300 es
precision highp float;
layout(location=0) in vec3 a_pos;
layout(location=1) in vec3 a_uv; // z: alpha
uniform mat4 u_matrix;
uniform vec4 u_uv;
out vec3 v_uv;
void main() {
  gl_Position = u_matrix * vec4(a_pos, 1.0);
  v_uv = vec3(mix(u_uv.xy, u_uv.zw, a_uv.xy), a_uv.z);
}`;
const SHAPE_FS = `#version 300 es
precision highp float;
uniform sampler2D u_texture;
uniform bool u_textured;
uniform vec4 u_color;
in vec3 v_uv;
out vec4 o_color;
void main() {
  vec4 t = u_textured ? texture(u_texture, v_uv.xy) : vec4(1.0);
  o_color = t * u_color * vec4(1.0, 1.0, 1.0, v_uv.z);
}`;

/** The corners of 1500 tries at a star (some fall out), as triangles: x, y, z. All versions have the same ones. */
export function stars(): Float32Array {
  const r = new JavaRandom(), out: number[] = [], part = (): number => (r.next32() >>> 8) / 0x1000000;
  r.setSeed(0, 10842);
  for (let i = 0; i < 1500; i++) {
    const x = part() * 2 - 1, y = part() * 2 - 1, z = part() * 2 - 1, size = 0.15 + part() * 0.1, d2 = x * x + y * y + z * z;
    if (d2 >= 1 || d2 <= 0.01) continue;
    const d = Math.sqrt(d2), turn = r.nextDouble() * Math.PI * 2, nx = x / d, ny = y / d, nz = z / d;
    // a square across the line to the star: `u` lies flat, `v` stands on both; then turned
    const flat = Math.hypot(nx, nz) || 1, ux = nz / flat, uz = -nx / flat, vx = ny * uz, vy = nz * ux - nx * uz, vz = -ny * ux;
    const corner = (a: number, b: number): number[] => {
      const p = (a * Math.cos(turn) - b * Math.sin(turn)) * size, q = (a * Math.sin(turn) + b * Math.cos(turn)) * size;
      return [nx * 100 + ux * p + vx * q, ny * 100 + vy * q, nz * 100 + uz * p + vz * q];
    };
    const c = [corner(-1, -1), corner(1, -1), corner(1, 1), corner(-1, 1)];
    for (const k of [0, 1, 2, 0, 2, 3]) out.push(...c[k]);
  }
  return Float32Array.from(out);
}

/** Vertices of the shapes, x, y, z, u, v, alpha; where each begins and how many it has. */
function shapes(): { data: Float32Array; quad: [number, number]; glow: [number, number]; box: [number, number]; stars: [number, number] } {
  const v: number[] = [], range = (add: () => void): [number, number] => { const from = v.length / 6; add(); return [from, v.length / 6 - from]; };
  const square = (at: (x: number, z: number) => [number, number, number], repeat: number): void => {
    for (const [x, z] of [[-1, -1], [1, -1], [1, 1], [-1, -1], [1, 1], [-1, 1]]) v.push(...at(x, z), (x + 1) / 2 * repeat, (z + 1) / 2 * repeat, 1);
  };
  return {
    // a square a hundred blocks up
    quad: range(() => square((x, z) => [x, 0, z], 1)),
    // sixteen slices from the middle at the horizon to a tilted ring
    glow: range(() => {
      for (let i = 0; i < 16; i++) {
        v.push(0, 100, 0, 0, 0, 1);
        for (const k of [i, i + 1]) { const a = (k * Math.PI) / 8; v.push(Math.sin(a) * 120, Math.cos(a) * 120, -Math.cos(a) * 40, 0, 0, 0); }
      }
    }),
    // six sides, the texture sixteen times along each
    box: range(() => {
      const sides: Array<(x: number, z: number) => [number, number, number]> = [
        (x, z) => [x, -100, z], (x, z) => [x, -z, -100], (x, z) => [x, z, 100], (x, z) => [x, 100, -z], (x, z) => [100, x, z], (x, z) => [-100, -x, z],
      ];
      for (const s of sides) square((x, z) => s(x * 100, z * 100), 16);
    }),
    stars: range(() => { const s = stars(); for (let i = 0; i < s.length; i += 3) v.push(s[i], s[i + 1], s[i + 2], 0, 0, 1); }),
    data: Float32Array.from(v),
  };
}

/**
 * Turns by `a` about x, then by `b` about y (radians), with x and z scaled by `size`, and moves `up` blocks along the
 * turned y. With b = −90° that is the way of the sun: a = 0 overhead, then down in the west.
 */
export function celestial(out: Mat4, a: number, b: number, size = 1, up = 0): Mat4 {
  const ca = Math.cos(a), sa = Math.sin(a), cb = Math.cos(b), sb = Math.sin(b);
  out[0] = cb * size; out[1] = 0; out[2] = -sb * size; out[3] = 0;
  out[4] = sa * sb; out[5] = ca; out[6] = sa * cb; out[7] = 0;
  out[8] = ca * sb * size; out[9] = -sa * size; out[10] = ca * cb * size; out[11] = 0;
  out[12] = out[4] * up; out[13] = out[5] * up; out[14] = out[6] * up; out[15] = 1;
  return out;
}

const DEG = Math.PI / 180;
const WHOLE: readonly number[] = [0, 0, 1, 1];

export class Sky implements Renderer {
  private readonly screen: { program: WebGLProgram; u: Uniforms };
  private readonly shape: { program: WebGLProgram; u: Uniforms };
  private readonly ranges = shapes();
  private readonly empty: WebGLVertexArrayObject;
  private readonly vao: WebGLVertexArrayObject;
  private readonly buffer: WebGLBuffer;
  private readonly textures: Partial<Record<(typeof USED)[number], WebGLTexture>> = {};
  /** The pictures of a version are there: until then there is no sun and no moon. */
  private ready = false;
  private readonly air: Air;
  /** The sky of this picture, for blocks that fade into it; null while no version asked for it. */
  private picture: { texture: WebGLTexture; width: number; height: number } | null = null;
  /** The one of the size before: a small second picture (extras/second.ts) and the large one take turns. */
  private spare: typeof this.picture = null;
  private readonly local = mat4();
  private readonly matrix = mat4();

  constructor(private readonly gl: WebGL2RenderingContext) {
    this.air = new Air(gl);
    const program = (vs: string, fs: string, names: string[]) => { const p = compile(gl, vs, fs); joinAir(gl, p); return { program: p, u: uniforms(gl, p, names) }; };
    this.screen = program(SCREEN_VS, SCREEN_FS, ['u_invViewProj', 'u_part', 'u_color', 'u_fade', 'u_shape']);
    this.shape = program(SHAPE_VS, SHAPE_FS, ['u_matrix', 'u_uv', 'u_texture', 'u_textured', 'u_color']);
    this.empty = gl.createVertexArray()!;
    this.vao = gl.createVertexArray()!;
    this.buffer = gl.createBuffer()!;
    gl.bindVertexArray(this.vao);
    gl.bindBuffer(gl.ARRAY_BUFFER, this.buffer);
    gl.bufferData(gl.ARRAY_BUFFER, this.ranges.data, gl.STATIC_DRAW);
    for (const [at, offset] of [[0, 0], [1, 12]]) { gl.enableVertexAttribArray(at); gl.vertexAttribPointer(at, 3, gl.FLOAT, false, 24, offset); }
    gl.bindVertexArray(null);
  }

  /** The pictures of a version, instead of the ones before. Without one of its own sun and moon are plain squares. */
  use(p: Pictures): void {
    const { gl, textures } = this;
    this.ready = true;
    for (const name of USED) {
      if (textures[name]) gl.deleteTexture(textures[name]);
      textures[name] = pictureTexture(gl, p[name], name === 'end_sky') ?? undefined;
    }
  }

  prepare(): void { /* all of it is in the frame's env */ }

  draw(f: Frame): void {
    const { gl } = this, { env } = f, { color } = env.air;
    this.air.update(env);
    gl.viewport(0, 0, f.width, f.height);
    gl.clearColor(color[0], color[1], color[2], 1);
    gl.clear(gl.COLOR_BUFFER_BIT | gl.DEPTH_BUFFER_BIT);
    gl.disable(gl.DEPTH_TEST);
    gl.depthMask(false);
    gl.disable(gl.CULL_FACE);
    if (env.sky === 'overworld') this.overworld(f, env);
    else if (env.sky === 'end') this.end(f, env);
    gl.disable(gl.BLEND);
    gl.bindVertexArray(null);
    gl.depthMask(true);
    gl.enable(gl.DEPTH_TEST);
    gl.depthFunc(gl.LEQUAL);
    if (env.air.overSky) this.copy(f.width, f.height);
  }

  private overworld(f: Frame, env: Env): void {
    const { gl, ranges } = this;
    this.pass(f, 0, env.skyColor, env.modern ? 1 : 0, 0);
    gl.enable(gl.BLEND);
    const glow = env.twilight;
    if (glow[3] > 0.001) {
      // it lies along the horizon on the sun's side, the taller the stronger it is
      const m = this.local, west = Math.sin(env.sunAngle) >= 0 ? 1 : -1;
      m.fill(0);
      m[2] = west; m[4] = -west; m[9] = -glow[3]; m[15] = 1;
      gl.blendFunc(gl.SRC_ALPHA, gl.ONE_MINUS_SRC_ALPHA);
      this.draw3d(f, m, ranges.glow, glow[0], glow[1], glow[2], glow[3]);
    }
    // these add their light to what is there
    gl.blendFunc(gl.SRC_ALPHA, gl.ONE);
    const { celestial: shine } = env, { sun, moon } = this.textures;
    if (shine > 0 && this.ready) {
      this.draw3d(f, celestial(this.local, env.sunAngle, -90 * DEG, sun ? 30 : 8, 100), ranges.quad, 1, 1, 1, shine, sun);
      // the phases lie in two rows of four; the moon's picture is the other way round
      const u = env.moonPhase % 4 / 4, v = env.moonPhase > 3 ? 0.5 : 0;
      this.draw3d(f, celestial(this.local, env.moonAngle, -90 * DEG, moon ? 20 : 5, 100), ranges.quad, 1, 1, 1, shine, moon, [u + 0.25, v + 0.5, u, v]);
    }
    if (env.stars > 0) this.draw3d(f, celestial(this.local, env.starAngle, -90 * DEG), ranges.stars, env.stars, env.stars, env.stars, env.stars);
    gl.blendFunc(gl.SRC_ALPHA, gl.ONE_MINUS_SRC_ALPHA);
    if (env.cover) this.pass(f, 1, env.air.color, env.cover.from, env.cover.to);
    if (env.floor.depth > 0) this.pass(f, 2, env.floor.color, env.floor.depth, 0);
  }

  private end(f: Frame, env: Env): void {
    const { gl, ranges, local } = this, { end_sky: tiles, end_flash: flash } = this.textures, { strength: s, x, y } = env.endFlash;
    if (tiles) { local.fill(0); local[0] = local[5] = local[10] = local[15] = 1; this.draw3d(f, local, ranges.box, 40 / 255, 40 / 255, 40 / 255, 1, tiles); }
    if (s <= 1e-5 || !flash) return;
    gl.enable(gl.BLEND);
    gl.blendFunc(gl.SRC_ALPHA, gl.ONE);
    this.draw3d(f, celestial(local, (-90 - x) * DEG, (180 - y) * DEG, 60, 100), ranges.quad, s, s, s, s, flash);
  }

  private pass(f: Frame, part: number, color: ArrayLike<number>, a: number, b: number): void {
    const { gl, screen: { program, u } } = this, { air } = f.env;
    gl.useProgram(program);
    gl.uniformMatrix4fv(u.u_invViewProj, false, f.invViewProj);
    gl.uniform1i(u.u_part, part);
    gl.uniform3f(u.u_color, color[0], color[1], color[2]);
    gl.uniform2f(u.u_fade, air.skyStart, air.skyEnd);
    gl.uniform2f(u.u_shape, a, b);
    gl.bindVertexArray(this.empty);
    gl.drawArrays(gl.TRIANGLES, 0, 3);
  }

  private draw3d(f: Frame, m: Mat4, [from, count]: [number, number], r: number, g: number, b: number, a: number, texture?: WebGLTexture, uv = WHOLE): void {
    const { gl, shape: { program, u } } = this;
    gl.useProgram(program);
    gl.uniformMatrix4fv(u.u_matrix, false, multiply(this.matrix, f.viewProj, m));
    gl.uniform4f(u.u_color, r, g, b, a);
    gl.uniform4f(u.u_uv, uv[0], uv[1], uv[2], uv[3]);
    gl.uniform1i(u.u_textured, texture ? 1 : 0);
    if (texture) { gl.activeTexture(gl.TEXTURE0); gl.bindTexture(gl.TEXTURE_2D, texture); gl.uniform1i(u.u_texture, 0); }
    gl.bindVertexArray(this.vao);
    gl.drawArrays(gl.TRIANGLES, from, count);
  }

  /** Keeps what is drawn so far. */
  private copy(width: number, height: number): void {
    const { gl } = this;
    gl.activeTexture(gl.TEXTURE0);
    let p = this.picture;
    if (p && (p.width !== width || p.height !== height)) { p = this.spare; this.spare = this.picture; this.picture = p; }
    if (!p || p.width !== width || p.height !== height) {
      if (p) gl.deleteTexture(p.texture);
      p = this.picture = { texture: gl.createTexture()!, width, height };
      gl.bindTexture(gl.TEXTURE_2D, p.texture);
      gl.texStorage2D(gl.TEXTURE_2D, 1, gl.RGB8, width, height);
      for (const name of [gl.TEXTURE_MIN_FILTER, gl.TEXTURE_MAG_FILTER]) gl.texParameteri(gl.TEXTURE_2D, name, gl.NEAREST);
    } else gl.bindTexture(gl.TEXTURE_2D, p.texture);
    gl.copyTexSubImage2D(gl.TEXTURE_2D, 0, 0, 0, 0, 0, width, height);
  }

  /** For `u_sky` of air.ts, once the sky is drawn. Where nothing fades into the sky it is one texel that nobody looks at. */
  bindPicture(unit: number): void {
    const { gl } = this;
    gl.activeTexture(gl.TEXTURE0 + unit);
    if (!this.picture) {
      this.picture = { texture: gl.createTexture()!, width: 1, height: 1 };
      gl.bindTexture(gl.TEXTURE_2D, this.picture.texture);
      gl.texStorage2D(gl.TEXTURE_2D, 1, gl.RGB8, 1, 1);
      for (const name of [gl.TEXTURE_MIN_FILTER, gl.TEXTURE_MAG_FILTER]) gl.texParameteri(gl.TEXTURE_2D, name, gl.NEAREST);
    } else gl.bindTexture(gl.TEXTURE_2D, this.picture.texture);
  }

  dispose(): void {
    const { gl } = this;
    for (const p of [this.screen, this.shape]) gl.deleteProgram(p.program);
    for (const v of [this.vao, this.empty]) gl.deleteVertexArray(v);
    gl.deleteBuffer(this.buffer);
    this.air.dispose();
    this.use({});
    for (const p of [this.picture, this.spare]) if (p) gl.deleteTexture(p.texture);
  }
}
