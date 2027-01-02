/** The HUD's parts against the game's own layout: where things are, when they are drawn again, what is left out. */
import { describe, expect, it } from 'vitest';
import { Reader, S, Writer } from '../../src/shared/protocol.js';
import { S2, type Item } from '../../src/shared/protocol2.js';
import { Sprites, below, guiScale, onScreen, type Panel, type View } from '../../src/ui/gui.js';
import type { Icons } from '../../src/ui/icons.js';
import { tagName, tagScore, tagVisible } from '../../src/ui/nametag.js';
import { InfoCard, PositionCard, facing, gameAngles, type BotInfo } from '../../src/ui/panels/cards.js';
import { ChatPanel, lineAlpha } from '../../src/ui/panels/chat.js';
import { Crosshair, Hotbar, wearColor } from '../../src/ui/panels/hotbar.js';
import { ActionBarLine, HeldName, Titles } from '../../src/ui/panels/messages.js';
import { PlayerList, sortPlayers } from '../../src/ui/panels/players.js';
import { ContainerScreen, Tooltip } from '../../src/ui/panels/screen.js';
import { Sidebar } from '../../src/ui/panels/sidebar.js';
import { StatusBars } from '../../src/ui/panels/status.js';
import { BossBarList, EffectIcons, shortTime, timeLeft } from '../../src/ui/panels/top.js';
import { Painter, bitmap, pixels, type Bitmap } from '../../src/ui/raster.js';
import { PanelState } from '../../src/ui/state.js';
import { SWITCHES, Switches } from '../../src/ui/switches.js';
import { Fonts } from '../../src/ui/text.js';
import { attackTicks } from '../../src/ui/weapons.js';
import { blockFont } from './fixture.js';
import { SITUATIONS, feed, json, lobby, status, survival, type Message } from './messages.js';

type Drawn = [name: string, x: number, y: number, w?: number];

/** Sprites that only write down where they go. */
class Recorder extends Sprites {
  readonly drawn: Drawn[] = [];
  constructor() { super({ sprites: {} }, () => null); }
  override has(name: string): boolean { return name.startsWith('tooltip/') || name.startsWith('container/slot_highlight'); }
  override draw(_p: Painter, name: string, x: number, y: number): void { this.drawn.push([name, x, y]); }
  override part(_p: Painter, name: string, _w: number, _h: number, x: number, y: number, _sx: number, _sy: number, w: number): void { this.drawn.push([name, x, y, w]); }
}

const letters = Object.fromEntries([...'abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789_:.,!/()[]<>$-+%\u221e'].map(c => [c, 5]));

/** 427 × 240 GUI pixels, as a window of 1280 × 720 has. */
function view(messages: Message[], more: Partial<View> = {}): View & { sprites: Recorder } {
  const state = new PanelState(), fonts = new Fonts(), icons: Icons = { version: 0, animated: () => false, name: () => undefined, rarity: () => 0, draw: () => undefined };
  feed(state, messages);
  fonts.set(new Map([['default', blockFont(letters)]]), () => undefined);
  return {
    state, fonts, icons, switches: new Switches({ get: () => null, set: () => undefined }), tick: 1000, w: 427, h: 240, scale: 1, bottom: 240, corners: [],
    version: 26, family: 'modern', firstPerson: true, account: 'Birch', attack: 1, open: { chat: false, players: false, screen: false }, info: null, pointer: null, skin: () => null, skins: 0,
    ...more, sprites: new Recorder(),
  };
}

function picture(p: Panel, v: View): Bitmap | null {
  const b = onScreen(p.box(v), v);
  if (!b) return null;
  const out = bitmap(b.w, b.h);
  p.draw(new Painter(out, 1, -b.x, -b.y), v);
  return out;
}
/** The colour (0xAARRGGBB) at a place of the screen. */
function colorAt(p: Panel, v: View, x: number, y: number): number {
  const b = onScreen(p.box(v), v)!, c = pixels(picture(p, v)!)[(y - b.y) * b.w + x - b.x];
  return ((c & 0xff00ff00) | ((c & 0xff) << 16) | ((c >>> 16) & 0xff)) >>> 0;
}
const named = (v: { sprites: Recorder }, part: string): Drawn[] => v.sprites.drawn.filter(([n]) => n.includes(part));

describe('state', () => {
  it('folds patches: tables by entry, fields as a whole, null takes away', () => {
    const s = new PanelState(), item = (id: string): Item => ({ id });
    feed(s, [json(S2.INVENTORY2, { clear: true, held: 2, slots: { 38: item('a'), 45: item('b') } })]);
    expect([s.heldSlot, s.held?.id, s.offHand?.id]).toEqual([2, 'a', 'b']);
    feed(s, [json(S2.INVENTORY2, { slots: { 38: null, 36: item('c') }, held: 0 })]);
    expect([s.held?.id, s.slot(38), s.offHand?.id]).toEqual(['c', null, 'b']);
    const before = s.changes;
    feed(s, [json(S2.WINDOW, { id: 1, kind: 'minecraft:hopper', size: 5 }), json(S2.WINDOW, null)]);
    expect([s.window, s.changes - before]).toEqual([null, 2]);
  });

  it('keeps the last hundred lines of chat', () => {
    const s = new PanelState(), lines = (n: number, from = 0) => Array.from({ length: n }, (_, i) => ({ text: String(from + i), at: 0 }));
    feed(s, [json(S2.CHAT, { clear: true, lines: lines(80) }), json(S2.CHAT, { lines: lines(80, 80) })]);
    expect([s.chat.length, s.chat[0].text, s.chat[99].text]).toEqual([100, '60', '159']);
    feed(s, [json(S2.CHAT, { clear: true, lines: lines(1) })]);
    expect(s.chat).toHaveLength(1);
  });

  it('takes the messages of old recordings too, and nothing that is not about the bot', () => {
    const s = new PanelState(), w = new Writer(), at = w.begin(S.VITALS);
    w.f32(13).u8(7).f32(0).u8(30).f32(0.5);
    w.end(at);
    expect(s.handle(S.VITALS, new Reader(w.done().slice(5)))).toBe(true);
    expect(s.status).toMatchObject({ health: 13, maxHealth: 20, food: 7, xpLevel: 30, jump: -1, gameMode: 0 });
    expect(s.handle(S.MOVES, new Reader(new Uint8Array(2)))).toBe(false);
  });

  it('prefers revision 2 as soon as it comes, panel by panel', () => {
    const s = new PanelState(), w = new Writer(), hotbar = (held: number, id: number) => {
      const o = new Writer(), at = o.begin(S.INVENTORY);
      o.u8(held);
      for (let i = 0; i < 9; i++) o.u16(i ? 0 : id).u16(0).u8(i ? 0 : 3);
      o.end(at);
      return new Reader(o.done().slice(5));
    };
    s.handle(S.INVENTORY, hotbar(0, 276));
    expect([s.held?.id, s.held?.count]).toEqual(['#276', 3]);
    // the real item stays when only another slot is held
    feed(s, [json(S.ITEMS, { hotbar: [{ id: 'minecraft:mace', count: 1, damage: 5, maxDamage: 500 }, ...Array(8).fill(null)], armour: [{ id: 'minecraft:iron_helmet', count: 1 }, null, null, null] })]);
    s.handle(S.INVENTORY, hotbar(1, 276));
    expect([s.heldSlot, s.slot(36), s.slot(5)?.id]).toEqual([1, { id: 'minecraft:mace', count: 1, damage: 5, max: 500, old: true }, 'minecraft:iron_helmet']);
    // revision 2 replaces all of it, and what revision 1 says after that does not count
    feed(s, [json(S2.INVENTORY2, { held: 2, slots: { 38: { id: 'minecraft:stone' } } })]);
    const { changes } = s, seen = s.seen.inventory;
    s.handle(S.INVENTORY, hotbar(0, 276));
    expect([s.held?.id, s.slot(36), s.slot(5), s.seen.inventory - seen, s.changes - changes]).toEqual(['minecraft:stone', null, null, 0, 1]);
    // the other panels are not touched by that
    const at = w.begin(S.VITALS);
    w.f32(8).u8(7).f32(0).u8(1).f32(0);
    w.end(at);
    s.handle(S.VITALS, new Reader(w.done().slice(5)));
    expect(s.status?.health).toBe(8);
    feed(s, [status({ health: 3 })]);
    s.handle(S.VITALS, new Reader(w.done().slice(5)));
    expect(s.status?.health).toBe(3);
    s.reset();
    s.handle(S.INVENTORY, hotbar(0, 276));
    expect(s.held?.id).toBe('#276');
  });

  it('names from a server are not mistaken for something of the language', () => {
    const s = new PanelState();
    feed(s, [json(S2.TEAMS, { clear: true, teams: { t: {} }, members: { Amber: 't' } })]);
    expect([s.teamOf('Amber'), s.teamOf('constructor'), s.teamOf('toString')]).toEqual(['t', undefined, undefined]);
  });
});

