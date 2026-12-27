/**
 * Everything the person at the page can choose, as one list: the quality of the picture, the camera and the extras of this
 * file, the light and the sky of look-options.ts, the panels of switches.ts. The dialog (settings.ts) lays it out, presets
 * set many at once. No DOM here.
 *
 * What is chosen is kept per browser. The URL goes on top until the option is touched: `set=clouds:0,fov:90` by the ids,
 * `set=base:fast,…` begins with a preset and the first value of everything else, whatever this browser has kept.
 */

/** The browser's storage, or a stand-in. */
export interface Store { get(key: string): string | null; set(key: string, value: string): void }

export interface Choice {
  id: string;
  label: string;
  /** A sentence more, in plain words. */
  note?: string;
  /** The values with their labels, for one that is not just on or off. */
  choices?: ReadonlyArray<readonly [value: number, label: string]>;
  /** 1 and 0 are on and off. */
  initial: number;
  /** On a phone. */
  small?: number;
  /** Seen only after the page was loaded again. */
  reload?: true;
  /** Not for a page in a host's frame (`?embed=1`). */
  alone?: true;
}

/** The tabs of the dialog: all of them have to fit beside each other. */
export const GROUPS = ['Quality', 'Light', 'Camera', 'HUD', 'Extras'] as const;
export type Group = (typeof GROUPS)[number];

/** Where the values of a list of choices are kept. */
export interface Holder {
  /** Another number after every change. */
  readonly version: number;
  value(id: string): number;
  set(id: string, value: number): void;
  /** What the URL says: it holds until the option is touched. */
  force(id: string, value: number): void;
}

interface Own extends Choice { group: Group; part?: string }

export const OWN = [
  { id: 'view', label: 'View distance', group: 'Quality', note: 'In chunks of 16 blocks. Costs the most: blocks, memory and time grow with its square.', choices: [[2, '2'], [4, '4'], [6, '6'], [8, '8'], [10, '10'], [12, '12'], [16, '16'], [24, '24'], [0, 'All there is']], initial: 0, small: 6 },
  { id: 'fog', label: 'Fog at the end of the view', group: 'Quality', note: 'Off: the world ends with an edge. Water, lava and the Nether keep their fog.', initial: 1 },
  { id: 'resolution', label: 'Resolution', group: 'Quality', note: 'Fewer pixels help most on phones and large screens.', choices: [[100, 'Full'], [75, '75 %'], [50, '50 %'], [35, '35 %']], initial: 100, small: 75 },
  { id: 'adapt', label: 'Lower it when the device is slow', group: 'Quality', note: 'First the resolution goes down, then the number of particles; both come back when there is room.', initial: 1 },
  { id: 'antialias', label: 'Smooth edges', group: 'Quality', note: 'Antialiasing.', initial: 1, small: 0, reload: true },
  { id: 'smooth', label: 'Smooth light', group: 'Quality', note: 'Soft shadows in corners; off: every block side has one brightness.', initial: 1 },
  { id: 'leaves', label: 'See-through leaves', group: 'Quality', note: 'Off: solid ones, much less to draw in a forest.', initial: 1, small: 0 },
  { id: 'blend', label: 'Soft borders between biomes', group: 'Quality', note: 'Over how many blocks the colours of grass, leaves and water mix.', choices: [[-1, 'As the version'], [0, 'Off'], [1, '3 × 3'], [2, '5 × 5'], [3, '7 × 7'], [4, '9 × 9'], [5, '11 × 11'], [6, '13 × 13'], [7, '15 × 15']], initial: -1, small: 1 },
  { id: 'mipmaps', label: 'Calm textures far away', group: 'Quality', note: 'Mipmaps; off: distant blocks are sharper, but they flicker.', initial: 1 },
  { id: 'particles', label: 'Particles', group: 'Quality', choices: [[2, 'All'], [1, 'Fewer'], [0, 'None']], initial: 2, small: 1 },
  { id: 'entities', label: 'Distance of mobs and things', group: 'Quality', note: 'As a share of the view distance. Helps on servers with many of them.', choices: [[100, 'All of it'], [75, '75 %'], [50, '50 %'], [25, '25 %']], initial: 100, small: 50 },
  { id: 'shadows', label: 'Shadows under mobs and things', group: 'Quality', initial: 1, small: 0 },
  { id: 'fps', label: 'Frame limit', group: 'Quality', note: 'Pictures a second at most. Fewer save battery.', choices: [[0, 'As the screen'], [60, '60'], [30, '30'], [15, '15']], initial: 0, small: 60 },
  // what the game does not have (extras/): all of it off at first, but for what the bot's program itself wants to show
  { id: 'lens', label: 'Zoom with C', group: 'Camera', part: 'More', note: 'Hold C to look closer; the wheel makes it stronger.', initial: 0 },
  { id: 'glide', label: 'Soft free camera', group: 'Camera', part: 'More', note: 'It starts, stops and turns gently, and the wheel sets its speed.', initial: 0 },
  { id: 'places', label: 'Camera places on 1 to 9', group: 'Camera', part: 'More', note: 'In the free camera a number saves the place when it is new and goes back to it later; with Shift it saves again.', initial: 0 },
  { id: 'turntable', label: 'Go around the bot', group: 'Camera', part: 'More', note: 'By itself, in the 3rd person: for a screen on the wall.', choices: [[0, 'Off'], [1, 'In 3 minutes'], [2, 'In 1 minute'], [3, 'In 20 seconds']], initial: 0 },
  { id: 'map', label: 'Map', group: 'Extras', part: 'On the page', note: 'In the corner, from above; the wheel zooms, M opens the large one.', initial: 0 },
  { id: 'second', label: 'Second view', group: 'Extras', part: 'On the page', note: 'A small picture beside the large one: the bot from behind in the 1st person, its eyes in the others. A click swaps them.', initial: 0 },
  { id: 'follow', label: 'Follow somebody else', group: 'Extras', part: 'On the page', note: 'Click a player or a mob in the picture or in the list; B goes back to the bot.', initial: 0 },
  { id: 'blockinfo', label: 'What block is that', group: 'Extras', part: 'On the page', note: 'Name, state, light and biome of the block the bot looks at (free camera: in the middle of the picture), or of one you click.', initial: 0 },
  { id: 'itemlog', label: 'Items in and out', group: 'Extras', part: 'On the page', note: 'What the bot gains and loses, and the totals since this was switched on with the rate per hour. It counts in a hidden tab too.', initial: 0 },
  { id: 'capture', label: 'Save pictures and films', group: 'Extras', part: 'On the page', note: 'F2 saves a picture, R starts and ends a film. Shift F2 does it the other way.', choices: [[0, 'Off'], [1, 'With the HUD'], [2, 'Without the HUD']], initial: 0, alone: true },
  { id: 'marks', label: 'Marks in recordings', group: 'Extras', part: 'On the page', note: 'Deaths, hits, joins and other dimensions on the time bar; N goes to the next one, the full stop and the comma go tick by tick.', initial: 0 },
  { id: 'trail', label: 'Trail of the bot', group: 'Extras', part: 'In the world', note: 'The way it went since this was switched on: blue is long ago, yellow is now.', choices: [[0, 'Off'], [1, '1 minute'], [5, '5 minutes'], [20, '20 minutes']], initial: 0 },
  { id: 'plans', label: 'What the bot plans', group: 'Extras', part: 'In the world', note: 'Lines and marks its program wants to show, such as the path it will walk. Nothing, when it shows none.', initial: 1 },
  { id: 'spawnlight', label: 'Light on the ground', group: 'Extras', part: 'In the world', note: 'The number is the light of torches and the like. Red: monsters can come, yellow: at night, green: never.', choices: [[0, 'Off'], [1, 'Where monsters come'], [2, 'Everywhere']], initial: 0 },
  { id: 'borders', label: 'Chunk borders', group: 'Extras', part: 'In the world', initial: 0 },
  { id: 'hitboxes', label: 'Hitboxes', group: 'Extras', part: 'In the world', note: 'The box of every entity, its eyes and where it looks.', initial: 0 },
] as const satisfies readonly Own[];

