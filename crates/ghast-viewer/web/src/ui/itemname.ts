/** What a stack is called and what its tooltip says. */
import type { Item } from '../shared/protocol2.js';
import { PLAIN, bare, type Run, type Style } from './components.js';
import type { View } from './gui.js';
import { roman, titleCase } from './itemtext.js';
import { GOOD, timeLeft } from './panels/top.js';
import type { OldStack } from './state.js';

/** What the texts are made with. */
export type ItemText = Pick<View, 'fonts' | 'icons' | 'version'>;

/** Whether two stacks have the same name over the hotbar. */
export function itemKey(it: Item): string { return `${it.id}|${it.max ? '' : it.damage ?? ''}|${it.brew ?? ''}|${JSON.stringify(it.name ?? it.title ?? '')}`; }

/**
 * What a stack counts as: the same text for all that is the same thing, however worn it is. A given name tells things
 * apart that a server made of one item, but not on tools: there it often counts what the tool has done.
 */
export function kindOf(it: Item): string {
  if (it.max || it.unbreakable || it.ench) return it.id;
  const name = it.name ?? it.title;
  return `${it.id}|${it.damage || ''}|${it.brew ?? ''}|${name === undefined ? '' : JSON.stringify(name)}`;
}

const WHITE = 0xffffff, YELLOW = 0xffff55, AQUA = 0x55ffff, PURPLE = 0xff55ff, GRAY = 0xaaaaaa, RED = 0xff5555, BLUE = 0x5555ff;
const RARITY = [WHITE, YELLOW, AQUA, PURPLE];

const words = (s: string): string[] => s.split(' ');
/** 0 common .. 3 epic, as the bot tells it. For an old recording: an enchantment raises it, but not the ones a book only keeps. */
function rarity(v: ItemText, it: Item): number {
  if (!(it as OldStack).old) return it.rarity ?? 0;
  const own = v.icons.rarity(it);
  if (!it.ench?.length || bare(it.id) === 'enchanted_book') return own;
  return v.version < 13 || own < 2 ? 2 : 3;
}

/** What 1.8.9's potions are of, by the low four bits of the metadata. */
const OLD_BREWS = ['', 'Regeneration', 'Swiftness', 'Fire Resistance', 'Poison', 'Healing', 'Night Vision', '', 'Weakness', 'Strength', 'Slowness', 'Leaping', 'Harming', 'Water Breathing', 'Invisibility', ''];

/** `Potion of Swiftness`, `Arrow of Slowness`; undefined: it is not brewed. */
function brewName(v: ItemText, id: string, it: Item): string | undefined {
  if (it.brew !== undefined) {
    const of = bare(it.brew).replace(/^(long|strong)_/, ''), { lang } = v.fonts;
    return lang(`item.minecraft.${id}.effect.${of}`) ?? lang(`${id}.effect.${of}`);
  }
  if (id !== 'potion' || v.version >= 9) return undefined;
  const meta = it.damage ?? 0, of = OLD_BREWS[meta & 15];
  return of ? `${meta & 0x4000 ? 'Splash ' : ''}Potion of ${of}` : meta ? undefined : 'Water Bottle';
}

/** The game's own name of an item. */
export function kindName(v: ItemText, it: Item): string {
  const id = bare(it.id), { lang } = v.fonts, brewed = brewName(v, id, it);
  if (brewed !== undefined) return brewed;
  if (v.version >= 13) return lang(`item.minecraft.${id}`) ?? lang(`block.minecraft.${id}`) ?? titleCase(id);
  return v.icons.name(it) ?? (id.startsWith('#') ? `Item ${id}` : titleCase(id));
}

/** Its name in the colour of its rarity; in italics when it was given one. */
export function itemName(v: ItemText, it: Item): Run[] {
  const style: Style = { ...PLAIN, color: RARITY[rarity(v, it)] ?? WHITE, italic: it.name !== undefined }, text = it.name ?? it.title;
  return text === undefined ? [{ text: kindName(v, it), style }] : v.fonts.runs(text, style, 1024);
}

/** What all stacks of one {@link kindOf} are called, as plain text. */
export function kindLabel(v: ItemText, it: Item): string {
  return it.max || it.unbreakable || it.ench ? kindName(v, it) : itemName(v, it).map(r => r.text).join('');
}