describe('switches', () => {
  it('come from the browser, and the URL goes before it until one is touched', () => {
    const kept: Record<string, string> = { 'viewer-hud': '{"chat":0,"scale":2,"sidebar":7,"nonsense":1}' };
    const store = { get: (k: string) => kept[k] ?? null, set: (k: string, v: string) => { kept[k] = v; } };
    const s = new Switches(store, new URLSearchParams('hide=hotbar&show=chat&gui=3'));
    expect([s.on('chat'), s.on('hotbar'), s.value('scale'), s.on('sidebar'), s.hidden]).toEqual([true, false, 3, true, false]);
    s.next('chat');
    expect([s.on('chat'), JSON.parse(kept['viewer-hud'])]).toEqual([false, { chat: 0, scale: 2 }]);
    expect(new Switches(store, new URLSearchParams('hud=0')).hidden).toBe(true);
    kept['viewer-hud'] = 'not json';
    expect(new Switches(store).on('chat')).toBe(true);
    expect(new Set(SWITCHES.map(o => o.id)).size).toBe(SWITCHES.length);
  });
});

describe('scale and sprites', () => {
  it('is the largest that leaves 320 by 240', () => {
    expect([[1280, 720], [1920, 1080], [854, 480], [1170, 2532], [300, 200]].map(([w, h]) => guiScale(w, h))).toEqual([3, 4, 2, 3, 1]);
    expect([guiScale(1920, 1080, 2), guiScale(854, 480, 5)]).toEqual([2, 2]);
  });

  it('nine slices keep the border; the middle is repeated or stretched', () => {
    const sheet = bitmap(4, 4), px = pixels(sheet);
    // a border of one pixel (1), and a middle of two by two in a pattern (2, 3)
    for (let y = 0; y < 4; y++) for (let x = 0; x < 4; x++) px[y * 4 + x] = 0xff000000 + (x % 3 === 0 || y % 3 === 0 ? 1 : x === 1 ? 2 : 3);
    const draw = (stretch?: true): string[] => {
      const s = new Sprites({ sprites: { a: { x: 0, y: 0, w: 4, h: 4, nine: { border: [1, 1, 1, 1], size: [4, 4], stretch } } } }, () => sheet), out = bitmap(8, 3);
      s.draw(new Painter(out, 1), 'a', 0, 0, 8, 3);
      const p = pixels(out);
      return [0, 1, 2].map(y => Array.from(p.subarray(y * 8, y * 8 + 8), c => c & 15).join(''));
    };
    expect(draw()).toEqual(['11111111', '12323231', '11111111']);
    expect(draw(true)).toEqual(['11111111', '12223331', '11111111']);
  });

  it('draws nothing for a name the version does not have', () => {
    const s = new Sprites({ sprites: {} }, () => bitmap(1, 1)), out = bitmap(4, 4);
    s.draw(new Painter(out, 1), 'constructor', 0, 0, 4, 4);
    expect(pixels(out).every(c => c === 0)).toBe(true);
  });
});

describe('hotbar', () => {
  it('is where the game has it, with the off hand on its left', () => {
    const v = view(survival().messages);
    expect(new Hotbar().box(v)).toEqual({ x: 93, y: 217, w: 240, h: 24 });
    new Hotbar().draw(new Painter(bitmap(1, 1), 1), v);
    expect(v.sprites.drawn).toEqual([['hud/hotbar', 122, 218], ['hud/hotbar_selection', 141, 217], ['hud/hotbar_offhand_left', 93, 217]]);
  });

  it('is not drawn again while nothing changes, and is while something waits', () => {
    const v = view(survival().messages, { tick: 5100 }), h = new Hotbar();
    h.tick(v);
    const key = h.key(v);
    v.tick += 40;
    expect(h.key(v)).toBe(key);
    v.tick = 5000; // the pearl's cooldown runs until 5012
    expect(h.key(v)).not.toBe(key);
  });

  it('a stack that grew is squeezed for five ticks, not one that was there', () => {
    const v = view([json(S2.INVENTORY2, { clear: true, held: 0, slots: { 36: { id: 'minecraft:dirt', count: 1 } } })]), h = new Hotbar();
    h.tick(v);
    const still = h.key(v);
    feed(v.state, [json(S2.INVENTORY2, { slots: { 36: { id: 'minecraft:dirt', count: 2 } } })]);
    h.tick(v);
    const grown = h.key(v);
    v.tick += 5;
    expect([h.key(v) === grown, still.endsWith('0')]).toEqual([false, true]);
  });

  it('the durability bar goes from green to red', () => {
    expect([wearColor(0, 26), wearColor(0.5, 26), wearColor(1, 26)]).toEqual([0xff00ff00, 0xffffff00, 0xffff0000]);
    expect(wearColor(0.5, 8)).toBe(0xff7f8000);
  });

  it('the attack recovers by the item in the hand', () => {
    expect([null, { id: 'minecraft:iron_sword' }, { id: 'minecraft:stone_axe' }].map(i => attackTicks(i, 26))).toEqual([5, 12.5, 25]);
    const v = view(survival().messages, { attack: 0.5 });
    new Crosshair().draw(new Painter(bitmap(1, 1), 1), v);
    expect(v.sprites.drawn).toEqual([['hud/crosshair', 206, 112], ['hud/crosshair_attack_indicator_background', 205, 129], ['hud/crosshair_attack_indicator_progress', 205, 129, 8]]);
    expect(new Crosshair().box(view(survival().messages, { firstPerson: false }))).toBeNull();
  });
});

