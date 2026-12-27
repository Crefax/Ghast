/**
 * The models that are blocks and items at once: chests, beds, banners, shields, tridents, heads, shulker boxes, pots,
 * statues. A matrix leads from the space of the model's block (0..1) to the picture; the models themselves count in
 * sixteenths, most with y down, which the matrix has to turn round (as `ItemSpecialNode.at` does).
 */
import type { BlockLook, ModelUse } from '../../shared/entity-data.js';
import type { SpecialModel } from '../../shared/item-data.js';
import type { Item } from '../../shared/protocol2.js';
import { GLINT, type Look } from './batch.js';
import type { Cloths, Pattern } from './cloths.js';
import { ruleFor, type Library } from './library.js';
import { copy, mat34, scale } from './m34.js';
import type { Canvas } from './print.js';
import type { Mat34, Rig } from './rig.js';
import type { Tex } from './sheets.js';
import type { Skins } from './skinsheet.js';
import { plain } from './uses.js';
import { View } from './view.js';

/** December 24 to 26. */
export const christmas = (d = new Date()): boolean => d.getMonth() === 11 && d.getDate() >= 24 && d.getDate() <= 26;

export class Specials {
  readonly view = new View();
  private readonly world = mat34();

  constructor(readonly lib: Library, readonly skins: Skins, readonly cloths: Cloths) {}

  /** Draws a model with its pose as the view says. `own` changes joints after it. */
  model(c: Canvas, use: ModelUse | undefined, m: Mat34, tex: Tex | undefined, draw?: Look, own?: (rig: Rig) => void, order = 0): void {
    if (!use || !tex) return;
    const model = this.lib.model(use), { rig } = model;
    rig.reset();
    model.pose(this.view);
    own?.(rig);
    c.put(model.mesh, c.pose(rig, scale(copy(this.world, m), 1 / 16)), tex, draw ?? model.draw, order);
  }

  private look(kind: keyof Library['data']['blocks']): BlockLook | undefined { return this.lib.data.blocks[kind]; }
  /** The texture of a block for some facts. */
  texture(look: BlockLook | undefined, facts: Record<string, string | boolean | undefined>): Tex | undefined {
    const tex = ruleFor(look?.rules, facts)?.tex;
    return tex === undefined ? undefined : this.lib.texture(tex);
  }
  private layer(name: string): ModelUse | undefined { const tree = this.lib.data.layers[name]; return tree === undefined ? undefined : { tree, pose: 'static' }; }

  /** `open`: 0..1, how far the lid is up. */
  chest(c: Canvas, m: Mat34, material: string, type = 'single', open = 0): void {
    const look = this.look('chest'), known = (x: string) => this.texture(look, { material: x, type });
    this.view.open = open;
    this.model(c, look?.models[type] ?? look?.models.single, m, known(material) ?? known('normal'));
  }

  bed(c: Canvas, m: Mat34, part: string, color: string): void {
    const look = this.look('bed');
    this.model(c, look?.models[part], m, this.texture(look, { color }));
  }

  /** `wave`: 0..1 of its swinging. Without `pole` it hangs on a wall. */
  banner(c: Canvas, m: Mat34, color: string, patterns: readonly Pattern[] = [], pole = true, wave = 0): void {
    const look = this.look('banner'), tex = this.cloths.banner(color, patterns), kind = pole ? 'standing' : 'wall';
    this.view.wave = wave; this.view.sitting = false;
    this.model(c, look?.models[kind], m, tex);
    this.model(c, look?.models[`${kind}_flag`], m, tex);
  }

  shield(c: Canvas, m: Mat34, item: Item): void {
    const { banner } = item, tex = banner ? this.cloths.shield(banner.base ?? 'white', banner.patterns) : this.lib.named('entity/shield/shield_base_nopattern') ?? this.lib.named('entity/shield_base_nopattern');
    this.model(c, this.layer('shield#main'), m, tex, 'solid');
  }