export type OwnId = (typeof OWN)[number]['id'];

/** What the presets set; `fancy` is what a new visitor on a computer has, `fast` on a phone. */
export const PRESETS = {
  fast: { view: 6, resolution: 75, antialias: 0, leaves: 0, blend: 1, particles: 1, entities: 50, shadows: 0, fps: 60, clouds: 1, cloudrange: 32, skyfog: 0 },
  fancy: { view: 0, resolution: 100, antialias: 1, leaves: 1, blend: -1, particles: 2, entities: 100, shadows: 1, fps: 0, clouds: 2, cloudrange: 128, skyfog: 1 },
  best: { view: 0, resolution: 100, antialias: 1, leaves: 1, blend: 5, particles: 2, entities: 100, shadows: 1, fps: 0, clouds: 2, cloudrange: 128, skyfog: 1 },
} as const satisfies Record<string, Record<string, number>>;
export type Preset = keyof typeof PRESETS;
const isPreset = (s: string): s is Preset => Object.hasOwn(PRESETS, s);

const listed = (c: Choice, v: number): boolean => (c.choices ? c.choices.some(([n]) => n === v) : v === 0 || v === 1);
/** What the URL may say besides: any resolution. */
const allowed = (c: Choice, v: number): boolean => listed(c, v) || (c.id === 'resolution' && v >= 25 && v <= 100);

/** `set=` of the URL: numbers by id, and the preset to begin with. */
export function readSet(text: string | null): { base: Preset | null; values: Map<string, number> } {
  const values = new Map<string, number>();
  let base: Preset | null = null;
  for (const part of (text ?? '').split(',')) {
    const [id, v = ''] = part.split(':');
    if (id === 'base') { if (isPreset(v)) base = v; } else if (id && v !== '' && Number.isFinite(Number(v))) values.set(id, Number(v));
  }
  return { base, values };
}

const KEY = 'viewer-options';

