/// <reference lib="dom" />
/**
 * The end's portals and gateways: windows to layers of stars that hang behind the screen and drift, each darker, smaller
 * and turned another way than the one before.
 */
import { AIR_FRAGMENT, AIR_VERTEX } from '../air.js';
import type { Frame } from '../frame.js';
import { compile, uniforms, type Uniforms } from '../gl.js';

const VS = `#version 300 es
layout(location=0) in vec3 a_pos;
uniform mat4 u_viewProj;
uniform vec3 u_at;
out vec4 v_clip;
out vec2 v_air;
${AIR_VERTEX}
void main() { vec3 p = a_pos + u_at; gl_Position = u_viewProj * vec4(p, 1.0); v_clip = gl_Position; v_air = airDistance(p); }`;

/** The colour of the sky behind and of each layer in front of it. */
const COLORS = [
  [0.022087, 0.098399, 0.110818], [0.011892, 0.095924, 0.089485], [0.027636, 0.101689, 0.100326], [0.046564, 0.109883, 0.114838], [0.064901, 0.117696, 0.097189], [0.063761, 0.086895, 0.123646],
  [0.084817, 0.111994, 0.16638], [0.097489, 0.15412, 0.091064], [0.106152, 0.131144, 0.195191], [0.097721, 0.110188, 0.187229], [0.133516, 0.138278, 0.148582], [0.070006, 0.243332, 0.235792],
  [0.196766, 0.142899, 0.214696], [0.047281, 0.315338, 0.32197], [0.204675, 0.39001, 0.302066], [0.080955, 0.314821, 0.661491],
];
const FS = `#version 300 es
precision highp float;
in vec4 v_clip;
in vec2 v_air;
uniform sampler2D u_behind;
uniform sampler2D u_stars;
uniform float u_time;
uniform int u_layers;
out vec4 o;
const vec3 COLORS[16] = vec3[16](${COLORS.map((c) => `vec3(${c.map((v) => v.toFixed(6)).join(',')})`).join(',')});
${AIR_FRAGMENT}
void main() {
  vec2 p = v_clip.xy / v_clip.w * 0.5 + 0.5;
  vec3 c = texture(u_behind, p).rgb * COLORS[0];
  for (int i = 0; i < u_layers; i++) {
    float n = float(i + 1), a = radians(mod((n * n * 4321.0 + n * 9.0) * 2.0, 360.0)), s = (4.5 - n / 4.0) * 2.0;
    vec2 q = vec2(p.x * cos(a) + p.y * sin(a), p.y * cos(a) - p.x * sin(a)) * s;
    q += vec2(17.0 / n, (2.0 + n / 1.5) * u_time * 1.5);
    c += texture(u_stars, q * 0.5 + 0.25).rgb * COLORS[i];
  }
  o = vec4(inAir(c, v_air), 1.0);
}`;

/** Of a portal the top and the bottom are seen, of a gateway all sides. */
const SIDES: ReadonlyArray<readonly number[]> = [
  [0, 0.75, 0, 0, 0.75, 1, 1, 0.75, 1, 1, 0.75, 0], [0, 0.375, 1, 0, 0.375, 0, 1, 0.375, 0, 1, 0.375, 1],
  [0, 1, 0, 0, 1, 1, 1, 1, 1, 1, 1, 0], [0, 0, 1, 0, 0, 0, 1, 0, 0, 1, 0, 1], [0, 1, 1, 0, 0, 1, 1, 0, 1, 1, 1, 1], [1, 1, 0, 1, 0, 0, 0, 0, 0, 0, 1, 0], [0, 1, 0, 0, 0, 0, 0, 0, 1, 0, 1, 1], [1, 1, 1, 1, 0, 1, 1, 0, 0, 1, 1, 0],
];

