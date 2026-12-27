/** What the bot's steps do to its view (anim.ts): bobbing, the tilt of a hit, how long an item is in use. The eyes: env.test.ts. */
import { describe, expect, it } from 'vitest';
import { HURT_TICKS, advanceFirstPerson, bobMatrix, firstPerson, stepFirstPerson } from '../src/render/entity/anim.js';

describe('the bot\'s view', () => {
  it('bobs only while it walks on the ground, and tilts when it is hurt', () => {
    const f = firstPerson();
    for (let i = 0; i < 20; i++) stepFirstPerson(f, 0, 4, 0, true, false);
    const still = bobMatrix(new Float32Array(16), f, 0.5);
    expect([...still]).toEqual([1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1]);
    for (let i = 0; i < 20; i++) stepFirstPerson(f, (i + 1) * 0.2158, 4, 0, true, false);
    expect(f.bob).toBeCloseTo(0.1, 2);
    const walking = bobMatrix(new Float32Array(16), f, 0.3);
    expect(Math.abs(walking[13]) + Math.abs(walking[12])).toBeGreaterThan(0.001);
    f.hurt = HURT_TICKS - 2; // the tilt peaks a couple of ticks after the hit
    f.bob = f.prevBob = 0;
    const hurt = bobMatrix(new Float32Array(16), f, 0.2, false);
    expect(Math.abs(hurt[1])).toBeGreaterThan(0.1); // rolled about z
    for (let i = 0; i < 20; i++) stepFirstPerson(f, 4.316 + (i + 1) * 0.2158, 4, 0, false, false);
    expect([f.bob < 0.001, f.hurt]).toEqual([true, 0]);
  });

  it('counts the ticks an item is in use, and does not walk when it is teleported', () => {
    const f = firstPerson();
    stepFirstPerson(f, 0, 4, 0, true, true);
    stepFirstPerson(f, 0, 4, 0, true, true);
    expect(f.use).toBe(1);
    stepFirstPerson(f, 0, 4, 0, true, false);
    expect(f.use).toBe(-1);
    stepFirstPerson(f, 500, 4, 0, true, false);
    expect(f.walked).toBe(0);
  });

  it('steps whole ticks of page time and gives the part of the next one', () => {
    const f = firstPerson();
    let steps = 0;
    expect(advanceFirstPerson(f, 120, () => { steps++; })).toBeCloseTo(0.4, 5);
    expect(steps).toBe(2);
    expect(advanceFirstPerson(f, 5000, () => { steps++; })).toBeCloseTo(0, 5); // away for 5 s: one tick, not a hundred
    expect(steps).toBe(3);
  });
});
