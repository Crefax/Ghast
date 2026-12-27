/**
 * What the bot gains and loses: the sum over its own inventory per kind of item, looked at again whenever that has come
 * to rest. A stack that moves from slot to slot is nothing then, one that goes into a chest is a loss.
 *
 * {@link ItemLog.look} is called before every message of the session, so it sees every state there was, also in a hidden
 * tab where no pictures are made. What comes all at once (another connection, another server, a jump in a recording) is
 * where it goes on from and does not count. No DOM here; itempanel.ts draws it.
 */
import type { Inventory, Item, Text, WindowState } from '../shared/protocol2.js';
import { kindOf } from '../ui/itemname.js';
import { SLOT, containerSize, itemAt, type PanelState } from '../ui/state.js';

/** At rest: nothing changed for so long; at the latest after the second one, ms. */
const QUIET = 250, LONGEST = 1000;
/** After a respawn, and after a join with nothing in the inventory, the server may still send what the bot has, ms. */
const SETTLES = 1500;
/** The same thing again within the first one is the same line, until that is as old as the second one, ms. */
const TOGETHER = 2500, ONE_LINE = 30_000;
/** What is kept: lines, and kinds in the totals. */
const LINES = 50, KINDS = 400;
/** Without a word from the server for so long the time does not count, ms. */
const SILENT = 5000;

type Tally = Map<string, { it: Item; n: number }>;

export interface LogLine {
  /** Null: everything that was lost at a death. */
  it: Item | null;
  /** More than 0: gained. */
  n: number;
  /** At a death: how many kinds. */
  kinds?: number;
  /** When it began, and when it changed last. */
  first: number; at: number;
  /** The container it went to or came from. */
  box?: { title?: Text };
  /** What else belongs to it. */
  readonly key: string;
}
export interface Total { it: Item; gained: number; lost: number }

/** A container, as it was at the last rest and as it is. */
interface Box { id: number; title?: Text; base: Tally; now: Tally; open: boolean }

function count(t: Tally, it: Item | null | undefined): void {
  const n = it ? it.count ?? 1 : 0;
  // (a stack of nothing is no stack)
  if (!it || n <= 0) return;
  const kind = kindOf(it), had = t.get(kind);
  if (had) had.n += n; else t.set(kind, { it, n });
}
/** The bot's own: grid, armour, inventory, hotbar, off hand and what it holds with its pointer. (what could be crafted is not there yet) */
function ownOf(inv: Inventory): Tally {
  const t: Tally = new Map();
  for (let n = SLOT.GRID; n <= SLOT.OFFHAND; n++) count(t, itemAt(inv.slots, n));
  count(t, inv.cursor);
  return t;
}
function boxOf(win: WindowState): Tally {
  const t: Tally = new Map();
  for (let n = containerSize(win) - 1; n >= 0; n--) count(t, itemAt(win.slots, n));
  return t;
}
/** What `b` has more than `a` of a kind. */
const more = (a: Tally, b: Tally, kind: string): number => (b.get(kind)?.n ?? 0) - (a.get(kind)?.n ?? 0);
const same = (a: Tally, b: Tally): boolean => a.size === b.size && [...a.keys()].every(k => more(a, b, k) === 0);

export class ItemLog {
  /** The newest first. */
  readonly lines: LogLine[] = [];
  /** By kind, the one that changed last at the end. */
  readonly totals = new Map<string, Total>();
  /** Another number after every change of the two. */
  version = 0;

  /** The inventory as it was counted last, and as it is. Null: nothing is known, or it is not looked at. */
  private base: Tally | null = null;
  private own: Tally = new Map();
  private box: Box | null = null;
  /** Something has changed since the last rest: when first and when last. */
  private moved: { first: number; last: number } | null = null;
  /** Dead: what is lost until a while after the respawn is lost at the death. `back`: when it lived again. */
  private death: { back: number | null } | null = null;
  /** Until then what comes into an empty inventory was there before. */
  private fills = 0;
  private readonly seen = { stream: -1, inventory: -1, told: -1, window: -1, opened: -1 };
  /** Time that was watched before `from`; `heard`: the last word of the server. */
  private watchedBefore = 0;
  private from = 0;
  private heard = 0;

  constructor(private readonly panels: PanelState) {}

  /**
   * How things are now, ms of any clock (of the recording's in a recording). `away`: what comes now is no change (not in
   * game, a recording that jumps). `still`: the clock stands, a recording is paused or at its end: what has changed is
   * counted as it is. True: call again soon, also when there is no message.
   */
  look(now: number, away = false, still = false): boolean {
    const { panels: p, seen } = this;
    if (p.begun.stream !== seen.stream) { this.leave(); seen.stream = p.begun.stream; }
    // (what is new came with the message right after the last look)
    if (this.base && p.inventory) this.notice(this.heard, p.inventory);
    if (away) this.leave();
    if (away || !p.inventory) return false;
    if (!this.base) { this.enter(now); return false; }
    this.heard = Math.max(now, this.heard);
    // (after a respawn it waits: what the server gives back then would be a gain)
    if (still) { if (this.moved && (this.death?.back ?? null) === null) this.flush(); return false; }
    this.settle(this.heard);
    return this.death ? this.death.back !== null : !!this.moved;
  }
  private notice(at: number, inv: Inventory): void {
    const { panels: p, seen } = this;
    this.health(at);
    if (p.begun.inventory !== seen.told && !this.death) { this.flush(); this.start(at); }
    if (p.seen.inventory !== seen.inventory) this.inventory(at, inv);
    if (p.seen.window !== seen.window) this.container(at, p.window);
  }

