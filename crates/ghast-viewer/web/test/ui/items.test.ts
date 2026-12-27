/** Items: which model a stack has, how it is drawn into a slot, and that data is loaded once and when it is needed. */
import { describe, expect, it, vi } from 'vitest';
import type { AssetManifest, BlockTexture, BlocksFile } from '../../src/shared/data.js';
import type { EntitiesFile, PartTree } from '../../src/shared/entity-data.js';
import type { ItemNode, ItemsFile } from '../../src/shared/item-data.js';
import type { Item } from '../../src/shared/protocol2.js';
import { UiAssets, defaultSkin, uuidHash, type Loader } from '../../src/ui/assets.js';
import { ItemIcons, type ItemSource } from '../../src/ui/icons.js';
import { brewColor, itemEntry, resolveItem, type ItemPlace } from '../../src/ui/itemmodel.js';
import { itemName, tooltip } from '../../src/ui/itemname.js';
import { drawFigure, type FigureLook } from '../../src/ui/figure.js';
import { Painter, bitmap, pixels, type Bitmap } from '../../src/ui/raster.js';
import { moved, product, render, scaled, slab, treeQuads, turned, type Texels } from '../../src/ui/solid.js';
import { Fonts } from '../../src/ui/text.js';

const plain = (color: number, size = 16): Texels => ({ px: new Uint32Array(size * size).fill(color), w: size, h: size });
const texture = (name: string, more: Partial<BlockTexture> = {}): BlockTexture => ({ name, size: 16, at: 0, ...more });
const items = (nodes: Record<string, ItemNode>, more: Partial<ItemsFile> = {}): ItemsFile => ({
  textures: [texture('missing'), texture('item/a'), texture('item/b')], models: [{ flat: [0], front: true }, { flat: [1], front: true }, { flat: [1, 2], front: true }, { block: 1, display: 1 }],
  displays: [{}, { gui: [30, 225, 0, 0, 0, 0, 0.625, 0.625, 0.625] }], items: nodes, foil: ['star'], rarity: { dragon_egg: 3, elytra: 2, 'golden_apple:1': 3 }, wear: {}, potions: {}, effects: {}, ...more,
});
const GUI: ItemPlace = { context: 'gui' };
const models = (node: ItemNode, it: Partial<Item> = {}, place: Partial<ItemPlace> = {}) => resolveItem(items({ thing: node }), { id: 'minecraft:thing', ...it }, { ...GUI, ...place }).map(p => p.index);

