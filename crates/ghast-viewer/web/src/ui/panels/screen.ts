/** The bot's inventory, or the container it has open, and the tooltip of the stack under the pointer. Only to look at. */
import type { Item, WindowState } from '../../shared/protocol2.js';
import { PLAIN, bare, type Run } from '../components.js';
import { Memo, type Box, type Panel, type View } from '../gui.js';
import { tooltip } from '../itemname.js';
import type { Bitmap, Painter } from '../raster.js';
import { SLOT, containerSize, itemAt } from '../state.js';
import { LINE, type Line } from '../text.js';
import { drawStack, stackKey } from './hotbar.js';
import { SlotMarks } from './slotmarks.js';
import { drawOffers, lastOffer, offerItems, offersOf } from './trades.js';

type Spot = readonly [x: number, y: number];

interface Layout {
  /** The background's sprite. */
  picture: string;
  w: number; h: number;
  /** The container's own slots in order; a slot without a place is not shown. */
  slots: readonly Spot[];
  /** Upper left slot of the 27 of the inventory; the hotbar is 58 below. */
  player: Spot;
  title?: { x: number; y: number; centred?: boolean };
  /** Where "Inventory" is written. */
  label?: Spot;
  /** A slot that comes after the inventory's (the crafter's result). */
  result?: Spot;
  extras?(p: Painter, v: View, win: WindowState, x: number, y: number): void;
}

const grid = (columns: number, rows: number, x: number, y: number): Spot[] => Array.from({ length: columns * rows }, (_, i): Spot => [x + (i % columns) * 18, y + Math.floor(i / columns) * 18]);

/** Most containers: 176 × 166 with the inventory in the lower half. */
function common(picture: string, slots: readonly Spot[], more: Partial<Layout> = {}): Layout {
  return { picture: `container/${picture}`, w: 176, h: 166, slots, player: [8, 84], title: { x: 8, y: 6 }, label: [8, 72], ...more };
}

const centred = { x: 88, y: 6, centred: true };
const prop = (win: WindowState, n: number): number => win.props?.[n] ?? 0;
const share = (a: number, b: number): number => (b > 0 ? Math.max(0, Math.min(1, a / b)) : 0);

/** Rows of nine, as many as it has; the background is cut in two. */
function chest(size: number): Layout {
  const rows = Math.max(1, Math.min(6, Math.ceil(size / 9)));
  return {
    picture: 'container/generic_54', w: 176, h: 114 + rows * 18, slots: grid(9, rows, 8, 18), player: [8, 31 + rows * 18],
    title: { x: 8, y: 6 }, label: [8, 20 + rows * 18],
  };
}

function furnace(kind: string): Layout {
  return common(kind, [[56, 17], [56, 53], [116, 35]], {
    title: centred,
    extras(p, v, win, x, y) {
      const lit = share(prop(win, 0), prop(win, 1) || 200), done = share(prop(win, 2), prop(win, 3));
      if (prop(win, 0) > 0) { const n = Math.ceil(lit * 13) + 1; v.sprites.part(p, `container/${kind}/lit_progress`, 14, 14, x + 56, y + 36, 0, 14 - n, 14, n); }
      v.sprites.part(p, `container/${kind}/burn_progress`, 24, 16, x + 79, y + 34, 0, 0, Math.ceil(done * 24), 16);
    },
  });
}

/** A beacon's powers by its level, with their numbers in `props` (the same in all versions). */
const POWERS: ReadonlyArray<ReadonlyArray<readonly [name: string, id: number]>> = [[['speed', 1], ['haste', 3]], [['resistance', 11], ['jump_boost', 8]], [['strength', 5]]];
const REGENERATION = 10;

