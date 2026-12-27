/**
 * The environment attributes of 26.x: what a place looks like (sky and fog colours, fog distances, sun, stars, light) is
 * a value per attribute that goes through layers, each changing what the one before left: the dimension type, the biomes
 * around, timelines that follow a clock, the weather, lightning. Pure; render/env.ts makes the picture's numbers of it.
 *
 * A value is a list of 1 number, 3 (red, green, blue in 0..1) or 4 (with alpha). Names go without `minecraft:visual/`.
 */

export type Value = number[];

/** How many numbers a value has, what it is without any layer, and the range it is kept in at the end. */
interface Kind { size: 1 | 3 | 4; start: Value; min?: number; max?: number; /** Not mixed between biomes: the biome at the place counts. */ whole?: true }

const number = (v: number, min?: number, max?: number): Kind => ({ size: 1, start: [v], min, max });
const rgb = (c: number): Kind => ({ size: 3, start: channels(c, 3) });
const argb = (c: number): Kind => ({ size: 4, start: channels(c, 4) });

export const KINDS = {
  sky_color: rgb(0), fog_color: rgb(0), water_fog_color: rgb(0x050533), cloud_color: argb(0), sunrise_sunset_color: argb(0),
  fog_start_distance: number(0), fog_end_distance: number(1024, 0), sky_fog_end_distance: number(512, 0), cloud_fog_end_distance: number(2048, 0),
  water_fog_start_distance: number(-8), water_fog_end_distance: number(96, 0), cloud_height: number(192.33),
  sun_angle: number(0), moon_angle: number(0), star_angle: number(0), star_brightness: number(0, 0, 1),
  block_light_tint: rgb(0xffd88c), sky_light_color: rgb(0xffffff), sky_light_factor: number(1, 0, 1), night_vision_color: rgb(0x999999), ambient_light_color: rgb(0),
  /** `gameplay/sky_light_level`: how much of 15 the sky gives now. */
  sky_light_level: number(15, 0, 15),
  /** 0 full, then waning to 4 new, and waxing. */
  moon_phase: { size: 1, start: [0], whole: true },
  has_sky_occluder: { size: 1, start: [0], whole: true },
} satisfies Record<string, Kind>;

export type Name = keyof typeof KINDS;
export type Values = Record<Name, Value>;
export const NAMES = Object.keys(KINDS) as Name[];
const kindOf = (name: Name): Kind => KINDS[name];

/** The four numbers of 0xAARRGGBB, or the three of 0xRRGGBB. */
export function channels(c: number, size: 3 | 4): Value {
  const out = [(c >> 16 & 255) / 255, (c >> 8 & 255) / 255, (c & 255) / 255];
  if (size === 4) out.push((c >>> 24) / 255);
  return out;
}

// ---- changes -------------------------------------------------------------------------------------------

/** `alpha_blend`'s last number is its share; `blend_to_gray` has a brightness and a share. */
export type Op = 'override' | 'alpha_blend' | 'add' | 'subtract' | 'multiply' | 'blend_to_gray' | 'minimum' | 'maximum';
export interface Change { op: Op; arg: Value }
export type Changes = Partial<Record<Name, Change>>;

/** Changes `v` in place. */
export function apply(v: Value, op: Op, arg: ArrayLike<number>): void {
  const n = v.length;
  switch (op) {
    case 'override': for (let i = 0; i < n; i++) v[i] = arg[i]; break;
    case 'multiply': for (let i = 0; i < n; i++) v[i] *= arg[i]; break;
    // (a colour's alpha stays, and a channel does not leave 0..1)
    case 'add': if (n === 1) v[0] += arg[0]; else for (let i = 0; i < 3; i++) v[i] = Math.min(1, v[i] + arg[i]); break;
    case 'subtract': if (n === 1) v[0] -= arg[0]; else for (let i = 0; i < 3; i++) v[i] = Math.max(0, v[i] - arg[i]); break;
    case 'minimum': v[0] = Math.min(v[0], arg[0]); break;
    case 'maximum': v[0] = Math.max(v[0], arg[0]); break;
    case 'alpha_blend': {
      const share = arg[n === 1 ? 1 : 3];
      if (n < 4) { for (let i = 0; i < n; i++) v[i] += (arg[i] - v[i]) * share; break; }
      const whole = share + v[3] * (1 - share);
      if (whole > 0) for (let i = 0; i < 3; i++) v[i] = (arg[i] * share + v[i] * (whole - share)) / whole;
      v[3] = whole;
      break;
    }
    case 'blend_to_gray': {
      const gray = Math.min(1, (v[0] * 0.3 + v[1] * 0.59 + v[2] * 0.11) * arg[0]);
      for (let i = 0; i < 3; i++) v[i] += (gray - v[i]) * arg[1];
    }
  }
}

