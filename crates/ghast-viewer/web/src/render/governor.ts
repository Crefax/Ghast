/// <reference lib="dom" />
/**
 * Holds the picture at 60 frames a second on slow devices: less resolution first, then fewer particles. It goes
 * by what a frame costs the page itself. The time between frames is no measure for that: a display or a browser
 * that shows 30 frames a second does so whatever the picture costs.
 */

/** A frame that costs more than this cannot be shown at 50 a second (ms). */
const TOO_SLOW = 20;
/** One that would cost less than this at the next higher resolution leaves room for it. */
const ROOM = 13;
/** Slower than 25 a second at the lowest resolution. */
const FAR_TOO_SLOW = 40;

export class Governor {
  /** Share of the full resolution, 0.5..1 (each axis). */
  scale = 1;
  private lowSince = 0;
  private highSince = 0;
  private slowSince = 0;

  /** Full resolution again. */
  reset(): void { this.scale = 1; this.lowSince = this.highSince = this.slowSince = 0; }

  /**
   * One frame at `now` (ms): what the last ones cost on the graphics side (`gpu`; the resolution only helps there) and
   * in the page's script (`js`). `settled` false: the world streams in, its uploads make frames slow anyway.
   * True: even the lowest resolution did not help, some of the particles must go.
   */
  step(now: number, gpu: number, js: number, settled: boolean): boolean {
    if (!settled) { this.lowSince = this.highSince = this.slowSince = 0; return false; }
    const up = Math.min(1, this.scale + 0.1);
    if (gpu > TOO_SLOW) {
      this.highSince = 0;
      this.lowSince ||= now;
      if (now - this.lowSince > 2000 && this.scale > 0.5) { this.scale = Math.max(0.5, this.scale - 0.15); this.lowSince = now; }
    } else if (this.scale < 1 && gpu * (up / this.scale) ** 2 < ROOM) {
      this.lowSince = 0;
      this.highSince ||= now;
      if (now - this.highSince > 5000) { this.scale = up; this.highSince = now; }
    } else this.lowSince = this.highSince = 0;

    if (this.scale > 0.5 || Math.max(gpu, js) < FAR_TOO_SLOW) { this.slowSince = 0; return false; }
    this.slowSince ||= now;
    if (now - this.slowSince <= 5000) return false;
    this.slowSince = now;
    return true;
  }
}

/**
 * How long the graphics side works on a frame: a fence after the last draw call, looked at until it is through. Only
 * one frame in ten is timed (the fence is polled every few ms; WebGL has no way to wait for it, and the timer
 * queries that would be exact are missing on phones).
 */
export class GpuTimer {
  /** Smoothed cost of a frame, ms. */
  cost = 0;
  private frames = 0;
  private sync: WebGLSync | null = null;

  constructor(private readonly gl: WebGL2RenderingContext) {}

  /** After the last draw call of a frame. */
  frameDrawn(): void {
    if (this.sync || this.frames++ % 10) return;
    const gl = this.gl, at = performance.now();
    this.sync = gl.fenceSync(gl.SYNC_GPU_COMMANDS_COMPLETE, 0);
    gl.flush();
    if (this.sync) setTimeout(() => this.poll(at, at), 1);
  }

  /** `before`: when the fence was last seen closed, so the end lies between then and now. */
  private poll(start: number, before: number): void {
    const gl = this.gl, sync = this.sync;
    if (!sync) return;
    const now = performance.now();
    // the page was busy or in the background: the time says nothing about the frame
    const late = now - before > 100;
    if (!late && gl.getSyncParameter(sync, gl.SYNC_STATUS) !== gl.SIGNALED && now - start < 1000) { setTimeout(() => this.poll(start, now), 1); return; }
    gl.deleteSync(sync);
    this.sync = null;
    if (late) return;
    const took = (before + now) / 2 - start;
    this.cost = this.cost ? this.cost + (took - this.cost) * 0.3 : took;
  }
}
