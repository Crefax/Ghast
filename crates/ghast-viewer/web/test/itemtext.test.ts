/** Names out of ids, and the header (itemtext.ts). */
import { describe, expect, it } from 'vitest';
import { gameLine, roman, titleCase } from '../src/ui/itemtext.js';

describe('small texts', () => {
  it('levels and names', () => {
    expect([roman(4), roman(12)]).toEqual(['IV', '12']);
    expect([titleCase('minecraft:fire_aspect'), titleCase('dirt')]).toEqual(['Fire Aspect', 'Dirt']);
  });
  it('the header names the game', () => {
    expect(gameLine({ game: '26.1', drawnWith: '1.8.9' })).toBe(' · 26.1 (drawn with 1.8.9 assets)');
    expect([gameLine({ game: '26.4.1' }), gameLine({})]).toEqual([' · 26.4.1', '']);
  });
});