/** The values of this file's own list. */
class OwnValues implements Holder {
  version = 0;
  private readonly kept = new Map<string, number>();
  private readonly forced = new Map<string, number>();

  constructor(private readonly infos: ReadonlyMap<string, Choice>, private readonly store: Store, private readonly small: boolean) {
    let kept: unknown = null;
    try { kept = JSON.parse(store.get(KEY) ?? 'null'); } catch { /* somebody else's value */ }
    if (typeof kept !== 'object' || kept === null) return;
    for (const [id, v] of Object.entries(kept)) { const c = infos.get(id); if (c && typeof v === 'number' && allowed(c, v)) this.kept.set(id, v); }
  }

  value(id: string): number { const c = this.infos.get(id)!; return this.forced.get(id) ?? this.kept.get(id) ?? (this.small ? c.small : undefined) ?? c.initial; }

  set(id: string, value: number): void {
    if (!allowed(this.infos.get(id)!, value)) return;
    this.forced.delete(id);
    this.kept.set(id, value);
    this.version++;
    this.store.set(KEY, JSON.stringify(Object.fromEntries(this.kept)));
  }

  force(id: string, value: number): void { if (allowed(this.infos.get(id)!, value)) { this.forced.set(id, value); this.version++; } }
}

/** One row of the dialog. `part`: a heading within its group. */
export interface Entry { info: Choice; group: Group; part?: string; holder: Holder }

export class Settings {
  readonly entries = new Map<string, Entry>();
  private readonly url: ReturnType<typeof readSet>;
  private readonly listeners: Array<(id: string) => void> = [];

  /** `small`: a phone. */
  constructor(store: Store, private readonly query = new URLSearchParams(), private readonly small = false) {
    const infos = new Map<string, Choice>(OWN.map(c => [c.id, c])), own = new OwnValues(infos, store, small);
    // what had a parameter of its own before there was `set`
    const number = (key: string): number => (query.has(key) ? Number(query.get(key)) || 0 : NaN), fx = number('fx'), scale = number('scale');
    if (fx === fx) own.force('particles', Math.max(0, Math.min(2, fx)));
    if (query.get('aa') === '0') own.force('antialias', 0);
    if (scale > 0) { own.force('resolution', Math.min(100, Math.max(25, scale * 100))); own.force('adapt', 0); }
    this.url = readSet(query.get('set'));
    this.join(OWN, own, (c) => ({ group: (c as Own).group, part: (c as Own).part }));
  }

  /** Another list with its values, once its owner is there. */
  join(infos: readonly Choice[], holder: Holder, place: (c: Choice) => Pick<Entry, 'group' | 'part'>): void {
    const { base, values } = this.url;
    for (const info of infos) {
      this.entries.set(info.id, { info, holder, ...place(info) });
      const first = base ? (PRESETS[base] as Record<string, number>)[info.id] ?? info.initial : undefined, v = values.get(info.id) ?? first;
      if (v !== undefined) holder.force(info.id, v);
    }
  }

  value(id: OwnId): number;
  value(id: string): number;
  value(id: string): number { const e = this.entries.get(id); return e ? e.holder.value(id) : 0; }
  on(id: OwnId): boolean { return this.value(id) !== 0; }

  set(id: string, value: number): void {
    const e = this.entries.get(id);
    if (!e || e.holder.value(id) === value) return;
    e.holder.set(id, value);
    this.changed(id);
  }

  /** Called after every change, with the option's id. */
  watch(f: (id: string) => void): void { this.listeners.push(f); }
  /** Something was changed without {@link set}. */
  changed(id: string): void { for (const f of this.listeners) f(id); }

  private first({ info }: Entry): number { return (this.small ? info.small : undefined) ?? info.initial; }

  /** The preset all of this is, if any. */
  preset(): Preset | null {
    const is = (values: Record<string, number>): boolean => Object.entries(values).every(([id, v]) => !this.entries.has(id) || this.value(id) === v);
    return (Object.keys(PRESETS) as Preset[]).find(p => is(PRESETS[p])) ?? null;
  }
  use(p: Preset): void { for (const [id, v] of Object.entries(PRESETS[p])) this.set(id, v); }

  /** Everything as a new visitor has it. */
  reset(): void { for (const [id, e] of this.entries) this.set(id, this.first(e)); }

  /** The query of a page that looks like this one in any browser. */
  link(): URLSearchParams {
    const q = withoutChoices(this.query), base = this.preset() ?? 'fancy', set: string[] = [`base:${base}`];
    for (const [id, { info }] of this.entries) { const v = this.value(id), of = (PRESETS[base] as Record<string, number>)[id] ?? info.initial; if (v !== of) set.push(`${id}:${+v.toFixed(3)}`); }
    q.set('set', set.join(','));
    return q;
  }
}

/** The query without what it says about options. */
export function withoutChoices(query: URLSearchParams): URLSearchParams {
  const q = new URLSearchParams(query);
  for (const k of ['set', 'look', 'hide', 'show', 'gui', 'fx', 'aa', 'scale']) q.delete(k);
  return q;
}
