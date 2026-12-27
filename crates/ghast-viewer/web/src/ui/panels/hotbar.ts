/** The hotbar with the off hand and the attack indicator, and how a stack looks in a slot anywhere. */
import type { Item } from '../../shared/protocol2.js';
import { countsAnew, type Box, type Panel, type View } from '../gui.js';
import type { Painter } from '../raster.js';
import { STAND_IN } from '../itemtext.js';
import { GAME_MODE, SLOT, type OldStack } from '../state.js';

/** Wear 0..1, or null: no bar. */
export function wear(it: Item): number | null {
  return it.max && it.max > 0 && it.damage ? Math.max(0, Math.min(1, it.damage / it.max)) : null;
}

/** The colour of the durability bar: a third of the colour circle, from green to red (1.8.9: a straight mix of the two). */
export function wearColor(worn: number, version: number): number {
  const left = 1 - worn;
  if (version < 9) { const g = Math.round(255 * left); return (0xff000000 | ((255 - g) << 16) | (g << 8)) >>> 0; }
  const [r, g] = left > 0.5 ? [2 - 2 * left, 1] : [1, 2 * left];
  return (0xff000000 | (Math.round(r * 255) << 16) | (Math.round(g * 255) << 8)) >>> 0;
}

/** What is left of an item's cooldown, 0..1. */
export function cooldown(v: View, it: Item): number {
  const all = v.state.cooldowns?.items, c = all && Object.hasOwn(all, it.id) ? all[it.id] : undefined;
  return c && c.until > c.from ? Math.max(0, Math.min(1, (c.until - v.tick) / (c.until - c.from))) : 0;
}

/** Whether a stack looks different in the next tick. The glint moves at half the tick rate: nobody sees more. */
export function stackKey(v: View, it: Item | null): string {
  if (!it) return '';
  return `${v.icons.animated(it) ? v.tick >> 1 : ''}${cooldown(v, it) > 0 ? `c${v.tick}` : ''}`;
}

/** A stack in a slot whose 16 × 16 pixels begin at (x, y); `pop` 0..1: it has just been picked up. */
export function drawStack(p: Painter, v: View, it: Item, x: number, y: number, pop = 0): void {
  const squeeze = 1 + pop, tall = (squeeze + 1) / 2;
  v.icons.draw(p, it, x + 8 - 8 / squeeze, y + 12 - 12 * tall, 16 / squeeze, 16 * tall, v.tick);
  const worn = wear(it);
  if (worn !== null) {
    p.fill(x + 2, y + 13, x + 15, y + 15, 0xff000000);
    // (1.8.9 has a dark shade of the colour where the bar is used up)
    if (v.version < 9) p.fill(x + 2, y + 13, x + 14, y + 14, (0xff004000 | (Math.floor((255 * worn) / 4) << 16)) >>> 0);
    p.fill(x + 2, y + 13, x + 2 + Math.round(13 - 13 * worn), y + 14, wearColor(worn, v.version));
  }
  const wait = cooldown(v, it);
  if (wait > 0) { const top = y + Math.floor(16 * (1 - wait)); p.fill(x, top, x + 16, top + Math.ceil(16 * wait), 0x7fffffff); }
  // an old recording of a newer version: 1.8.9 has no such item, this is what comes nearest
  if ((it as OldStack).standIn && v.version < 13) v.fonts.draw(p, STAND_IN, x - 1, y - 1, { color: 0xffffcf4a });
  if ((it.count ?? 1) !== 1) { const n = String(it.count); v.fonts.draw(p, n, x + 17 - v.fonts.width(n), y + 9); }
}

const POP_TICKS = 5;

export class Hotbar implements Panel {
  readonly name = 'hotbar';
  private seen = -1;
  private begun = -1;
  private lastTick = 0;
  private readonly counts = new Map<number, number>();
  /** By slot: the tick something came in. */
  private readonly popped = new Map<number, number>();

