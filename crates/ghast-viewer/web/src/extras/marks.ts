/**
 * What happened when in a recording: deaths, hits, joins, other dimensions. The server can name them all at the start
 * (`HELLO.replay.marks`); without that they are noted while the recording plays, so that one can go back to them. No DOM.
 */
import { EVENT, Reader, S, SELF, readJson } from '../shared/protocol.js';
import { S2, readWorld } from '../shared/protocol2.js';

export type MarkKind = 'death' | 'hurt' | 'join' | 'leave' | 'world';
export interface Mark { /** From the start of the recording, ms. */ at: number; kind: MarkKind; text: string }

const TEXTS: Record<MarkKind, string> = { death: 'The bot died', hurt: 'The bot was hit', join: 'Joined the game', leave: 'Left the game', world: 'Another dimension' };
/** Hits closer together than this are one fight. */
const FIGHT = 5000;
/** The same thing noted twice (it was played twice). */
const SAME = 400;

const isKind = (k: unknown): k is MarkKind => typeof k === 'string' && Object.hasOwn(TEXTS, k);

export class Marks {
  /** By time. */
  readonly list: Mark[] = [];
  version = 0;
  private inGame: boolean | undefined;
  private world: string | undefined;
  private alive = true;
  /** The recording is of wire revision 1. */
  private old = false;

  /** What the server says: `[ms, kind, text?]`. */
  load(marks: unknown): void {
    if (!Array.isArray(marks)) return;
    for (const m of marks) if (Array.isArray(m) && typeof m[0] === 'number' && isKind(m[1])) this.add(m[0], m[1], typeof m[2] === 'string' ? m[2] : undefined);
  }

  add(at: number, kind: MarkKind, text = TEXTS[kind]): void {
    const { list } = this;
    let i = list.length;
    while (i > 0 && list[i - 1].at > at) i--;
    const near = kind === 'hurt' ? FIGHT : SAME;
    for (const o of [list[i - 1], list[i]]) if (o?.kind === kind && Math.abs(o.at - at) < near) return;
    list.splice(i, 0, { at, kind, text });
    this.version++;
  }

  /**
   * One message at `at` of the recording. `jumped`: it is part of what a jump to another time sends: it says how things
   * are there, not that they happened then.
   */
  see(type: number, r: Reader, at: number, jumped: boolean): void {
    switch (type) {
      case S.HELLO: {
        const h = readJson<{ protocol?: number; replay?: { marks?: unknown } }>(r);
        this.old = h.protocol !== 2;
        this.load(h.replay?.marks);
        break;
      }
      // (recordings of wire revision 1 only say that the world is another one)
      case S.RESET: if (this.old && !jumped && this.inGame) this.add(at, 'world', 'Another world'); break;
      case S.STATE: {
        const inGame = !!readJson<{ inGame?: boolean }>(r).inGame;
        if (!jumped && inGame !== this.inGame && (inGame || this.inGame)) this.add(at, inGame ? 'join' : 'leave');
        this.inGame = inGame;
        break;
      }
      case S2.WORLD: {
        const { type: name } = readWorld(r);
        if (!jumped && this.world !== undefined && name !== this.world) this.add(at, 'world', `Another dimension: ${name.replace(/^minecraft:/, '').replace(/_/g, ' ')}`);
        this.world = name;
        break;
      }
      case S.EVENTS:
        for (let n = r.u16(); n > 0; n--) { const id = r.u32(), ev = r.u8(); if (id === SELF && ev === EVENT.HURT && !jumped) this.add(at, 'hurt'); }
        break;
      // (both begin with the health)
      case S2.STATUS: case S.VITALS: this.health(r.f32(), at, jumped); break;
    }
  }
  /** The messages {@link see} reads. */
  static readonly WANTS: ReadonlySet<number> = new Set([S.HELLO, S.STATE, S.RESET, S2.WORLD, S.EVENTS, S2.STATUS, S.VITALS]);

  private health(health: number, at: number, jumped: boolean): void {
    if (health <= 0 && this.alive && !jumped) this.add(at, 'death');
    this.alive = health > 0;
  }

  /** The next mark after a time, or the last one before it; a little room, so that one gets on from a mark. */
  next(at: number, back: boolean): Mark | undefined {
    return back ? this.list.findLast(m => m.at < at - 1500) : this.list.find(m => m.at > at + 250);
  }
}

/** Whatever the server says so long after a jump is about it, ms: back a little and already past the old place looks like a word from before. */
const DONE = 10_000;

/**
 * Where a recording is, between the server's word four times a second; and whether what comes in belongs to a jump, which
 * ends with the server's first word about the new place. That may be far behind it already: a server with much to send
 * says nothing meanwhile. Words from before the jump still come after it, and only ever go on from where they were.
 */
export class Playhead {
  duration = 0; speed = 1;
  private cursor = 0;
  private at = 0;
  private target: number | null = 0;
  /** When the page asked for it, and the places that words from before can go on from. */
  private asked = 0;
  private readonly before: number[] = [];

  constructor(private readonly clock: () => number) {}

  /** The server's word. */
  update(cursor: number, duration: number, speed: number): void {
    if (this.target !== null && (this.duration === 0 || this.there(cursor, Math.min(this.target, duration)))) { this.target = null; this.before.length = 0; }
    this.cursor = cursor; this.duration = duration; this.speed = speed; this.at = this.clock();
  }
  private there(cursor: number, target: number): boolean {
    return cursor >= target - 1 && (this.clock() - this.asked > DONE || !this.before.some(b => b > target && b <= cursor));
  }

  /** The page has asked for another time. `from`: of a server that has just begun there, and knows nothing of before. */
  jump(to: number, from?: number): void {
    if (from !== undefined) this.before.length = 0;
    this.before.push(from ?? this.target ?? this.cursor);
    this.target = to; this.asked = this.clock();
  }

  get jumped(): boolean { return this.target !== null; }
  /** Where to go on after the connection was lost: what was asked for last, else what the server said last. */
  get place(): number { return this.target ?? this.cursor; }
  get now(): number { return Math.min(this.duration, this.cursor + (this.speed > 0 ? (this.clock() - this.at) * this.speed : 0)); }
}