/** The powers to choose from: which are there at this level, and which are chosen. */
function beacon(p: Painter, v: View, win: WindowState, x: number, y: number): void {
  const levels = prop(win, 0), first = prop(win, 1), second = prop(win, 2);
  const button = (bx: number, by: number, icon: string, active: boolean, chosen: boolean) => {
    v.sprites.draw(p, `container/beacon/button${!active ? '_disabled' : chosen ? '_selected' : ''}`, x + bx, y + by);
    v.sprites.draw(p, icon, x + bx + 2, y + by + 2, 18, 18);
  };
  const row = (middle: number, n: number, i: number) => middle + i * 24 - Math.floor((n * 24 - 2) / 2);
  POWERS.forEach((list, tier) => list.forEach(([name, id], i) => button(row(76, list.length, i), 22 + tier * 25, `mob_effect/${name}`, tier < levels, id === first)));
  button(row(167, 2, 0), 47, 'mob_effect/regeneration', levels > 3, second === REGENERATION);
  const name = POWERS.flat().find(([, id]) => id === first)?.[0];
  if (name) button(row(167, 2, 1), 47, `mob_effect/${name}`, levels > 3, second === first);
  button(164, 107, 'container/beacon/confirm', !!itemAt(win.slots, 0) && first > 0, false);
  button(190, 107, 'container/beacon/cancel', true, false);
  for (const [key, old, text, middle] of [['block.minecraft.beacon.primary', 'tile.beacon.primary', 'Primary Power', 62], ['block.minecraft.beacon.secondary', 'tile.beacon.secondary', 'Secondary Power', 169]] as const) {
    const label = v.fonts.lang(key) ?? v.fonts.lang(old) ?? text;
    v.fonts.draw(p, label, x + middle - Math.floor(v.fonts.width(label) / 2), y + 10, { color: 0xffe0e0e0 });
  }
}

const BUBBLES = [29, 24, 20, 16, 11, 6, 0];