describe('which model a stack has', () => {
  it('by its name, its item_model, or the id and metadata of old', () => {
    const f = items({ thing: 1, other: 2 });
    expect([itemEntry(f, { id: 'minecraft:thing' }), itemEntry(f, { id: 'minecraft:thing', model: 'minecraft:other' }), itemEntry(f, { id: 'minecraft:thing', model: 'pack:own' })]).toEqual(['thing', 'other', 'thing']);
    const old = items({ red: 1, any: 2 }, { ids: { 'dye:1': 'red', dye: 'any', '351:1': 'red' } });
    expect([{ id: 'minecraft:dye', damage: 1 }, { id: 'minecraft:dye', damage: 7 }, { id: '#351', damage: 1 }].map(i => itemEntry(old, i))).toEqual(['red', 'any', 'red']);
    // an old recording of a newer version names the icon itself; with that version's own data it does not count
    const mace = { id: 'minecraft:mace', drawn: '351:1' };
    expect([itemEntry(old, mace), itemEntry(items({ mace: 1 }), mace)]).toEqual(['red', 'mace']);
    expect(models(1)).toEqual([1]);
    expect(resolveItem(f, { id: 'minecraft:unknown' }, GUI).map(p => p.index)).toEqual([0]);
    expect(resolveItem(f, { id: 'minecraft:constructor' }, GUI).map(p => p.index)).toEqual([0]);
  });

  it('conditions, choices and ranges', () => {
    const broken: ItemNode = { type: 'condition', property: 'broken', on_true: 1, on_false: 2 };
    expect([models(broken, { damage: 9, max: 10 }), models(broken, { damage: 8, max: 10 }), models(broken)]).toEqual([[1], [2], [2]]);
    const place: ItemNode = { type: 'select', property: 'display_context', cases: [{ when: ['gui', 'ground'], model: 1 }], fallback: 2 };
    expect([models(place), models(place, {}, { context: 'head' })]).toEqual([[1], [2]]);
    const loaded: ItemNode = { type: 'select', property: 'charge_type', cases: [{ when: ['arrow'], model: 1 }, { when: ['rocket'], model: 2 }] };
    expect([models(loaded), models(loaded, { charged: 'minecraft:arrow' }), models(loaded, { charged: 'minecraft:firework_rocket' })]).toEqual([[0], [1], [2]]);
    const pull: ItemNode = { type: 'range_dispatch', property: 'use_duration', scale: 0.05, entries: [{ threshold: 0.65, model: 1 }, { threshold: 0.9, model: 2 }], fallback: 3 };
    expect([0, 13, 18].map(using => models(pull, {}, { using }))).toEqual([[3], [1], [2]]);
    const data: ItemNode = { type: 'range_dispatch', property: 'custom_model_data', entries: [{ threshold: 5, model: 1 }], fallback: 2 };
    expect([models(data, { cmd: 7 }), models(data, { cmd: { floats: [4] } }), models(data)]).toEqual([[1], [2], [2]]);
    expect(models({ type: 'composite', models: [1, 2, { type: 'empty' }] })).toEqual([1, 2]);
    // one that names itself for ever ends
    const loop: ItemNode = { type: 'composite', models: [] };
    loop.models.push(loop);
    expect(models(loop)).toEqual([]);
  });

  it('tints: the dye, the potion, the pack\'s own, else the default', () => {
    const node: ItemNode = { type: 'model', model: 1, tints: [{ type: 'dye', default: 0xa06540 }, { type: 'potion', default: 1 }, { type: 'custom_model_data', default: 2, index: 1 }, -1] };
    const tints = (it: Partial<Item>) => resolveItem(items({ thing: node }), { id: 'thing', ...it }, GUI)[0].tints;
    expect(tints({})).toEqual([0xa06540, 1, 2, 0xffffff]);
    expect(tints({ dye: 0x112233, potion: 0x445566, cmd: { colors: [0, 0x778899] } })).toEqual([0x112233, 0x445566, 0x778899, 0xffffff]);
  });

  it('a potion\'s colour comes from what it is of, unless it has its own', () => {
    const file = items({}, { potions: { swiftness: 0x33ebff, awkward: 5, 2: 0x7cafc6 }, potionFoil: true }), color = (it: Partial<Item>) => brewColor(file, { id: 'minecraft:potion', ...it });
    expect([color({ brew: 'minecraft:swiftness' }), color({ brew: 'minecraft:strong_swiftness' }), color({ brew: 'minecraft:swiftness', potion: 1 }), color({ damage: 8194 }), color({ brew: 'minecraft:water' })])
      .toEqual([0x33ebff, 0x33ebff, 1, 0x7cafc6, undefined]);
    const glitters = (it: Item) => icons(file).glitters(it);
    expect([{ id: 'minecraft:potion', brew: 'minecraft:swiftness' }, { id: 'minecraft:potion', brew: 'minecraft:awkward' }, { id: 'minecraft:tipped_arrow', brew: 'minecraft:swiftness' }, { id: 'minecraft:star' }, { id: 'minecraft:star', glint: false }].map(glitters))
      .toEqual([true, false, false, true, false]);
  });
});

const WHITE = 0xffffffff;
const cube = { from: [0, 0, 0], to: [16, 16, 16], faces: Object.fromEntries(['down', 'up', 'north', 'south', 'west', 'east'].map(d => [d, { uv: [0, 0, 16, 16], tex: 0 }])) };

function icons(file: ItemsFile, over: Partial<ItemSource> = {}): ItemIcons {
  const blocks = { textures: [texture('white')], models: [{ elements: [] }, { elements: [cube] }] } as unknown as BlocksFile;
  return new ItemIcons({
    items: () => file, blocks: () => blocks, entities: () => null, itemTexture: t => plain(t.name === 'item/b' ? 0x80ff0000 : 0xff00ff00), blockTexture: () => plain(WHITE),
    entityTexture: () => null, skin: () => null, glint: () => null, ...over,
  }, () => 26);
}
const draw = (i: ItemIcons, it: Item, scale = 2, tick = 0) => { const b = bitmap(16 * scale, 16 * scale); i.draw(new Painter(b, scale), it, 0, 0, 16, 16, tick); return pixels(b); };

