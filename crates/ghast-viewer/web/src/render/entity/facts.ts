/**
 * What the conditions of the entity data (`When` in shared/entity-data.ts) ask about an entity, read from its metadata:
 * numbers of the older versions become the names the data uses. And the colours of dyes.
 */
import type { Being } from './being.js';
import { plain } from './uses.js';

/** What the conditions of a rule are asked about: values by the words of `When`. */
export type Facts = Record<string, string | boolean | undefined>;

const num = (v: unknown, or = 0): number => (typeof v === 'number' ? v : v === true ? 1 : or);
/** A registry name, or a number into a list. */
const named = (v: unknown, names: readonly string[], or = 0): string => (typeof v === 'string' ? plain(v) : names[num(v, or)] ?? names[or]);

const HORSE = ['white', 'creamy', 'chestnut', 'brown', 'black', 'gray', 'dark_brown'], MARKINGS = ['none', 'white', 'white_field', 'white_dots', 'black_dots'];
const HORSES_18 = ['horse', 'donkey', 'mule', 'zombie', 'skeleton'];
const RABBIT = ['brown', 'white', 'black', 'white_splotched', 'gold', 'salt'];
const GENES = ['normal', 'lazy', 'worried', 'playful', 'brown', 'weak', 'aggressive'];
const TEMPERATURE = ['temperate', 'warm', 'cold'];
const FISH = [['kob', 'sunstreak', 'snooper', 'dasher', 'brinely', 'spotty'], ['flopper', 'stripey', 'glitter', 'blockfish', 'betty', 'clayfish']];
const VILLAGERS_18 = ['farmer', 'librarian', 'priest', 'smith', 'butcher', 'nitwit'];

const VARIANTS: Record<string, (b: Being) => string> = {
  horse: (b) => HORSE[num(b.meta.type_variant ?? b.meta.variant) & 255] ?? HORSE[0],
  llama: (b) => named(b.meta.variant, ['creamy', 'white', 'brown', 'gray']), trader_llama: (b) => named(b.meta.variant, ['creamy', 'white', 'brown', 'gray']),
  parrot: (b) => named(b.meta.variant, ['red_blue', 'blue', 'green', 'yellow_blue', 'gray']),
  axolotl: (b) => named(b.meta.variant, ['lucy', 'wild', 'gold', 'cyan', 'blue']),
  fox: (b) => named(b.meta.type ?? b.meta.variant, ['red', 'snow']), mooshroom: (b) => named(b.meta.type ?? b.meta.variant, ['red', 'brown']),
  salmon: (b) => named(b.meta.type ?? b.meta.variant, ['small', 'medium', 'large'], 1),
  rabbit: (b) => { const v = b.meta.type ?? b.meta.variant; return num(v) === 99 ? 'evil' : named(v, RABBIT); },
  cat: (b) => named(b.meta.variant, ['tabby', 'black', 'red', 'siamese', 'british_shorthair', 'calico', 'persian', 'ragdoll', 'white', 'jellie', 'all_black'], 1),
  ocelot: (b) => named(b.meta.cat_type, ['ocelot', 'black', 'red', 'siamese']),
  panda: (b) => { // brown and weak show only when both genes are
    const main = named(b.meta.main_gene, GENES), hidden = named(b.meta.hidden_gene, GENES);
    return (main === 'brown' || main === 'weak') && main !== hidden ? 'normal' : main;
  },
  wolf: (b) => named(b.meta.variant, ['pale']),
  frog: (b) => named(b.meta.variant, TEMPERATURE),
  // (1.8.9 has these under one name)
  guardian: (b) => (b.meta.elder === true ? 'elder' : ''),
  skeleton: (b) => (num(b.meta.skeleton_type) === 1 ? 'wither' : ''),
  zombie: (b) => (b.meta.zombie_villager === true ? 'villager' : ''),
};

export interface Villager { type: string; profession: string; level: number }
export function villagerOf(b: Being): Villager | undefined {
  const d = b.meta.villager_data as { type?: unknown; profession?: unknown; level?: number } | undefined;
  if (b.era < 14) return undefined;
  return {
    type: named(d?.type, ['desert', 'jungle', 'plains', 'savanna', 'snow', 'swamp', 'taiga'], 2),
    profession: named(d?.profession, ['none', 'armorer', 'butcher', 'cartographer', 'cleric', 'farmer', 'fisherman', 'fletcher', 'leatherworker', 'librarian', 'mason', 'nitwit', 'shepherd', 'toolsmith', 'weaponsmith']),
    level: Math.max(1, Math.min(5, d?.level ?? 1)),
  };
}

/** A tropical fish: its shape, pattern and two dyes, all in one number. */
export function fishOf(b: Being): { large: boolean; pattern: string; body: string; second: string } {
  const v = num(b.meta.type_variant ?? b.meta.variant), large = (v & 255) === 1;
  return { large, pattern: FISH[large ? 1 : 0][(v >> 8) & 255] ?? 'kob', body: DYES[(v >> 16) & 255] ?? 'white', second: DYES[(v >> 24) & 255] ?? 'white' };
}

/** Text of a custom name, without its style. */
export function nameOf(b: Being): string {
  const n = b.meta.custom_name;
  return typeof n === 'string' ? n : n && !Array.isArray(n) && typeof n.text === 'string' ? n.text : '';
}

