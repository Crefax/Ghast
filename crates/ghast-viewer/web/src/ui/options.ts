/// <reference lib="dom" />
/**
 * What the person at the page can choose, put together: the URL parameters, the camera chips, and the settings dialog over
 * the lists of choices.ts, look-options.ts and switches.ts.
 */
import type { CameraControl, Mode, View } from '../camera.js';
import { Settings, type Store } from './choices.js';
import { byId } from './info.js';
import type { Keys } from './keys.js';
import { LOOKS, type LookOptions } from './look-options.js';
import { ownUrl } from './replay.js';
import { SettingsDialog } from './settings.js';
import { SWITCHES } from './switches.js';
import type { Ui } from './ui.js';

/** A setting kept in the browser (not in its private mode). */
export const stored: Store = {
  get(key: string): string | null { try { return localStorage.getItem(key); } catch { return null; } },
  set(key: string, value: string): void { try { localStorage.setItem(key, value); } catch { /* private mode */ } },
};

/** The page's URL parameters that are no options (web/README.md lists them all; choices.ts reads the others). */
export class UrlOptions {
  readonly q = ownUrl();
  readonly mode: Mode = this.q.get('mode') === 'tp' ? 'tp' : this.q.get('mode') === 'free' ? 'free' : 'fp';
  /** ?embed=1: the page sits in a host page's frame that has its own first/third person controls (it reloads the frame with another ?mode=). */
  readonly embedded = this.q.get('embed') === '1';
  readonly debug = this.q.get('debug') === '1';
  /** Terrain passes to leave out. */
  readonly skip = new Set((this.q.get('skip') ?? '').split(',').filter(Boolean));
  /** ?replay=<name>: a recording instead of the live view (the server plays it back on the same socket). */
  readonly replay = this.q.get('replay');

  /** ?md=0: without WEBGL_multi_draw; ?graph=0: everything in the frustum is drawn, also what rock hides (tests). */
  readonly multiDraw = this.q.get('md') !== '0';
  readonly graph = this.q.get('graph') !== '0';

  /** ?speed=: of the recording; 0: it stands still. */
  get speed(): number { const v = parseFloat(this.q.get('speed') ?? ''); return v >= 0 ? v : 1; }
  /** ?t=: where it begins, ms. */
  get start(): number { return Math.max(0, Number(this.q.get('t')) || 0); }
  /** The socket's own parameters. */
  get socket(): string {
    const recording = this.replay ? `&replay=${encodeURIComponent(this.replay)}&t=${this.start}&speed=${this.speed}` : '';
    return `mode=${this.mode}&proto=2${recording}`;
  }
  /** ?cam=x,y,z,yaw,pitch: a fixed free camera (screenshots, tests). */
  get camera(): View | null {
    const c = this.q.get('cam')?.split(',').map(Number);
    return c?.length === 5 && c.every(Number.isFinite) ? { x: c[0], y: c[1], z: c[2], yaw: c[3], pitch: c[4] } : null;
  }
}

/** Options of the picture's light and sky that say how much there is to draw. */
const COSTLY = new Set(['clouds', 'cloudrange', 'skyfog', 'weather']);

/** The lists of the 3D look and of the panels join the page's own. */
export function joinLists(settings: Settings, look: LookOptions, ui: Pick<Ui, 'switches' | 'changed'>): void {
  settings.join(LOOKS, look, ({ id }) => {
    const { group } = LOOKS.find(l => l.id === id)!;
    return COSTLY.has(id) ? { group: 'Quality' } : group === 'Over the screen' ? { group: 'Light', part: group } : { group: group === 'Camera' ? group : 'Light' };
  });
  settings.join(SWITCHES, ui.switches, ({ id }) => ({ group: 'HUD', part: SWITCHES.find(s => s.id === id)!.group }));
  settings.watch((id) => { if (settings.entries.get(id)?.holder === ui.switches) ui.changed(); });
}

export interface OptionsParts {
  url: UrlOptions; settings: Settings; camera: CameraControl; keys: Keys;
  /** Where the camera is now (the free camera goes on from there), when there is a bot to look at. */
  view(): View | undefined;
  /** For the dialog. */
  loaded(): number;
  lowered(): string;
}

/** The chips over the picture, and the dialog. */
export class Options {
  readonly dialog: SettingsDialog;
  private readonly gear = byId<HTMLButtonElement>('gear');
  private seen = 0;

  constructor({ url, settings, camera, keys, view, loaded, lowered }: OptionsParts) {
    if (url.embedded) document.body.classList.add('embedded'); // (only the free camera's chip stays)
    const chips = document.querySelectorAll<HTMLButtonElement>('[data-mode]');
    const mark = () => chips.forEach(b => b.classList.toggle('on', b.dataset.mode === camera.mode));
    chips.forEach(b => b.addEventListener('click', (e) => {
      const m = b.dataset.mode as Mode;
      // a second tap on Free goes back to the bot's view (the only way back when embedded)
      camera.setMode(m === 'free' && camera.mode === 'free' ? (url.mode === 'free' ? 'fp' : url.mode) : m, view());
      if (e.detail > 0) b.blur(); // (a focused button keeps its keys)
    }));
    camera.onModeChange = mark;
    if (url.camera) camera.place(url.camera);
    mark();
    this.dialog = new SettingsDialog(settings, { embedded: url.embedded, loaded, lowered, link: (q) => { q.set('mode', camera.mode); } }, this.gear);
    this.lowered = lowered;
    keys.add({ code: 'KeyO', name: 'O', does: 'Settings', press: () => this.dialog.toggle() });
  }

  private readonly lowered: () => string;

  /** Now and then: what the page lowered by itself shows on the gear. */
  update(now: number): void {
    if (now - this.seen < 500) return;
    this.seen = now;
    const text = this.lowered();
    this.gear.classList.toggle('lowered', !!text);
    this.gear.title = text ? `Settings (O). ${text}` : 'Settings (O)';
    this.dialog.tick();
  }
}