const LAYOUTS: Record<string, (v: View, win: WindowState) => Layout> = {
  crafting: () => common('crafting_table', [[124, 35], ...grid(3, 3, 30, 17)], { title: { x: 29, y: 6 } }),
  furnace: () => furnace('furnace'), blast_furnace: () => furnace('blast_furnace'), smoker: () => furnace('smoker'),
  generic_3x3: () => common('dispenser', grid(3, 3, 62, 17), { title: centred }),
  crafter_3x3: () => common('crafter', grid(3, 3, 26, 17), {
    title: centred, result: [134, 35],
    extras(p, v, win, x, y) {
      grid(3, 3, 25, 16).forEach(([dx, dy], i) => { if (prop(win, i) === 1) v.sprites.draw(p, 'container/crafter/disabled_slot', x + dx, y + dy); });
      v.sprites.draw(p, `container/crafter/${prop(win, 9) === 1 ? '' : 'un'}powered_redstone`, x + 97, y + 35);
    },
  }),
  shulker_box: () => common('shulker_box', grid(9, 3, 8, 18), { label: [8, 73] }),
  hopper: () => common('hopper', grid(5, 1, 44, 20), { h: 133, player: [8, 51], label: [8, 39] }),
  brewing_stand: v => common('brewing_stand', v.version < 9 ? [[56, 46], [79, 53], [102, 46], [79, 17]] : [[56, 51], [79, 58], [102, 51], [79, 17], [17, 17]], {
    title: centred,
    extras(p, w, win, x, y) {
      const time = prop(win, 0), fuel = Math.max(0, Math.min(18, Math.floor((18 * prop(win, 1) + 19) / 20)));
      if (w.version >= 9) w.sprites.part(p, 'container/brewing_stand/fuel_length', 18, 4, x + 60, y + 44, 0, 0, fuel, 4);
      if (time <= 0) return;
      w.sprites.part(p, 'container/brewing_stand/brew_progress', 9, 28, x + 97, y + 16, 0, 0, 9, Math.floor(28 * (1 - share(time, 400))));
      const up = BUBBLES[Math.floor(time / 2) % 7];
      w.sprites.part(p, 'container/brewing_stand/bubbles', 12, 29, x + 63, y + 14, 0, 29 - up, 12, up);
    },
  }),
  anvil: () => common('anvil', [[27, 47], [76, 47], [134, 47]], {
    title: { x: 60, y: 6 },
    extras(p, v, win, x, y) {
      const first = itemAt(win.slots, 0);
      v.sprites.draw(p, `container/anvil/text_field${first ? '' : '_disabled'}`, x + 59, y + 20);
      if (prop(win, 0) <= 0 || !itemAt(win.slots, 2)) return;
      const cost = v.fonts.runs({ translate: 'container.repair.cost', with: [prop(win, 0)], fallback: 'Enchantment Cost: %s' }), right = x + 166, wide = v.fonts.width(cost);
      p.fill(right - wide - 2, y + 67, right + 2, y + 79, 0x4f000000);
      v.fonts.draw(p, cost, right - wide, y + 69, { color: 0xff80ff20 });
    },
  }),
  enchantment: () => common('enchanting_table', [[15, 47], [35, 47]], {
    extras(p, v, win, x, y) {
      for (let i = 0; i < 3; i++) {
        const cost = prop(win, i), top = y + 14 + i * 19;
        v.sprites.draw(p, `container/enchanting_table/enchantment_slot${cost > 0 ? '' : '_disabled'}`, x + 60, top);
        if (cost <= 0) continue;
        v.sprites.draw(p, `container/enchanting_table/level_${i + 1}`, x + 61, top + 1);
        v.fonts.draw(p, String(cost), x + 166 - v.fonts.width(String(cost)), top + 9, { color: 0xff80ff20 });
      }
    },
  }),
  beacon: () => ({ picture: 'container/beacon', w: 230, h: 219, slots: [[136, 110]], player: [36, 137], extras: beacon }),
  grindstone: () => common('grindstone', [[49, 19], [49, 40], [129, 34]]),
  cartography_table: () => common('cartography_table', [[15, 15], [15, 52], [145, 39]], { title: { x: 8, y: 4 } }),
  loom: () => common('loom', [[13, 26], [33, 26], [23, 45], [143, 57]], { title: { x: 8, y: 4 } }),
  stonecutter: () => common('stonecutter', [[20, 33], [143, 33]], { title: { x: 8, y: 5 } }),
  smithing: v => (v.version < 20 ? common('smithing', [[27, 47], [76, 47], [134, 47]], { title: { x: 60, y: 18 } })
    : common('smithing', [[8, 48], [26, 48], [44, 48], [98, 48]], { title: { x: 44, y: 15 } })),
  merchant: v => (v.version < 14 ? common('villager', [[36, 53], [62, 53], [120, 53]], { title: centred })
    : { picture: 'container/villager', w: 276, h: 166, slots: [[136, 37], [162, 37], [220, 37]], player: [108, 84], title: { x: 187, y: 6, centred: true }, label: [107, 72] }),
  horse: (_v, win) => {
    const columns = Math.max(0, Math.min(5, Math.floor((containerSize(win) - 2) / 3)));
    return common('horse', [[8, 18], [8, 36], ...grid(columns, 3, 80, 18)], {
      extras(p, w, _win, x, y) {
        // (the frames of saddle and armour are not in the background)
        for (const top of [17, 35]) w.sprites.draw(p, 'container/slot', x + 7, y + top, 18, 18);
        if (columns) w.sprites.part(p, 'container/horse/chest_slots', 90, 54, x + 79, y + 17, 0, 0, columns * 18, 54);
      },
    });
  },
};

/** The names of the older versions' windows. */
const OLD_KINDS: Record<string, string> = {
  crafting_table: 'crafting', enchanting_table: 'enchantment', villager: 'merchant', dispenser: 'generic_3x3', dropper: 'generic_3x3', EntityHorse: 'horse',
};

function layoutOf(v: View, win: WindowState): Layout {
  const name = bare(win.kind), kind = Object.hasOwn(OLD_KINDS, name) ? OLD_KINDS[name] : name.endsWith('shulker_box') ? 'shulker_box' : name;
  return Object.hasOwn(LAYOUTS, kind) ? LAYOUTS[kind](v, win) : chest(containerSize(win));
}

