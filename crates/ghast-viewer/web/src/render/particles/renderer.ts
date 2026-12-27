/// <reference lib="dom" />
/**
 * Draws the particles with one instanced call: quads that turn to the camera (or lie as they want), cut out of the
 * version's picture of particles or of its block textures, in the world's light and fog.
 */
import type { BlockTextures } from '../blocktextures.js';
import { AIR_FRAGMENT, AIR_VERTEX } from '../air.js';
import type { Frame } from '../frame.js';
import { LIGHT, compile, uniforms, type Uniforms } from '../gl.js';
import { CELL, type Sprites } from './sprites.js';
import { WORDS, type ParticleSystem } from './system.js';

/** The unit of the sprites' picture; the block textures follow it. */
const ATLAS = 0;

const VS = `#version 300 es
precision highp float;
layout(location=0) in vec2 a_corner;
layout(location=1) in vec3 a_at;
layout(location=2) in vec3 a_right;
layout(location=3) in vec3 a_up;
layout(location=4) in vec4 a_cut;
layout(location=5) in vec4 a_color;
layout(location=6) in float a_sheet;
layout(location=7) in vec4 a_manner;
uniform mat4 u_viewProj;
out vec2 v_uv;
out float v_sheet; // (these three are the same at all corners, but not flat: gl.ts, compile)
out vec4 v_color;
out vec3 v_manner;
out vec2 v_air;
${AIR_VERTEX}
void main() {
  vec3 p = a_at + a_right * a_corner.x + a_up * a_corner.y;
  gl_Position = u_viewProj * vec4(p, 1.0);
  v_uv = a_cut.xy + vec2(a_corner.x * 0.5 + 0.5, 0.5 - a_corner.y * 0.5) * a_cut.zw;
  v_sheet = a_sheet;
  v_color = a_color;
  v_manner = a_manner.xyz;
  v_air = airDistance(p);
}`;

const fragment = (blocks: string): string => `#version 300 es
precision highp float;
uniform sampler2D u_atlas;
uniform float u_least;
in vec2 v_uv;
in float v_sheet;
in vec4 v_color;
in vec3 v_manner;
in vec2 v_air;
out vec4 o_color;
${LIGHT}${AIR_FRAGMENT}${blocks}
void main() {
  vec4 t = (v_sheet < -0.5 ? textureLod(u_atlas, v_uv, 0.0) : blockTexel(uint(v_sheet + 0.5), v_uv, true)) * v_color;
  bool mixed = v_manner.z > 0.5;
  // what is cut out has no half tones
  if (t.a < (mixed ? u_least : 0.1)) discard;
  o_color = vec4(inAir(t.rgb * lightOf(v_manner.x, v_manner.y), v_air), mixed ? t.a : 1.0);
}`;

export class ParticleRenderer {
  private program: WebGLProgram | null = null;
  private u: Uniforms = {};
  private vao: WebGLVertexArrayObject | null = null;
  private corners: WebGLBuffer | null = null;
  private instances: WebGLBuffer | null = null;
  private atlas: WebGLTexture | null = null;
  private room = 0;
  private floats = new Float32Array(0);
  private words = new Uint32Array(0);
  private readonly right = new Float32Array(3);
  private readonly up = new Float32Array(3);
  private blocks: BlockTextures | null = null;
  private sprites: Sprites | null = null;
  private image: ImageBitmap | null = null;
  private least = 0.1;
  /** Particles in the last picture, and what its numbers and the call cost the script, ms. */
  drawn = 0; cost = 0;

  constructor(private gl: WebGL2RenderingContext) {}

  /** The pictures of another version. `least`: what is fainter than this is not drawn at all. */
  use(sprites: Sprites, image: ImageBitmap, blocks: BlockTextures, least: number): void {
    this.dispose();
    this.sprites = sprites; this.image = image; this.blocks = blocks; this.least = least;
    this.make();
  }

  private make(): void {
    const { gl, sprites, image, blocks } = this;
    if (!sprites || !image || !blocks) return;
    const program = this.program = compile(gl, VS, fragment(blocks.glsl));
    this.u = uniforms(gl, program, ['u_viewProj', 'u_atlas', 'u_least']);
    gl.uniform1i(this.u.u_atlas, ATLAS);
    gl.uniform1f(this.u.u_least, this.least);
    blocks.assign(program, ATLAS + 1);

    this.vao = gl.createVertexArray();
    gl.bindVertexArray(this.vao);
    this.corners = gl.createBuffer();
    gl.bindBuffer(gl.ARRAY_BUFFER, this.corners);
    gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([-1, -1, 1, -1, -1, 1, 1, 1]), gl.STATIC_DRAW);
    gl.enableVertexAttribArray(0);
    gl.vertexAttribPointer(0, 2, gl.FLOAT, false, 0, 0);
    this.instances = gl.createBuffer();
    this.room = 0;
    gl.bindBuffer(gl.ARRAY_BUFFER, this.instances);
    // as ParticleSystem.fill writes them
    const parts: ReadonlyArray<readonly [size: number, type: number, at: number]> = [[3, gl.FLOAT, 0], [3, gl.FLOAT, 3], [3, gl.FLOAT, 6], [4, gl.FLOAT, 9], [4, gl.UNSIGNED_BYTE, 13], [1, gl.FLOAT, 14], [4, gl.UNSIGNED_BYTE, 15]];
    parts.forEach(([size, type, at], i) => {
      gl.enableVertexAttribArray(i + 1);
      gl.vertexAttribPointer(i + 1, size, type, type === gl.UNSIGNED_BYTE, WORDS * 4, at * 4);
      gl.vertexAttribDivisor(i + 1, 1);
    });
    gl.bindVertexArray(null);