const PHASES = ['full_moon', 'waning_gibbous', 'third_quarter', 'waning_crescent', 'new_moon', 'waxing_crescent', 'first_quarter', 'waxing_gibbous'];
const isObject = (v: unknown): v is Record<string, unknown> => typeof v === 'object' && v !== null && !Array.isArray(v);

/** A colour as `#rrggbb`, `#aarrggbb`, a number or a list of 0..1. */
export function color(v: unknown, size: 3 | 4): Value | null {
  if (typeof v === 'number') return channels(v, size);
  if (typeof v === 'string' && /^#([0-9a-f]{6}|[0-9a-f]{8})$/i.test(v)) return channels(parseInt(v.slice(1), 16) | (v.length === 7 ? 0xff000000 : 0), size);
  return Array.isArray(v) && v.length === size && v.every(x => typeof x === 'number') ? v as Value : null;
}

/** The argument of `op` for an attribute, as the game's files and registries write it; null when it is none. */
function argument(name: Name, op: Op, v: unknown): Value | null {
  const { size } = kindOf(name);
  if (op === 'blend_to_gray') return isObject(v) ? [Number(v.brightness), Number(v.factor)] : null;
  if (size !== 1) return color(v, op === 'alpha_blend' ? 4 : op === 'add' || op === 'subtract' ? 3 : size);
  if (op === 'alpha_blend') return isObject(v) ? [Number(v.value), Number(v.alpha ?? 1)] : null;
  if (name === 'moon_phase') { const i = PHASES.indexOf(String(v)); return i < 0 ? null : [i]; }
  // (a boolean that came through NBT is a number)
  return typeof v === 'number' ? [v] : typeof v === 'boolean' ? [v ? 1 : 0] : null;
}

/** `minecraft:visual/sky_color` → `sky_color`; undefined for what does not belong to the picture. */
export function nameOf(key: string): Name | undefined {
  const name = key.replace(/^minecraft:/, '').replace(/^(visual|gameplay)\//, '');
  return name in KINDS ? name as Name : undefined;
}

/** The `attributes` of a dimension type or a biome: values, or `{modifier, argument}`. What the page does not know is left out. */
export function readChanges(attributes: unknown): Changes {
  const out: Changes = {};
  if (!isObject(attributes)) return out;
  for (const [key, v] of Object.entries(attributes)) {
    const name = nameOf(key);
    if (!name) continue;
    const op = isObject(v) && 'modifier' in v ? v.modifier as Op : 'override', arg = argument(name, op, op === 'override' && !(isObject(v) && 'argument' in v) ? v : (v as Record<string, unknown>).argument);
    if (arg) out[name] = { op, arg };
  }
  return out;
}

// ---- timelines -----------------------------------------------------------------------------------------

type Ease = (x: number) => number;

/** The curve of CSS and of the game: its y where its x is `x`. */
export function cubicBezier(x1: number, y1: number, x2: number, y2: number): Ease {
  const at = (a: number, b: number, t: number): number => (((3 * a - 3 * b + 1) * t + (3 * b - 6 * a)) * t + 3 * a) * t;
  return (x) => {
    let lo = 0, hi = 1;
    for (let i = 0; i < 24; i++) { const mid = (lo + hi) / 2; if (at(x1, x2, mid) < x) lo = mid; else hi = mid; }
    return at(y1, y2, (lo + hi) / 2);
  };
}

/** An attribute over time: keys in order, straight lines between them unless there is an `ease`; `period`: begins again after so many ticks. */
export interface Track { op: Op; ticks: number[]; args: Value[]; ease?: Ease; steps?: boolean; period?: number }
export type Timeline = Partial<Record<Name, Track>>;

/** The track's argument at a time (ticks, with a fraction) into `out`. */
export function sample(t: Track, clock: number, out: Value): Value {
  const { ticks, args, period, ease, steps } = t, n = ticks.length, last = n - 1;
  const at = period ? ((clock % period) + period) % period : clock;
  // the key before it and the one behind it; around the end of a period the last and the first
  let i = -1;
  while (i < last && ticks[i + 1] <= at) i++;
  const from = i < 0 ? (period ? last : 0) : i, to = i === last ? (period ? 0 : last) : i + 1;
  const a = i < 0 && period ? ticks[from] - period : ticks[from], b = i === last && period ? ticks[to] + period : ticks[to];
  let k = steps || b <= a ? 0 : Math.max(0, (at - a) / (b - a));
  if (ease) k = ease(k);
  const p = args[from], q = args[to];
  out.length = p.length;
  for (let j = 0; j < p.length; j++) out[j] = p[j] + (q[j] - p[j]) * k;
  return out;
}

/** A timeline of the game's own files (`data/…/timeline/*.json`) or of the registry. */
export function readTimeline(json: unknown): Timeline {
  const out: Timeline = {};
  if (!isObject(json) || !isObject(json.tracks)) return out;
  const period = typeof json.period_ticks === 'number' ? json.period_ticks : undefined;
  for (const [key, t] of Object.entries(json.tracks)) {
    const name = nameOf(key);
    if (!name || !isObject(t) || !Array.isArray(t.keyframes)) continue;
    const op = (t.modifier ?? 'override') as Op, keys = t.keyframes as Array<{ ticks: number; value: unknown }>, args = keys.map(k => argument(name, op, k.value));
    if (!keys.length || args.some(a => !a)) continue;
    const curve = isObject(t.ease) && Array.isArray(t.ease.cubic_bezier) ? t.ease.cubic_bezier as [number, number, number, number] : null;
    out[name] = { op, ticks: keys.map(k => k.ticks), args: args as Value[], period, ...(curve ? { ease: cubicBezier(...curve) } : {}), ...(t.ease === 'constant' || kindOf(name).whole ? { steps: true } : {}) };
  }
  return out;
}

/** Turns the sun has gone since noon (0..1), as every version before 26 had it: a little faster at noon and midnight. */
export function sunTurn(clock: number): number {
  const day = ((clock / 24000 - 0.25) % 1 + 1) % 1;
  return (day * 2 + 0.5 - Math.cos(day * Math.PI) / 2) / 3;
}

/** Red, green, blue and strength of the sunrise and sunset by the sun's turn; strength 0 while it is high or deep. */
export function twilight(turn: number, out: Value = [0, 0, 0, 0]): Value {
  const height = Math.cos(turn * Math.PI * 2);
  if (Math.abs(height) > 0.4) { out[3] = 0; return out; }
  const k = height / 0.8 + 0.5, strength = 1 - (1 - Math.sin(k * Math.PI)) * 0.99;
  out[0] = k * 0.3 + 0.7; out[1] = k * k * 0.7 + 0.2; out[2] = 0.2; out[3] = strength * strength;
  return out;
}

/** Brightness of the stars by the sun's turn. */
export function starlight(turn: number): number {
  const k = Math.min(1, Math.max(0, 0.75 - Math.cos(turn * Math.PI * 2) * 2));
  return k * k / 2;
}

/**
 * The timelines of the overworld, for a session whose files are not there: the day in straight lines from dawn to dusk.
 * The keys of its sunrise and stars are the older versions' formulas, so those are asked at short intervals here.
 */
export function overworldTimelines(): Timeline[] {
  const day = 24000, white = [1, 1, 1], turning = cubicBezier(0.362, 0.241, 0.638, 0.759);
  /** `light` by day, `dark` by night; the four times are when dawn ends, dusk begins, dusk ends and dawn begins. */
  const daily = (times: number[], light: Value, dark: Value): Track => ({ op: 'multiply', ticks: times, args: [light, light, dark, dark], period: day });
  const sky = [133, 11867, 13670, 22330], light = [730, 11270, 13140, 22860];
  const often = (op: Op, of: (clock: number) => Value): Track => { const ticks = Array.from({ length: 241 }, (_, i) => i * 100); return { op, ticks, args: ticks.map(of), period: day }; };
  const turn = (from: number): Track => ({ op: 'override', ticks: [6000, 6000], args: [[from + 360], [from]], ease: turning, period: day });
  return [{
    sky_color: daily(sky, white, [0, 0, 0]), fog_color: daily(sky, white, channels(0x0f0f16, 3)), cloud_color: daily(sky, [1, 1, 1, 1], channels(0xff191926, 4)),
    sky_light_color: daily(light, white, channels(0x7a7aff, 3)), sky_light_factor: daily(light, [1], [0.24]), sky_light_level: daily(sky, [1], [4 / 15]),
    sun_angle: turn(0), star_angle: turn(0), moon_angle: turn(180),
    star_brightness: often('maximum', c => [starlight(sunTurn(c))]), sunrise_sunset_color: often('override', c => twilight(sunTurn(c), [0.7, 0.2, 0.2, 0])),
    moon_phase: { op: 'override', ticks: PHASES.map((_, i) => i * day), args: PHASES.map((_, i) => [i]), steps: true, period: day * 8 },
  }];
}

// ---- weather -------------------------------------------------------------------------------------------

const NIGHT_LIGHT = channels(0x7a7aff, 3);
/** What full rain or full thunder makes of the attributes. */
const storm = (gray: [number, number], cloud: [number, number], dim: number, share: number): Changes => ({
  sky_color: { op: 'blend_to_gray', arg: gray }, cloud_color: { op: 'blend_to_gray', arg: cloud },
  fog_color: { op: 'multiply', arg: [dim, dim, dim * 1.2] }, sunrise_sunset_color: { op: 'multiply', arg: [dim, dim, dim * 1.2, 1] },
  sky_light_level: { op: 'alpha_blend', arg: [4, share] }, sky_light_factor: { op: 'alpha_blend', arg: [0.24, share] },
  sky_light_color: { op: 'alpha_blend', arg: [...NIGHT_LIGHT, share] }, star_brightness: { op: 'override', arg: [0] },
});
const RAIN = storm([0.6, 0.75], [0.24, 0.5], 0.5, 0.3125), THUNDER = storm([0.24, 0.94], [0.095, 0.94], 0.25, 0.52734375);
/** The sky in a lightning strike goes this far towards the flash's colour, and gives full light. */
const FLASH = { share: 0.22, color: [0.8, 0.8, 1] };

// ---- all together ----------------------------------------------------------------------------------------

/** The biomes around a place: ids and how much each counts (any sum), and the one at the place itself. */
export interface Around { count: number; ids: Int32Array; weights: Float64Array; here: number }

export class AttributeLayers {
  /** What {@link compute} found last. */
  readonly values = Object.fromEntries(NAMES.map(n => [n, [...kindOf(n).start]])) as Values;
  /** Under the biomes: defaults and dimension type. */
  private readonly base: Values;
  private readonly arg: Value = [];
  private readonly mixed: Value = [];
  private readonly changed: Value = [];

  /** `biomes`: changes by numeric id. */
  constructor(dimension: Changes, private readonly biomes: ReadonlyArray<Changes | null | undefined>, private readonly timelines: readonly Timeline[]) {
    this.base = Object.fromEntries(NAMES.map((n) => {
      const v = [...kindOf(n).start], c = dimension[n];
      if (c) apply(v, c.op, c.arg);
      return [n, v];
    })) as Values;
  }

  /** `clock`: the day clock in ticks, days included. `rain` and `thunder` 0..1, thunder at most rain. */
  compute(clock: number, around: Around, rain: number, thunder: number, flash: boolean): Values {
    for (const name of NAMES) {
      const v = this.values[name], kind = kindOf(name);
      set(v, this.base[name]);
      this.biome(name, v, around, kind.whole === true);
      for (const t of this.timelines) { const track = t[name]; if (track) apply(v, track.op, sample(track, clock, this.arg)); }
      this.weather(v, RAIN[name], rain - thunder);
      this.weather(v, THUNDER[name], thunder);
      if (flash && name === 'sky_light_factor') v[0] = 1;
      if (flash && name === 'sky_color') for (let i = 0; i < 3; i++) v[i] += (FLASH.color[i] - v[i]) * FLASH.share;
      if (kind.min !== undefined) v[0] = Math.max(kind.min, v[0]);
      if (kind.max !== undefined) v[0] = Math.min(kind.max, v[0]);
    }
    return this.values;
  }

  private biome(name: Name, v: Value, around: Around, whole: boolean): void {
    if (whole || around.count < 2) {
      const c = this.biomes[whole || !around.count ? around.here : around.ids[0]]?.[name];
      if (c) apply(v, c.op, c.arg);
      return;
    }
    const { mixed, changed } = this;
    mixed.length = v.length;
    mixed.fill(0);
    let sum = 0, any = false;
    for (let k = 0; k < around.count; k++) {
      const c = this.biomes[around.ids[k]]?.[name], w = around.weights[k];
      sum += w;
      if (c) { set(changed, v); apply(changed, c.op, c.arg); any = true; }
      const from = c ? changed : v;
      for (let i = 0; i < v.length; i++) mixed[i] += from[i] * w;
    }
    if (any) for (let i = 0; i < v.length; i++) v[i] = mixed[i] / sum;
  }

  private weather(v: Value, c: Change | undefined, level: number): void {
    if (!c || level <= 0) return;
    const { changed } = this;
    set(changed, v);
    apply(changed, c.op, c.arg);
    for (let i = 0; i < v.length; i++) v[i] += (changed[i] - v[i]) * level;
  }
}

function set(out: Value, from: Value): void { out.length = from.length; for (let i = 0; i < from.length; i++) out[i] = from[i]; }
