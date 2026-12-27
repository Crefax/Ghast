/**
 * What an entity is drawn with: its body and all that lies over it in the order the game has (clothes, armour, wool,
 * eyes, saddles), as models, textures and colours. Worked out once, and again when its metadata or equipment change;
 * what is different in every picture (a charge that wanders over a creeper, a warden's heart) is in `live`.
 */
import type { Draw, Extra, ModelUse } from '../../shared/entity-data.js';
import type { Item } from '../../shared/protocol2.js';
import { WHITE, rgba, type Batch } from './batch.js';
import { showsCape, type Being } from './being.js';
import { DYES, dyeRgb, fishOf, nameOf, rainbow, woolRgb } from './facts.js';
import { bodyFor, ruleFor, type Library, type Model } from './library.js';
import type { Tex } from './sheets.js';
import type { Skins } from './skinsheet.js';
import type { Trimmings } from './trimmings.js';
import { plain } from './uses.js';
import type { View } from './view.js';

/** Sets the style for this picture; false: not to be seen in it. */
type Live = (b: Being, v: View, batch: Batch) => boolean;

export interface Layer {
  /** Null: the body's own boxes once more. */
  model: Model | null;
  /** Index into the data's textures, or the texture itself (it may come later). */
  tex: number | (() => Tex | null | undefined);
  draw: Draw;
  /** What lies exactly on something else is drawn after it: 1 and up. */
  order: number;
  tint: number;
  glint: boolean;
  /** Turns red with the body when it is hurt. */
  hurts: boolean;
  /** Also on an invisible one. */
  always: boolean;
  /** Where it hangs: on the body, or behind it. */
  at: 'body' | 'wings' | 'cape' | 'cape over armour';
  live?: Live;
}

export interface Outfit {
  body: Model;
  tex: Layer['tex'];
  tint: number;
  layers: Layer[];
  /** What it holds and carries, in the order it is drawn: names of `Extra.kind`. */
  hands: string[];
}

const PIECES = [['chest', 'chestplate'], ['legs', 'leggings'], ['feet', 'boots'], ['head', 'helmet']] as const;
const METALS: Record<string, string> = { golden: 'gold', turtle: 'turtle_scute', wolf: 'armadillo_scute' };
const WORN = /^(\w+?)_(helmet|chestplate|leggings|boots|horse_armor|nautilus_armor|armor)$/;
const PLACE: Record<string, string> = { helmet: 'head', chestplate: 'chest', leggings: 'legs', boots: 'feet' };
/** `ItemsFile.wear`: the place and the looks of what can be worn. */
export type Wear = Readonly<Record<string, readonly [slot: string, asset: string]>>;

/** Where an item is worn and what it looks like there; `wear` knows better, where it is loaded. */
export function wornAs(item: Item | undefined, wear?: Wear): readonly [slot: string, asset: string] | undefined {
  const n = plain(item?.id);
  if (!n) return undefined;
  if (wear) return wear[n];
  if (n === 'elytra') return ['chest', 'elytra'];
  if (n === 'saddle') return ['saddle', 'saddle'];
  if (/_(carpet|harness)$/.test(n)) return ['body', n];
  const m = WORN.exec(n);
  return m ? [PLACE[m[2]] ?? 'body', METALS[m[1]] ?? m[1]] : undefined;
}

export class Wardrobe {
  wear?: Wear;

  constructor(private readonly lib: Library, private readonly skins: Skins, private readonly trims: Trimmings) {}

  /** As {@link wornAs}, with the name the data have for it (a turtle's shell had its animal's name at first). */
  private worn(item: Item | undefined): readonly [slot: string, asset: string] | undefined {
    const w = wornAs(item, this.wear);
    return w?.[1] === 'turtle_scute' && !this.lib.data.equipment.turtle_scute ? [w[0], 'turtle'] : w;
  }

  /** Undefined: nobody knows its shape. */
  outfit(b: Being): Outfit | undefined {
    const { look, facts } = b, { lib } = this;
    if (!look) return undefined;
    const rule = ruleFor(look.rules, facts), use = bodyFor(look.models, rule, facts.baby === true);
    if (!use) return undefined;
    const slim = b.slim || look === lib.look('player_slim');
    const out: Outfit = {
      body: lib.model(use), tex: b.player ? () => this.skins.skin(b.skin, slim, b.standard) : rule?.tex ?? (() => undefined),
      tint: b.kin === 'tropical_fish' ? rgba(dyeRgb(fishOf(b).body)) : WHITE, layers: [], hands: [],
    };
    look.extras?.forEach((e, i) => this.extra(out, e, b, Math.min(12, i + 1)));
    return out;
  }