export class Voids {
  private readonly program: WebGLProgram;
  private readonly u: Uniforms;
  private readonly vao: WebGLVertexArrayObject | null;
  private readonly buffer: WebGLBuffer | null;
  private readonly textures: Array<WebGLTexture | null>;

  /** Black until the pictures come. */
  constructor(private readonly gl: WebGL2RenderingContext) {
    this.program = compile(gl, VS, FS);
    this.u = uniforms(gl, this.program, ['u_viewProj', 'u_at', 'u_behind', 'u_stars', 'u_time', 'u_layers']);
    this.vao = gl.createVertexArray(); this.buffer = gl.createBuffer();
    gl.bindVertexArray(this.vao);
    gl.bindBuffer(gl.ARRAY_BUFFER, this.buffer);
    gl.bufferData(gl.ARRAY_BUFFER, new Float32Array(SIDES.flatMap((s) => [0, 1, 2, 0, 2, 3].flatMap((i) => s.slice(i * 3, i * 3 + 3)))), gl.STATIC_DRAW);
    gl.enableVertexAttribArray(0);
    gl.vertexAttribPointer(0, 3, gl.FLOAT, false, 12, 0);
    gl.bindVertexArray(null);
    this.textures = [0, 1].map(() => {
      const t = gl.createTexture();
      gl.bindTexture(gl.TEXTURE_2D, t);
      gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, 1, 1, 0, gl.RGBA, gl.UNSIGNED_BYTE, new Uint8Array([0, 0, 0, 255]));
      for (const f of [gl.TEXTURE_MIN_FILTER, gl.TEXTURE_MAG_FILTER]) gl.texParameteri(gl.TEXTURE_2D, f, gl.NEAREST);
      return t;
    });
  }

  /** The sky behind (0) and the stars (1). */
  picture(which: 0 | 1, img: ImageBitmap): void {
    const { gl } = this;
    gl.activeTexture(gl.TEXTURE0);
    gl.bindTexture(gl.TEXTURE_2D, this.textures[which]);
    for (const p of [gl.UNPACK_PREMULTIPLY_ALPHA_WEBGL, gl.UNPACK_FLIP_Y_WEBGL]) gl.pixelStorei(p, false);
    for (const p of [gl.UNPACK_IMAGE_HEIGHT, gl.UNPACK_ROW_LENGTH]) gl.pixelStorei(p, 0);
    gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, gl.RGBA, gl.UNSIGNED_BYTE, img);
  }

  /** `list`: the blocks' corners in the world; `ticks`: the world's age. */
  draw(f: Pick<Frame, 'viewProj' | 'cam'>, list: ReadonlyArray<{ x: number; y: number; z: number; gateway: boolean }>, ticks: number): void {
    if (!list.length) return;
    const { gl, u } = this, { cam } = f;
    gl.useProgram(this.program);
    gl.uniformMatrix4fv(u.u_viewProj, false, f.viewProj);
    gl.uniform1i(u.u_behind, 0); gl.uniform1i(u.u_stars, 1); gl.uniform1f(u.u_time, ticks % 24000 / 24000);
    this.textures.forEach((t, i) => { gl.activeTexture(gl.TEXTURE0 + i); gl.bindTexture(gl.TEXTURE_2D, t); });
    gl.bindVertexArray(this.vao);
    gl.enable(gl.CULL_FACE);
    for (const p of list) {
      gl.uniform3f(u.u_at, p.x - cam.x, p.y - cam.y, p.z - cam.z);
      gl.uniform1i(u.u_layers, p.gateway ? 16 : 15);
      gl.drawArrays(gl.TRIANGLES, p.gateway ? 12 : 0, p.gateway ? 36 : 12);
    }
    gl.disable(gl.CULL_FACE);
    gl.bindVertexArray(null);
  }

  dispose(): void { const { gl } = this; gl.deleteProgram(this.program); gl.deleteBuffer(this.buffer); gl.deleteVertexArray(this.vao); for (const t of this.textures) gl.deleteTexture(t); }
}
