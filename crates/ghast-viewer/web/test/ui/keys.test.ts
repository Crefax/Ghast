/// <reference lib="dom" />
/** The command keys (ui/keys.ts): what counts as one, held keys, taking them back. */
import { describe, expect, it } from 'vitest';
import { Keys } from '../../src/ui/keys.js';

function keyboard() {
  const on: Record<string, (e: unknown) => void> = {};
  const keys = new Keys({ addEventListener: (type: string, f: (e: unknown) => void) => { on[type] = f; } } as unknown as Window);
  const press = (code: string, more: Partial<KeyboardEvent> & { tag?: string } = {}): boolean => {
    let ours = false;
    on.keydown({ code, key: '', ctrlKey: false, metaKey: false, altKey: false, shiftKey: false, repeat: false, isComposing: false, target: { matches: (s: string) => !!more.tag && s.includes(more.tag) }, preventDefault: () => { ours = true; }, ...more });
    return ours;
  };
  return { keys, press, release: (code: string) => on.keyup({ code }), blur: () => on.blur({}) };
}

describe('command keys', () => {
  it('do nothing while somebody types, or together with Ctrl', () => {
    const { keys, press } = keyboard();
    let n = 0;
    keys.add({ code: 'KeyO', name: 'O', does: '', press: () => { n++; } });
    expect([press('KeyO'), press('KeyO', { tag: 'select' }), press('KeyO', { ctrlKey: true }), press('KeyP'), press('KeyO', { repeat: true })]).toEqual([true, false, false, false, true]);
    expect(n).toBe(1);
  });
  it('tell Shift apart only where it matters, and find a sign wherever the keyboard has it', () => {
    const { keys, press } = keyboard(), seen: string[] = [];
    keys.add(
      { code: ['Digit1', 'Digit2'], shift: false, name: '', does: '', press: (e) => seen.push(e.code) },
      { code: ['Digit1', 'Digit2'], shift: true, name: '', does: '', press: (e) => seen.push(`shift ${e.code}`) },
      { code: '.', name: '', does: '', press: () => seen.push('stop') },
      { code: 'KeyB', name: '', does: '', when: () => seen.length > 3, press: () => seen.push('back') },
    );
    press('KeyB'); press('Digit2'); press('Digit1', { shiftKey: true }); press('Slash', { key: '.' }); press('Period', { key: ':' }); press('KeyB');
    expect(seen).toEqual(['Digit2', 'shift Digit1', 'stop']);
    seen.push('x');
    press('KeyB');
    expect(seen.at(-1)).toBe('back');
  });
  it('are let go when the page loses the keyboard, and when they are taken back', () => {
    const { keys, press, release, blur } = keyboard();
    let held = 0;
    const back = keys.add({ code: 'KeyC', name: '', does: '', press: () => { held++; }, release: () => { held--; } });
    press('KeyC');
    expect(held).toBe(1);
    release('KeyC'); release('KeyC');
    expect(held).toBe(0);
    press('KeyC'); blur();
    expect(held).toBe(0);
    press('KeyC'); back();
    expect(held).toBe(0);
    expect([press('KeyC'), keys.list.length]).toEqual([false, 0]);
  });
});
