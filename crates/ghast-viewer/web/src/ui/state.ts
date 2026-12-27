/**
 * What the HUD and the screens show, out of the messages about the bot (docs/protocol.md, "The bot and its panels").
 * No GL and no DOM: session.ts hands it every message it takes, the panels read it.
 *
 * Revision 1's INVENTORY, VITALS and ITEMS fill the same state, so an old recording has a HUD too.
 */
import { S, readJson, type Reader } from '../shared/protocol.js';
import {
  CHAT_LINES, S2, TABLES, mergePatch, readActionBar, readChat, readPatch, readStatus, readTitle,
  type ActionBar, type BossBars, type ChatLine, type Cooldowns, type Effects, type Inventory, type Item, type Patch, type Scores, type Status, type TabList,
  type Teams, type Title, type WindowState,
} from '../shared/protocol2.js';
import { bare } from './components.js';

/** Slots of the bot's own inventory (window 0). */
export const SLOT = { RESULT: 0, GRID: 1, HEAD: 5, CHEST: 6, LEGS: 7, FEET: 8, MAIN: 9, HOTBAR: 36, OFFHAND: 45 } as const;

export const GAME_MODE = { SURVIVAL: 0, CREATIVE: 1, ADVENTURE: 2, SPECTATOR: 3 } as const;

/** What the counters in `PanelState.seen` count changes of. */
export type Part = 'status' | 'inventory' | 'window' | 'effects' | 'tabList' | 'teams' | 'scores' | 'bossBars' | 'cooldowns' | 'title' | 'actionBar' | 'chat';

/**
 * A stack out of an old recording, drawn with 1.8.9's data whatever its version: `drawn` is the icon by number and
 * metadata there. `old`: nobody told its rarity, the data has to.
 */
export interface OldStack extends Item { drawn?: string; standIn?: boolean; old: true }

/** Revision 1's ITEMS: the real items of a session that is drawn with 1.8.9's. */
interface OldItems { hotbar: Array<OldItem | null>; armour: Array<OldItem | null> }
interface OldItem {
  id: string; count: number; damage?: number; maxDamage?: number; customName?: string;
  /** Its 1.8 icon, and whether that is only a look-alike. */
  drawn?: [id: number, meta: number]; standIn?: boolean;
  enchantments?: Array<{ id?: string; registry?: number; legacy?: number; level: number }>;
}

/** Whether `PanelState` takes the message. */
export function isPanelMessage(type: number): boolean {
  return (type >= S2.INVENTORY2 && type <= S2.COOLDOWNS) || type === S.INVENTORY || type === S.VITALS || type === S.ITEMS;
}

export class PanelState {
  status: Status | null = null;
  inventory: Inventory | null = null;
  /** The open container, null: none. */
  window: WindowState | null = null;
  effects: Effects | null = null;
  tabList: TabList | null = null;
  teams: Teams | null = null;
  scores: Scores | null = null;
  bossBars: BossBars | null = null;
  cooldowns: Cooldowns | null = null;
  title: Title | null = null;
  actionBar: ActionBar | null = null;
  /** The newest last. */
  chat: ChatLine[] = [];
  /** Another number after every change of that part. */
  readonly seen: Record<Part, number> = {
    status: 0, inventory: 0, window: 0, effects: 0, tabList: 0, teams: 0, scores: 0, bossBars: 0, cooldowns: 0, title: 0, actionBar: 0, chat: 0,
  };
  /** Another number after a change of any of them. */
  changes = 0;
  /**
   * Another number whenever contents are told from the start: what is there then has not just come in. `stream`: another
   * connection; `window`: another container, and the first things in it, which come a moment after it has opened.
   */
  readonly begun = { stream: 0, inventory: 0, window: 0 };
  /** The container has opened and nothing of it is known yet, nor has anything moved since. */
  private unfilled = false;
  /** Revision 2's own message came: revision 1's, which says less, does not count any more. */
  private own = { status: false, inventory: false };
  /** The last ITEMS: INVENTORY alone has only look-alikes, and comes alone when another slot is held. */
  private real: OldItems | null = null;

  /** A new connection: its stream begins with everything there is. */
  reset(): void {
    this.status = this.inventory = this.window = this.effects = this.tabList = this.teams = this.scores = null;
    this.bossBars = this.cooldowns = this.title = this.actionBar = null;
    this.chat = [];
    this.own = { status: false, inventory: false };
    this.real = null;
    for (const k of Object.keys(this.seen) as Part[]) this.seen[k]++;
    this.begun.stream++; this.begun.inventory++; this.begun.window++;
    this.changes++;
  }

  /** An item of the bot's own inventory. */
  slot(n: number): Item | null { return itemAt(this.inventory?.slots, n); }
  get heldSlot(): number { return this.inventory?.held ?? 0; }
  get held(): Item | null { return this.slot(SLOT.HOTBAR + this.heldSlot); }
  get offHand(): Item | null { return this.slot(SLOT.OFFHAND); }

  /** The name of the team a player (or an entity, by UUID) is in. */
  teamOf(name: string): string | undefined {
    const m = this.teams?.members;
    return m && Object.hasOwn(m, name) ? m[name] : undefined;
  }

  /** One message; false: it is not about the panels. */
  handle(type: number, r: Reader): boolean {
    const mine = this.take(type, r);
    if (mine) this.changes++;
    return mine;
  }

