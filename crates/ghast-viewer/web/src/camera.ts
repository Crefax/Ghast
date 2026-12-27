/// <reference lib="dom" />
/**
 * Camera modes: first person (the bot's eyes, exact), third person (orbit around the bot: drag turns,
 * wheel / pinch zooms, double tap puts it behind the bot again) and free (drag looks, WASD/Space/Shift
 * or two fingers move, pinch flies forward). Only the view changes: nothing goes to the bot.
 *
 * What the extras (extras/) add is off until they set it: another one's eyes instead of the bot's, a camera that glides,
 * a turn around the bot by itself, a lens.
 */
import { clamp, forward } from './math.js';
import { typed } from './ui/dom.js';

export type Mode = 'fp' | 'tp' | 'free';
export interface View { x: number; y: number; z: number; yaw: number; pitch: number }

/** Where the third person starts: looking a little down on the bot from behind, as many blocks away as in the game. */
const BEHIND = { pitch: -0.35, dist: 4 };
/** Blocks a second of the free camera, and how far the wheel can take that. */
const SPEED = 12, SLOWEST = 0.5, FASTEST = 200;
/** How fast a gliding camera comes to a new speed and direction, per second. */
const GLIDE_MOVE = 2.5, GLIDE_TURN = 6;

/** How far one gets from a point in a direction (of length one) before a block is in the way, at most `reach` blocks. */
export type Clear = (x: number, y: number, z: number, dx: number, dy: number, dz: number, reach: number) => number;

/**
 * How far the camera can go back from the eye: as far as nothing is in the way of eight lines that start around it, so
 * that no block cuts into the corners of the picture either. `around`: how far from the eye on each axis they start.
 */
export function clearDistance(eye: View, dx: number, dy: number, dz: number, dist: number, around: number, clear: Clear): number {
  for (let i = 0; i < 8; i++) {
    const side = (bit: number): number => (i & bit ? around : -around);
    dist = Math.min(dist, clear(eye.x + side(1), eye.y + side(2), eye.z + side(4), dx, dy, dz, dist));
  }
  return dist;
}

/** The distance of the near plane's corners from the camera, but not less than what the game keeps from the walls. */
export const nearCorner = (near: number, fovy: number, aspect: number): number => {
  const h = Math.tan(fovy / 2);
  return Math.max(0.1, near * Math.hypot(1, h, h * aspect));
};

/** A lens that is held before the camera: it comes and goes smoothly, and the wheel makes it stronger. */
export class Lens {
  on = false;
  power = 4;
  /** How much it enlarges now. */
  now = 1;

  step(dt: number): void {
    const to = this.on ? this.power : 1;
    // (even steps of the power, not of the angle, look even)
    this.now = Math.abs(to / this.now - 1) < 0.002 ? to : this.now * (to / this.now) ** (1 - Math.exp(-dt * 14));
  }
  turn(steps: number): void { this.power = clamp(this.power * 1.25 ** -steps, 1.5, 40); }
  /** The field of view through it (vertical, radians). */
  fov(fovy: number): number { return this.now === 1 ? fovy : 2 * Math.atan(Math.tan(fovy / 2) / this.now); }
}

export class CameraControl {
  mode: Mode;
  private orbit = { yaw: 0, ...BEHIND, init: false };
  private free: View = { x: 0, y: 80, z: 0, yaw: 0, pitch: 0 };
  /** The free camera has a place: a page opened with ?mode=free gives it the bot's when that is known. */
  private placed = false;
  private keys = new Set<string>();
  private pointers = new Map<number, { x: number; y: number }>();
  private pinch = 0;
  private lastTap = 0;
  onModeChange: (m: Mode) => void = () => {};
  /** The blocks around the bot (world/box.ts); without them nothing is in the way. */
  clear: Clear = (_x, _y, _z, _dx, _dy, _dz, reach) => reach;
  /** See {@link nearCorner}; render/frame.ts sets it. */
  around = 0.1;

  // ---- for the extras
  readonly lens = new Lens();
  /** The eyes of another one, that the first and the third person are of instead of the bot; null when it is gone. */
  subject: (() => View | null) | null = null;
  /** The subject has gone: the bot is followed again. */
  onLost: () => void = () => {};
  /** Radians a second the third person goes around by itself. */
  turning = 0;
  /** The free camera glides: it starts, stops and turns softly, and the wheel sets its speed. */
  glides = false;
  speed = SPEED;
  onSpeed: (speed: number) => void = () => {};
  /** What the gliding camera does now: blocks a second to the right, up and forward, and where it looks. */
  private readonly glide = { r: 0, u: 0, f: 0, yaw: 0, pitch: 0 };

