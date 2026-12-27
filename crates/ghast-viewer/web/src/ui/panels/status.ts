/** Hearts, armour, food, air, the mount's hearts, and the bar over the hotbar (experience or a horse's jump). */
import type { Status } from '../../shared/protocol2.js';
import { countsAnew, type Box, type Panel, type View } from '../gui.js';
import type { Painter } from '../raster.js';
import { GAME_MODE } from '../state.js';

/** Whether the bot has an effect. */
export function hasEffect(v: View, name: string): boolean {
  const e = v.state.effects?.effects;
  return !!e && Object.hasOwn(e, `minecraft:${name}`);
}

/** Hearts blink for so many ticks after damage and after healing, and the old value stays behind them for a second. */
const BLINK_DAMAGE = 20, BLINK_HEAL = 10, OLD_STAYS = 20;

/** A number that is another one for every tick and place, for what shakes. */
function noise(tick: number, n: number): number {
  let h = Math.imul(tick ^ (n * 0x9e3779b1), 0x85ebca6b);
  h = Math.imul(h ^ (h >>> 13), 0xc2b2ae35);
  return (h ^ (h >>> 16)) >>> 0;
}

/** Everything the picture depends on, worked out once per check. */
interface Shown {
  hurts: boolean;
  health: number; old: number; max: number; absorption: number; blink: boolean;
  rows: number; rowHeight: number;
  /** The heart regeneration lifts, or -1. */
  wave: number;
  shake: boolean; jitter: boolean;
  mount: number;
}

export class StatusBars implements Panel {
  readonly name = 'status';
  private last = -1;
  private lastTick = 0;
  private old = 0;
  private oldAt = 0;
  private blinkUntil = 0;
  private air = 0;
  /** Losing air: under water. */
  private under = false;

  tick(v: View): void {
    const s = v.state.status;
    const { tick } = v;
    // (what is there then is no change)
    if (countsAnew(tick, this.lastTick)) { this.last = -1; this.blinkUntil = 0; }
    this.lastTick = tick;
    if (!s) { this.last = -1; return; }
    const health = Math.ceil(s.health);
    if (this.last < 0) { this.old = health; this.oldAt = tick; }
    else if (health !== this.last) { this.blinkUntil = tick + (health < this.last ? BLINK_DAMAGE : BLINK_HEAL); this.oldAt = tick; }
    if (tick - this.oldAt > OLD_STAYS) { this.old = health; this.oldAt = tick; }
    this.last = health;
    if (s.air !== this.air) { this.under = s.air < this.air || s.air <= 0; this.air = s.air; }
  }

  private shown(v: View, s: Status): Shown {
    const health = Math.ceil(s.health), max = Math.max(s.maxHealth, this.old, health), absorption = Math.ceil(s.absorption);
    const rows = Math.ceil((max + absorption) / 20), left = this.blinkUntil - v.tick;
    return {
      hurts: s.gameMode === GAME_MODE.SURVIVAL || s.gameMode === GAME_MODE.ADVENTURE,
      health, old: this.old, max, absorption, blink: left > 0 && Math.floor(left / 3) % 2 === 1,
      rows, rowHeight: Math.max(10 - (rows - 2), 3),
      wave: hasEffect(v, 'regeneration') ? v.tick % Math.ceil(max + 5) : -1,
      shake: health + absorption <= 4,
      jitter: s.saturation <= 0 && v.tick % (s.food * 3 + 1) === 0,
      mount: s.vehicleMaxHealth > 0 ? Math.min(30, Math.floor((s.vehicleMaxHealth + 0.5) / 2)) : 0,
    };
  }

  private visible(v: View): Status | null {
    const s = v.state.status;
    return s && v.switches.on('status') && (s.gameMode !== GAME_MODE.SPECTATOR || s.vehicleMaxHealth > 0) ? s : null;
  }

  box(v: View): Box | null {
    const s = this.visible(v);
    if (!s) return null;
    const { rows, rowHeight, mount } = this.shown(v, s);
    // over the lowest row: the other rows of hearts and the armour, or the mount's and the air; a heart can jump by 2
    const high = Math.max((rows - 1) * rowHeight + 10, Math.max(1, Math.ceil(mount / 10)) * 10) + 2;
    return { x: Math.floor(v.w / 2) - 91, y: v.bottom - 39 - high, w: 182, h: high + 39 - 24 };
  }

  key(v: View): string {
    const s = this.visible(v);
    if (!s) return '';
    const n = this.shown(v, s);
    return `${v.state.seen.status},${v.state.seen.effects},${n.old},${n.blink},${n.wave},${n.shake || n.jitter ? v.tick : ''},${this.under}${s.air <= 0 && s.air < s.maxAir ? v.tick : ''}`;
  }

  draw(p: Painter, v: View): void {
    const s = this.visible(v)!, n = this.shown(v, s), cx = Math.floor(v.w / 2), base = v.bottom - 39;
    if (n.hurts) {
      this.armour(p, v, s, cx - 91, base - (n.rows - 1) * n.rowHeight - 10);
      this.hearts(p, v, s, n, cx - 91, base);
      if (!n.mount) this.food(p, v, s, n.jitter, cx + 91, base);
      // above the food; in the old versions beside the armour
      const y = v.version < 13 ? base - (n.rows - 1) * n.rowHeight - 10 : base - 10 * Math.max(1, Math.ceil(n.mount / 10));
      this.bubbles(p, v, s, cx + 91, y);
    }
    if (n.mount) this.mount(p, v, s, n.mount, cx + 91, base);
    this.bar(p, v, s, cx - 91, v.bottom - 29);
  }