describe('icons', () => {
  it('a block shows three sides: the upper one bright, the left one darker, the right one darkest', () => {
    const px = draw(icons(items({ block: 3 })), { id: 'minecraft:block' }, 4), at = (x: number, y: number) => px[y * 64 + x] & 255;
    expect([at(32, 14), at(18, 40), at(46, 40), px[0], px[63 * 64 + 63]]).toEqual([255, 166, 102, 0, 0]);
    // nothing shines through between the sides (the block's own edges slant past the corners of a larger square)
    let holes = 0;
    for (let y = 11; y < 53; y++) for (let x = 14; x < 50; x++) if (!(px[y * 64 + x] >>> 24)) holes++;
    expect(holes).toBe(0);
  });

  it('a flat item is its layers over each other, as bright as they are', () => {
    const px = draw(icons(items({ flat: 2 })), { id: 'minecraft:flat' });
    // half blue (0xAABBGGRR) over green
    expect(px.every(c => c === (px[0]))).toBe(true);
    expect([(px[0] >>> 16) & 255, (px[0] >>> 8) & 255, px[0] >>> 24]).toEqual([128, 127, 255]);
  });

  it('is made again when its texture was not there the first time', () => {
    let there = false;
    const i = icons(items({ flat: 1 }), { itemTexture: () => (there ? plain(0xff00ff00) : null) });
    expect(draw(i, { id: 'flat' })[0]).toBe(0);
    there = true;
    expect(draw(i, { id: 'flat' })[0]).toBe(0xff00ff00);
  });

  it('is kept: the same stack does not ask for its texture twice', () => {
    const itemTexture = vi.fn(() => plain(0xff00ff00)), i = icons(items({ flat: 1 }), { itemTexture });
    draw(i, { id: 'flat', count: 3 });
    draw(i, { id: 'flat', count: 4, name: 'other' });
    expect(itemTexture).toHaveBeenCalledTimes(1);
    i.arrived();
    draw(i, { id: 'flat' });
    expect(itemTexture).toHaveBeenCalledTimes(2);
  });

  it('a shield has the colours of its cloth, a plain one its own picture', () => {
    // (0xAABBGGRR; the cloth leaves the lower half free)
    const cloth = plain(WHITE, 64), names = ['shield_base', 'shield_base_nopattern', 'shield/base', 'shield/creeper'].map(n => `entity/${n}`);
    cloth.px.fill(0, 64 * 32);
    const plate = { name: 'plate', at: [8, 8, 0], cubes: [{ from: [-8, -8, 0], size: [16, 16, 1], uv: [0, 0] }] };
    const e = { trees: [{ size: [64, 64], parts: [plate] }], layers: { 'shield#main': 0 }, textures: names.map(name => ({ name, w: 64, h: 64 })), blocks: {}, entities: {} } as unknown as EntitiesFile;
    const entityTexture = vi.fn((i: number) => [plain(0xff808080, 64), plain(0xff204060, 64), cloth, cloth][i]);
    const colors = (it: Item): number[] => [...new Set(draw(icons(items({ shield: { type: 'special', special: { kind: 'shield' }, base: 1 } as unknown as ItemNode }), { entities: () => e, entityTexture }), it))].filter(c => c >>> 24);
    const bare = colors({ id: 'shield' }), blue = colors({ id: 'shield', banner: { base: 'blue', patterns: [] } }), creeper = colors({ id: 'shield', banner: { base: 'blue', patterns: [['minecraft:creeper', 'red']] } });
    const reddish = (cs: number[]) => cs.some(c => (c & 255) > 2 * ((c >>> 16) & 255)), bluish = (cs: number[]) => cs.some(c => ((c >>> 16) & 255) > 1.5 * (c & 255));
    expect([bare.length > 0, bluish(blue), reddish(blue), bluish(creeper), reddish(creeper)]).toEqual([true, true, false, false, true]);
  });

  it('the glint moves, and is only where the item is', () => {
    const glint = plain(0xff000000, 64);
    for (let k = 0; k < 64 * 64; k++) if (k % 64 < 32) glint.px[k] = WHITE;
    const i = icons(items({ star: 3, plain: 3 }), { glint: () => glint, blockTexture: () => plain(0xff404040) }), a = draw(i, { id: 'star' }, 4, 0), b = draw(i, { id: 'star' }, 4, 400);
    expect([i.animated({ id: 'star' }), i.animated({ id: 'plain' }), i.animated({ id: 'plain', glint: true })]).toEqual([true, false, true]);
    expect([a[0], Array.from(a).some((c, k) => c !== b[k])]).toEqual([0, true]);
    expect(Array.from(a).filter(c => c >>> 24).length).toBe(Array.from(draw(i, { id: 'plain' }, 4)).filter(c => c >>> 24).length);
  });
});

