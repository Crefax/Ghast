/// <reference lib="dom" />
/** Making elements, and which keys are the page's. */

export function el<K extends keyof HTMLElementTagNameMap>(tag: K, props: Partial<HTMLElementTagNameMap[K]> = {}): HTMLElementTagNameMap[K] {
  return Object.assign(document.createElement(tag), props);
}

export function button(text: string, title: string, click: () => void): HTMLButtonElement {
  const b = el('button', { type: 'button', textContent: text, title });
  b.addEventListener('click', click);
  return b;
}

/** Whether a key press is typed into something on the page (a field, a list, a switch): it is not a command then. */
export const typed = (e: KeyboardEvent): boolean => (e.target as Element | null)?.matches?.('input, select, textarea, button, a, [contenteditable]') === true;
