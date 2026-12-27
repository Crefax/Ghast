/// <reference lib="dom" />
/**
 * One picture: the `Frame` every renderer reads, and the contract the renderers follow.
 *
 * World coordinates are doubles; everything that goes to GL is relative to the camera.
 */
import { nearCorner, type CameraControl, type Mode, type View } from '../camera.js';
import { Samples } from '../clock.js';
import { frustum, invert, mat4, multiply, perspective, viewFromYawPitch, type Mat4 } from '../math.js';
import { STANDING_EYE } from '../profile.js';
import type { Session } from '../session.js';
import { POSE } from '../shared/protocol.js';
import type { PoseSample } from '../track.js';
import { DEATH_TICKS, advanceFirstPerson, eyeAt, stepEye, stepFirstPerson } from './entity/anim.js';
import type { Env } from './env.js';
import type { Look } from './look.js';
import { SectionList } from './visibility.js';

/** (The builder's constructor puts the real one in.) */
const NO_ENV = null as unknown as Env;
/** The near plane, blocks. */
const NEAR = 0.05;

/** The bot in this picture. */
export interface SelfFrame {
  /** Where it is and looks at this moment (between the server's ticks). */
  pose: PoseSample;
  /** Partial ticks of its first-person view (session.ts `self`). */
  viewPt: number;
}

/** One preallocated object, filled again for every picture; renderers only read it. */
export interface Frame {
  /** Page time of the picture (ms) and the seconds since the last one (at most 0.1). */
  now: number; dt: number;
  /** The server's clock (ms) at this moment, and what the bot's side of the picture is behind it. */
  serverNow: number; delay: number;
  /** The bot's client tick and its fraction 0..1. */
  tick: number; partial: number;
  proj: Mat4; view: Mat4; viewProj: Mat4; invViewProj: Mat4; planes: Float32Array;
  cam: View; mode: Mode;
  /** The bot's eyes and look, whatever the camera does (while there is `self`). */
  eye: View;
  /** Pixels of the drawing buffer; the vertical field of view (radians). */
  width: number; height: number; fov: number;
  env: Env;
  /** Null until the bot is in game and its first pose is there: then there is only sky to draw. */
  self: SelfFrame | null;
  /** View bobbing and hurt tilt in front of the camera's rotation (`view` has it already); null outside the first person. */
  bob: Mat4 | null;
  /** The sections in the picture, nearest first (terrain.ts sets it in prepare()). */
  visible: SectionList;
}

/**
 * A part of the picture. All of them are prepared, then each draws in the order app.ts names. draw() binds what it needs
 * (program, vertex arrays, textures) and leaves blending off, depth test and depth writes on, and no vertex array bound.
 */
export interface Renderer {
  /** State for this frame: animation steps, visible lists, uploads. Nothing is drawn. */
  prepare(f: Frame): void;
  draw(f: Frame): void;
  /** Frees its GL objects. */
  dispose(): void;
  /**
   * Makes them again in a new context. Optional for now: after a lost context the page loads again (device.ts), which
   * needs nothing from the renderers.
   */
  restore?(gl: WebGL2RenderingContext): void;
}

/** Fills the frame from the session and the camera. */
export class FrameBuilder {
  /** Milliseconds from a tick on the bot's side to the first picture with it, and between pictures. */
  readonly latency = new Samples();
  readonly times = new Samples();
  private last = performance.now();
  private seenPose = 0;
  private lastView: View = { x: 0, y: 80, z: 0, yaw: 0, pitch: 0 };
  private readonly selfFrame: SelfFrame = { pose: { t: 0, x: 0, y: 0, z: 0, yaw: 0, pitch: 0, headYaw: 0, flags: 0 }, viewPt: 0 };
  private readonly bobM = mat4();
  private readonly eye: View = { x: 0, y: 0, z: 0, yaw: 0, pitch: 0 };
  readonly frame: Frame = {
    now: 0, dt: 0, serverNow: 0, delay: 0, tick: 0, partial: 0,
    proj: mat4(), view: mat4(), viewProj: mat4(), invViewProj: mat4(), planes: new Float32Array(24),
    cam: this.lastView, mode: 'fp', eye: this.eye, width: 1, height: 1, fov: 1.2, env: NO_ENV, self: null, bob: null, visible: new SectionList(),
  };

  constructor(private readonly session: Session, private readonly camera: CameraControl, private readonly look: Look) { this.frame.env = look.environment.env; }

  /** `flash`: how much a lightning strike lights the sky (0..1). */
  build(now: number, serverNow: number, width: number, height: number, flash: number): Frame {
    const f = this.frame, s = this.session;
    f.now = now;
    f.dt = Math.min(0.1, (now - this.last) / 1000);
    this.times.push(now - this.last);
    this.last = now;
    f.serverNow = serverNow;
    f.delay = s.delay.step(f.dt);
    f.width = width; f.height = height;
    const ticks = s.ticks.at(serverNow);
    f.tick = Math.floor(ticks); f.partial = ticks - f.tick;

    const pose = s.bot.at(serverNow - f.delay, now);
    if (s.bot.version !== this.seenPose) {
      const newest = s.bot.newest();
      if (newest) this.latency.push(serverNow - newest.t);
      this.seenPose = s.bot.version;
    }

    f.self = pose && s.inGame ? this.stepSelf(pose, f.dt) : null;
    f.mode = this.camera.picture;
    this.camera.around = nearCorner(NEAR, f.fov, width / height);
    f.cam = this.camera.update(f.dt, f.self ? this.eye : this.lastView, !!f.self);
    this.lastView = f.cam;
    this.look.compute(f, flash);
    f.fov = this.camera.lens.fov(f.fov);
    perspective(f.proj, f.fov, width / height, NEAR, this.look.depth);
    viewFromYawPitch(f.view, f.cam.yaw, f.cam.pitch);
    f.bob = f.mode === 'fp' && f.self ? this.look.shake(this.bobM, f, f.self.viewPt) : null;
    if (f.bob) multiply(f.view, f.bob, f.view);
    multiply(f.viewProj, f.proj, f.view);
    frustum(f.viewProj, f.planes);
    invert(f.invViewProj, f.viewProj);
    return f;
  }

  /** The bot's own per-tick state: bobbing, the tilt of a hit, how long it uses an item, how long it is dead, eye height. */
  private stepSelf(p: PoseSample, dt: number): SelfFrame {
    const { self, panels, profile } = this.session, { view, eye } = self, out = this.selfFrame;
    const using = (p.flags & POSE.USE) !== 0 && !!panels.held;
    out.pose = p;
    out.viewPt = advanceFirstPerson(view, dt * 1000, () => {
      stepFirstPerson(view, p.x, p.y, p.z, (p.flags & POSE.GROUND) !== 0, using);
      if (self.death && self.death < DEATH_TICKS) self.death++;
      stepEye(eye, (p.flags & POSE.SNEAK) !== 0 ? profile.sneakEye : STANDING_EYE, profile.eyeEases);
    });
    const v = this.eye;
    v.x = p.x; v.y = p.y + eyeAt(eye, out.viewPt); v.z = p.z; v.yaw = p.yaw; v.pitch = p.pitch;
    return out;
  }
}