  constructor(private readonly el: HTMLElement, mode: Mode) {
    this.mode = mode;
    el.addEventListener('pointerdown', (e) => this.down(e));
    el.addEventListener('pointermove', (e) => this.move(e));
    el.addEventListener('pointerup', (e) => this.up(e));
    el.addEventListener('pointercancel', (e) => this.up(e));
    el.addEventListener('wheel', (e) => { e.preventDefault(); this.wheel(Math.sign(e.deltaY)); }, { passive: false });
    window.addEventListener('keydown', (e) => {
      // a shortcut of the browser: with Cmd held macOS never says that another key was let go (Shift with Ctrl is ours: faster)
      if (e.metaKey || e.key === 'Meta') this.keys.clear();
      else if (!typed(e) && (!e.ctrlKey || e.shiftKey || e.code === 'ControlLeft')) this.keys.add(e.code);
    });
    window.addEventListener('keyup', (e) => this.keys.delete(e.code));
    window.addEventListener('blur', () => this.keys.clear());
  }

  /** Whose picture it is: another one's eyes are no first person, the bot has to be drawn and has no hand in it. */
  get picture(): Mode { return this.subject ? 'free' : this.mode; }

  /** The view that looks along yaw / pitch at the eye from `dist` blocks behind it, or nearer where a block is in the way. */
  private behind(eye: View, yaw = eye.yaw, pitch = BEHIND.pitch, dist = BEHIND.dist): View {
    const [fx, fy, fz] = forward(yaw, pitch), d = clearDistance(eye, -fx, -fy, -fz, dist, this.around, this.clear);
    return { x: eye.x - fx * d, y: eye.y - fy * d, z: eye.z - fz * d, yaw, pitch };
  }

  /** The third person's first view of an eye, whatever the camera does (a second picture). */
  aside(eye: View): View { return this.behind(eye); }

  setMode(m: Mode, from?: View): void {
    if (m === this.mode) return;
    // (from the first person a step back: the bot's own head would be all there is to see)
    if (m === 'free' && from) this.put(this.mode === 'fp' ? this.behind(from) : from);
    if (m === 'tp') this.orbit.init = false;
    this.mode = m;
    this.onModeChange(m);
  }

  /** The free camera at a place, whatever the mode was. */
  place(at: View): void {
    this.setMode('free');
    this.put(at);
  }

  private put(at: View): void {
    this.free = { ...at };
    Object.assign(this.glide, { r: 0, u: 0, f: 0, yaw: at.yaw, pitch: at.pitch });
    this.placed = true;
  }

  /** The first and the third person are of another one from now on; null: of the bot. */
  follow(subject: (() => View | null) | null): void {
    this.subject = subject;
    this.orbit.init = false;
  }

  private down(e: PointerEvent): void {
    this.el.setPointerCapture?.(e.pointerId);
    this.pointers.set(e.pointerId, { x: e.clientX, y: e.clientY });
    if (this.pointers.size === 2) this.pinch = this.spread();
    const now = performance.now();
    if (this.pointers.size === 1 && now - this.lastTap < 300 && this.mode === 'tp') this.orbit.init = false;
    this.lastTap = now;
  }

  private up(e: PointerEvent): void {
    this.pointers.delete(e.pointerId);
    this.pinch = this.pointers.size === 2 ? this.spread() : 0;
  }

  private spread(): number {
    const [a, b] = [...this.pointers.values()];
    return Math.hypot(a.x - b.x, a.y - b.y);
  }

  private move(e: PointerEvent): void {
    const p = this.pointers.get(e.pointerId);
    if (!p) return;
    const dx = e.clientX - p.x, dy = e.clientY - p.y;
    p.x = e.clientX; p.y = e.clientY;
    const sens = 0.0055 / this.lens.now;
    if (this.pointers.size === 2) {
      const s = this.spread();
      if (this.pinch) {
        const d = s - this.pinch;
        if (this.mode === 'tp') this.zoom(-d * 0.004);
        else if (this.mode === 'free') this.fly(0, 0, d * 0.03);
      }
      this.pinch = s;
      // two-finger drag pans in free mode (half per finger)
      if (this.mode === 'free') this.fly(-dx * 0.01, dy * 0.01, 0);
      return;
    }
    if (this.mode === 'tp') {
      this.orbit.yaw -= dx * sens;
      this.orbit.pitch = clamp(this.orbit.pitch - dy * sens, -1.5, 1.5);
    } else if (this.mode === 'free') {
      this.free.yaw -= dx * sens;
      this.free.pitch = clamp(this.free.pitch - dy * sens, -1.55, 1.55);
    }
  }

