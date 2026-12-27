/**
 * What the picture of a game version does differently: one row per range of versions, chosen by the game
 * version the server names in HELLO / STATE (none: 1.8.9).
 */
export interface VersionProfile {
  /** The first version of the row: the minor of 1.x, else major.minor (26.04 for 26.4). */
  from: number;
  /** Look and HUD family; it also picks the formulas of light, sky and fog (render/env.ts, render/light-tone.ts). */
  family: 'legacy' | 'classic' | 'modern';
  /** Bottom of the clouds, world y (26.x: when the dimension type does not say). */
  cloudY: number;
  /** Where the fog of the view distance begins, for a view of `far` blocks (it ends there). */
  fogStart(far: number): number;
  /** The fog is a cylinder around the camera (the larger of the horizontal and the vertical distance), else a sphere. */
  fogCylinder: boolean;
  /** Far blocks fade into the sky behind them, else into the one colour of the fog. */
  fogOverSky: boolean;
  /** The sky fades into the fog below the horizon, else sun and moon can be seen down there. */
  skyCover: boolean;
  /** The brightness setting of a new installation. */
  brightness: number;
  /** Eye height of a sneaking player, and of one that swims, crawls or glides. */
  sneakEye: number;
  lowEye: number;
  /** The camera goes half the way to a new eye height in every tick (else it is there at once). */
  eyeEases: boolean;
  /** The bot's own model sinks 1/8 block while it sneaks, like the other players'. */
  selfSinks: boolean;
  /** Falling and jumping turn the view up and down. */
  fallTilts: boolean;
  /** Strength of the picture over the screen while the eyes are under water. */
  waterOverlay: number;
  /** Width of the lines around the targeted block for a picture of `width` pixels. */
  outlineWidth(width: number): number;
}

/** Eye height of a standing player. */
export const STANDING_EYE = 1.62;

const quarter = (far: number): number => far * 0.75;
const tenth = (far: number): number => far - Math.max(4, Math.min(64, far / 10));
const thick = (width: number): number => Math.max(2.5, (width / 1920) * 2.5);

const LEGACY: VersionProfile = {
  from: 8, family: 'legacy', cloudY: 128.33, fogStart: quarter, fogCylinder: false, fogOverSky: false, skyCover: false, brightness: 0,
  sneakEye: 1.54, lowEye: 1.62, eyeEases: false, selfSinks: false, fallTilts: true, waterOverlay: 0.5, outlineWidth: () => 2,
};
const CLASSIC: VersionProfile = {
  ...LEGACY, from: 14, family: 'classic', sneakEye: 1.27, lowEye: 0.4, eyeEases: true, selfSinks: true, fallTilts: false, waterOverlay: 0.1, outlineWidth: thick,
};
const MODERN: VersionProfile = { ...CLASSIC, from: 26, family: 'modern', cloudY: 192.33, fogStart: tenth, fogCylinder: true, brightness: 0.5 };

const PROFILES: readonly VersionProfile[] = [
  LEGACY,
  { ...LEGACY, from: 9, lowEye: 0.4, selfSinks: true },
  CLASSIC,
  MODERN,
  { ...MODERN, from: 26.04, fogOverSky: true, skyCover: true },
];

/** The profile of a game version ("1.12.2", "26.4.1"); 1.8.9's when the server names none. */
export function profileOf(game?: string): VersionProfile {
  const [major, minor = 0] = (game ?? '1.8.9').split('.').map(Number);
  const v = major === 1 ? minor : major + minor / 100;
  let out = PROFILES[0];
  for (const p of PROFILES) if (v >= p.from) out = p;
  return out;
}
