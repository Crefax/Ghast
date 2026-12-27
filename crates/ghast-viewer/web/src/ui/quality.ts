/// <reference lib="dom" />
/**
 * The quality options at work: hands them to the parts of the picture they are about, and lowers the resolution and then
 * the particles by itself on a device that is too slow (render/governor.ts).
 */
import type { EntityScene } from '../render/entity/scene.js';
import { Governor } from '../render/governor.js';
import type { Look } from '../render/look.js';
import type { Effects } from '../render/particles/index.js';
import type { WorldScene } from '../render/scene.js';
import type { Options as WorldOptions } from '../world/messages.js';
import type { Settings } from './choices.js';

/** Which of the pictures a display asks for are drawn, so that there are at most `limit` a second. */
export class Pacer {
  private next = 0;

  /** `limit` 0: all of them. */
  due(now: number, limit: number): boolean {
    if (!limit) return true;
    const step = 1000 / limit;
    // (a display's pictures do not come to the millisecond)
    if (now < this.next - 2) return false;
    this.next = now - this.next > step ? now + step : this.next + step;
    return true;
  }
}

export interface QualityParts {
  scene: { readonly visibility: { farthest: number }; choose: WorldScene['choose'] };
  particles: Pick<Effects, 'level' | 'clear'>;
  look: Pick<Look, 'farthest' | 'fog'>;
  entities: Pick<EntityScene, 'range' | 'shadows'>;
}

export class Quality {
  private readonly governor = new Governor();
  private readonly pacer = new Pacer();
  /** Steps the particles were lowered by itself. */
  private fewer = 0;
  /** What the worker was told last. */
  private world: WorldOptions = { smooth: true, fancyLeaves: true };

  constructor(private readonly settings: Settings, private readonly parts: QualityParts) {
    settings.watch(() => this.apply());
    this.apply();
  }

  private apply(): void {
    const { settings: s, parts: { scene, look, entities } } = this, view = s.value('view') * 16 || Infinity, blend = s.value('blend');
    look.farthest = view; look.fog = s.on('fog');
    if (!s.on('adapt')) { this.governor.reset(); this.fewer = 0; }
    this.setParticles();
    entities.range = s.value('entities') / 100; entities.shadows = s.on('shadows');
    scene.visibility.farthest = view;
    const wanted: WorldOptions = { smooth: s.on('smooth'), fancyLeaves: s.on('leaves'), blend: blend < 0 ? undefined : blend }, { world } = this;
    // (all meshes are made again when any of them is told)
    const changed = Object.fromEntries(Object.entries(wanted).filter(([k, v]) => v !== world[k as keyof WorldOptions]));
    this.world = wanted;
    scene.choose(changed, s.on('mipmaps'));
  }

  private setParticles(): void {
    const { particles } = this.parts, level = Math.max(0, this.settings.value('particles') - this.fewer);
    if (level === particles.level) return;
    particles.level = level;
    if (!level) particles.clear();
  }

  /** Whether this picture is to be drawn: the frame limit. */
  due(now: number): boolean { return this.pacer.due(now, this.settings.value('fps')); }

  /** Share of the full resolution on each axis. */
  get scale(): number { return Math.max(0.2, (this.settings.value('resolution') / 100) * this.governor.scale); }

  /** After a picture; see {@link Governor.step}. */
  step(now: number, gpu: number, js: number, settled: boolean): void {
    if (!this.settings.on('adapt')) return;
    if (this.governor.step(now, gpu, js, settled) && this.parts.particles.level > 0) { this.fewer++; this.setParticles(); }
    // (they went last, at the lowest resolution: when all of that is back there is room for them too)
    else if (this.fewer && this.governor.scale === 1) { this.fewer = 0; this.setParticles(); }
  }

  /** What was lowered by itself, in words; '' when nothing is. */
  get lowered(): string {
    const { scale } = this.governor, what = [...(scale < 1 ? [`the resolution to ${Math.round(scale * 100)} %`] : []), ...(this.fewer ? ['the number of particles'] : [])];
    return what.length ? `This device is too slow for all of it: the page has lowered ${what.join(' and ')}.` : '';
  }
}