  private extra(out: Outfit, e: Extra, b: Being, order: number): void {
    const { facts } = b, small = facts.baby === true, rule = ruleFor(e.rules, facts);
    // a skin made for the grown one does not go over the young one's own body
    const grown = small && !!b.look?.models.baby && !!e.models?.adult && !e.models.baby;
    const add = (more: Partial<Layer>, use: ModelUse | null | undefined = e.models ? bodyFor(e.models, rule, small) : null): void => {
      if (use === undefined || (use && grown)) return;
      const tex = more.tex ?? rule?.tex;
      if (tex !== undefined) out.layers.push({ model: use && this.lib.model(use), draw: e.draw ?? use?.draw ?? 'cutout', order, tint: WHITE, glint: false, hurts: true, always: false, at: 'body', ...more, tex });
    };
    switch (e.kind) {
      case 'armor': this.armour(out, e, b, order); break;
      case 'wings': case 'cape': this.back(out, e, b, order); break;
      case 'equipment': case 'wolf_armor': this.harness(out, e, b, order); break;
      case 'profession': this.clothes(out, e, b, order); break;
      case 'ears': if (b.meta.name === 'deadmau5') add({ tex: out.tex }); break;
      case 'wool': case 'wool_undercoat': {
        const wool = Number(b.meta.wool ?? 0), dye = typeof b.meta.color === 'string' ? plain(b.meta.color) : wool & 15, jeb = nameOf(b) === 'jeb_';
        if ((wool & 16) !== 0 || b.meta.sheared === true) break;
        if (e.kind === 'wool_undercoat' && (small || (!jeb && (dye === 0 || dye === 'white')))) break;
        add({ tint: rgba(woolRgb(dye, b.era)), ...(jeb ? { live: (s, v, batch) => { batch.tint = rgba(rainbow(s, v.age)); return true; } } : {}) });
        break;
      }
      case 'collar': if (Number(b.meta.flags ?? 0) & 4) add({ tint: rgba(dyeRgb(b.meta.collar_color ?? 14, b.era)) }); break;
      case 'pattern': add({ tint: rgba(dyeRgb(fishOf(b).second)), always: true }); break;
      case 'markings': case 'cracks': add({}); break;
      case 'outer': add({ always: true }); break;
      case 'eyes': add({ hurts: false, always: true }); break;
      case 'emissive': { const live = this.glow(b, e); if (live) add({ hurts: false, live }); break; }
      case 'slime_outer': add({ tex: rule?.tex ?? out.tex, draw: 'translucent' }); break;
      case 'inner': if (!b.gear.body) add({}); break;
      case 'overlay': add({ tint: rgba(0xffffff, 0.15) }); break;
      case 'swirl':
        // the charge round a creeper, a wither's armour: it wanders over the body
        if (b.kin === 'creeper' ? b.meta.is_powered === true : facts.armored === true) add({
          draw: 'swirl', tint: rgba(0x808080), hurts: false, always: true,
          live: (s, v, batch) => { batch.shiftU = (s.kin === 'creeper' ? v.age * 0.01 : Math.cos(v.age * 0.02) * 3) % 1; batch.shiftV = (v.age * 0.01) % 1; return true; },
        });
        break;
      case 'wind': add({ hurts: false, live: (_, v, batch) => { batch.shiftU = (v.age * 0.02) % 1; return true; } }); break;
      case 'ropes': if (b.meta.is_leash_holder === true && b.gear.body) add({}); break;
      case 'spin_attack': add({ hurts: false, live: (s) => s.is('spin_attack') }); break;
      // before 26.1 a shulker's head is a hidden part of the body
      case 'shulker_head': break;
      default: out.hands.push(e.kind);
    }
  }

  /** The lights of a warden beat, those of a creaking are on while it is awake. */
  private glow(b: Being, e: Extra): Live | undefined {
    const name = this.lib.data.textures[ruleFor(e.rules, b.facts)?.tex ?? 0].name;
    const lit = (k: (b: Being, v: View) => number): Live => (s, v, batch) => { const a = k(s, v); batch.tint = rgba(0xffffff, Math.min(1, Math.max(0, a))); return a > 1e-5; };
    if (b.kin === 'creaking') return b.meta.is_active === true ? () => true : undefined;
    if (b.kin !== 'warden') return () => true;
    if (name.endsWith('spots_1')) return lit((_, v) => Math.cos(v.age * 0.045) * 0.25);
    if (name.endsWith('spots_2')) return lit((_, v) => Math.cos(v.age * 0.045 + Math.PI) * 0.25);
    // the angrier, the faster: a beat every 40 to 10 ticks
    if (name.endsWith('heart')) return lit((s, v) => 1 - (v.age % (40 - Math.floor(Math.min(1, Number(s.meta.client_anger_level ?? 0) / 80) * 30))) / 10);
    return name.endsWith('/warden') ? lit((_, v) => v.tendrils) : () => true;
  }

  // ---- worn things

  /** The layers of a thing worn at a place, over each other. `own`: a player's own texture for it. */
  private put(out: Outfit, model: Model, asset: string, slot: string, item: Item | undefined, more: Partial<Layer>, order: number, own?: Layer['tex']): void {
    const trim = slot === 'humanoid_baby' ? undefined : item?.trim, base = { model, draw: 'cutout' as const, hurts: false, always: true, at: 'body' as const, ...more };
    let glint = item?.glint === true && !trim;
    for (const l of this.lib.data.equipment[asset]?.[slot] ?? []) {
      const dye = l.dye === undefined ? 0xffffff : item?.dye ?? l.dye;
      if (dye === null) continue;
      out.layers.push({ ...base, tex: l.player && own ? own : l.tex, order, tint: rgba(dye), glint });
      glint = false;
    }
    if (trim) out.layers.push({ ...base, tex: () => this.trims.texture(trim.pattern, trim.material, slot, asset), order: order + 1, tint: WHITE, glint: item?.glint === true });
  }

