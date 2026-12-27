/**
 * What of the 2D side is shown: one list of options with their names (a settings dialog lays them out), their values
 * kept per browser, and the URL on top of both.
 *
 * URL: `hud=0` hides all of it, `hide=chat,sidebar` and `show=times` switch single ones, `gui=2` sets the GUI scale.
 */

export interface SwitchInfo {
  id: string;
  label: string;
  /** A sentence more, where the label does not say it. */
  note?: string;
  group: 'Bars' | 'Text' | 'Lists' | 'Screens' | 'Cards' | 'Size';
  /** The values with their labels, for one that is not just on or off. */
  choices?: ReadonlyArray<readonly [value: number, label: string]>;
  /** 1 and 0 are on and off. */
  initial: number;
}

export const SWITCHES = [
  { id: 'hotbar', label: 'Hotbar and off hand', group: 'Bars', initial: 1 },
  { id: 'status', label: 'Health, armour, food, air and experience', group: 'Bars', initial: 1 },
  { id: 'crosshair', label: 'Crosshair', group: 'Bars', initial: 1 },
  { id: 'attack', label: 'Attack indicator', group: 'Bars', note: 'How far the attack has recovered (from 1.9 on); the page works it out from the bot\'s swings.', choices: [[0, 'Off'], [1, 'Crosshair'], [2, 'Hotbar']], initial: 1 },
  { id: 'effects', label: 'Effect icons', group: 'Bars', initial: 1 },
  { id: 'times', label: 'Time left under the effect icons', group: 'Bars', note: 'The game shows it in the inventory only.', initial: 1 },
  { id: 'bossbars', label: 'Boss bars', group: 'Bars', initial: 1 },
  { id: 'itemname', label: 'Name of the held item', group: 'Text', initial: 1 },
  { id: 'actionbar', label: 'Action bar', group: 'Text', initial: 1 },
  { id: 'titles', label: 'Titles', group: 'Text', initial: 1 },
  { id: 'chat', label: 'Chat', group: 'Text', initial: 1 },
  { id: 'sidebar', label: 'Scoreboard', group: 'Lists', initial: 1 },
  { id: 'players', label: 'Player list', group: 'Lists', note: 'While Tab is held, or with its button.', initial: 1 },
  { id: 'heads', label: 'Heads in the player list', group: 'Lists', note: 'Wherever a skin is known; the game shows them on encrypted connections only.', initial: 1 },
  { id: 'containers', label: 'Show what the bot opens', group: 'Screens', note: 'A chest or another container is shown as soon as the bot opens it.', initial: 1 },
  { id: 'info', label: 'Bot info', group: 'Cards', note: 'Health, food, ping, place, light, held item and the block it looks at.', initial: 0 },
  { id: 'position', label: 'Coordinates and chunk', group: 'Cards', initial: 0 },
  { id: 'scale', label: 'GUI scale', group: 'Size', choices: [[0, 'Auto'], [1, '1'], [2, '2'], [3, '3'], [4, '4'], [5, '5'], [6, '6']], initial: 0 },
] as const satisfies readonly SwitchInfo[];

export type SwitchId = (typeof SWITCHES)[number]['id'];

/** The browser's storage, or a stand-in. */
export interface Store { get(key: string): string | null; set(key: string, value: string): void }

const KEY = 'viewer-hud';

export class Switches {
  /** Another number after every change. */
  version = 0;
  /** All of it is hidden (F1). Not kept: a page that opens empty would look broken. */
  hidden: boolean;
  private readonly values = new Map<string, number>();
  /** What the URL says holds until the switch is touched. */
  private readonly forced = new Map<string, number>();

  constructor(private readonly store: Store, query = new URLSearchParams()) {
    let kept: unknown = null;
    try { kept = JSON.parse(store.get(KEY) ?? 'null'); } catch { /* somebody else's value */ }
    for (const s of SWITCHES) {
      const v = typeof kept === 'object' && kept !== null ? (kept as Record<string, unknown>)[s.id] : undefined;
      if (allowed(s, v)) this.values.set(s.id, v);
    }
    const names = (key: string) => (query.get(key) ?? '').split(',').filter(Boolean);
    for (const id of names('hide')) this.forced.set(id, 0);
    for (const id of names('show')) this.forced.set(id, 1);
    if (query.has('gui')) this.forced.set('scale', Math.max(0, Math.min(6, Math.floor(Number(query.get('gui'))) || 0)));
    this.hidden = query.get('hud') === '0';
  }

  value(id: SwitchId): number { return this.forced.get(id) ?? this.values.get(id) ?? SWITCHES.find(s => s.id === id)!.initial; }
  on(id: SwitchId): boolean { return this.value(id) !== 0; }

  set(id: SwitchId, value: number): void {
    if (!allowed(SWITCHES.find(s => s.id === id)!, value)) return;
    this.forced.delete(id);
    this.values.set(id, value);
    this.version++;
    this.store.set(KEY, JSON.stringify(Object.fromEntries(this.values)));
  }

  /** As the URL's: it holds until the switch is touched (choices.ts). */
  force(id: string, value: number): void {
    if (allowed(SWITCHES.find(s => s.id === id)!, value)) { this.forced.set(id, value); this.version++; }
  }

  /** The next value, for a button that goes through them. */
  next(id: SwitchId): void {
    const s: SwitchInfo = SWITCHES.find(o => o.id === id)!, list = s.choices?.map(([v]) => v) ?? [0, 1];
    this.set(id, list[(list.indexOf(this.value(id)) + 1) % list.length]);
  }

  hideAll(hidden = !this.hidden): void { this.hidden = hidden; this.version++; }
}

function allowed(s: SwitchInfo, v: unknown): v is number {
  return typeof v === 'number' && (s.choices ? s.choices.some(([c]) => c === v) : v === 0 || v === 1);
}
