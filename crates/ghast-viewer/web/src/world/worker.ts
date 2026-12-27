/** The world worker's entry: ties the engine to the worker's own port and clock. */
import { Engine } from './engine.js';
import type { ToWorker } from './messages.js';

declare const self: { postMessage(m: unknown, transfer?: Transferable[]): void; onmessage: ((e: MessageEvent) => void) | null };

/** A message to oneself comes after those that wait, and at once: timers of 0 ms are held back to 4 ms. */
const channel = new MessageChannel();
let task: (() => void) | null = null;
channel.port1.onmessage = () => { const t = task; task = null; t?.(); };

const engine = new Engine({
  post: (m, transfer) => self.postMessage(m, transfer),
  later: (t) => { task = t; channel.port2.postMessage(0); },
  after: (ms, t) => { const timer = setTimeout(t, ms); return () => clearTimeout(timer); },
});

self.onmessage = (e: MessageEvent<ToWorker>) => { void engine.receive(e.data); };