describe('models of parts', () => {
  it('a cube\'s sides take their places in the texture', () => {
    // each side of a 2 × 2 × 2 cube is one colour: 1 top, 2 bottom, 3 west, 4 north, 5 east, 6 south
    const px = new Uint32Array(8 * 4), put = (x: number, y: number, c: number) => { for (let j = 0; j < 2; j++) for (let i = 0; i < 2; i++) px[(y + j) * 8 + x + i] = 0xff000000 + c; };
    put(2, 0, 1); put(4, 0, 2); put(0, 2, 3); put(2, 2, 4); put(4, 2, 5); put(6, 2, 6);
    const tree: PartTree = { size: [8, 4], parts: [{ name: '', cubes: [{ uv: [0, 0], from: [-1, -1, -1], size: [2, 2, 2] }] }] };
    const seen = treeQuads(tree, { px, w: 8, h: 4 }).map(q => px[Math.floor(((q.uv[0][1] + q.uv[2][1]) / 2) * 4) * 8 + Math.floor(((q.uv[0][0] + q.uv[2][0]) / 2) * 8)] & 15);
    expect(seen).toEqual([1, 2, 4, 6, 3, 5]);
    // from the front (north looks at the viewer when the model is turned as the game does it): the sides hide each other
    const front = render(treeQuads(tree, { px, w: 8, h: 4 }, { cull: true }), scaled(-4, -4, -4), 16, 16, 'figure');
    expect(pixels(front)[8 * 16 + 8] & 15).toBeGreaterThan(0);
  });

  it('a hidden part takes its children with it; a pose moves one', () => {
    const c = [{ uv: [0, 0] as [number, number], from: [0, 0, 0] as const, size: [1, 1, 1] as const }] as unknown as PartTree['parts'][0]['cubes'];
    const tree: PartTree = { size: [8, 8], parts: [{ name: '' }, { name: 'body', parent: 0, hidden: true, cubes: c }, { name: 'arm', parent: 1, cubes: c }, { name: 'head', parent: 0, at: [0, 5, 0], cubes: c }] };
    expect(treeQuads(tree, plain(WHITE))).toHaveLength(6);
    expect(treeQuads(tree, plain(WHITE), { pose: { head: { at: [0, 9, 0] } } })[0].pos[0][1]).toBe(9);
  });
});

