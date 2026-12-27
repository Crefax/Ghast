/// <reference lib="dom" />
/**
 * The page's command keys in one place, so that an overview can list them (help.ts). A key that is typed into a field or
 * pressed on a focused button is not a command.
 */
import { typed } from './dom.js';

export interface Key {
  /** `KeyboardEvent.code`, the place on the keyboard, one or more; or one sign as it is typed (`.`), wherever that is. */
  code: string | readonly string[];
  shift?: boolean;
  /** How the overview writes it; '': it does not. */
  name: string;
  does: string;
  /** Only then is it a command (default: always). */
  when?(): boolean;
  press?(e: KeyboardEvent): void;
  release?(): void;
}

export class Keys {
  readonly list: Key[] = [];
  /** Held keys that want to know when they are let go. */
  private readonly held = new Map<string, Key>();

  constructor(target: Pick<Window, 'addEventListener'> = window) {
    const all = (): void => { for (const code of [...this.held.keys()]) this.up(code); };
    // (with Cmd held macOS never says that another key was let go)
    target.addEventListener('keydown', (e) => { if (e.key === 'Meta') all(); if (this.down(e)) e.preventDefault(); });
    target.addEventListener('keyup', (e) => this.up(e.code));
    target.addEventListener('blur', all);
  }

  /** Returns how to take it back. */
  add(...keys: Key[]): () => void {
    this.list.push(...keys);
    return () => { for (const k of keys) { const i = this.list.indexOf(k); if (i >= 0) this.list.splice(i, 1); for (const [code, h] of this.held) if (h === k) this.up(code); } };
  }

  /** Whether the key was one of these. */
  down(e: KeyboardEvent): boolean {
    if (e.ctrlKey || e.metaKey || e.altKey || e.isComposing || typed(e)) return false;
    const k = this.list.find(o => o.press && (typeof o.code === 'string' ? o.code === e.code || o.code === e.key : o.code.includes(e.code)) &&(o.shift === undefined || o.shift === e.shiftKey) && (o.when?.() ?? true));
    if (!k) return false;
    if (e.repeat) return true;
    if (k.release) this.held.set(e.code, k);
    k.press!(e);
    return true;
  }

  private up(code: string): void { const k = this.held.get(code); this.held.delete(code); k?.release?.(); }
}