describe('another session, whose ticks begin at 0 again', () => {
  const players = { chat: false, players: true, screen: false };
  const slot = (count: number, clear?: true) => json(S2.INVENTORY2, { ...(clear && { clear, held: 0 }), slots: { 36: { id: 'minecraft:dirt', count } } });
  /** The keys of a panel in `n` ticks that follow. */
  const keys = (p: Panel, v: View, n: number): Set<string> => new Set(Array.from({ length: n }, () => { v.tick++; p.tick?.(v); return p.key(v); }));

  it('no slot stays squeezed, and what is there from the start does not pop', () => {
    const v = view([slot(1, true)], { tick: 500_000 }), h = new Hotbar();
    h.tick(v);
    feed(v.state, [slot(2)]);
    h.tick(v);
    v.tick = 5; // a recording that went back: the same things are there
    expect(keys(h, v, 100).size).toBe(1);
    v.tick = 500_000;
    v.state.reset();
    feed(v.state, [slot(64, true)]);
    v.tick = 0;
    expect(keys(h, v, 100).size).toBe(1);
  });

  it('hearts do not blink until the old tick comes again', () => {
    const v = view([status({ health: 20 })], { tick: 500_000 }), p = new StatusBars();
    p.tick(v);
    feed(v.state, [status({ health: 14 })]);
    v.tick++;
    p.tick(v);
    v.tick = 5;
    expect(keys(p, v, 100).size).toBe(1);
    // and another health at the start is no hit
    v.tick = 3;
    feed(v.state, [status({ health: 5 })]);
    expect(keys(p, v, 100).size).toBe(1);
  });

  it('but one tick back is the same session: what blinks and pops goes on', () => {
    const v = view([slot(1, true), status({ health: 20 })], { tick: 500 }), h = new Hotbar(), p = new StatusBars();
    const tick = (by: number): string[] => { v.tick += by; h.tick(v); p.tick(v); return [h.key(v), p.key(v)]; };
    tick(0);
    feed(v.state, [slot(2), status({ health: 14 })]);
    tick(1);
    const [, , after] = [tick(1), tick(1), tick(1)];
    tick(1);
    expect(tick(-1)).toEqual(after);
  });

  it('nor do those of the player list', () => {
    const list = (hp: number) => json(S2.SCORES, { list: { abc: hp }, listHearts: true });
    const v = view([json(S2.TABLIST, { clear: true, players: { a: { name: 'abc' } } }), list(20)], { tick: 500_000, open: players }), p = new PlayerList();
    p.tick(v);
    feed(v.state, [list(13)]);
    v.tick++;
    p.tick(v);
    v.tick = 5;
    expect(keys(p, v, 100).size).toBe(1);
  });

  it('chat lines of the old one are not new for hours', () => {
    const v = view([json(S2.CHAT, { clear: true, lines: [{ text: 'old', at: 500_000 }] })], { tick: 5 }), p = new ChatPanel();
    expect(p.box(v)).toBeNull();
    feed(v.state, [json(S2.CHAT, { lines: [{ text: 'new', at: 7 }] })]); // (the page's tick is a little behind)
    expect(p.box(v)).toMatchObject({ h: 9 });
  });
});

describe('health and the rest over the hotbar', () => {
  const bars = (s: Parameters<typeof status>[0], more: Message[] = [], v: Partial<View> = {}) => {
    const w = view([status(s), ...more], v), p = new StatusBars();
    p.tick(w);
    p.draw(new Painter(bitmap(1, 1), 1), w);
    return { v: w, p };
  };

  it('ten hearts from the left, food from the right, 39 above the edge', () => {
    const { v } = bars({ health: 13, food: 15 });
    expect(named(v, 'heart/container')).toHaveLength(10);
    expect(named(v, 'heart/full').map(d => d[1]).sort((a, b) => a - b)).toEqual([122, 130, 138, 146, 154, 162]);
    expect(named(v, 'heart/half')).toEqual([['hud/heart/half', 170, 201]]);
    expect(named(v, 'food_empty')[0]).toEqual(['hud/food_empty', 295, 201]);
    expect(named(v, 'food_full')).toHaveLength(7);
    expect(named(v, 'food_half')).toEqual([['hud/food_half', 239, 201]]);
  });

  it('absorption gets a row of its own and lifts the armour', () => {
    const { v } = bars({ absorption: 4, armour: 15 });
    expect(named(v, 'absorbing_full').map(d => d.slice(1))).toEqual([[130, 191], [122, 191]]);
    expect(named(v, 'armor_full')[0]).toEqual(['hud/armor_full', 122, 181]);
    expect([named(v, 'armor_full').length, named(v, 'armor_half').length, named(v, 'armor_empty').length]).toEqual([7, 1, 2]);
  });

  it('kinds of hearts: poison, wither, frost, hardcore', () => {
    const effect = (id: string) => [json(S2.EFFECTS, { clear: true, effects: { [`minecraft:${id}`]: {} } })];
    expect(named(bars({}, effect('poison')).v, 'heart/poisoned_full')).toHaveLength(10);
    expect(named(bars({ hardcore: true }, effect('wither')).v, 'heart/withered_hardcore_full')).toHaveLength(10);
    expect(named(bars({ hardcore: true }).v, 'heart/container_hardcore')).toHaveLength(10);
    expect(named(bars({ frozen: 140 }).v, 'heart/frozen_full')).toHaveLength(10);
    expect(named(bars({}, effect('hunger')).v, 'food_full_hunger')).toHaveLength(10);
  });

  it('blinks after damage, with the old health behind the new one', () => {
    const v = view([status({ health: 20 })]), p = new StatusBars();
    p.tick(v);
    feed(v.state, [status({ health: 14 })]);
    v.tick++;
    p.tick(v);
    v.tick += 3;
    p.draw(new Painter(bitmap(1, 1), 1), v);
    expect([named(v, 'heart/full_blinking').length, named(v, 'container_blinking').length]).toEqual([10, 10]);
    v.tick += 25;
    p.tick(v);
    v.sprites.drawn.length = 0;
    p.draw(new Painter(bitmap(1, 1), 1), v);
    expect([named(v, 'blinking').length, named(v, 'heart/full').length]).toEqual([0, 7]);
  });

  it('air is over the food, one that bursts, and only below the full measure', () => {
    expect(named(bars({ air: 300 }).v, 'hud/air')).toEqual([]);
    const v = view([status({ air: 200 })]), p = new StatusBars();
    p.tick(v);
    feed(v.state, [status({ air: 181 })]);
    p.tick(v);
    p.draw(new Painter(bitmap(1, 1), 1), v);
    expect(named(v, 'hud/air').map(d => d[0]).slice(0, 8)).toEqual([...Array(6).fill('hud/air'), 'hud/air_bursting', 'hud/air_empty']);
    expect(named(v, 'hud/air')[0]).toEqual(['hud/air', 295, 191]);
  });

  it('a mount has its hearts in the place of the food, and its jump in that of the experience', () => {
    const { v } = bars({ vehicleHealth: 25, vehicleMaxHealth: 30, jump: 0.5, xpLevel: 3 });
    expect([named(v, 'food').length, named(v, 'vehicle_container').length, named(v, 'vehicle_full').length, named(v, 'vehicle_half').length]).toEqual([0, 15, 12, 1]);
    expect([named(v, 'jump_bar_progress'), named(v, 'experience').length]).toEqual([[['hud/jump_bar_progress', 122, 211, 91]], 0]);
  });

  it('the experience bar fills by pixels; a creative bot has neither it nor hearts', () => {
    expect(named(bars({ xpProgress: 0.5 }).v, 'experience_bar_progress')).toEqual([['hud/experience_bar_progress', 122, 211, 91]]);
    expect(bars({ gameMode: 1 }).v.sprites.drawn).toEqual([]);
    // a spectator has nothing at all, unless it rides something
    expect([new StatusBars().box(view([status({ gameMode: 3 })])), new Hotbar().box(view([...survival().messages, status({ gameMode: 3 })]))]).toEqual([null, null]);
    expect(new StatusBars().box(view([status({ gameMode: 3, vehicleHealth: 10, vehicleMaxHealth: 10 })]))).not.toBeNull();
  });
});

