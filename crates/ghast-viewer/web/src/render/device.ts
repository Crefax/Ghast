/// <reference lib="dom" />
/**
 * The canvas and its WebGL context: its size in pixels, what the GPU can do, and what to do when the browser takes the
 * context away.
 */

/** WEBGL_multi_draw: many draws of one buffer in one call. Firefox has none. */
export interface MultiDraw {
  multiDrawElementsWEBGL(mode: number, counts: Int32Array, countsFrom: number, type: number, offsets: Int32Array, offsetsFrom: number, draws: number): void;
}

/** A context and what it can do. */
export class Device {
  /** Null where there is none, or when it is not wanted (`?md=0`, to try the way without it). */
  readonly multiDraw: MultiDraw | null;
  /** Layers of a texture array: at least 256, mostly 2048. */
  readonly maxLayers: number;

  constructor(readonly gl: WebGL2RenderingContext, readonly wanted: { multiDraw?: boolean; maxLayers?: number } = {}) {
    this.multiDraw = wanted.multiDraw === false ? null : gl.getExtension('WEBGL_multi_draw') as MultiDraw | null;
    this.maxLayers = Math.min(wanted.maxLayers ?? Infinity, gl.getParameter(gl.MAX_ARRAY_TEXTURE_LAYERS) as number);
  }

  /** The same context after it was lost and came back: extensions are asked for again. */
  again(): Device { return new Device(this.gl, this.wanted); }
}

/** The drawing buffer of a canvas that fills the page. */
export class Surface {
  /** CSS pixels, kept by an observer: asking the page for them in a frame lays it out each time. */
  width: number;
  private height: number;

  constructor(readonly canvas: HTMLCanvasElement) {
    this.width = canvas.clientWidth; this.height = canvas.clientHeight;
    new ResizeObserver(() => { this.width = canvas.clientWidth; this.height = canvas.clientHeight; }).observe(canvas);
  }

  /** Gives the canvas the page's size in device pixels (at most 2 per CSS pixel) times `scale`. */
  resize(scale: number): void {
    const { canvas } = this, k = Math.min(window.devicePixelRatio || 1, 2) * scale;
    const w = Math.max(1, Math.round(this.width * k)), h = Math.max(1, Math.round(this.height * k));
    if (canvas.width !== w || canvas.height !== h) { canvas.width = w; canvas.height = h; }
  }
}

const KEY = 'viewer-context-lost';

/**
 * Whether to load the page again after a lost context: once, and again only when the last time is a minute ago (a
 * context that is lost right after every start would reload for good). `storage` keeps the time over the reload; where
 * the browser blocks it, already asking for it throws.
 */
export function mayReload(now: number, storage: () => Pick<Storage, 'getItem' | 'setItem'>): boolean {
  try {
    const store = storage(), last = Number(store.getItem(KEY) ?? 0);
    store.setItem(KEY, String(now));
    return now - last > 60_000;
  } catch { return false; } // private mode: it could not be remembered
}

/** Loads the page again when the minute is over and somebody looks at it (in the background the context may go at once again). */
function loadLater(load: () => void): void {
  const go = (): void => { if (!document.hidden) load(); };
  setTimeout(() => { document.addEventListener('visibilitychange', go); go(); }, 60_000);
}

/**
 * A driver reset or too many pages with WebGL take the context, and with it every texture and buffer: the page says so
 * and loads again (`load`), the second time in a minute only after another one. `stop` ends the drawing, `show` puts a
 * message over the picture. When the context comes back, `again` may make everything anew in it and go on; it returns
 * false when it cannot.
 */
export function reloadWhenLost(canvas: HTMLCanvasElement, stop: () => void, show: (text: string) => void, load: () => void, again: () => boolean = () => false): void {
  canvas.addEventListener('webglcontextlost', (e) => {
    e.preventDefault(); // else it never comes back
    stop();
    if (!mayReload(Date.now(), () => sessionStorage)) { show('The browser took the graphics away twice in a row. The page loads again in a minute.'); loadLater(load); return; }
    show('The graphics were reset, loading again…');
    const waiting = setTimeout(load, 3000); // it does not always say when it is back
    canvas.addEventListener('webglcontextrestored', () => { clearTimeout(waiting); if (!again()) load(); }, { once: true });
  });
}