  private armour(p: Painter, v: View, s: Status, x: number, y: number): void {
    if (s.armour <= 0) return;
    for (let i = 0; i < 10; i++) {
      const k = i * 2 + 1;
      v.sprites.draw(p, k < s.armour ? 'hud/armor_full' : k === s.armour ? 'hud/armor_half' : 'hud/armor_empty', x + i * 8, y);
    }
  }

  private hearts(p: Painter, v: View, s: Status, n: Shown, x: number, base: number): void {
    const kind = hasEffect(v, 'poison') ? 'poisoned_' : hasEffect(v, 'wither') ? 'withered_' : s.frozen >= 140 ? 'frozen_' : '';
    const hard = s.hardcore ? 'hardcore_' : '';
    const heart = (type: string, half: boolean, blinks: boolean, X: number, Y: number) => {
      v.sprites.draw(p, `hud/heart/${type}${hard}${half ? 'half' : 'full'}${blinks ? '_blinking' : ''}`, X, Y);
    };
    const own = Math.ceil(n.max / 2);
    for (let i = own + Math.ceil(n.absorption / 2) - 1; i >= 0; i--) {
      const X = x + (i % 10) * 8, half = i * 2;
      let Y = base - Math.floor(i / 10) * n.rowHeight;
      if (n.shake) Y += noise(v.tick, i) & 1;
      if (i < own && i === n.wave) Y -= 2;
      v.sprites.draw(p, `hud/heart/container${s.hardcore ? '_hardcore' : ''}${n.blink ? '_blinking' : ''}`, X, Y);
      const extra = half - own * 2;
      if (i >= own && extra < n.absorption) heart(kind === 'withered_' ? kind : 'absorbing_', extra + 1 === n.absorption, false, X, Y);
      if (n.blink && half < n.old) heart(kind, half + 1 === n.old, true, X, Y);
      if (half < n.health) heart(kind, half + 1 === n.health, false, X, Y);
    }
  }

  private food(p: Painter, v: View, s: Status, jitter: boolean, right: number, base: number): void {
    const kind = hasEffect(v, 'hunger') ? '_hunger' : '';
    for (let i = 0; i < 10; i++) {
      const x = right - i * 8 - 9, y = base + (jitter ? (noise(v.tick, 50 + i) % 3) - 1 : 0), k = i * 2 + 1;
      v.sprites.draw(p, `hud/food_empty${kind}`, x, y);
      if (k < s.food) v.sprites.draw(p, `hud/food_full${kind}`, x, y); else if (k === s.food) v.sprites.draw(p, `hud/food_half${kind}`, x, y);
    }
  }

  private bubbles(p: Painter, v: View, s: Status, right: number, y: number): void {
    const air = Math.max(0, Math.min(s.air, s.maxAir));
    if (s.maxAir <= 0 || air >= s.maxAir) return;
    const at = (ticks: number) => Math.ceil((ticks * 10) / s.maxAir), full = at(air - 2), popping = at(air);
    const empty = 10 - at(air + (air !== 0 && this.under ? 1 : 0));
    for (let i = 1; i <= 10; i++) {
      const x = right - (i - 1) * 8 - 9;
      if (i <= full) v.sprites.draw(p, 'hud/air', x, y);
      else if (i === popping && this.under) v.sprites.draw(p, 'hud/air_bursting', x, y);
      // (only the newest versions have a picture for these)
      else if (i > 10 - empty) v.sprites.draw(p, 'hud/air_empty', x, y + (empty === 10 && v.tick % 2 === 0 ? noise(v.tick, 80 + i) & 1 : 0));
    }
  }

  private mount(p: Painter, v: View, s: Status, hearts: number, right: number, base: number): void {
    const health = Math.ceil(s.vehicleHealth);
    for (let i = 0; i < hearts; i++) {
      const x = right - (i % 10) * 8 - 9, y = base - Math.floor(i / 10) * 10, k = i * 2 + 1;
      v.sprites.draw(p, 'hud/heart/vehicle_container', x, y);
      if (k < health) v.sprites.draw(p, 'hud/heart/vehicle_full', x, y); else if (k === health) v.sprites.draw(p, 'hud/heart/vehicle_half', x, y);
    }
  }

  private bar(p: Painter, v: View, s: Status, x: number, y: number): void {
    const survives = s.gameMode === GAME_MODE.SURVIVAL || s.gameMode === GAME_MODE.ADVENTURE;
    if (s.jump >= 0) {
      v.sprites.draw(p, 'hud/jump_bar_background', x, y);
      v.sprites.part(p, 'hud/jump_bar_progress', 182, 5, x, y, 0, 0, s.jump > 0 ? Math.floor(Math.min(1, s.jump) * 181) + 1 : 0, 5);
    } else if (survives) {
      v.sprites.draw(p, 'hud/experience_bar_background', x, y);
      v.sprites.part(p, 'hud/experience_bar_progress', 182, 5, x, y, 0, 0, Math.min(182, Math.floor(s.xpProgress * 183)), 5);
    }
    if (survives && s.xpLevel > 0) {
      const text = String(s.xpLevel), X = Math.floor((v.w - v.fonts.width(text)) / 2), Y = v.bottom - 35;
      for (const [dx, dy] of [[1, 0], [-1, 0], [0, 1], [0, -1]]) v.fonts.draw(p, text, X + dx, Y + dy, { color: 0xff000000, shadow: false });
      v.fonts.draw(p, text, X, Y, { color: 0xff80ff20, shadow: false });
    }
  }
}