describe('sidebar', () => {
  it('stands on the right, a third of it below the middle, with red numbers', () => {
    const lines = Array.from({ length: 20 }, (_, i) => ({ text: `l${i}`, score: '7' })), v = view([json(S2.SCORES, { clear: true, sidebar: { title: 'abcdefghij', lines } })]), p = new Sidebar();
    // 15 lines of 9: the lower edge at 120 + 45, the title 60 wide
    expect(p.box(v)).toEqual({ x: 362, y: 20, w: 64, h: 145 });
    expect([colorAt(p, v, 362, 20), colorAt(p, v, 362, 40)]).toEqual([0x66000000, 0x4c000000]);
    expect(colorAt(p, v, 421, 31)).toBe(0xffff5555);
    expect([colorAt(p, { ...v, version: 8 }, 362, 20), colorAt(p, { ...v, version: 8 }, 362, 40)]).toEqual([0x60000000, 0x50000000]);
  });
});

describe('boss bars and effects', () => {
  it('as many bars as fit a third of the screen, one in 1.8.9', () => {
    const bars = Object.fromEntries(Array.from({ length: 9 }, (_, i) => [String(i), { title: 'a', progress: i / 8, color: 'red', at: i }]));
    const v = view([json(S2.BOSSBARS, { clear: true, bars })]), p = new BossBarList();
    p.draw(new Painter(bitmap(1, 1), 1), v);
    expect(named(v, 'red_background').map(d => d.slice(1, 3))).toEqual([[122, 12], [122, 31], [122, 50], [122, 69]]);
    expect(named(v, 'red_progress').map(d => d[3])).toEqual([0, 23, 46, 68]);
    expect(p.box({ ...v, version: 8, h: 241 })!.h).toBe(20);
  });

  it('good effects in the upper row, from the right, the longest first', () => {
    const v = view(survival().messages, { tick: 5000, scale: 3 }), p = new EffectIcons();
    p.draw(new Painter(bitmap(1, 1), 1), v);
    // (the times take more room where they are written whole)
    expect([p.box(v)!.h, p.box({ ...v, scale: 1 })!.h]).toEqual([32 + 31, 35 + 34]);
    expect(named(v, 'mob_effect').map(d => d.slice(0, 3))).toEqual([
      ['mob_effect/haste', 405, 4], ['mob_effect/night_vision', 380, 4], ['mob_effect/absorption', 355, 4], ['mob_effect/speed', 330, 4], ['mob_effect/poison', 405, 36],
    ]);
    expect(named(v, 'effect_background_ambient')).toHaveLength(1);
    v.switches.set('times', 0);
    expect(p.box(v)).toEqual({ x: 327, y: 1, w: 100, h: 50 });
  });

  it('the time that is left, as the version writes it', () => {
    const at = (version: number) => ({ version }) as View;
    expect([timeLeft(1300, at(26)), timeLeft(73_300, at(26)), timeLeft(Infinity, at(26))]).toEqual(['01:05', '01:01:05', '\u221e']);
    expect([timeLeft(1300, at(8)), timeLeft(32_766, at(8)), timeLeft(Infinity, at(8))]).toEqual(['1:05', '27:18', '**:**']);
    // at the smallest scale they are written whole: never wider than an icon and its gap
    const short = [0, 199, 1300, 11_999, 12_000, 118_799, 118_800, 1_000_000].map(t => shortTime(t, at(26)));
    expect(short).toEqual(['0:00', '0:09', '1:05', '9:59', '10m', '98m', '1h', '13h']);
    const { fonts } = view([]);
    expect(short.every(t => fonts.width(t) <= 25)).toBe(true);
  });

  it('go below what the page has in the corners', () => {
    const v = { corners: [{ x: 0, y: 0, w: 150, h: 20.5 }] } as unknown as View;
    expect([below(v, 122, 2, 182, 20), below(v, 200, 2, 50, 20)]).toEqual([20, 0]);
    // below the first it would lie on the second
    const two = { corners: [{ x: 0, y: 0, w: 150, h: 20 }, { x: 140, y: 14, w: 100, h: 20 }] } as unknown as View;
    expect(below(two, 100, 2, 100, 20)).toBe(33);
    // a phone with a column of cards down to the hotbar: not down there
    const phone = { h: 484, corners: [{ x: 0, y: 28, w: 100, h: 27 }, { x: 0, y: 60, w: 100, h: 400 }] } as unknown as View;
    expect([below(phone, 90, 2, 182, 20), below(phone, 90, 30, 182, 20)]).toEqual([0, 26]);
  });
});