/** The bot's own: result, grid, armour from the helmet down, inventory, hotbar, off hand. */
function ownSlots(v: View): Array<[slot: number, x: number, y: number]> {
  const old = v.version < 9, out: Array<[number, number, number]> = [old ? [SLOT.RESULT, 144, 36] : [SLOT.RESULT, 154, 28]];
  grid(2, 2, old ? 88 : 98, old ? 26 : 18).forEach(([x, y], i) => out.push([SLOT.GRID + i, x, y]));
  for (let i = 0; i < 4; i++) out.push([SLOT.HEAD + i, 8, 8 + i * 18]);
  grid(9, 3, 8, 84).forEach(([x, y], i) => out.push([SLOT.MAIN + i, x, y]));
  for (let i = 0; i < 9; i++) out.push([SLOT.HOTBAR + i, 8 + i * 18, 142]);
  if (!old) out.push([SLOT.OFFHAND, 77, 62]);
  return out;
}

const EMPTY_PICTURE: Record<number, string> = { [SLOT.HEAD]: 'helmet', [SLOT.CHEST]: 'chestplate', [SLOT.LEGS]: 'leggings', [SLOT.FEET]: 'boots', [SLOT.OFFHAND]: 'shield' };

/** Where the player's picture is in the inventory. */
const FIGURE = { x: 26, y: 8, w: 49, h: 70 };

const OWN = 1000;

/** A slot as it is on the screen: its first pixel, GUI pixels. */
interface Place {
  x: number; y: number; it: Item | null; empty?: string;
  /** Its number: the container's own as they are, those of the inventory from `OWN` on. */
  n?: number;
  /** Not a slot (a trade's item): it has a tooltip, but does not light up. */
  loose?: true;
}

export type Figure = (v: View, w: number, h: number, right: number, down: number) => Bitmap | null;

export class ContainerScreen implements Panel {
  readonly name = 'screen';
  private readonly places = new Memo<Place[]>();
  readonly marks = new SlotMarks();
  /** The first trade shown, and the window it is of. */
  private first = 0;
  private firstOf = -1;

  /** Scrolls the trades by so many rows; false: there is nothing to scroll. */
  scroll(rows: number, v: View): boolean {
    const last = this.box(v) ? lastOffer(offersOf(v.state.window), v.version) : 0;
    if (!last) return false;
    this.first = Math.max(0, Math.min(last, this.firstOffer(v) + rows));
    return true;
  }
  private firstOffer(v: View): number {
    const id = v.state.window?.id ?? -1;
    if (id !== this.firstOf) { this.firstOf = id; this.first = 0; }
    return Math.min(this.first, lastOffer(offersOf(v.state.window), v.version));
  }

  /** `figure`: draws the player for the inventory. */
  constructor(private readonly figure: Figure = () => null) {}

  private layout(v: View): Layout {
    const win = v.state.window;
    return win ? layoutOf(v, win) : common('inventory', []);
  }

  box(v: View): Box | null {
    if (!v.open.screen || !(v.state.window || v.state.inventory)) return null;
    const { w, h } = this.layout(v);
    // (wider than the background: the stack the bot holds with its pointer lies beside it)
    return { x: Math.floor((v.w - w) / 2) - 4, y: Math.max(0, Math.floor((v.h - h) / 2) - 22), w: w + 30, h: h + 26 };
  }
  private corner(v: View): Spot { const { w, h } = this.layout(v); return [Math.floor((v.w - w) / 2), Math.max(0, Math.floor((v.h - h) / 2))]; }

  private slots(v: View): Place[] {
    const { state } = v, win = state.window, [x, y] = this.corner(v);
    const first = this.firstOffer(v);
    return this.places.get(`${state.seen.window},${state.seen.inventory},${x},${y},${v.version},${first}`, () => {
      if (!win) return ownSlots(v).map(([n, dx, dy]) => ({ x: x + dx, y: y + dy, it: state.slot(n), empty: EMPTY_PICTURE[n], n: OWN + n }));
      const { slots, player, result } = this.layout(v), size = containerSize(win), out: Place[] = slots.slice(0, size).map(([dx, dy], i) => ({ x: x + dx, y: y + dy, it: itemAt(win.slots, i), n: i }));
      if (result) out.push({ x: x + result[0], y: y + result[1], it: itemAt(win.slots, size + 36), n: size });
      for (const o of offerItems(offersOf(win), first, v.version)) out.push({ x: x + o.x, y: y + o.y, it: o.it, loose: true });
      for (let i = 0; i < 36; i++) {
        const row = Math.floor(i / 9);
        out.push({ x: x + player[0] + (i % 9) * 18, y: y + player[1] + (row === 3 ? 58 : row * 18), it: itemAt(win.slots, size + i) ?? state.slot(SLOT.MAIN + i), n: OWN + SLOT.MAIN + i });
      }
      return out;
    });
  }

