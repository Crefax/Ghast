/// <reference lib="dom" />
/**
 * A small second view: the bot from behind while one looks through its eyes, its eyes in every other mode. It is drawn
 * before the large picture, twenty times a second at most, kept as a texture and laid over the end result, where an
 * element of the page keeps the place free.
 * Only what stands still for a frame is in it: sky, blocks, entities, clouds and the hand.
 */
import type { CameraControl } from '../camera.js';
import { frustum, invert, mat4, multiply, perspective, viewFromYawPitch } from '../math.js';
import type { Frame } from '../render/frame.js';
import { compile, uniforms, type Uniforms } from '../render/gl.js';
import { SectionList } from '../render/visibility.js';

const EVERY_MS = 45, NEAR = 0.05;

const VS = `#version 300 es
uniform vec4 u_place; // corner and size, 0..1
out vec2 v_at;
void main() { v_at = vec2(gl_VertexID & 1, gl_VertexID >> 1); gl_Position = vec4((u_place.xy + v_at * u_place.zw) * 2.0 - 1.0, 0.0, 1.0); }`;
const FS = `#version 300 es
precision highp float;
uniform sampler2D u_picture;
uniform vec2 u_line; // a pixel
in vec2 v_at;
out vec4 o_color;
void main() {
  bool edge = any(lessThan(v_at, u_line)) || any(greaterThan(v_at, 1.0 - u_line));
  o_color = edge ? vec4(0.05, 0.06, 0.08, 1.0) : vec4(texture(u_picture, v_at).rgb, 1.0);
}`;

export class SecondView {
  private readonly program: WebGLProgram;
  private readonly u: Uniforms;
  private texture: WebGLTexture | null = null;
  private width = 0; private height = 0;
  private at = -Infinity;
  private readonly own: Pick<Frame, 'proj' | 'view' | 'viewProj' | 'invViewProj' | 'planes' | 'visible'> = {
    proj: mat4(), view: mat4(), viewProj: mat4(), invViewProj: mat4(), planes: new Float32Array(24), visible: new SectionList(),
  };
  /** Script time of the last one, ms. */
  cost = 0;

  /** Its corner (lower left) and size, in shares of the picture. */
  private readonly place = { x: 0, y: 0, w: 0, h: 0 };

  /** `frame`: the element it lies in. `draw`: the sky, the blocks and all that stands on them for a frame, over the whole of its size. */
  constructor(private readonly gl: WebGL2RenderingContext, private readonly frame: HTMLElement, private readonly camera: CameraControl, private readonly draw: (f: Frame) => void) {
    this.program = compile(gl, VS, FS);
    this.u = uniforms(gl, this.program, ['u_place', 'u_line', 'u_picture']);
  }

  /** Before the picture `f` is drawn; true when it drew something of its own. */
  before(f: Frame): boolean {
    if (!f.self || f.now - this.at < EVERY_MS) return false;
    const { gl, own, place } = this, start = performance.now(), r = this.frame.getBoundingClientRect(), w = window.innerWidth, h = window.innerHeight, mode = f.mode === 'fp' ? 'tp' : 'fp';
    this.at = f.now;
    place.x = r.left / w; place.y = 1 - r.bottom / h; place.w = r.width / w; place.h = r.height / h;
    const width = Math.round(f.width * place.w), height = Math.round(f.height * place.h);
    if (width < 8 || height < 8) return false;
    const cam = mode === 'fp' ? { ...f.eye } : this.camera.aside(f.eye), s: Frame = { ...f, ...own, width, height, mode, cam, fov: (70 * Math.PI) / 180, bob: null };
    perspective(s.proj, s.fov, width / height, NEAR, Math.max(256, f.env.air.reach * 4));
    viewFromYawPitch(s.view, cam.yaw, cam.pitch);
    multiply(s.viewProj, s.proj, s.view);
    frustum(s.viewProj, s.planes);
    invert(s.invViewProj, s.viewProj);
    this.draw(s);
    gl.activeTexture(gl.TEXTURE0);
    if (!this.texture || this.width !== width || this.height !== height) {
      if (this.texture) gl.deleteTexture(this.texture);
      this.width = width; this.height = height;
      gl.bindTexture(gl.TEXTURE_2D, this.texture = gl.createTexture());
      gl.texStorage2D(gl.TEXTURE_2D, 1, gl.RGB8, width, height);
      for (const n of [gl.TEXTURE_MIN_FILTER, gl.TEXTURE_MAG_FILTER]) gl.texParameteri(gl.TEXTURE_2D, n, gl.LINEAR);
      for (const n of [gl.TEXTURE_WRAP_S, gl.TEXTURE_WRAP_T]) gl.texParameteri(gl.TEXTURE_2D, n, gl.CLAMP_TO_EDGE);
    } else gl.bindTexture(gl.TEXTURE_2D, this.texture);
    gl.copyTexSubImage2D(gl.TEXTURE_2D, 0, 0, 0, 0, 0, width, height);
    this.cost = performance.now() - start;
    return true;
  }

  /** Over the picture. */
  after(f: Frame): void {
    if (!this.texture || !f.self) return;
    const { gl, u, place } = this;
    gl.useProgram(this.program);
    gl.uniform4f(u.u_place, place.x, place.y, place.w, place.h);
    gl.uniform2f(u.u_line, 1.5 / this.width, 1.5 / this.height);
    gl.activeTexture(gl.TEXTURE0);
    gl.bindTexture(gl.TEXTURE_2D, this.texture);
    gl.uniform1i(u.u_picture, 0);
    gl.disable(gl.DEPTH_TEST); gl.disable(gl.CULL_FACE); gl.disable(gl.BLEND);
    gl.bindVertexArray(null);
    gl.drawArrays(gl.TRIANGLE_STRIP, 0, 4);
    gl.enable(gl.DEPTH_TEST);
  }

  dispose(): void { this.gl.deleteProgram(this.program); if (this.texture) this.gl.deleteTexture(this.texture); }
}