describe('player list', () => {
  it('orders like the game: the server\'s order, spectators last, teams, names', () => {
    const players = (l: Array<[string, object?]>) => Object.fromEntries(l.map(([name, more], i) => [String(i), { name, ...more }]));
    const v = view([
      json(S2.TABLIST, { clear: true, players: players([['delta'], ['Charlie'], ['bravo', { mode: 3 }], ['Alpha'], ['zulu', { order: 1 }], ['ghost', { hidden: true }], ['echo']]) }),
      json(S2.TEAMS, { clear: true, teams: { b: {}, a: {} }, members: { echo: 'b', delta: 'a' } }),
    ]);
    expect(sortPlayers(v).map(([, p]) => p.name)).toEqual(['zulu', 'Alpha', 'Charlie', 'delta', 'echo', 'bravo']);
  });

  it('at most 80 players, 20 to a column, faces only when there are skins', () => {
    const v = view(lobby().messages, { open: { chat: false, players: true, screen: false } }), p = new PlayerList();
    p.draw(new Painter(bitmap(1, 1), 1), v);
    const pings = named(v, 'icon/ping');
    expect([pings.length, new Set(pings.map(d => d[1])).size, new Set(pings.map(d => d[2])).size]).toEqual([60, 3, 20]);
    expect(p.box({ ...v, open: { chat: false, players: false, screen: false } })).toBeNull();
    const many = Object.fromEntries(Array.from({ length: 200 }, (_, i) => [String(i), { name: `p${i}`, bars: 5 }]));
    feed(v.state, [json(S2.TABLIST, { clear: true, players: many })]);
    v.sprites.drawn.length = 0;
    p.draw(new Painter(bitmap(1, 1), 1), v);
    expect(named(v, 'icon/ping_5')).toHaveLength(80);
  });

  it('hearts as a list objective', () => {
    const v = view([json(S2.TABLIST, { clear: true, players: { a: { name: 'abc' } } }), json(S2.SCORES, { clear: true, list: { abc: 13 }, listHearts: true })], { open: { chat: false, players: true, screen: false } }), p = new PlayerList();
    p.tick(v);
    p.draw(new Painter(bitmap(1, 1), 1), v);
    expect([named(v, 'heart/container').length, named(v, 'heart/full').length, named(v, 'heart/half').length]).toEqual([10, 6, 1]);
  });
});

describe('cards', () => {
  const info: BotInfo = { x: 12.5, y: 64, z: -3.2, yaw: -170, pitch: 12, dimension: 'minecraft:the_nether', biome: 'minecraft:soul_sand_valley', light: 0x73, target: { x: 12, y: 63, z: -6, block: 'minecraft:soul_sand' } };
  const said = (p: Panel, v: View): string => [...p.key(v).matchAll(/"text":"([^"]*)"/g)].map(m => m[1]).join('|');

  it('are off, and say where the bot is and how it is when they are on', () => {
    const v = view([...survival().messages, json(S2.TABLIST, { clear: true, players: { a: { name: 'Birch', bars: 4 } } })], { info }), position = new PositionCard(), card = new InfoCard(position);
    expect([position.box(v), card.box(v)]).toEqual([null, null]);
    v.switches.set('info', 1);
    expect(card.box(v)).toMatchObject({ x: 2, y: 2 });
    expect(said(card, v)).toBe('13/20 +4|15|15|The Nether, Soul Sand Valley|Facing north|light 7|(sky 7, block 3)|Diamond Pickaxe|61/1561|Looks at Soul Sand|12 63 -6');
    v.switches.set('position', 1);
    expect(said(position, v)).toBe('XYZ: 12.500 / 64.00000 / -3.200|Block: 12 64 -4|Chunk: 0 4 -1 |[12 0 12]|Facing: north (-Z) (-170.0 / 12.0)');
    // below the other one, with a gap
    expect(card.box(v)!.y).toBe(position.box(v)!.y + position.box(v)!.h + 2);
    // one GUI scale smaller than the rest, in whole pixels
    const large = position.box({ ...v, scale: 3 })!;
    expect(large.h).toBe(Math.ceil((4 * 9 * 2) / 3));
  });

  it('nothing is known yet: nothing is shown', () => {
    const v = view([]), position = new PositionCard();
    v.switches.set('info', 1); v.switches.set('position', 1);
    expect([position.box(v), new InfoCard(position).box(v)]).toEqual([null, null]);
  });

  it('turns the wire\'s angles into the game\'s', () => {
    const at = (yaw: number) => { const a = gameAngles(yaw, 0.5); return [Math.round(a.yaw), facing(a.yaw)[0], Math.round(a.pitch)]; };
    expect([0, Math.PI / 2, Math.PI, -Math.PI / 2].map(at)).toEqual([[180, 'north', -29], [90, 'west', -29], [0, 'south', -29], [-90, 'east', -29]]);
  });
});

describe('names over players', () => {
  const teams = (nametag?: string, more = {}) => view([
    json(S2.TEAMS, { clear: true, teams: { red: { prefix: '[R] ', color: 'red', suffix: { text: '!', color: 'gold' }, nametag, ...more }, blue: {} }, members: { Amber: 'red', Birch: 'red', Cedar: 'blue' } }),
    json(S2.SCORES, { clear: true, below: { Amber: 7 }, belowTitle: { text: 'wins', color: 'green' } }),
  ]);
  const text = (r: ReturnType<typeof tagName> | null) => r?.map(i => [i.text, i.style.color]);

  it('have the team\'s prefix, colour and suffix, and the score below', () => {
    const v = teams();
    expect([text(tagName(v, 'Amber')), text(tagName(v, 'Dune'))]).toEqual([[['[R] ', 0xff5555], ['Amber', 0xff5555], ['!', 0xffaa00]], [['Dune', null]]]);
    expect([text(tagScore(v, 'Amber')), text(tagScore(v, 'Dune'))?.[0]]).toEqual([[['7', null], [' ', null], ['wins', 0x55ff55]], ['0', null]]);
    expect(tagScore(view([]), 'Amber')).toBeNull();
  });

  it('are hidden as the team says', () => {
    // seen by one of the same team, of another, and of none
    const seen = (nametag?: string, more = {}, hidden = false) => ['Birch', 'Cedar', 'Dune'].map(bot => tagVisible(teams(nametag, more).state, 'Amber', bot, hidden));
    expect([seen(), seen('never'), seen('hideForOtherTeams'), seen('hideForOwnTeam')]).toEqual([[true, true, true], [false, false, false], [true, false, true], [false, true, true]]);
    expect([seen(undefined, {}, true), seen('hideForOtherTeams', { seeInvisible: true }, true)]).toEqual([[false, false, false], [true, false, false]]);
  });
});