  /** One step of the wheel, 1 towards the hand. */
  private wheel(steps: number): void {
    if (this.lens.on) { this.lens.turn(steps); return; }
    if (!this.glides || this.mode !== 'free') { this.zoom(steps * 0.12); return; }
    this.speed = clamp(this.speed * 1.25 ** -steps, SLOWEST, FASTEST);
    this.onSpeed(this.speed);
  }

  private zoom(f: number): void {
    if (this.mode === 'tp') this.orbit.dist = clamp(this.orbit.dist * (1 + f), 1.5, 40);
    else if (this.mode === 'free') this.fly(0, 0, -f * 20);
  }

  /** Move the free camera: right, up, forward (blocks), as it looks. */
  private fly(r: number, u: number, f: number, { yaw, pitch }: Pick<View, 'yaw' | 'pitch'> = this.free): void {
    const v = this.free;
    const [fx, fy, fz] = forward(yaw, pitch);
    const rx = Math.cos(yaw), rz = -Math.sin(yaw);
    v.x += fx * f + rx * r; v.y += fy * f + u; v.z += fz * f + rz * r;
  }

  /** The camera for this frame from the bot's (interpolated) eye position and look; `known` false: `eye` is only a stand-in for it. */
  update(dt: number, eye: View, known = true): View {
    this.lens.step(dt);
    if (this.subject && this.mode !== 'free') {
      const other = this.subject();
      if (other) { eye = other; known = true; } else { this.follow(null); this.onLost(); }
    }
    if (this.mode === 'fp') return eye;
    if (this.mode === 'tp') {
      if (!known) return eye; // it would settle behind something that is not the bot
      if (!this.orbit.init) { this.orbit.yaw = eye.yaw; this.orbit.pitch = BEHIND.pitch; this.orbit.init = true; }
      if (!this.pointers.size) this.orbit.yaw += this.turning * dt;
      return this.behind(eye, this.orbit.yaw, this.orbit.pitch, this.orbit.dist);
    }
    if (!this.placed && known) this.put(this.behind(eye));
    const speed = this.speed * (this.keys.has('ShiftLeft') && this.keys.has('ControlLeft') ? 40 / SPEED : 1);
    let f = 0, r = 0, u = 0;
    if (this.keys.has('KeyW') || this.keys.has('ArrowUp')) f += speed;
    if (this.keys.has('KeyS') || this.keys.has('ArrowDown')) f -= speed;
    if (this.keys.has('KeyD') || this.keys.has('ArrowRight')) r += speed;
    if (this.keys.has('KeyA') || this.keys.has('ArrowLeft')) r -= speed;
    if (this.keys.has('Space')) u += speed;
    if (this.keys.has('ShiftLeft')) u -= speed;
    if (this.glides) return this.gliding(dt, r, u, f);
    if (f || r || u) this.fly(r * dt, u * dt, f * dt);
    return { ...this.free };
  }

  /** The free camera with weight: `free` looks where the hand has turned it to, the picture follows. */
  private gliding(dt: number, r: number, u: number, f: number): View {
    const { glide: g, free } = this, move = 1 - Math.exp(-dt * GLIDE_MOVE), turn = 1 - Math.exp(-dt * GLIDE_TURN);
    g.r += (r - g.r) * move; g.u += (u - g.u) * move; g.f += (f - g.f) * move;
    g.yaw += (free.yaw - g.yaw) * turn; g.pitch += (free.pitch - g.pitch) * turn;
    this.fly(g.r * dt, g.u * dt, g.f * dt, g);
    return { ...free, yaw: g.yaw, pitch: g.pitch };
  }

  /** The free camera glides from now on, or no more. */
  setGlide(on: boolean): void {
    if (on === this.glides) return;
    this.glides = on;
    this.speed = SPEED;
    Object.assign(this.glide, { r: 0, u: 0, f: 0, yaw: this.free.yaw, pitch: this.free.pitch });
  }
}
