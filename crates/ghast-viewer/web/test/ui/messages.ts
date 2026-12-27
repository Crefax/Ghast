/**
 * Messages about the bot as a server would send them, for a few situations: what the tests and a fixture page feed the
 * panels with. Everything in it is made up.
 */
import { Reader, Writer } from '../../src/shared/protocol.js';
import { S2, type ChatLine, type Item, type Status, type TabPlayer } from '../../src/shared/protocol2.js';
import type { PanelState } from '../../src/ui/state.js';

export type Message = [type: number, body: Uint8Array];

export const json = (type: number, v: unknown): Message => [type, new TextEncoder().encode(JSON.stringify(v))];

export function status(s: Partial<Status> = {}): Message {
  const a: Status = {
    health: 20, maxHealth: 20, absorption: 0, food: 20, saturation: 5, xpLevel: 0, xpProgress: 0, armour: 0, air: 300, maxAir: 300, frozen: 0,
    gameMode: 0, hardcore: false, vehicleHealth: 0, vehicleMaxHealth: 0, jump: -1, ...s,
  };
  const w = new Writer(), at = w.begin(S2.STATUS), air = (n: number) => n & 0xffff;
  w.f32(a.health).f32(a.maxHealth).f32(a.absorption).u8(a.food).f32(a.saturation).i32(a.xpLevel).f32(a.xpProgress).u8(a.armour).u16(air(a.air)).u16(air(a.maxAir)).u16(a.frozen);
  w.u8(a.gameMode).u8(a.hardcore ? 1 : 0).f32(a.vehicleHealth).f32(a.vehicleMaxHealth).f32(a.jump);
  w.end(at);
  return [S2.STATUS, w.done().slice(5)];
}

export function feed(state: PanelState, messages: Message[]): void {
  for (const [type, body] of messages) if (!state.handle(type, new Reader(body))) throw new Error(`message ${type} was not taken`);
}

/** A situation: the version it is of, the tick it is looked at in, and what came before. */
export interface Situation { game: string; account: string; tick: number; messages: Message[] }

const uuid = (n: number): string => `00000000-0000-4000-8000-${String(n).padStart(12, '0')}`;
const NAMES = 'Amber Birch Cedar Dune Ember Fern Gale Hazel Iris Jade Kelp Lark Moss Nettle Olive Pine Quill Reed Sage Thorn Umber Vale Wren Yarrow Zinnia'.split(' ');
const name = (i: number): string => `${NAMES[i % NAMES.length]}${i >= NAMES.length ? `_${Math.floor(i / NAMES.length)}${i % 7}` : ''}`;
const line = (text: ChatLine['text'], at: number): ChatLine => ({ text, at });