describe('chat', () => {
  const chat = (n: number, at = 1000): Message => json(S2.CHAT, { clear: true, lines: Array.from({ length: n }, (_, i) => ({ text: `line${i}`, at })) });
  it('stands 40 above the edge (28 in 1.8.9), ten lines, and fades in the last second', () => {
    const v = view([chat(30)]), p = new ChatPanel();
    expect(p.box(v)).toEqual({ x: 0, y: 110, w: 332, h: 90 });
    expect(p.box({ ...v, version: 8 })!.y).toBe(122);
    expect([0, 180, 190, 200, 1e6].map(lineAlpha)).toEqual([1, 1, 0.25, 0, 0].map(a => expect.closeTo(a, 6)));
    v.tick = 1201;
    expect(p.box(v)).toBeNull();
  });

  it('says so when it is opened and there is nothing in it', () => {
    const v = view([]), p = new ChatPanel();
    expect([p.box(v), p.key(v)]).toEqual([null, '']);
    v.open.chat = true;
    expect([p.box(v), p.text(v).map(l => l.text)]).toEqual([{ x: 0, y: 191, w: 332, h: 9 }, ['No messages yet']]);
    const empty = p.key(v);
    feed(v.state, [chat(1)]);
    expect([p.text(v).map(l => l.text), p.key(v) === empty]).toEqual([['line0'], false]);
  });

  it('open: twenty lines, scrolls to the oldest and stays where it is read', () => {
    const v = view([chat(50)], { tick: 9000, open: { chat: true, players: false, screen: false } }), p = new ChatPanel();
    expect(p.text(v).map(l => l.text).at(-1)).toBe('line49');
    p.scroll(1000, v);
    expect([p.text(v)[0].text, p.text(v).length]).toEqual(['line0', 20]);
    p.scroll(-10, v);
    feed(v.state, [json(S2.CHAT, { lines: [{ text: 'new', at: 9000 }] })]);
    expect(p.text(v)[0].text).toBe('line10');
    v.open.chat = false;
    p.box(v);
    v.open.chat = true;
    expect(p.text(v).at(-1)!.text).toBe('new');
  });
});

describe('lines that come and go', () => {
  it('the held item\'s name shows for two seconds after a change', () => {
    const v = view(survival().messages), p = new HeldName();
    p.tick(v);
    expect(p.box(v)).toMatchObject({ y: 180 });
    expect(p.opacity()).toBe(1);
    for (let i = 0; i < 35; i++) { v.tick++; p.tick(v); }
    expect(p.opacity()).toBeCloseTo(0.5, 1);
    v.tick += 5;
    p.tick(v);
    expect(p.box(v)).toBeNull();
    feed(v.state, [json(S2.INVENTORY2, { held: 3 })]);
    v.tick++;
    p.tick(v);
    expect(p.box(v)).not.toBeNull();
  });

  it('the action bar for 60 ticks, titles by their own times', () => {
    const v = view([json(S2.ACTIONBAR, { text: 'abc', at: 1000 }), json(S2.TITLE, { title: 'ab', subtitle: 'abc', at: 1000, fadeIn: 10, stay: 20, fadeOut: 10 })]), a = new ActionBarLine(), t = new Titles();
    expect(a.box(v)).toEqual({ x: 203, y: 166, w: 21, h: 14 });
    v.tick = 1005;
    expect(t.opacity(v)).toBe(0.5);
    v.tick = 1035;
    expect(t.opacity(v)).toBe(0.5);
    v.tick = 1050;
    expect([t.box(v), a.opacity(v)]).toEqual([null, 0.5]);
    v.tick = 1060;
    expect(a.box(v)).toBeNull();
    // the open player list hides it, one that is switched off does not
    v.tick = 1015;
    feed(v.state, [json(S2.TABLIST, { clear: true, players: {} })]);
    v.open.players = true;
    expect(t.box(v)).toBeNull();
    v.switches.set('players', 0);
    expect(t.box(v)).not.toBeNull();
    v.tick = 1060;
    // a subtitle alone is not shown
    feed(v.state, [json(S2.TITLE, { subtitle: 'abc', at: 1060, fadeIn: 0, stay: 20, fadeOut: 10 })]);
    expect(t.box(v)).toBeNull();
  });
});