  /** The totals and the lines begin again. */
  again(now: number): void {
    this.lines.length = 0;
    this.totals.clear();
    this.watchedBefore = 0;
    this.from = Math.max(now, this.heard);
    this.version++;
  }

  /** For how long all of this was watched, ms. */
  watched(now: number): number { return this.watchedBefore + (this.base ? Math.max(0, Math.min(now, this.heard + SILENT) - this.from) : 0); }

  // ---- what there is

  private enter(now: number): void {
    this.from = this.heard = now;
    this.start(now);
    this.seen.window = -1;
    this.container(now, this.panels.window);
  }
  /** From here on, whatever was before. */
  private start(now: number): void {
    const { panels: p, seen } = this;
    this.base = this.own = ownOf(p.inventory!);
    this.fills = this.base.size ? 0 : now + SETTLES;
    this.moved = null;
    seen.inventory = p.seen.inventory; seen.told = p.begun.inventory;
  }
  /** The bot, its connection or this moment of a recording is gone; what was seen of it still counts. */
  private leave(): void {
    if (!this.base) return;
    this.flush();
    this.watchedBefore += Math.max(0, this.heard - this.from);
    this.base = this.box = this.death = null;
  }

  private inventory(now: number, inv: Inventory): void {
    this.seen.inventory = this.panels.seen.inventory; this.seen.told = this.panels.begun.inventory;
    const own = ownOf(inv), was = this.own;
    this.own = own;
    if (own.size && now < this.fills && !this.death) { this.base = own; this.fills = 0; } else if (!same(was, own)) this.move(now);
  }

  private container(now: number, win: WindowState | null): void {
    const { begun, seen } = this.panels, another = begun.window !== this.seen.opened;
    this.seen.window = seen.window; this.seen.opened = begun.window;
    if (!win) { if (this.box) this.box.open = false; if (!this.moved) this.box = null; return; }
    const items = boxOf(win);
    if (!this.box || another) {
      if (this.box && (this.box.id !== win.id || !this.box.open) && !this.death) this.flush();
      this.box = { id: win.id, title: win.title, base: items, now: items, open: true };
      return;
    }
    const was = this.box.now;
    this.box.now = items;
    if (!same(was, items)) this.move(now);
  }

  private health(now: number): void {
    const { status } = this.panels;
    if (!status) return;
    if (status.health > 0) { if (this.death) this.death.back ??= now; } else if (this.death) this.death.back = null; else this.death = { back: null };
  }

  // ---- when it rests

  private move(now: number): void { if (this.moved) this.moved.last = now; else this.moved = { first: now, last: now }; }

  private settle(now: number): void {
    const { moved, death } = this;
    if (death) { if (death.back !== null && now - death.back >= SETTLES) this.flush(); } else if (moved && (now - moved.last >= QUIET || now - moved.first >= LONGEST)) this.flush();
  }

  /** Everything up to now is counted. */
  private flush(): void {
    const { own, box, death } = this, base = this.base!, at = this.moved?.last ?? this.heard;
    let lost = 0, kinds = 0;
    for (const kind of new Set([...base.keys(), ...own.keys()])) {
      const by = more(base, own, kind), { it } = (own.get(kind) ?? base.get(kind))!;
      if (!by) continue;
      if (death && by < 0) { lost -= by; kinds++; this.add(kind, it, by, false); } else this.note(kind, it, by, at, box && more(box.base, box.now, kind) === -by ? { title: box.title } : undefined);
    }
    if (lost) this.push({ it: null, n: -lost, kinds, first: at, at, key: '' });
    this.base = own;
    this.moved = this.death = null;
    if (box) { box.base = box.now; if (!box.open) this.box = null; }
  }

  private note(kind: string, it: Item, by: number, at: number, box: LogLine['box']): void {
    const key = `${kind}${box ? `>${JSON.stringify(box.title ?? '')}` : ''}`;
    const line = this.lines.find(l => l.key === key && at - l.at <= TOGETHER && at - l.first <= ONE_LINE), on = line && line.n > 0 === by > 0;
    // (taken back: it never happened. But a line does not turn round, what was gained before a sale was gained)
    if (!line || (!on && Math.abs(by) > Math.abs(line.n))) { this.add(kind, it, by, false); this.push({ it, n: by, first: at, at, box, key }); return; }
    this.add(kind, it, by, !on);
    line.n += by; line.at = at; line.it = it;
    if (!line.n) this.lines.splice(this.lines.indexOf(line), 1);
    this.version++;
  }
  private push(l: LogLine): void {
    this.lines.unshift(l);
    if (this.lines.length > LINES) this.lines.length = LINES;
    this.version++;
  }

  /** `back`: it undoes what was counted the other way. */
  private add(kind: string, it: Item, by: number, back: boolean): void {
    const { totals } = this, t = totals.get(kind) ?? { it, gained: 0, lost: 0 }, n = back ? -Math.abs(by) : Math.abs(by);
    if (by > 0 !== back) t.gained = Math.max(0, t.gained + n); else t.lost = Math.max(0, t.lost + n);
    t.it = it;
    totals.delete(kind);
    if (t.gained > 0 || t.lost > 0) totals.set(kind, t);
    if (totals.size > KINDS) totals.delete(totals.keys().next().value!);
  }
}