describe('things in hands', () => {
  it('a flat picture has an edge around every hole and faces outwards everywhere', () => {
    // a ring: 3 × 3 texels without the middle one
    const px = new Uint32Array(9).fill(WHITE);
    px[4] = 0;
    const quads = slab({ px, w: 3, h: 3 }, 0xffffff);
    expect(quads).toHaveLength(2 + 12 + 4);
    // closed: the areas of all sides, as vectors, add up to nothing, but for the hole both large sides have
    const sum = [0, 0, 0];
    for (const { pos: [a, b, c] } of quads) {
      const u = b.map((n, i) => n - a[i]), v = c.map((n, i) => n - b[i]);
      [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]].forEach((n, i) => { sum[i] += n; });
    }
    expect(sum.map(n => Math.abs(n) < 1e-9)).toEqual([true, true, true]);
    // from the front one sees through the hole; from the side only the edge, 1/16 block wide
    const seen = (turn: number) => pixels(render(quads, product(scaled(32), turned(1, turn), moved(-0.5, -0.5, -0.5)), 32, 32, 'side')), front = seen(0), side = seen(-Math.PI / 2);
    expect([front[0] >>> 24, front[16 * 32 + 16]]).toEqual([255, 0]);
    expect(Array.from(side.subarray(16 * 32, 17 * 32)).filter(c => c >>> 24)).toHaveLength(2);
  });

  const box = (x: number, y: number, w: number, h: number) => ({ uv: [0, 0] as const, from: [x, y, -2] as const, size: [w, h, 4] as const });
  const body = { size: [64, 64], parts: [
    { name: 'head', cubes: [box(-4, -8, 8, 8)] }, { name: 'body', cubes: [box(-4, 0, 8, 12)] },
    { name: 'right_arm', at: [-5, 2, 0], cubes: [box(-3, -2, 4, 12)] }, { name: 'left_arm', at: [5, 2, 0], cubes: [box(-1, -2, 4, 12)] },
  ] } as unknown as PartTree;
  const file = (more: object = {}) => ({
    trees: [body], textures: [], entities: { player: { models: { adult: { tree: 0 } }, extras: [{ kind: 'armor', models: { chestplate: { tree: 0 } } }] } }, equipment: { iron: { humanoid: [{ tex: 0 }] } }, ...more,
  }) as unknown as EntitiesFile;
  const source = (e: EntitiesFile, over: Partial<ItemSource> = {}): ItemSource => ({
    items: () => items({ thing: 1, plate: 1 }, { wear: { plate: ['chest', 'iron'] } } as unknown as Partial<ItemsFile>), blocks: () => null, entities: () => e, itemTexture: () => plain(0xff0000ff), blockTexture: () => null,
    entityTexture: () => null, skin: () => null, glint: () => null, ...over,
  });
  const look = (more: Partial<FigureLook> = {}): FigureLook => ({ slim: false, skin: plain(0xff00ff00, 64), worn: [null, null, null, null], held: [[], []], right: 0, down: 0, ...more });
  /** How many pixels of the left and the right half fulfil `is`. */
  const halves = (b: Bitmap | null, is: (c: number) => boolean) => { const px = pixels(b!), n = [0, 0]; px.forEach((c, i) => { if (c >>> 24 && is(c)) n[i % b!.width < b!.width / 2 ? 0 : 1]++; }); return n; };
  const red = (c: number) => (c & 255) > 60 && ((c >>> 8) & 255) === 0;

  it('the right hand is on the left of the picture: the figure looks at us', () => {
    const s = source(file()), i = new ItemIcons(s, () => 26), thing = { id: 'thing' }, seen = (held: FigureLook['held']) => halves(drawFigure(s, look({ held }), 49, 70, 2), red);
    const right = seen([i.inHand(thing, false, 0), []]), left = seen([[], i.inHand(thing, true, 0)]);
    // (without a transform of its own the item is a whole block wide and reaches over the middle)
    expect([right[0] > 5 * right[1], left[1] > 5 * left[0], right[0] > 500, left[1] > 500]).toEqual([true, true, true, true]);
    expect(seen([[], []])).toEqual([0, 0]);
  });

  it('a trim has the colours of its material, another one on armour of the same', () => {
    const trims = { patterns: { coast: { tex: { humanoid: 1 } } }, key: [0x808080], palettes: { iron: [0x0000ff], iron_darker: [0xff0000] }, darker: { iron: { iron: 'iron_darker' } } };
    const s = source(file({ trims }), { entityTexture: n => plain(n === 0 ? WHITE : 0xff808080, 64) });
    const colors = (it: Partial<Item>) => { const b = drawFigure(s, look({ worn: [null, null, { id: 'plate', ...it }, null] }), 49, 70, 2); return [red, (c: number) => (c >>> 16 & 255) > 60 && (c & 0xffff) === 0].map(is => halves(b, is).some(n => n > 50)); };
    expect(colors({})).toEqual([false, false]);
    expect(colors({ trim: { pattern: 'minecraft:coast', material: 'minecraft:iron' } })).toEqual([true, false]);
    expect(colors({ trim: { pattern: 'minecraft:coast', material: 'minecraft:unknown' } })).toEqual([false, false]);
    delete (trims.darker as Partial<typeof trims.darker>).iron;
    expect(colors({ trim: { pattern: 'minecraft:coast', material: 'minecraft:iron' } })).toEqual([false, true]);
  });
});