describe('screens', () => {
  const open = { chat: false, players: false, screen: true };
  it('a chest has its rows, then the inventory; the pointer finds a slot and its tooltip', () => {
    const v = view(SITUATIONS.openChest().messages, { open }), s = new ContainerScreen(), t = new Tooltip(s);
    // 176 × 222 in the middle: (125, 9)
    v.pointer = { x: 125 + 8 + 2 * 18 + 3, y: 9 + 18 + 3 };
    expect(s.hovered(v)?.it?.id).toBe('minecraft:diamond');
    expect(t.box(v)).toEqual({ x: 172, y: 6, w: 7 * 6 + 24, h: 32 });
    v.pointer = { x: 125 + 9, y: 9 + 139 + 58 + 1 }; // the first slot of the hotbar
    expect(s.hovered(v)?.it?.id).toBe('minecraft:netherite_sword');
    // (no language file here: names from the ids; "Mending" has only one level)
    expect(t.key(v)).toContain('Thorn\nSharpness V\nMending\nCurse of Vanishing\nFound in the old mine');
    v.pointer = { x: 2, y: 2 };
    expect([s.hovered(v), t.box(v)]).toEqual([null, null]);
  });

  it('a chest of three rows has three: its size on the wire counts the inventory too', () => {
    // 27 slots, then the 36 of the inventory: the last row of the inventory's 27, and the hotbar
    const v = view([json(S2.WINDOW, { clear: true, id: 1, kind: 'minecraft:generic_9x3', size: 63, slots: { 26: { id: 'minecraft:stone' }, 27: { id: 'minecraft:dirt' }, 62: { id: 'minecraft:torch' } } })], { open }), s = new ContainerScreen();
    expect(s.box(v)).toMatchObject({ y: 36 - 22, h: 168 + 26 }); // 176 × 168 in the middle: (125, 36)
    const at = (x: number, y: number): string | undefined => s.hovered({ ...v, pointer: { x: 125 + x + 4, y: 36 + y + 4 } })?.it?.id;
    expect([at(152, 54), at(8, 85), at(152, 143)]).toEqual(['minecraft:stone', 'minecraft:dirt', 'minecraft:torch']);
    // a donkey without a chest, and one with
    const columns = (size: number): number => {
      const w = view([json(S2.WINDOW, { clear: true, id: 1, kind: 'minecraft:horse', size })], { open });
      new ContainerScreen().draw(new Painter(bitmap(1, 1), 1), w);
      return (named(w, 'chest_slots')[0]?.[3] ?? 0) / 18;
    };
    expect([columns(38), columns(53)]).toEqual([0, 5]);
  });

  it('the inventory: 1.8.9 has no off hand and another place for crafting', () => {
    const v = view(survival().messages, { open }), s = new ContainerScreen(), x = 125, y = 37;
    v.pointer = { x: x + 78, y: y + 63 };
    expect(s.hovered(v)?.it?.id).toBe('minecraft:shield');
    const old = new ContainerScreen();
    expect(old.hovered({ ...v, version: 8 })).toBeNull();
    expect(old.hovered({ ...v, version: 8, pointer: { x: x + 145, y: y + 37 } })).toMatchObject({ x: x + 144, y: y + 36 });
  });

  it('trades: a list that scrolls, one at a time before 1.14, with tooltips', () => {
    const offers = Array.from({ length: 10 }, (_, i) => ({ buy: { id: 'minecraft:emerald', count: i + 1 }, ...(i === 1 ? { buy2: { id: 'minecraft:book' } } : {}), sell: { id: `minecraft:thing_${i}` }, ...(i === 2 ? { out: true } : {}) }));
    const v = view([json(S2.WINDOW, { clear: true, id: 4, kind: 'minecraft:merchant', size: 39, offers })], { open }), s = new ContainerScreen(), x = 75, y = 37;
    s.draw(new Painter(bitmap(1, 1), 1), v);
    expect(named(v, 'trade_arrow').map(d => d[0].endsWith('stock'))).toEqual([false, false, true, false, false, false, false]);
    v.pointer = { x: x + 5 + 70, y: y + 18 + 3 * 20 + 5 };
    expect(s.hovered(v)?.it?.id).toBe('minecraft:thing_3');
    const key = s.key(v);
    expect([s.scroll(2, v), s.hovered(v)?.it?.id, s.key(v) === key]).toEqual([true, 'minecraft:thing_5', false]);
    s.scroll(100, v);
    expect(s.hovered(v)?.it?.id).toBe('minecraft:thing_6');
    const old = { ...v, version: 8, pointer: { x: 125 + 121, y: 37 + 25 } };
    expect(new ContainerScreen().hovered(old)?.it?.id).toBe('minecraft:thing_0');
    // another villager begins at the top; a window without trades does not scroll
    feed(v.state, [json(S2.WINDOW, { clear: true, id: 5, kind: 'minecraft:merchant', size: 39, offers })]);
    expect(s.hovered(v)?.it?.id).toBe('minecraft:thing_3');
    feed(v.state, [json(S2.WINDOW, { clear: true, id: 6, kind: 'minecraft:hopper', size: 41 })]);
    expect(s.scroll(1, v)).toBe(false);
  });

  it('a crafter\'s result lies behind the inventory; a beacon shows its powers', () => {
    const v = view([json(S2.WINDOW, { clear: true, id: 1, kind: 'minecraft:crafter_3x3', size: 46, slots: { 45: { id: 'minecraft:torch' } }, props: { 4: 1, 9: 1 } })], { open, pointer: { x: 125 + 140, y: 37 + 40 } }), s = new ContainerScreen();
    expect(s.hovered(v)?.it?.id).toBe('minecraft:torch');
    s.draw(new Painter(bitmap(1, 1), 1), v);
    expect([named(v, 'disabled_slot'), named(v, 'powered_redstone').map(d => d[0])]).toEqual([[['container/crafter/disabled_slot', 125 + 43, 37 + 34]], ['container/crafter/powered_redstone']]);
    // two levels: speed is chosen, strength is not to be had
    feed(v.state, [json(S2.WINDOW, { clear: true, id: 2, kind: 'minecraft:beacon', size: 37, props: { 0: 2, 1: 1, 2: 0 } })]);
    v.sprites.drawn.length = 0;
    s.draw(new Painter(bitmap(1, 1), 1), v);
    expect(named(v, 'beacon/button').map(d => d[0].slice('container/beacon/button'.length))).toEqual(['_selected', '', '', '', '_disabled', '_disabled', '_disabled', '_disabled', '']);
  });

  describe('what came and went', () => {
    const bag = (slots: object, more: object = {}) => json(S2.INVENTORY2, { slots, ...more }), wheat = (count: number, more = {}): Item => ({ id: 'minecraft:wheat', count, ...more });
    const chest = (slots: object, more: object = {}) => json(S2.WINDOW, { slots, ...more }), opened = { clear: true, id: 1, kind: 'minecraft:generic_9x3', size: 63 };
    /** A screen, and what is marked after some messages and a tick. */
    const watch = (messages: Message[]) => {
      const v = view(messages, { open }), s = new ContainerScreen();
      s.tick(v);
      return { v, s, then: (list: Message[], ticks = 1) => { feed(v.state, list); v.tick += ticks; s.tick(v); return s.marks.list; } };
    };

    it('is marked for a good second, and only then is the screen drawn again', () => {
      const { v, s, then } = watch([bag({ 36: wheat(20), 37: { id: 'minecraft:stick' } }, { clear: true, held: 0 })]), still = s.key(v);
      expect(then([])).toEqual([]);
      expect(s.key(v)).toBe(still);
      expect(then([bag({ 36: wheat(36), 37: null })])).toEqual([[1036, 16], [1037, -1]]);
      const keys = new Set<string>();
      for (let i = 0; i < 100; i++) { keys.add(s.key(v)); v.tick++; s.tick(v); }
      expect([keys.size, s.marks.list]).toEqual([7, []]);
      // blue for more, orange for less, whatever else is there
      then([bag({ 36: wheat(20), 37: { id: 'minecraft:stick', count: 2 } })]);
      const [less, more] = [0, 1].map(i => colorAt(s, v, 125 + 8 + i * 18, 37 + 142 + 12));
      expect([(less >> 16 & 255) > (less & 255) + 80, (more & 255) > (more >> 16 & 255) + 80]).toEqual([true, true]);
    });

    it('stays when the clock is put right by a few ticks, and is not a stack of nothing', () => {
      const { v, s, then } = watch([bag({ 36: wheat(20) }, { clear: true, held: 0 })]);
      then([bag({ 36: wheat(36) })]);
      const key = s.key(v);
      expect(then([], -3)).toEqual([[1036, 16]]);
      expect(s.key(v)).toBe(key);
      expect(then([], -100)).toEqual([]);
      expect(then([bag({ 37: wheat(0) })])).toEqual([]);
      expect(then([bag({ 38: wheat(0) })])).toEqual([]);
    });

    it('counts together while it goes on, and all of another kind is new', () => {
      const { then } = watch([bag({ 36: wheat(20) }, { clear: true, held: 0 })]);
      then([bag({ 36: wheat(21) })]);
      expect(then([bag({ 36: wheat(23) })])).toEqual([[1036, 3]]);
      expect(then([bag({ 36: wheat(22) })])).toEqual([[1036, -1]]);
      expect(then([bag({ 36: { id: 'minecraft:bread', count: 5 } })])).toEqual([[1036, 5]]);
    });

    it('is not wear, a cooldown or a name that counts', () => {
      const pick = (damage: number, name: string): Item => ({ id: 'minecraft:diamond_pickaxe', damage, max: 1561, name });
      const { then } = watch([bag({ 36: pick(0, 'Digger [1]') }, { clear: true, held: 0 })]);
      expect(then([bag({ 36: pick(7, 'Digger [2]') }), json(S2.COOLDOWNS, { clear: true, items: { 'minecraft:diamond_pickaxe': { from: 1000, until: 1100 } } })])).toEqual([]);
      // before 1.13 the damage is the colour
      expect(watch([bag({ 36: { id: 'minecraft:wool', damage: 1 } }, { clear: true })]).then([bag({ 36: { id: 'minecraft:wool', damage: 2 } })])).toEqual([[1036, 1]]);
    });

    it('is not what a container has when it opens, however late that comes', () => {
      const { then } = watch([bag({ 36: wheat(64) }, { clear: true, held: 0 })]);
      expect(then([chest({}, opened)])).toEqual([]);
      expect(then([chest({ 0: wheat(5), 1: wheat(64) })])).toEqual([]);
      expect(then([bag({ 36: null }), chest({ 0: wheat(64), 2: wheat(5) })])).toEqual([[0, 59], [2, 5], [1036, -64]]);
      // another one
      expect(then([chest({ 0: wheat(1) }, { ...opened, id: 2 })])).toEqual([]);
      expect(then([json(S2.WINDOW, null)])).toEqual([]);
      // an empty one: the first thing in it is news when it came out of the inventory
      then([bag({ 36: wheat(64) }), chest({}, { ...opened, id: 3 })], 60);
      expect(then([bag({ 36: null }), chest({ 0: wheat(64) })])).toEqual([[0, 64], [1036, -64]]);
    });

    it('is nothing after another connection, a jump in time, or while nobody looked', () => {
      const { v, s, then } = watch([bag({ 36: wheat(1) }, { clear: true, held: 0 })]);
      expect(then([bag({ 36: wheat(2) }, { clear: true })])).toEqual([]);
      expect(then([bag({ 36: wheat(3) })], 5000)).toEqual([]);
      expect(then([bag({ 36: wheat(4) })], -3000)).toEqual([]);
      expect(then([bag({ 36: wheat(5) })])).toEqual([[1036, 1]]);
      v.open = { ...open, screen: false };
      expect(then([bag({ 36: wheat(6) })])).toEqual([]);
      v.open = open;
      expect(then([])).toEqual([]);
      v.state.reset();
      expect(then([])).toEqual([]);
      expect(then([bag({ 36: wheat(9) }, { clear: true })])).toEqual([]);
      expect(picture(s, v)).not.toBeNull();
    });
  });

  it('takes every window there is, and one it does not know', () => {
    const kinds = ['crafting', 'furnace', 'blast_furnace', 'smoker', 'generic_3x3', 'crafter_3x3', 'shulker_box', 'hopper', 'brewing_stand', 'anvil', 'enchantment', 'beacon', 'grindstone',
      'cartography_table', 'loom', 'stonecutter', 'smithing', 'merchant', 'generic_9x1', 'something_new', 'constructor', 'chest', 'villager', 'purple_shulker_box'];
    for (const kind of [...kinds.map(k => `minecraft:${k}`), 'EntityHorse']) {
      for (const version of [8, 12, 16, 26]) {
        const v = view([json(S2.WINDOW, { clear: true, id: 1, kind, title: { text: 'abc' }, size: 63, slots: { 0: { id: 'minecraft:stone' }, 2: { id: 'minecraft:stone' } }, props: { 0: 50, 1: 100, 2: 20, 3: 200 } })], { open, version });
        const s = new ContainerScreen();
        expect(picture(s, v), `${kind} ${version}`).not.toBeNull();
      }
    }
  });
});

