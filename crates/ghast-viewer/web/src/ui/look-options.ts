/**
 * What of the 3D picture can be chosen: light, sky, camera and what lies over the screen. The same shape of list as the
 * 2D side's (switches.ts), so that one dialog can lay out both; the values are kept per browser, the URL goes on top.
 *
 * URL: `look=clouds:0,fov:90` sets single ones by their id.
 */
import type { VersionProfile } from '../profile.js';
import type { AirOptions, CloudMode } from '../render/env.js';

export interface LookInfo {
  id: string;
  label: string;
  /** A sentence more, where the label does not say it. */
  note?: string;
  group: 'Light and sky' | 'Camera' | 'Over the screen';
  /** The values with their labels, for one that is not just on or off. */
  choices?: ReadonlyArray<readonly [value: number, label: string]>;
  /** 1 and 0 are on and off. */
  initial: number;
  /** On a phone. */
  small?: number;
}

export const LOOKS = [
  { id: 'brightness', label: 'Brightness', group: 'Light and sky', note: 'The version\'s own: Moody up to 1.16.5, 50 % from 26 on.', choices: [[-1, 'As the version'], [0, 'Moody'], [0.5, '50 %'], [1, 'Bright']], initial: -1 },
  { id: 'clouds', label: 'Clouds', group: 'Light and sky', choices: [[2, 'Fancy'], [1, 'Fast'], [0, 'Off']], initial: 2, small: 1 },
  { id: 'cloudrange', label: 'Cloud distance', group: 'Light and sky', note: 'In chunks; from 26 on.', choices: [[16, '16'], [32, '32'], [64, '64'], [128, '128']], initial: 128, small: 32 },
  { id: 'skyfog', label: 'Far blocks fade into the sky', group: 'Light and sky', note: 'From 26.4 on; off: into the colour of the fog.', initial: 1, small: 0 },
  { id: 'weather', label: 'Rain and snow', group: 'Light and sky', initial: 1 },
  { id: 'worldborder', label: 'World border', group: 'Light and sky', note: 'The wall; the map shows the border in any case.', initial: 1 },
  { id: 'flashes', label: 'Lightning flashes', group: 'Light and sky', initial: 1 },
  { id: 'fov', label: 'Field of view', group: 'Camera', choices: [[50, '50'], [60, '60'], [70, '70 (Normal)'], [80, '80'], [90, '90'], [100, '100'], [110, '110 (Quake Pro)']], initial: 70 },
  { id: 'fovfx', label: 'Speed changes the field of view', group: 'Camera', note: 'Sprinting, flying, potions, a drawn bow, water.', initial: 1 },
  { id: 'bobbing', label: 'View bobbing', group: 'Camera', initial: 1 },
  { id: 'tilt', label: 'Damage tilts the view', group: 'Camera', initial: 1 },
  { id: 'vignette', label: 'Darker corners in dark places', group: 'Over the screen', initial: 1 },
  { id: 'overlays', label: 'Water, fire, frost and portals', group: 'Over the screen', initial: 1 },
  { id: 'outline', label: 'Outline of the targeted block', group: 'Over the screen', initial: 1 },
] as const satisfies readonly LookInfo[];

export type LookId = (typeof LOOKS)[number]['id'];
const infoOf = (id: string): LookInfo | undefined => LOOKS.find(l => l.id === id);
const allowed = (l: LookInfo, v: unknown): v is number => typeof v === 'number' && (l.choices ? l.choices.some(c => c[0] === v) : v === 0 || v === 1);

/** The browser's storage, or a stand-in. */
export interface Store { get(key: string): string | null; set(key: string, value: string): void }

const KEY = 'viewer-look';
const CLOUDS: readonly CloudMode[] = ['off', 'fast', 'fancy'];

export class LookOptions {
  /** Another number after every change. */
  version = 0;
  private readonly kept = new Map<string, number>();
  /** What the URL says holds until the option is touched. */
  private readonly forced = new Map<string, number>();
  /** Filled again by {@link air}. */
  private readonly forAir: AirOptions = { brightness: 0, clouds: 'fancy', cloudRange: 128, fogOverSky: true };

  constructor(private readonly store: Store, query = new URLSearchParams(), private readonly small = false) {
    let kept: unknown = null;
    try { kept = JSON.parse(store.get(KEY) ?? 'null'); } catch { /* somebody else's value */ }
    if (typeof kept === 'object' && kept !== null) for (const [id, v] of Object.entries(kept)) { const l = infoOf(id); if (l && allowed(l, v)) this.kept.set(id, v); }
    for (const part of (query.get('look') ?? '').split(',')) {
      const [id, v] = part.split(':');
      if (infoOf(id) && v !== undefined && Number.isFinite(Number(v))) this.force(id, Number(v));
    }
    this.version = 0;
  }

  /** As the URL's: it holds until the option is touched. Any field of view and brightness will do here, not only the ones to choose from. */
  force(id: string, n: number): void {
    if (id === 'fov' ? n >= 30 && n <= 110 : (id === 'brightness' && n >= 0 && n <= 1) || allowed(infoOf(id)!, n)) { this.forced.set(id, n); this.version++; }
  }

  value(id: LookId): number {
    const l: LookInfo = infoOf(id)!;
    return this.forced.get(id) ?? this.kept.get(id) ?? (this.small ? l.small : undefined) ?? l.initial;
  }
  on(id: LookId): boolean { return this.value(id) !== 0; }

  set(id: LookId, value: number): void {
    if (!allowed(infoOf(id)!, value)) return;
    this.forced.delete(id);
    this.kept.set(id, value);
    this.version++;
    this.store.set(KEY, JSON.stringify(Object.fromEntries(this.kept)));
  }

  brightness(profile: VersionProfile): number { const v = this.value('brightness'); return v < 0 ? profile.brightness : v; }

  /** What render/env.ts wants to know. */
  air(profile: VersionProfile): AirOptions {
    const o = this.forAir;
    o.brightness = this.brightness(profile);
    o.clouds = CLOUDS[this.value('clouds')];
    o.cloudRange = this.value('cloudrange');
    o.fogOverSky = this.on('skyfog');
    return o;
  }
}