/** A minigame lobby: 60 players in teams, sidebar, boss bars, coloured names, a title, talk. */
export function lobby(): Situation {
  const players: Record<string, TabPlayer> = {}, members: Record<string, string> = {}, list: Record<string, number> = {};
  for (let i = 0; i < 60; i++) {
    const n = name(i);
    players[uuid(i)] = { name: n, bars: [5, 5, 5, 4, 4, 3, 2, 1, 0][i % 9], ...(i === 9 ? { mode: 3 } : {}), ...(i === 4 ? { order: 5 } : {}) };
    members[n] = i < 4 ? 'a_staff' : i < 14 ? 'b_red' : i < 24 ? 'c_blue' : 'd_none';
    list[n] = (i * 37) % 250;
  }
  return {
    game: '26.4.1', account: 'Birch', tick: 1000,
    messages: [
      status({ health: 20, food: 20, gameMode: 2 }),
      json(S2.INVENTORY2, { clear: true, held: 4, slots: { 36: { id: 'minecraft:compass', name: { text: 'Game Menu', color: 'green', italic: false } }, 40: { id: 'minecraft:player_head' }, 44: { id: 'minecraft:red_bed' } } }),
      json(S2.TABLIST, {
        clear: true, players,
        header: { text: '', extra: [{ text: 'EXAMPLE NETWORK', color: 'gold', bold: true }, '\n', { text: 'Bed Wars Lobby', color: '#55ddff' }] },
        footer: ['\n', { text: 'Players: ', color: 'gray' }, { text: '60', color: 'white' }, { text: '  Ping: ', color: 'gray' }, { text: '34', color: 'green' }],
      }),
      json(S2.TEAMS, {
        clear: true, members,
        teams: {
          a_staff: { prefix: { text: '[MOD] ', color: 'dark_green', bold: true }, color: 'green' }, b_red: { prefix: { text: 'R ', color: 'red', bold: true }, color: 'red' },
          c_blue: { prefix: { text: 'B ', color: 'blue', bold: true }, color: 'blue', suffix: { text: ' \u2714', color: 'aqua' } }, d_none: { color: 'gray' },
        },
      }),
      json(S2.SCORES, {
        clear: true, list,
        sidebar: {
          title: { text: 'BED WARS', color: 'yellow', bold: true },
          lines: [
            { text: { text: '12/27/26  ', color: 'gray', extra: [{ text: 'm12A', color: 'dark_gray' }] } }, { text: '' }, { text: ['Map: ', { text: 'Lighthouse', color: 'green' }] },
            { text: ['Players: ', { text: '7/16', color: 'green' }] }, { text: ' ' }, { text: ['Starting in ', { text: '12s', color: 'green' }] }, { text: '  ' },
            { text: ['Mode: ', { text: 'Fours', color: 'green' }] }, { text: 'Kills', score: '3' }, { text: 'Beds', score: { text: '1', color: 'aqua' } }, { text: { text: 'www.example.net', color: 'yellow' } },
          ],
        },
      }),
      json(S2.BOSSBARS, {
        clear: true, bars: {
          [uuid(900)]: { title: { text: 'Playing on ', extra: [{ text: 'EXAMPLE.NET', color: 'yellow', bold: true }] }, progress: 1, color: 'pink', at: 10 },
          [uuid(901)]: { title: { translate: 'event.minecraft.raid', fallback: 'Raid' }, progress: 0.42, color: 'red', notches: 10, at: 20 },
        },
      }),
      json(S2.TITLE, { title: { text: 'BED WARS', color: 'gold', bold: true }, subtitle: { text: 'Protect your bed', color: 'gray' }, at: 960, fadeIn: 10, stay: 70, fadeOut: 20 }),
      json(S2.ACTIONBAR, { text: [{ text: 'Coins: ', color: 'yellow' }, '1,240'], at: 985 }),
      json(S2.CHAT, {
        clear: true, lines: [
          line({ text: 'Amber', color: 'green', extra: [{ text: ' joined the lobby!', color: 'gold' }] }, 700),
          line({ translate: 'chat.type.text', with: [{ text: 'Cedar', color: 'red' }, 'good luck everyone, may the best team win this time around \u2764'] }, 812),
          line({ text: '', extra: [{ text: '[MOD] ', color: 'dark_green' }, { text: 'Birch', color: 'green' }, ': ', { text: 'https://example.net/rules', color: 'aqua', underlined: true }] }, 940),
          line({ text: 'g', color: '#ff0000', extra: ['radient'.split('').map((c, i) => ({ text: c, color: `#ff${(i * 32).toString(16).padStart(2, '0')}00` }))].flat() }, 960),
          line({ text: 'secret ', extra: [{ text: 'letters', obfuscated: true }, ' ', { text: 'gone', strikethrough: true }, ' ', { text: 'leaning', italic: true }] }, 990),
        ],
      }),
    ],
  };
}

const item = (id: string, more: Partial<Item> = {}): Item => ({ id: `minecraft:${id}`, ...more });

/** Survival: wounded, poisoned, with absorption, armour, effects and something in the off hand. */
export function survival(): Situation {
  return {
    game: '26.4.1', account: 'Birch', tick: 5000,
    messages: [
      status({ health: 13, absorption: 4, food: 15, saturation: 2, xpLevel: 27, xpProgress: 0.63, armour: 15, air: 190 }),
      json(S2.INVENTORY2, {
        clear: true, held: 1, slots: {
          5: item('diamond_helmet', { damage: 40, max: 363 }), 6: item('iron_chestplate', { damage: 100, max: 240 }), 8: item('leather_boots', { dye: 0x3355cc, max: 65 }),
          9: item('cobblestone', { count: 64 }), 10: item('oak_log', { count: 23 }), 11: item('glass', { count: 12 }), 13: item('oak_stairs', { count: 40 }), 17: item('chest', { count: 3 }),
          20: item('enchanted_book', { ench: [['minecraft:mending', 1]], glint: true }), 26: item('white_banner', { banner: { patterns: [['minecraft:stripe_top', 'red'], ['minecraft:creeper', 'black']] } }),
          36: item('netherite_sword', { damage: 700, max: 2031, glint: true, ench: [['minecraft:sharpness', 5], ['minecraft:mending', 1], ['minecraft:vanishing_curse', 1]], name: { text: 'Thorn' }, lore: [{ text: 'Found in the old mine' }] }),
          37: item('diamond_pickaxe', { damage: 1500, max: 1561, glint: true, ench: [['minecraft:efficiency', 5], ['minecraft:unbreaking', 3]] }), 38: item('bow', { damage: 3, max: 384 }), 39: item('cooked_beef', { count: 32 }),
          40: item('water_bucket'), 41: item('torch', { count: 64 }), 42: item('ender_pearl', { count: 11 }), 43: item('grass_block', { count: 5 }), 44: item('potion', { potion: 0xff5555 }),
          45: item('shield', { damage: 50, max: 336 }),
        },
      }),
      json(S2.EFFECTS, {
        clear: true, effects: {
          'minecraft:speed': { amp: 1, until: 6805 }, 'minecraft:poison': { until: 5150 }, 'minecraft:absorption': { until: 7300 }, 'minecraft:haste': { amp: 1, until: 5230, ambient: true },
          'minecraft:night_vision': {}, 'minecraft:glowing': { until: 5400, hidden: true },
        },
      }),
      json(S2.COOLDOWNS, { clear: true, items: { 'minecraft:ender_pearl': { from: 4992, until: 5012 } } }),
      json(S2.CHAT, { clear: true, lines: [line({ translate: 'multiplayer.player.joined', with: ['Hazel'], color: 'yellow' }, 4990)] }),
    ],
  };
}