describe('names and tooltips', () => {
  const words: Record<string, string> = { 'item.minecraft.diamond_sword': 'Diamond Sword', 'enchantment.minecraft.sharpness': 'Sharpness', 'enchantment.level.5': 'V' };
  const about = (version = 26) => { const fonts = new Fonts(); fonts.set(new Map(), k => words[k]); return { fonts, icons: icons(items({})), version }; };
  it('the rarity the bot tells colours the name; the item\'s own title does not lean, a given name does', () => {
    const name = (it: Item) => { const [r] = itemName(about(), it); return [r.text, r.style.color, r.style.italic]; };
    expect(name({ id: 'minecraft:dragon_egg' })).toEqual(['Dragon Egg', 0xffffff, false]); // (a server made it common)
    expect(name({ id: 'minecraft:stick', title: 'Wand', rarity: 1 })).toEqual(['Wand', 0xffff55, false]);
    expect(name({ id: 'minecraft:stick', title: 'Wand', name: 'Twig', rarity: 9 })).toEqual(['Twig', 0xffffff, true]);
  });
  it('a tooltip tells effects, what a bundle holds and that it never wears; a quiet one says nothing', () => {
    const lines = (it: Partial<Item>) => tooltip(about(), { id: 'minecraft:thing', ...it }).slice(1).map(l => [l.map(r => r.text).join(''), l[0].style.color]);
    expect(lines({ effects: [['minecraft:speed', 1, 3600], ['minecraft:poison', 0, 20], ['minecraft:luck', 0, -1]] })).toEqual([['Speed II (03:00)', 0x5555ff], ['Poison', 0xff5555], ['Luck (\u221e)', 0x5555ff]]);
    expect(lines({ bundle: [{ id: 'minecraft:stick', count: 20 }, { id: 'minecraft:egg', rarity: 2 }], unbreakable: true })).toEqual([['Stick x 20', 0xffffff], ['Egg', 0x55ffff], ['Unbreakable', 0x5555ff]]);
    expect(tooltip(about(), { id: 'minecraft:thing', quiet: true, lore: ['a'] })).toEqual([]);
  });
  it('in old recordings the data knows the rarity, and an enchantment raises it', () => {
    const name = (it: Item) => { const [r] = itemName(about(), { ...it, old: true } as Item); return [r.text, r.style.color, r.style.italic]; };
    expect(name({ id: 'minecraft:diamond_sword' })).toEqual(['Diamond Sword', 0xffffff, false]);
    expect(name({ id: 'minecraft:diamond_sword', ench: [['minecraft:sharpness', 5]], name: 'Thorn' })).toEqual(['Thorn', 0x55ffff, true]);
    expect(name({ id: 'minecraft:dragon_egg' })).toEqual(['Dragon Egg', 0xff55ff, false]);
    expect(name({ id: 'minecraft:elytra', ench: [['minecraft:mending', 1]] })[1]).toBe(0xff55ff);
    expect(name({ id: 'minecraft:enchanted_book', ench: [['minecraft:mending', 1]] })[1]).toBe(0xffffff);
    // by metadata in the old versions, where an enchantment always makes rare
    const old = { ...about(8), icons: icons(items({ red: 1 }, { ids: { 'dye:4': 'red', '351:4': 'red' }, names: { 'dye:4': 'Lapis Lazuli', 'golden_apple:1': 'Enchanted Golden Apple' } })) };
    const said = (it: Item) => { const [r] = itemName(old, { ...it, old: true } as Item); return [r.text, r.style.color]; };
    expect([said({ id: 'minecraft:dye', damage: 4 }), said({ id: '#351', damage: 4 }), said({ id: 'minecraft:golden_apple', damage: 1 }), said({ id: 'minecraft:elytra', ench: [['x', 1]] })])
      .toEqual([['Lapis Lazuli', 0xffffff], ['Red', 0xffffff], ['Enchanted Golden Apple', 0xff55ff], ['Elytra', 0x55ffff]]);
  });
  it('a potion is called by what it is of', () => {
    const named = (version: number, it: Item) => itemName(about(version), it)[0].text;
    words['item.minecraft.splash_potion.effect.swiftness'] = 'Splash Potion of Swiftness';
    words['potion.effect.healing'] = 'Potion of Healing';
    expect([named(26, { id: 'minecraft:splash_potion', brew: 'minecraft:long_swiftness' }), named(12, { id: 'minecraft:potion', brew: 'minecraft:strong_healing' }), named(8, { id: 'minecraft:potion', damage: 16386 }), named(8, { id: 'minecraft:potion', damage: 0 }), named(26, { id: 'minecraft:potion' })])
      .toEqual(['Splash Potion of Swiftness', 'Potion of Healing', 'Splash Potion of Swiftness', 'Water Bottle', 'Potion']);
  });
  it('has a limit, whatever the lore is', () => {
    const lore = Array.from({ length: 5000 }, () => 'x'.repeat(5000)), t = tooltip(about(), { id: 'minecraft:diamond_sword', ench: [['minecraft:sharpness', 5]], lore });
    expect(t.length).toBe(60);
    expect(t[1][0].text).toBe('Sharpness V');
    expect(Math.max(...t.map(l => l.reduce((n, r) => n + r.text.length, 0)))).toBeLessThanOrEqual(512);
  });
});