  private armour(out: Outfit, e: Extra, b: Being, order: number): void {
    const small = b.facts.baby === true, { equipment } = this.lib.data;
    for (const [slot, piece] of PIECES) {
      const item = b.gear[slot], worn = this.worn(item), use = (small ? e.models?.[`baby_${piece}`] : undefined) ?? e.models?.[piece];
      if (worn?.[0] !== slot || !use) continue;
      const place = small && b.kin !== 'armor_stand' && equipment[worn[1]]?.humanoid_baby ? 'humanoid_baby' : slot === 'legs' ? 'humanoid_leggings' : 'humanoid';
      this.put(out, this.lib.model(use), worn[1], place, item, {}, order);
    }
  }

  /** Elytra and capes; elytra hide the cape and take its picture. */
  private back(out: Outfit, e: Extra, b: Being, order: number): void {
    const worn = this.worn(b.gear.chest), look = worn && this.lib.data.equipment[worn[1]], { cape } = b;
    const own = b.player && cape && showsCape(b) ? (): Tex | null => this.skins.cape(cape) : undefined;
    const use = e.models && bodyFor(e.models, undefined, b.facts.baby === true);
    if (!use) return;
    if (e.kind === 'wings') { if (worn && look?.wings) this.put(out, this.lib.model(use), worn[1], 'wings', b.gear.chest, { at: 'wings' }, order, own); }
    else if (own && !look?.wings) out.layers.push({ model: this.lib.model(use), tex: own, draw: 'cutout', order, tint: WHITE, glint: false, hurts: false, always: false, at: look?.humanoid ? 'cape over armour' : 'cape' });
  }

  /** Saddles, horse armour, carpets, harnesses, a wolf's armour. */
  private harness(out: Outfit, e: Extra, b: Being, order: number): void {
    const slot = e.slot ?? 'body', saddle = slot.endsWith('saddle'), small = b.facts.baby === true, { equipment } = this.lib.data;
    if (small && e.models && !e.models.baby) return;
    const item = saddle ? b.gear.saddle : b.gear.body ?? (b.era < 21 && slot !== 'wolf_body' ? b.gear.chest : undefined), worn = this.worn(item);
    let asset = worn && equipment[worn[1]]?.[slot] ? worn[1] : undefined;
    // older versions say in the metadata what is on; a trader's llama has a blanket of its own
    if (!asset && saddle && b.meta.saddled === true) asset = 'saddle';
    if (!asset && slot === 'horse_body') asset = ['', 'iron', 'gold', 'diamond'][Number(b.meta.horse_armor ?? 0)];
    if (!asset && slot === 'llama_body' && typeof b.meta.carpet_color === 'number') asset = `${DYES[b.meta.carpet_color & 15]}_carpet`;
    if (!asset && slot === 'llama_body' && b.kin === 'trader_llama') asset = small ? 'trader_llama_baby' : 'trader_llama';
    if (!asset) return;
    // (no model of its own: a horse's armour is painted on the horse before 1.13)
    const model = e.models ? this.lib.model(bodyFor(e.models, undefined, small)!) : out.body, cracks = e.kind === 'wolf_armor' ? ruleFor(e.rules, b.facts)?.tex : undefined;
    this.put(out, model, asset, slot, item, {}, order);
    if (cracks !== undefined) out.layers.push({ model, tex: cracks, draw: 'translucent', order: order + 2, tint: WHITE, glint: false, hurts: false, always: true, at: 'body' });
  }

  /** A villager's clothes: of its biome, of its work, and the badge of its level. */
  private clothes(out: Outfit, e: Extra, b: Being, order: number): void {
    const { facts } = b, { lib } = this, small = facts.baby === true;
    const pick = (key: string): number | undefined => e.rules?.find((r) => r.when?.[key] !== undefined && ruleFor([r], facts))?.tex;
    const type = pick('type'), work = facts.profession !== 'none' && !small ? pick('profession') : undefined;
    const hat = (t?: number): string => (t === undefined ? 'none' : lib.data.textures[t].hat ?? 'none');
    // the hat of the biome gives way to the one of the work
    const shows = hat(work) === 'none' || (hat(work) === 'partial' && hat(type) !== 'full'), bare = e.models?.[small ? 'no_hat_baby' : 'no_hat'];
    const add = (tex: number | undefined, up: number, model: Model | null = null): void => {
      if (tex !== undefined) out.layers.push({ model, tex, draw: 'cutout', order: order + up, tint: WHITE, glint: false, hurts: true, always: false, at: 'body' });
    };
    add(type, 0, shows ? null : bare ? lib.model(bare) : lib.hatless(out.body));
    add(work, 1);
    if (work !== undefined && facts.profession !== 'nitwit') add(pick('level'), 2);
  }
}