/** A double chest is open, a stack is on the bot's pointer. */
export function openChest(): Situation {
  const s = survival(), slots: Record<string, Item> = {};
  const things = ['stone', 'diamond', 'emerald_block', 'iron_ingot', 'spruce_planks', 'tnt', 'crafting_table', 'bookshelf', 'golden_apple', 'arrow', 'stone_slab', 'oak_fence', 'red_wool', 'ice', 'lever', 'rail', 'shulker_box', 'anvil'];
  things.forEach((id, i) => { slots[i * 2 + (i > 8 ? 9 : 0)] = item(id, { count: 1 + ((i * 13) % 64) }); });
  for (let i = 0; i < 9; i++) slots[54 + 27 + i] = JSON.parse(new TextDecoder().decode(s.messages[1][1])).slots[36 + i];
  return { ...s, messages: [...s.messages, json(S2.WINDOW, { clear: true, id: 3, kind: 'minecraft:generic_9x6', title: { translate: 'container.chestDouble' }, size: 90, slots })] };
}

/** A villager's trades. */
export function trades(): Situation {
  const s = survival(), offers = [
    { buy: item('emerald', { count: 13 }), buy2: item('book'), sell: item('enchanted_book', { ench: [['minecraft:mending', 1]] }) }, { buy: item('paper', { count: 24 }), sell: item('emerald') },
    { buy: item('emerald', { count: 9 }), sell: item('bookshelf') }, { buy: item('emerald'), sell: item('lantern'), out: true }, { buy: item('emerald'), sell: item('glass', { count: 4 }) },
    { buy: item('ink_sac', { count: 5 }), sell: item('emerald') }, { buy: item('emerald', { count: 5 }), sell: item('clock') }, { buy: item('emerald', { count: 4 }), sell: item('compass') }, { buy: item('emerald', { count: 20 }), sell: item('name_tag') },
  ];
  return { ...s, messages: [...s.messages, json(S2.WINDOW, { clear: true, id: 9, kind: 'minecraft:merchant', title: { translate: 'entity.minecraft.villager.librarian' }, size: 39, slots: {}, offers })] };
}

/** 1.8.9: section signs, numeric ids of old, one boss bar, a horse. */
export function legacy(): Situation {
  const players: Record<string, TabPlayer> = {};
  for (let i = 0; i < 23; i++) players[uuid(i)] = { name: name(i), bars: 5 - (i % 6) };
  return {
    game: '1.8.9', account: 'Birch', tick: 3000,
    messages: [
      status({ health: 7, food: 9, xpLevel: 5, xpProgress: 0.2, armour: 9, hardcore: true }),
      json(S2.INVENTORY2, { clear: true, held: 0, slots: { 36: item('diamond_sword', { damage: 800, max: 1561 }), 37: item('dye', { damage: 4, count: 9 }), 38: item('stone', { damage: 5, count: 64 }), 44: item('golden_apple', { damage: 1, count: 2, glint: true }) } }),
      json(S2.TABLIST, { clear: true, players, header: '\u00a76\u00a7lExample\u00a7r\n\u00a77Survival', footer: '\u00a7awww.example.net' }),
      json(S2.TEAMS, { clear: true, teams: { vip: { prefix: '\u00a7a[VIP] ' } }, members: { Amber: 'vip', Dune: 'vip' } }),
      json(S2.SCORES, { clear: true, sidebar: { title: '\u00a7e\u00a7lSURVIVAL', lines: [{ text: '\u00a7fMoney: \u00a7a$1,250', score: '4' }, { text: '\u00a7fIsland: \u00a7b12', score: '3' }, { text: '\u00a71', score: '2' }, { text: '\u00a7ewww.example.net', score: '1' }] } }),
      json(S2.BOSSBARS, { clear: true, bars: { [uuid(1)]: { title: '\u00a7dEnder Dragon', progress: 0.7, at: 1 } } }),
      json(S2.CHAT, { clear: true, lines: [line('\u00a77[\u00a7aVIP\u00a77] Amber\u00a7f: selling 64 \u00a7l\u00a7bdiamonds', 2950), line({ text: '<Dune> ', extra: [{ text: 'hi', color: 'yellow' }] }, 2990)] }),
    ],
  };
}

export const SITUATIONS: Record<string, () => Situation> = { lobby, survival, openChest, trades, legacy };