  /** What came and went is marked for a moment. */
  tick(v: View): void {
    if (!this.box(v)) { this.marks.clear(); return; }
    const { seen, begun, window: win } = v.state;
    this.marks.tick(v.tick, `${win?.id ?? ''},${begun.window},${begun.inventory}`, `${seen.window},${seen.inventory}`, () => this.slots(v).flatMap(s => (s.n === undefined ? [] : [[s.n, s.it] as const])));
  }

  /** The slot under the pointer. */
  hovered(v: View): Place | null {
    const at = v.pointer;
    if (!at || !this.box(v)) return null;
    return this.slots(v).find(s => at.x >= s.x - 1 && at.x < s.x + 17 && at.y >= s.y - 1 && at.y < s.y + 17) ?? null;
  }

  /** From the player's eyes to the pointer, in steps: it is not drawn again for every pixel. */
  private look(v: View): Spot {
    const [x, y] = this.corner(v), at = v.pointer;
    return at && !v.state.window ? [Math.round((at.x - x - FIGURE.x - FIGURE.w / 2) / 4) * 4, Math.round((at.y - y - FIGURE.y - FIGURE.h / 2) / 4) * 4] : [0, 0];
  }

  key(v: View): string {
    if (!this.box(v)) return '';
    const { seen } = v.state, over = this.hovered(v);
    return `${seen.window},${seen.inventory},${seen.cooldowns},${v.skins},${this.firstOffer(v)},${over ? `${over.x}.${over.y}` : ''},${this.look(v)},${this.slots(v).map(s => stackKey(v, s.it)).join('')},${this.marks.key(v.tick)}`;
  }

  draw(p: Painter, v: View): void {
    const { state, fonts, sprites } = v, win = state.window, l = this.layout(v), [x, y] = this.corner(v), dark = { color: 0xff404040, shadow: false };
    const size = sprites.get(l.picture);
    if (size && l.picture === 'container/generic_54') {
      const top = l.h - 97; // the rows of the container; then the lower part of the picture, from 126 on
      sprites.part(p, l.picture, size.w, size.h, x, y, 0, 0, 176, top);
      sprites.part(p, l.picture, size.w, size.h, x, y + top - 126, 0, 126, 176, 96);
    } else sprites.draw(p, l.picture, x, y);
    if (win) {
      if (l.title) {
        const title = fonts.fit(fonts.single(win.title)?.runs ?? [], l.w - 16), wide = fonts.width(title);
        fonts.draw(p, title, x + (l.title.centred ? l.title.x - Math.floor(wide / 2) : l.title.x), y + l.title.y, dark);
      }
      if (l.label) fonts.draw(p, fonts.lang('container.inventory') ?? 'Inventory', x + l.label[0], y + l.label[1], dark);
      l.extras?.(p, v, win, x, y);
      const offers = offersOf(win);
      if (offers.length) drawOffers(p, v, offers, this.firstOffer(v), x, y);
    } else {
      const [tx, ty] = v.version < 9 ? [86, 16] : v.version < 14 ? [97, 8] : [97, 6];
      fonts.draw(p, fonts.lang('container.crafting') ?? 'Crafting', x + tx, y + ty, dark);
      const [right, down] = this.look(v), figure = this.figure(v, FIGURE.w, FIGURE.h, right, down);
      if (figure) p.blit(figure, 0, 0, figure.width, figure.height, x + FIGURE.x, y + FIGURE.y, FIGURE.w, FIGURE.h);
    }
    const place = this.hovered(v), over = place?.loose ? null : place, modern = sprites.has('container/slot_highlight_back');
    if (over && modern) sprites.draw(p, 'container/slot_highlight_back', over.x - 4, over.y - 4);
    for (const s of this.slots(v)) {
      if (s.n !== undefined) this.marks.under(p, s.n, v.tick, s.x, s.y);
      if (s.it) drawStack(p, v, s.it, s.x, s.y); else if (s.empty) sprites.draw(p, `container/slot/${s.empty}`, s.x, s.y);
    }
    for (const s of this.slots(v)) if (s.n !== undefined) this.marks.over(p, fonts, s.n, v.tick, s.x, s.y);
    if (over) { if (modern) sprites.draw(p, 'container/slot_highlight_front', over.x - 4, over.y - 4); else p.fill(over.x, over.y, over.x + 16, over.y + 16, 0x80ffffff); }
    const held = state.inventory?.cursor;
    if (held) drawStack(p, v, held, x + l.w + 4, y + 4);
  }
}