  trident(c: Canvas, m: Mat34): void { this.model(c, this.layer('trident#main'), m, this.lib.named('entity/trident/trident') ?? this.lib.named('entity/trident'), 'solid'); }

  /** `sherds`: the items on its back, left, right and front. */
  pot(c: Canvas, m: Mat34, sherds: readonly (string | undefined)[] = []): void {
    const look = this.look('decorated_pot'), side = (n: number): Tex | undefined => {
      const pattern = plain(sherds[n]).replace(/_pottery_sherd$/, '');
      return (pattern && this.texture({ models: {}, rules: look?.rules.filter((r) => r.when?.pattern) ?? [] }, { pattern })) || this.lib.named('entity/decorated_pot/decorated_pot_side');
    };
    this.model(c, look?.models.base, m, this.lib.named('entity/decorated_pot/decorated_pot_base'));
    // sides with the same picture go together
    const names = ['back', 'left', 'right', 'front'], done = new Set<Tex | undefined>();
    for (let i = 0; i < 4; i++) {
      const tex = side(i);
      if (done.has(tex)) continue;
      done.add(tex);
      this.model(c, look?.models.sides, m, tex, undefined, (r) => names.forEach((n, k) => { r.joint(n).visible = side(k) === tex; }));
    }
  }

  /** `skin`: a player's, as served. `time`: ticks a dragon's or piglin's head has been moving. */
  head(c: Canvas, m: Mat34, type: string, skin?: string, time = 0): void {
    const look = this.look('head'), use = look?.models[type] ?? look?.models.player, v = this.view, tex = type === 'player' ? this.skins.skin(skin) : this.texture({ models: {}, rules: look?.rules.filter((r) => r.model === type) ?? [] }, {});
    v.headX = v.headY = 0; v.pos = time;
    this.model(c, use, m, tex);
  }

  shulker(c: Canvas, m: Mat34, color: string | undefined, open = 0): void {
    const look = this.look('shulker_box');
    this.view.open = open;
    this.model(c, look?.models.main, m, this.texture(look, { color }));
  }

  conduit(c: Canvas, m: Mat34): void { const look = this.look('conduit'); this.model(c, look?.models.shell, m, this.lib.named('entity/conduit/base')); }

  statue(c: Canvas, m: Mat34, pose: string, weathering: string | undefined, own?: (rig: Rig) => void): void {
    const look = this.look('copper_golem_statue');
    this.model(c, look?.models[pose] ?? look?.models.standing, m, this.texture(look, { weathering }), undefined, own);
  }

  /** What an item's special model draws; `m` has its `at` already. */
  item(c: Canvas, s: SpecialModel, item: Item, m: Mat34, glint: boolean): void {
    const a = s as Record<string, unknown>, text = (k: string): string | undefined => (typeof a[k] === 'string' ? a[k] : undefined), open = Number(a.openness ?? 0);
    c.glint = glint ? GLINT.MODEL : GLINT.NONE;
    switch (s.kind) {
      case 'chest': { const material = text('material') ?? 'normal'; this.chest(c, m, /^(normal|trapped)$/.test(material) && christmas() ? 'christmas' : material, text('type'), open); break; }
      case 'bed': this.bed(c, m, text('part') ?? 'head', text('color') ?? 'red'); break;
      case 'banner': this.banner(c, m, item.banner?.base ?? text('color') ?? 'white', item.banner?.patterns); break;
      case 'shield': this.shield(c, m, item); break;
      case 'trident': this.trident(c, m); break;
      case 'conduit': this.conduit(c, m); break;
      case 'decorated_pot': this.pot(c, m); break;
      case 'head': this.head(c, m, text('type') ?? 'player', item.skin); break;
      case 'shulker_box': this.shulker(c, m, text('color'), open); break;
      case 'copper_golem_statue': this.statue(c, m, text('pose') ?? 'standing', text('weathering')); break;
    }
    c.glint = GLINT.NONE;
  }
}