  tick(v: View): void {
    if (countsAnew(v.tick, this.lastTick)) this.popped.clear();
    this.lastTick = v.tick;
    if (v.state.seen.inventory === this.seen) return;
    const first = v.state.begun.inventory !== this.begun;
    this.seen = v.state.seen.inventory; this.begun = v.state.begun.inventory;
    for (let i = 0; i < 10; i++) {
      const n = i < 9 ? SLOT.HOTBAR + i : SLOT.OFFHAND, it = v.state.slot(n), count = it ? it.count ?? 1 : 0;
      if (!first && count > (this.counts.get(n) ?? 0)) this.popped.set(n, v.tick);
      this.counts.set(n, count);
    }
  }

  box(v: View): Box | null {
    if (!v.switches.on('hotbar') || !v.state.inventory || v.state.status?.gameMode === GAME_MODE.SPECTATOR) return null;
    return { x: Math.floor(v.w / 2) - 120, y: v.bottom - 23, w: 240, h: 24 };
  }

  key(v: View): string {
    let k = `${v.state.seen.inventory},${v.state.seen.cooldowns},${v.switches.value('attack') === 2 ? Math.floor(v.attack * 19) : ''}`;
    for (let n = SLOT.HOTBAR; n <= SLOT.OFFHAND; n++) k += `,${stackKey(v, v.state.slot(n))}${this.pop(v, n)}`;
    return k;
  }

  private pop(v: View, n: number): number {
    const at = this.popped.get(n);
    return at === undefined ? 0 : Math.max(0, Math.min(1, 1 - (v.tick - at) / POP_TICKS));
  }

  draw(p: Painter, v: View): void {
    const { state, sprites } = v, cx = Math.floor(v.w / 2), y = v.bottom, off = state.offHand;
    sprites.draw(p, 'hud/hotbar', cx - 91, y - 22);
    sprites.draw(p, 'hud/hotbar_selection', cx - 92 + state.heldSlot * 20, y - 23);
    if (off) sprites.draw(p, 'hud/hotbar_offhand_left', cx - 120, y - 23);
    for (let i = 0; i < 9; i++) {
      const it = state.slot(SLOT.HOTBAR + i);
      if (it) drawStack(p, v, it, cx - 88 + i * 20, y - 19, this.pop(v, SLOT.HOTBAR + i));
    }
    if (off) drawStack(p, v, off, cx - 117, y - 19, this.pop(v, SLOT.OFFHAND));
    if (v.switches.value('attack') === 2 && v.attack < 1 && v.version >= 9) {
      const n = Math.floor(v.attack * 19);
      sprites.draw(p, 'hud/hotbar_attack_indicator_background', cx + 97, y - 20);
      sprites.part(p, 'hud/hotbar_attack_indicator_progress', 18, 18, cx + 97, y - 20, 0, 18 - n, 18, n);
    }
  }
}

/** The crosshair with the attack indicator under it. ui.ts lays its canvas over the picture so that it inverts it. */
export class Crosshair implements Panel {
  readonly name = 'crosshair';

  box(v: View): Box | null {
    if (!v.switches.on('crosshair') || !v.firstPerson || v.state.status?.gameMode === GAME_MODE.SPECTATOR) return null;
    return { x: this.left(v) - 1, y: this.top(v) - 1, w: 19, h: 24 };
  }
  private left(v: View): number { return v.version < 14 ? Math.floor(v.w / 2) - 7 : Math.floor((v.w - 15) / 2); }
  private top(v: View): number { return v.version < 14 ? Math.floor(v.h / 2) - 7 : Math.floor((v.h - 15) / 2); }

  key(v: View): string { return v.switches.value('attack') === 1 && v.version >= 9 && v.attack < 1 ? `${Math.floor(v.attack * 17)}` : ''; }

  draw(p: Painter, v: View): void {
    v.sprites.draw(p, 'hud/crosshair', this.left(v), this.top(v));
    if (!this.key(v)) return;
    const x = Math.floor(v.w / 2) - 8, y = Math.floor(v.h / 2) + 9;
    v.sprites.draw(p, 'hud/crosshair_attack_indicator_background', x, y);
    v.sprites.part(p, 'hud/crosshair_attack_indicator_progress', 16, 4, x, y, 0, 0, Math.floor(v.attack * 17), 4);
  }
}