/** `clock`: the world's age, for angers that end at a time. */
export function factsOf(b: Being, clock = 0): Facts {
  const { meta, kin } = b, flags = num(meta.flags);
  const f: Facts = { baby: b.baby };
  const variant = VARIANTS[kin]?.(b) ?? (typeof meta.variant === 'string' ? plain(meta.variant) : undefined);
  if (variant) f.variant = variant;
  const angry = meta.angry === true || num(meta.anger_end_time, -1) > clock;
  switch (kin) {
    case 'armor_stand': f.small = (num(meta.client_flags) & 1) !== 0; f.baby = f.small; break;
    case 'arrow': f.tipped = num(meta.effect_color, -1) > 0; break;
    case 'wolf': f.tame = (flags & 4) !== 0; f.angry = angry; f.crackiness = worn(b.gear.body?.damage ?? 0, 64); break;
    case 'bee': f.angry = angry; f.nectar = (flags & 8) !== 0; break;
    case 'fox': f.sleeping = (flags & 32) !== 0; break;
    case 'vex': f.charging = (flags & 1) !== 0; break;
    case 'ghast': f.charging = meta.is_charging === true || num(meta.is_charging) === 1; break;
    case 'strider': f.cold = meta.suffocating === true; break;
    case 'iron_golem': { const h = num(meta.health, 100) / 100; f.crackiness = h < 0.25 ? 'high' : h < 0.5 ? 'medium' : h < 0.75 ? 'low' : 'none'; break; }
    case 'rabbit': f.toast = nameOf(b) === 'Toast'; break;
    case 'wither': { const t = num(meta.inv); f.invulnerable = t > 0 && (t > 80 || Math.floor(t / 5) % 2 !== 1); f.armored = num(meta.health, 300) <= 150; break; }
    case 'wither_skull': f.dangerous = meta.dangerous === true; break;
    case 'pufferfish': f.size = ['small', 'medium', 'big'][num(meta.puff_state)] ?? 'big'; break;
    case 'tropical_fish': f.pattern = fishOf(b).pattern; break;
    case 'shulker': f.color = named(meta.color, [...DYES, 'none'], b.era < 13 ? 10 : 16); break;
    case 'boat': f.variant = plain(typeof meta.boat_type === 'string' ? meta.boat_type : 'oak'); break;
    case 'cushion': f.color = named(meta.color, DYES); break;
    case 'copper_golem': f.weathering = named(meta.weather_state, ['unaffected', 'exposed', 'weathered', 'oxidized']); break;
    case 'horse':
      f.markings = MARKINGS[num(meta.type_variant ?? meta.variant) >> 8] ?? 'none';
      if (b.era < 11) f.type = HORSES_18[num(meta.horse_type)] ?? 'horse';
      break;
    case 'villager': case 'zombie_villager': {
      const d = villagerOf(b);
      if (d) { f.type = d.type; f.profession = d.profession; f.level = String(d.level); } else f.variant = named(meta.profession, VILLAGERS_18);
      break;
    }
  }
  return f;
}

/** How cracked a thing is that has taken `damage` of `max`. */
function worn(damage: number, max: number): string {
  const left = 1 - damage / max;
  return damage <= 0 ? 'none' : left < 0.32 ? 'high' : left < 0.69 ? 'medium' : left < 0.95 ? 'low' : 'none';
}

// ---- dyes

export const DYES = ['white', 'orange', 'magenta', 'light_blue', 'yellow', 'lime', 'pink', 'gray', 'light_gray', 'cyan', 'purple', 'blue', 'brown', 'green', 'red', 'black'] as const;
const RGB = [0xf9fffe, 0xf9801d, 0xc74ebd, 0x3ab3da, 0xfed83d, 0x80c71f, 0xf38baa, 0x474f52, 0x9d9d97, 0x169c9c, 0x8932b8, 0x3c44aa, 0x835432, 0x5e7c16, 0xb02e26, 0x1d1d21];
/** Before 1.12: tenths and halves of tenths. */
const RGB_18 = [0xffffff, 0xd87f33, 0xb24cd8, 0x6699d8, 0xe5e533, 0x7fcc19, 0xf27fa5, 0x4c4c4c, 0x999999, 0x4c7f99, 0x7f3fb2, 0x334cb2, 0x664c33, 0x667f33, 0x993333, 0x191919];

/** The dye with this name or number. */
export const dyeIndex = (dye: unknown): number => (typeof dye === 'number' ? dye & 15 : Math.max(0, DYES.indexOf(plain(String(dye)) as (typeof DYES)[number])));
export const dyeRgb = (dye: unknown, era = 26): number => (era < 12 ? RGB_18 : RGB)[dyeIndex(dye)];

/** A fleece is darker than its dye. */
export function woolRgb(dye: unknown, era: number): number {
  const i = dyeIndex(dye);
  if (era < 12) return RGB_18[i];
  return i === 0 ? 0xe6e6e6 : dim(RGB[i], 0.75);
}
const dim = (rgb: number, k: number): number => (Math.floor((rgb >> 16) * k) << 16) | (Math.floor(((rgb >> 8) & 255) * k) << 8) | Math.floor((rgb & 255) * k);

/** A sheep called jeb_ goes through all of them, one in 25 ticks. */
export function rainbow(b: Being, age: number): number {
  const t = Math.floor(age / 25) + b.id, k = (Math.floor(age) % 25 + (age % 1)) / 25;
  const from = woolRgb(t & 15, b.era), to = woolRgb((t + 1) & 15, b.era);
  const c = (s: number): number => Math.round(((from >> s) & 255) * (1 - k) + ((to >> s) & 255) * k) << s;
  return c(16) | c(8) | c(0);
}