    this.atlas = gl.createTexture();
    gl.activeTexture(gl.TEXTURE0 + ATLAS);
    gl.bindTexture(gl.TEXTURE_2D, this.atlas);
    this.asIs();
    gl.texStorage2D(gl.TEXTURE_2D, 1, gl.RGBA8, sprites.width, sprites.height);
    gl.texSubImage2D(gl.TEXTURE_2D, 0, 0, 0, gl.RGBA, gl.UNSIGNED_BYTE, image);
    for (const k of [gl.TEXTURE_MIN_FILTER, gl.TEXTURE_MAG_FILTER]) gl.texParameteri(gl.TEXTURE_2D, k, gl.NEAREST);
    for (const k of [gl.TEXTURE_WRAP_S, gl.TEXTURE_WRAP_T]) gl.texParameteri(gl.TEXTURE_2D, k, gl.CLAMP_TO_EDGE);
    sprites.again();
  }

  /** Pixels go to the GPU as they are. (another renderer may have left its own way) */
  private asIs(): void {
    const { gl } = this;
    gl.pixelStorei(gl.UNPACK_PREMULTIPLY_ALPHA_WEBGL, false);
    gl.pixelStorei(gl.UNPACK_FLIP_Y_WEBGL, false);
  }

  /** `part`: of the way from the last tick to the next. */
  draw(f: Frame, system: ParticleSystem, part: number): void {
    this.drawn = 0;
    const { gl, sprites, blocks, right, up } = this, { view } = f;
    if (!this.program || !sprites || !blocks || !system.count) return;
    const start = performance.now();
    if (this.floats.length < system.count * WORDS) {
      this.floats = new Float32Array(Math.min(system.limit, Math.max(512, system.count * 2)) * WORDS);
      this.words = new Uint32Array(this.floats.buffer);
    }
    // the rows of the camera's rotation
    for (let i = 0; i < 3; i++) { right[i] = view[i * 4]; up[i] = view[i * 4 + 1]; }
    const n = this.drawn = system.fill(this.floats, this.words, f.cam, right, up, part);
    if (n) {
      gl.useProgram(this.program);
      gl.uniformMatrix4fv(this.u.u_viewProj, false, f.viewProj);
      blocks.bind(ATLAS + 1);
      gl.activeTexture(gl.TEXTURE0 + ATLAS);
      gl.bindTexture(gl.TEXTURE_2D, this.atlas);
      if (sprites.uploads.length) {
        this.asIs();
        for (const { x, y, px } of sprites.uploads) gl.texSubImage2D(gl.TEXTURE_2D, 0, x, y, CELL, CELL, gl.RGBA, gl.UNSIGNED_BYTE, new Uint8Array(px.buffer));
        sprites.uploads.length = 0;
      }
      gl.bindBuffer(gl.ARRAY_BUFFER, this.instances);
      if (this.room < this.floats.byteLength) { gl.bufferData(gl.ARRAY_BUFFER, this.floats.byteLength, gl.DYNAMIC_DRAW); this.room = this.floats.byteLength; }
      gl.bufferSubData(gl.ARRAY_BUFFER, 0, this.floats, 0, n * WORDS);
      gl.disable(gl.CULL_FACE);
      gl.enable(gl.BLEND);
      gl.blendFunc(gl.SRC_ALPHA, gl.ONE_MINUS_SRC_ALPHA);
      gl.bindVertexArray(this.vao);
      gl.drawArraysInstanced(gl.TRIANGLE_STRIP, 0, 4, n);
      gl.bindVertexArray(null);
      gl.disable(gl.BLEND);
    }
    this.cost = performance.now() - start;
  }

  dispose(): void {
    const { gl } = this;
    gl.deleteProgram(this.program); gl.deleteVertexArray(this.vao); gl.deleteBuffer(this.corners); gl.deleteBuffer(this.instances); gl.deleteTexture(this.atlas);
    this.program = null; this.vao = null; this.corners = this.instances = null; this.atlas = null;
  }

  restore(gl: WebGL2RenderingContext): void { this.gl = gl; this.make(); }
}