  private take(type: number, r: Reader): boolean {
    switch (type) {
      case S2.STATUS: this.status = readStatus(r); this.own.status = true; this.seen.status++; return true;
      case S2.INVENTORY2: {
        const was = this.own.inventory ? this.inventory : null, patch = readPatch(r);
        if (!was || !patch || patch.clear) this.begun.inventory++; else if (patch.slots || patch.cursor !== undefined) this.unfilled = false;
        this.inventory = mergePatch(was, patch, TABLES[type]);
        this.own.inventory = true;
        this.seen.inventory++;
        return true;
      }
      case S2.WINDOW: this.container(readPatch(r)); this.seen.window++; return true;
      case S2.EFFECTS: this.effects = mergePatch(this.effects, readPatch(r), TABLES[type]); this.seen.effects++; return true;
      case S2.TABLIST: this.tabList = mergePatch(this.tabList, readPatch(r), TABLES[type]); this.seen.tabList++; return true;
      case S2.TEAMS: this.teams = mergePatch(this.teams, readPatch(r), TABLES[type]); this.seen.teams++; return true;
      case S2.SCORES: this.scores = mergePatch(this.scores, readPatch(r), TABLES[type]); this.seen.scores++; return true;
      case S2.BOSSBARS: this.bossBars = mergePatch(this.bossBars, readPatch(r), TABLES[type]); this.seen.bossBars++; return true;
      case S2.COOLDOWNS: this.cooldowns = mergePatch(this.cooldowns, readPatch(r), TABLES[type]); this.seen.cooldowns++; return true;
      case S2.TITLE: this.title = readTitle(r); this.seen.title++; return true;
      case S2.ACTIONBAR: this.actionBar = readActionBar(r); this.seen.actionBar++; return true;
      case S2.CHAT: {
        const c = readChat(r);
        this.chat = [...(c.clear ? [] : this.chat), ...c.lines].slice(-CHAT_LINES);
        this.seen.chat++;
        return true;
      }
      case S.INVENTORY: if (!this.own.inventory) { this.oldHotbar(r); this.seen.inventory++; } return true;
      case S.ITEMS: if (!this.own.inventory) { this.real = readJson<OldItems>(r); this.oldItems(this.real); this.seen.inventory++; } return true;
      case S.VITALS: if (!this.own.status) { this.status = oldStatus(this.status, r); this.seen.status++; } return true;
      default: return false;
    }
  }

  private container(patch: Patch): void {
    const { window: was } = this, id = was?.id, kind = was?.kind, now = this.window = mergePatch(was, patch, TABLES[S2.WINDOW]);
    const filled = (slots: object | undefined): boolean => !!now && Object.keys(slots ?? {}).some(n => Number(n) < containerSize(now));
    if (!was || !now || patch?.clear || now.id !== id || now.kind !== kind) { this.begun.window++; this.unfilled = !filled(now?.slots); }
    else if (this.unfilled && filled(patch?.slots as object | undefined)) { this.begun.window++; this.unfilled = false; }
  }

  private oldHotbar(r: Reader): void {
    const slots = { ...this.inventory?.slots };
    const held = r.u8();
    for (let i = 0; i < 9; i++) {
      const id = r.u16(), damage = r.u16(), count = r.u8(), it: OldStack = { id: `#${id}`, damage, count, old: true };
      if (id) slots[SLOT.HOTBAR + i] = it; else delete slots[SLOT.HOTBAR + i];
    }
    this.inventory = { held, slots };
    if (this.real) this.oldItems(this.real);
  }

  /** ITEMS names what INVENTORY only has a look-alike of. */
  private oldItems(t: OldItems): void {
    const slots = { ...this.inventory?.slots };
    const put = (n: number, it: OldItem | null) => { if (it) slots[n] = fromOld(it); else delete slots[n]; };
    t.hotbar.forEach((it, i) => put(SLOT.HOTBAR + i, it));
    t.armour.forEach((it, i) => put(SLOT.HEAD + i, it));
    this.inventory = { ...this.inventory, slots };
  }
}

export function itemAt(slots: Record<string, Item> | undefined, n: number): Item | null { return slots?.[n] ?? null; }

/** Slots of a window that are the container's own: `size` counts the 36 of the inventory behind them too, where there are any. */
export function containerSize(win: Pick<WindowState, 'kind' | 'size'>): number {
  // (the crafter's result comes after the inventory's)
  return bare(win.kind) === 'crafter_3x3' ? Math.min(9, win.size) : win.size > 36 ? win.size - 36 : win.size;
}

function fromOld(t: OldItem): Item {
  const out: OldStack = { id: t.id, count: t.count, old: true };
  if (t.drawn) out.drawn = t.drawn.join(':');
  if (t.standIn) out.standIn = true;
  if (t.damage) out.damage = t.damage;
  if (t.maxDamage) out.max = t.maxDamage;
  if (t.customName) out.name = t.customName;
  if (t.enchantments?.length) { out.glint = true; out.ench = t.enchantments.map(e => [e.id ?? `#${e.registry ?? e.legacy ?? '?'}`, e.level]); }
  return out;
}

function oldStatus(was: Status | null, r: Reader): Status {
  const health = r.f32(), food = r.u8(), saturation = r.f32(), xpLevel = r.u8(), xpProgress = r.f32();
  return {
    maxHealth: 20, absorption: 0, armour: 0, air: 300, maxAir: 300, frozen: 0, gameMode: GAME_MODE.SURVIVAL, hardcore: false,
    vehicleHealth: 0, vehicleMaxHealth: 0, jump: -1, ...was, health, food, saturation, xpLevel, xpProgress,
  };
}