/** The text of the stack under the pointer. */
export class Tooltip implements Panel {
  readonly name = 'tooltip';
  private readonly text = new Memo<Line[]>();

  constructor(private readonly screen: ContainerScreen) {}

  private get(v: View): { lines: Line[]; w: number; h: number; x: number; y: number } | null {
    const it = this.screen.hovered(v)?.it, at = v.pointer;
    if (!it || !at) return null;
    const { fonts } = v, room = Math.max(120, v.w - 40);
    const lines = this.text.get(`${JSON.stringify(it)},${fonts.version},${v.icons.version},${room}`, () => tooltip(v, it).flatMap((runs: Run[]) => {
      const broken = fonts.wrap(runs, room, 20);
      return broken.length ? broken : fonts.wrap([{ text: ' ', style: PLAIN }]);
    }));
    if (!lines.length) return null;
    const w = Math.max(...lines.map(l => l.width)), h = lines.length * 10 - (lines.length > 1 ? 0 : 2);
    let x = Math.floor(at.x) + 12, y = Math.floor(at.y) - 12;
    if (x + w > v.w) x = Math.max(x - 24 - w, 4);
    if (y + h + 3 > v.h) y = v.h - h - 3;
    return { lines, w, h, x, y: Math.max(4, y) };
  }

  box(v: View): Box | null { const t = this.get(v); return t ? { x: t.x - 12, y: t.y - 12, w: t.w + 24, h: t.h + 24 } : null; }
  key(v: View): string {
    const t = this.get(v);
    return t ? `${v.state.seen.window},${v.state.seen.inventory},${t.lines.map(l => l.runs.map(r => r.text).join('')).join('\n')}${t.lines.some(l => l.animated) ? `~${v.tick}` : ''}` : '';
  }

  draw(p: Painter, v: View): void {
    const { lines, w, h, x, y } = this.get(v)!;
    if (v.sprites.has('tooltip/background')) {
      v.sprites.draw(p, 'tooltip/background', x - 12, y - 12, w + 24, h + 24);
      v.sprites.draw(p, 'tooltip/frame', x - 12, y - 12, w + 24, h + 24);
    } else gradientBox(p, x, y, w, h);
    lines.forEach((l, i) => v.fonts.draw(p, l.runs, x, y + i * (LINE + 1) + (i ? 2 : 0)));
  }
}

/** The tooltip before 1.21.2: dark, with a border that goes from blue to purple. */
function gradientBox(p: Painter, x: number, y: number, w: number, h: number): void {
  const back = 0xf0100010, from = 0x505000ff, to = 0x5028007f;
  p.fill(x - 3, y - 4, x + w + 3, y + h + 4, back);
  p.fill(x - 4, y - 3, x - 3, y + h + 3, back);
  p.fill(x + w + 3, y - 3, x + w + 4, y + h + 3, back);
  p.fill(x - 3, y - 3, x + w + 3, y - 2, from);
  p.fill(x - 3, y + h + 2, x + w + 3, y + h + 3, to);
  for (let i = 0; i < h + 4; i++) {
    const t = i / (h + 3), mix = (shift: number) => Math.round(((from >>> shift) & 255) * (1 - t) + ((to >>> shift) & 255) * t) << shift;
    const c = (0x50000000 | mix(16) | mix(8) | mix(0)) >>> 0;
    p.fill(x - 3, y - 2 + i, x - 2, y - 1 + i, c);
    p.fill(x + w + 2, y - 2 + i, x + w + 3, y - 1 + i, c);
  }
}