/** Enchantments without a level number, because there is only one. */
const ONE_LEVEL = new Set(words('aqua_affinity binding_curse channeling flame infinity mending multishot silk_touch vanishing_curse'));

/** Names the ids do not tell; before 1.13 the language file has these texts under other keys. */
const OLD_NAMES: Record<string, string> = {
  vanishing_curse: 'Curse of Vanishing', binding_curse: 'Curse of Binding', sweeping: 'Sweeping Edge', luck_of_the_sea: 'Luck of the Sea',
  bane_of_arthropods: 'Bane of Arthropods',
};

function enchantment(v: ItemText, id: string, level: number): Run {
  const key = bare(id), text = (s: string, curse = false): Run => ({ text: s, style: { ...PLAIN, color: curse ? RED : GRAY } });
  if (!/^[a-z0-9_.:/-]+$/.test(key)) return text(`Enchantment ${key} ${roman(level)}`);
  const name = v.fonts.lang(`enchantment.minecraft.${key}`) ?? (Object.hasOwn(OLD_NAMES, key) ? OLD_NAMES[key] : titleCase(key));
  const number = v.fonts.lang(`enchantment.level.${level}`) ?? roman(level);
  return text(level === 1 && ONE_LEVEL.has(key) ? name : `${name} ${number}`, key.endsWith('_curse'));
}

/** `Speed II (3:00)`: good ones blue, bad ones red. */
function effect(v: ItemText, [name, amplifier, ticks]: NonNullable<Item['effects']>[number]): Run {
  const id = bare(name), called = v.fonts.lang(`effect.minecraft.${id}`) ?? titleCase(id), power = amplifier > 0 ? ` ${v.fonts.lang(`potion.potency.${amplifier}`) ?? roman(amplifier + 1)}` : '';
  const time = ticks < 0 ? Infinity : ticks;
  return { text: `${called}${power}${time > 20 ? ` (${timeLeft(time, v)})` : ''}`, style: { ...PLAIN, color: GOOD.has(id) ? BLUE : RED } };
}

/** At most so many lines of a tooltip, and characters in one. */
const LINES = 60, CHARS = 512;

/** The lines of a stack's tooltip; none when the server says it has none. */
export function tooltip(v: ItemText, it: Item): Run[][] {
  if (it.quiet) return [];
  const out: Run[][] = [itemName(v, it)], gray = (text: string): Run[] => [{ text, style: { ...PLAIN, color: GRAY } }];
  const { lang } = v.fonts;
  if (it.map !== undefined) out.push(v.version < 13 ? [...out.shift()!, { text: ` (#${it.map})`, style: PLAIN }] : gray(`#${it.map}`));
  if (it.charged) out.push([{ text: `${lang('item.minecraft.crossbow.projectile') ?? 'Projectile:'} [${kindName(v, { id: it.charged })}]`, style: PLAIN }]);
  // (the game shows a bundle's as pictures)
  for (const b of it.bundle ?? []) out.push([...itemName(v, b), ...((b.count ?? 1) > 1 ? gray(` x ${b.count}`) : [])]);
  for (const e of it.effects ?? []) out.push([effect(v, e)]);
  if (it.trim) {
    out.push(gray(lang('item.minecraft.smithing_template.upgrade') ?? 'Upgrade:'));
    const { pattern, material } = it.trim;
    out.push(gray(` ${lang(`trim_pattern.minecraft.${bare(pattern)}`) ?? titleCase(pattern)}`), gray(` ${lang(`trim_material.minecraft.${bare(material)}`) ?? titleCase(material)}`));
  }
  for (const [id, level] of it.ench ?? []) out.push([enchantment(v, id, level)]);
  if (it.dye !== undefined) out.push([{ text: lang('item.dyed') ?? 'Dyed', style: { ...PLAIN, color: GRAY, italic: true } }]);
  for (const l of it.lore ?? []) out.push(v.fonts.runs(l, { ...PLAIN, color: 0xaa00aa, italic: true }, CHARS));
  if (it.unbreakable) out.push([{ text: lang('item.unbreakable') ?? 'Unbreakable', style: { ...PLAIN, color: BLUE } }]);
  if (it.max && it.damage) out.push([{ text: `Durability: ${it.max - it.damage} / ${it.max}`, style: PLAIN }]);
  return out.slice(0, LINES);
}