describe('a server that sends too much', () => {
  it('every panel full of long text that changes in every tick stays far below a frame', () => {
    // (a packet holds 2 MB at most: texts longer than what is looked at, and lists longer than what is shown)
    const text = (n: number) => ({ text: 'x'.repeat(n), obfuscated: true, bold: true, underlined: true }), long = text(200_000), row = text(1000);
    const many = <T>(n: number, f: (i: number) => T) => Array.from({ length: n }, (_, i) => f(i));
    const v = view([
      status({ health: 1, maxHealth: 1024, absorption: 1000, xpLevel: 2 ** 31 - 1, vehicleHealth: 1e9, vehicleMaxHealth: 1e9 }),
      json(S2.SCORES, { clear: true, sidebar: { title: long, lines: many(1000, () => ({ text: row, score: row })) }, list: {} }),
      json(S2.TABLIST, { clear: true, header: long, footer: long, players: Object.fromEntries(many(1500, i => [String(i), { name: `p${i}`, display: row }])) }),
      json(S2.BOSSBARS, { clear: true, bars: Object.fromEntries(many(1500, i => [String(i), { title: row, progress: 5, at: i }])) }),
      json(S2.EFFECTS, { clear: true, effects: Object.fromEntries(many(300, i => [`minecraft:e${i}`, { until: 1100 }])) }),
      json(S2.TITLE, { title: long, subtitle: long, at: 1000, fadeIn: 0, stay: 1e9, fadeOut: 0 }), json(S2.ACTIONBAR, { text: long, at: 1000 }),
      json(S2.CHAT, { clear: true, lines: many(100, () => ({ text: text(20_000), at: 1000 })) }),
      json(S2.INVENTORY2, { clear: true, held: 0, slots: { 36: { id: 'minecraft:stone', count: 1e9, name: long, lore: many(1000, () => row) } } }),
    ], { open: { chat: true, players: true, screen: true }, pointer: { x: 125 + 9, y: 37 + 143 } });
    const screen = new ContainerScreen();
    const panels: Panel[] = [new Hotbar(), new StatusBars(), new EffectIcons(), new BossBarList(), new Sidebar(), new HeldName(), new ActionBarLine(), new Titles(), new ChatPanel(), new PlayerList(), screen, new Tooltip(screen)];
    const turn = () => { for (const p of panels) { p.tick?.(v); p.key(v); const b = picture(p, v); expect(!b || (b.width <= v.w && b.height <= v.h), p.name).toBe(true); } };
    const first = performance.now();
    turn(); // everything is laid out
    const start = performance.now();
    for (let i = 0; i < 5; i++) { v.tick = v.fonts.tick = 1001 + i; turn(); }
    const each = (performance.now() - start) / 5;
    console.log(`too much of everything: ${(start - first).toFixed(0)} ms once, ${each.toFixed(1)} ms per tick`);
    expect(each).toBeLessThan(100);
  });
});

describe('every situation', () => {
  it('draws in every version, on every size of screen, without touching a pixel outside', () => {
    for (const make of Object.values(SITUATIONS)) {
      for (const [version, w, h] of [[26, 427, 240], [16, 320, 240], [8, 640, 360], [12, 390, 844]] as const) {
        const sit = make(), v = view(sit.messages, { version, w, h, bottom: h, tick: sit.tick, open: { chat: true, players: true, screen: true }, pointer: { x: w / 2, y: h / 2 } });
        const screen = new ContainerScreen();
        for (const p of [new Hotbar(), new StatusBars(), new EffectIcons(), new BossBarList(), new Sidebar(), new HeldName(), new ActionBarLine(), new Titles(), new ChatPanel(), new PlayerList(), screen, new Tooltip(screen), new Crosshair()] as Panel[]) {
          p.tick?.(v);
          p.key(v);
          const b = p.box(v);
          if (b) expect([Number.isInteger(b.x), Number.isInteger(b.y), Number.isInteger(b.w), Number.isInteger(b.h)], p.name).toEqual([true, true, true, true]);
          picture(p, v);
        }
      }
    }
  });
});