describe('assets', () => {
  const manifest = { files: { gui: 'g.json', guiHud: 'h.png', font: 'f.json', fontImage: 'f.png', lang: 'l.json', items: 'i.json', itemPack: 'i.bin' } } as unknown as AssetManifest;
  function loader(): Loader & { asked: string[] } {
    const asked: string[] = [], json: Record<string, unknown> = { 'v2/g.json': { sprites: { 'hud/hotbar': { x: 0, y: 0, w: 1, h: 1 } }, images: {} }, 'v2/f.json': { w: 1, h: 1, fonts: { default: { spaces: {}, sets: [] } } }, 'v2/l.json': { a: 'b' }, 'v2/i.json': items({}) };
    return {
      asked, fallback: () => null, png: async () => bitmap(64, 64),
      bytes: async (url) => { asked.push(url); if (url in json) return new TextEncoder().encode(JSON.stringify(json[url])).buffer as ArrayBuffer; if (url.endsWith('.bin')) return new ArrayBuffer(4 * 341 * 4); return new ArrayBuffer(8); },
    };
  }

  it('loads each file once, when it is asked for', async () => {
    const l = loader(), came: string[] = [], a = new UiAssets(manifest.files, 'v2/', l, w => came.push(w));
    expect([a.sprites(), a.sprites(), a.lang()]).toEqual([null, null, null]);
    expect(l.asked).toEqual(['v2/g.json', 'v2/h.png', 'v2/l.json']);
    await vi.waitFor(() => expect(a.sprites()?.has('hud/hotbar')).toBe(true));
    expect([a.lang(), came.filter(c => c === 'gui').length, l.asked.length]).toEqual([{ a: 'b' }, 2, 3]);
    // a file this version does not have is not asked for
    expect([a.entities(), a.blocks(), l.asked.length]).toEqual([null, null, 3]);
  });

  it('says nothing more once another version is there', async () => {
    const l = loader(), came: string[] = [], a = new UiAssets(manifest.files, 'v2/', l, w => came.push(w));
    a.lang();
    a.dispose();
    await new Promise(r => setTimeout(r, 5));
    expect(came).toEqual([]);
  });

  it('asks again for what did not come, after pauses that grow, and says so once', async () => {
    vi.useFakeTimers();
    const said = vi.spyOn(console, 'warn').mockImplementation(() => undefined);
    try {
      const l = loader(), { bytes } = l, came: string[] = [], a = new UiAssets(manifest.files, 'v2/', l, w => came.push(w));
      let broken = true;
      l.bytes = async (url) => { const data = await bytes(url); if (broken) throw new Error('offline'); return data; };
      /** Everything is asked for in every picture. */
      const pictures = async (ms: number): Promise<number> => { for (let t = 0; t < ms; t += 100) { a.lang(); a.itemTexture({ name: 'x', size: 16, at: 0 }, 0); await vi.advanceTimersByTimeAsync(100); } return l.asked.length; };
      expect(await pictures(2900)).toBe(2);
      expect(await pictures(60_000)).toBeLessThanOrEqual(2 * 5);
      expect(l.asked.length).toBeGreaterThan(2 * 3);
      expect(await pictures(3_600_000)).toBeLessThan(2 * 25);
      expect(said).toHaveBeenCalledTimes(2);
      broken = false;
      came.length = 0;
      await pictures(300_000);
      expect([a.lang(), a.itemTexture({ name: 'x', size: 16, at: 0 }, 0)?.w, came.includes('font'), came.includes('item')]).toEqual([{ a: 'b' }, 16, true, true]);
      // what this version does not have never comes
      const none = new UiAssets({ ...manifest.files, itemPack: undefined } as unknown as AssetManifest['files'], 'v2/', l, () => undefined), before = l.asked.length;
      for (let i = 0; i < 100; i++) { none.itemTexture({ name: 'x', size: 16, at: 0 }, 0); await vi.advanceTimersByTimeAsync(1000); }
      expect(l.asked.length).toBe(before);
    } finally { vi.useRealTimers(); said.mockRestore(); }
  });

  it('keeps the skins that are shown, and lets old ones go', async () => {
    const l = loader(), a = new UiAssets(manifest.files, 'v2/', l, () => undefined), path = (i: number): string => `skins/${i.toString(16)}.png`;
    for (let i = 0; i < 1000; i++) { a.skin(path(i)); a.skin(path(0)); if (i % 50 === 0) await new Promise(r => setTimeout(r)); }
    await vi.waitFor(() => expect(a.skin(path(999))).not.toBeNull());
    expect(l.asked).toHaveLength(1000);
    expect([a.skin(path(0))?.w, a.skin(path(900))?.w, l.asked.length]).toEqual([64, 64, 1000]);
    a.skin(path(1)); // long gone: it is fetched again
    expect(l.asked).toHaveLength(1001);
  });

  it('a skin is only fetched from where skins are served', async () => {
    const l = loader(), a = new UiAssets(manifest.files, 'v2/', l, () => undefined);
    for (const path of ['https://example.com/x.png', '../secret.png', 'skins/../v2/x.png', '//example.com/skins/ab.png', 'skins/AB.svg', '']) expect(a.skin(path)).toBeNull();
    expect(l.asked).toEqual([]);
    a.skin('skins/00ff12.png');
    expect(l.asked).toEqual(['skins/00ff12.png']);
    await vi.waitFor(() => expect(a.skin('skins/00ff12.png')?.w).toBe(64));
  });

  it('the default skin goes by the player\'s id', () => {
    expect([uuidHash('00000000-0000-0000-0000-000000000000'), uuidHash('00000000-0000-0000-0000-000000000013'), uuidHash('not an id')]).toEqual([0, 1, null]);
    // (alex is 0 and 9, steve 6 and 15; the last digits count alone when the rest is nothing)
    const skin = (last: number, modern: boolean) => { const s = defaultSkin(`00000000-0000-0000-0000-0000000000${last.toString(16).padStart(2, '0')}`, modern); return `${s.name} ${s.slim}`; };
    expect([skin(0, true), skin(6, true), skin(15, true)]).toEqual(['entity/player/slim/alex true', 'entity/player/slim/steve true', 'entity/player/wide/steve false']);
    expect([skin(0, false), skin(7, false)]).toEqual(['entity/steve false', 'entity/alex true']);
    expect([defaultSkin('', true), defaultSkin('', false)]).toEqual([{ name: 'entity/player/wide/steve', slim: false }, { name: 'entity/steve', slim: false }]);
    expect(uuidHash('ffffffff-0000-0000-0000-000000000000')).toBe(17);
  });
});
