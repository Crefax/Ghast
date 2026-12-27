/// <reference lib="dom" />
/**
 * Pictures (F2) and short films (R) of what is seen, saved as files by the browser: the 3D picture alone, or with the
 * HUD's canvases over it as they lie on the page.
 */

const two = (n: number): string => String(n).padStart(2, '0');
/** `ghast-2026-12-27_07.05.09.png`. */
export function fileName(at: Date, kind: string): string {
  return `ghast-${at.getFullYear()}-${two(at.getMonth() + 1)}-${two(at.getDate())}_${two(at.getHours())}.${two(at.getMinutes())}.${two(at.getSeconds())}.${kind}`;
}

function save(blob: Blob, name: string): void {
  const a = document.createElement('a');
  a.href = URL.createObjectURL(blob);
  a.download = name;
  a.click();
  setTimeout(() => URL.revokeObjectURL(a.href), 10_000);
}

/** The picture, and over it the canvases of `over` where they are shown. Right after it was drawn: later it is gone. */
export function compose(ctx: CanvasRenderingContext2D, view: HTMLCanvasElement, over: Iterable<HTMLCanvasElement>): void {
  const { width: w, height: h } = ctx.canvas, page = view.getBoundingClientRect(), k = w / page.width;
  ctx.globalCompositeOperation = 'source-over';
  ctx.imageSmoothingEnabled = true;
  ctx.drawImage(view, 0, 0, w, h);
  // (the HUD's pixels are the screen's)
  ctx.imageSmoothingEnabled = false;
  for (const c of over) {
    const r = c.getBoundingClientRect();
    if (c.hidden || !c.width || !r.width) continue;
    // (the crosshair inverts what is under it: page.html)
    ctx.globalCompositeOperation = c.id === 'cross' ? 'exclusion' : 'source-over';
    ctx.drawImage(c, (r.left - page.left) * k, (r.top - page.top) * k, r.width * k, r.height * k);
  }
  ctx.globalCompositeOperation = 'source-over';
}

/** What films can be saved as, the most useful first. */
const FILMS = ['video/mp4;codecs=avc1.640028', 'video/mp4;codecs=avc1.42E01E', 'video/webm;codecs=vp9', 'video/webm;codecs=vp8', 'video/webm'];
/** Films end by themselves after this long, ms: they lie in memory until they are saved. */
const LONGEST = 5 * 60_000;

export class Capture {
  /** What the next picture is to be saved with; null: it is not. */
  private wanted: 'hud' | 'plain' | null = null;
  private film: { recorder: MediaRecorder; ctx: CanvasRenderingContext2D; hud: boolean; since: number; parts: Blob[] } | null = null;

  /** `hud`: the canvases over the picture, the crosshair first. `said`: what happened, for the person. */
  constructor(private readonly view: HTMLCanvasElement, private readonly hud: () => Iterable<HTMLCanvasElement>, private readonly said: (text: string) => void) {}

  static get films(): string | undefined {
    if (typeof MediaRecorder !== 'function' || !('captureStream' in HTMLCanvasElement.prototype)) return undefined;
    return FILMS.find(t => MediaRecorder.isTypeSupported(t));
  }

  picture(hud: boolean): void { this.wanted = hud ? 'hud' : 'plain'; }

  get filming(): boolean { return !!this.film; }
  /** How long already, ms. */
  length(now: number): number { return this.film ? now - this.film.since : 0; }

  /** Begins a film, or ends it. */
  toggle(hud: boolean): void {
    if (this.film) { this.film.recorder.stop(); return; }
    const type = Capture.films;
    if (!type) { this.said('This browser cannot record films'); return; }
    // a size of its own: the picture's may change on the way. (coders want even numbers)
    const canvas = document.createElement('canvas'), r = this.view.getBoundingClientRect(), k = Math.min(2, window.devicePixelRatio || 1, 1920 / Math.max(r.width, r.height));
    canvas.width = Math.round((r.width * k) / 2) * 2; canvas.height = Math.round((r.height * k) / 2) * 2;
    const ctx = canvas.getContext('2d', { alpha: false })!, recorder = new MediaRecorder(canvas.captureStream(), { mimeType: type, videoBitsPerSecond: 12_000_000 }), parts: Blob[] = [];
    recorder.addEventListener('dataavailable', (e) => { if (e.data.size) parts.push(e.data); });
    recorder.addEventListener('stop', () => {
      this.film = null;
      for (const t of recorder.stream.getTracks()) t.stop();
      if (!parts.length) { this.said('Nothing was recorded'); return; }
      save(new Blob(parts, { type: type.split(';')[0] }), fileName(new Date(), type.includes('mp4') ? 'mp4' : 'webm'));
      this.said('Film saved');
    });
    recorder.addEventListener('error', () => { this.said('The film could not be recorded'); });
    recorder.start(1000);
    this.film = { recorder, ctx, hud, since: performance.now(), parts };
  }

  /** At the end of a frame, while its picture is still there. */
  frame(now: number): void {
    const { film, wanted, view } = this;
    if (film) {
      compose(film.ctx, view, film.hud ? this.hud() : []);
      if (now - film.since > LONGEST) film.recorder.stop();
    }
    if (!wanted) return;
    this.wanted = null;
    const canvas = document.createElement('canvas'), k = Math.min(2, window.devicePixelRatio || 1), r = view.getBoundingClientRect();
    // (alone it is saved pixel by pixel)
    canvas.width = wanted === 'hud' ? Math.round(r.width * k) : view.width; canvas.height = wanted === 'hud' ? Math.round(r.height * k) : view.height;
    compose(canvas.getContext('2d', { alpha: false })!, view, wanted === 'hud' ? this.hud() : []);
    canvas.toBlob((blob) => { if (blob) { save(blob, fileName(new Date(), 'png')); this.said('Picture saved'); } else this.said('The picture could not be saved'); }, 'image/png');
  }

  dispose(): void { this.film?.recorder.stop(); }
}
