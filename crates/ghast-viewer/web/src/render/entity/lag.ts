/** Values that change once a tick and are drawn between two ticks. */
const { PI } = Math;

/** An angle in -π .. π. */
export function wrap(a: number): number {
  let d = a % (2 * PI);
  if (d >= PI) d -= 2 * PI;
  if (d < -PI) d += 2 * PI;
  return d;
}

/** A way to the left and forth of something that looks along `yaw` (the game's: 0 south, clockwise), as x and z. */
export function rotateAbout(side: number, forth: number, yaw: number): [x: number, z: number] {
  const s = Math.sin(yaw), c = Math.cos(yaw);
  return [side * c - forth * s, forth * c + side * s];
}

/** A value of this tick and the last. */
export class Lag {
  prev: number; now: number;
  constructor(v = 0) { this.prev = this.now = v; }
  to(v: number): void { this.prev = this.now; this.now = v; }
  /** Towards 1 or 0 in steps. */
  step(on: boolean, up: number, down: number): void { this.to(on ? Math.min(1, this.now + up) : Math.max(0, this.now - down)); }
  set(v: number): void { this.prev = this.now = v; }
  at(pt: number): number { return this.prev + (this.now - this.prev) * pt; }
  /** Of an angle, the short way round. */
  turn(pt: number): number { return this.prev + wrap(this.now - this.prev) * pt; }
}
