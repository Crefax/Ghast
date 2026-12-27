/**
 * Small texts: names out of ids, the header, and what an old recording says of entities that are drawn as something else.
 * Pure functions.
 */

/** Revision 1's `ENTITY` message: what an entity really is. */
export interface EntityText { id: number; type: string; name: string; standIn: boolean; item?: { id: string; name: string; count: number; standIn: boolean } }

/** The mark of a stand-in icon / model (the 1.8.9 assets have no such thing). */
export const STAND_IN = '≈';

const ROMAN = ['', 'I', 'II', 'III', 'IV', 'V', 'VI', 'VII', 'VIII', 'IX', 'X'];
/** Enchantment levels the way the game writes them (roman up to X, then digits). */
export function roman(n: number): string { return n >= 0 && n < ROMAN.length ? ROMAN[n] : String(n); }

/** `minecraft:fire_aspect` → `Fire Aspect`. */
export function titleCase(id: string): string {
  return id.replace(/^[a-z0-9_.-]+:/, '').split('_').filter(Boolean).map(w => w[0].toUpperCase() + w.slice(1)).join(' ');
}

/** The header suffix: the session's version, and the one whose assets it is drawn with when that is another. */
export function gameLine(hello: { game?: string; drawnWith?: string }): string {
  return hello.game ? ` · ${hello.game}${hello.drawnWith ? ` (drawn with ${hello.drawnWith} assets)` : ''}` : '';
}
