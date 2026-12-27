/// <reference lib="dom" />
/**
 * A page that was open while the bot was updated still runs the old script: HELLO says which one the server has now, and
 * the page loads again, once for each in a tab. A server that does not say it (up to 0.9.3) changes nothing.
 */
const KEY = 'viewer-builds';
/** After a film the browser is still saving it, ms. */
const SAVING = 10_000;

export class NewBuild {
  private waits = false;
  private filmedAt = -Infinity;

  /** `own`: of the script that runs; `filming`: a film would be lost. */
  constructor(private readonly own: string | undefined, private readonly filming: () => boolean, private readonly reload: () => void) {}

  /** The server's word. */
  said(build: unknown): void { this.waits = !!this.own && typeof build === 'string' && build !== '' && build !== this.own && this.first(build); }

  /** Remembers what it loaded again for: a page that comes out of a cache is the old one again. */
  private first(build: string): boolean {
    try {
      const known = (sessionStorage.getItem(KEY) ?? '').split(' ');
      if (known.includes(build)) return false;
      this.build = build;
      return true;
    } catch { return false; } // private mode: it could not be remembered
  }
  private build = '';

  /** Once per picture, so only while the page is seen. */
  frame(now: number): void {
    if (!this.waits) return;
    if (this.filming()) this.filmedAt = now;
    if (now - this.filmedAt < SAVING) return;
    this.waits = false;
    try { sessionStorage.setItem(KEY, `${sessionStorage.getItem(KEY) ?? ''} ${this.build}`); } catch { return; }
    this.reload();
  }
}
