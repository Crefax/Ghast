/// <reference lib="dom" />
/**
 * The statistics overlay and the hooks for tools (window.__viewer…, web/README.md).
 *
 * Latency probe: every POSE carries the server's clock at the tick; the first picture after it arrives records
 * (estimated server time at that picture − tick time). The overlay shows its average and p95, the network RTT, the
 * pose buffer delay, fps and bandwidth.
 */
import type { CameraControl } from '../camera.js';
import type { Samples } from '../clock.js';
import type { Net } from '../net.js';
import type { Frame, FrameBuilder } from '../render/frame.js';
import type { Lightning } from '../render/lightning.js';
import type { EntityScene } from '../render/entity/scene.js';
import type { Effects } from '../render/particles/index.js';
import type { WorldScene } from '../render/scene.js';
import type { Session } from '../session.js';
import { byId } from './info.js';
import { stored } from './options.js';

declare global {
  interface Window {
    __viewerStats?: () => Record<string, unknown>;
    __viewerReset?: () => void;
    __viewerEntities?: () => unknown[];
    /** The free camera at a place in world coordinates (radians; yaw 0 looks to −z), for the screenshot tool. */
    __viewerCam?: (x: number, y: number, z: number, yaw: number, pitch: number) => void;
  }
}

export interface DebugSources {
  net: Net; session: Session; camera: CameraControl; builder: FrameBuilder;
  scene: WorldScene; entities: EntityScene; particles: Effects; lightning: Lightning;
  /** Script time of the last pictures (ms) and of the terrain passes in them (sums since the last reset). */
  script: Samples; passes: { opaque: number; translucent: number; frames: number };
  gpu: { cost: number };
}

export class DebugOverlay {
  private readonly box = byId('debug');
  private shown: boolean;
  private last = 0;

  constructor(private readonly s: DebugSources, open: boolean) {
    this.shown = open || stored.get('viewer-debug') === '1';
    this.box.hidden = !this.shown;
    byId('dbg').addEventListener('click', () => {
      this.shown = !this.shown;
      this.box.hidden = !this.shown;
      stored.set('viewer-debug', this.shown ? '1' : '0');
    });
    this.hooks();
  }

  /** Four times a second while it is open. */
  update(f: Frame): void {
    if (!this.shown || Math.floor(f.now / 250) === this.last) return;
    this.last = Math.floor(f.now / 250);
    const { net, session, builder, scene, entities, particles, script, gpu } = this.s, { times, latency } = builder, ns = net.stats(), w = scene.link.stats;
    this.box.textContent = [
      `FPS ${(1000 / times.mean(30)).toFixed(0)}  frame p95 ${times.quantile(0.95).toFixed(1)} ms  resolution ${f.width}×${f.height}`,
      `cost of a frame: script ${script.mean(30).toFixed(1)} ms  graphics ${gpu.cost.toFixed(1)} ms`,
      `latency (tick→frame) avg ${latency.mean().toFixed(0)} ms  p95 ${latency.quantile(0.95).toFixed(0)} ms`,
      `RTT ${ns.rtt.toFixed(0)} ms  arrival ${session.delay.lag.toFixed(0)} ms  buffer ${f.delay.toFixed(0)} ms`,
      `net ${(ns.bytesPerSec / 1024).toFixed(1)} KB/s  total ${(ns.total / 1048576).toFixed(2)} MB`,
      `sections ${scene.count}  drawn ${scene.drawn}  quads ${(scene.quads / 1000).toFixed(0)}k  GPU ${(scene.gpuBytes / 1048576).toFixed(1)} MB`,
      `mesh ${w.meshed} (${w.meshed ? (w.meshMs / w.meshed).toFixed(1) : 0} ms)  columns ${w.columns}`,
      `entities ${Object.entries(entities.stats).map(([k, v]) => `${k} ${+v.toFixed(2)}`).join('  ')}`,
      `particles ${particles.count} (level ${particles.level})  ${particles.cost.tick.toFixed(2)} ms a tick, ${particles.cost.draw.toFixed(2)} a picture`,
    ].join('\n');
  }

  private hooks(): void {
    const { net, session, camera, builder, scene, entities, particles, lightning, script, passes, gpu } = this.s, { times, latency, frame } = builder, { link } = scene;
    const signs = (): number => { let n = 0; for (const list of link.tiles.values()) for (const t of list) if (t.data.kind === 'sign') n++; return n; };
    window.__viewerReset = () => { latency.clear(); times.clear(); passes.opaque = passes.translucent = passes.frames = 0; };
    window.__viewerCam = (x, y, z, yaw, pitch) => { camera.place({ x, y: y - session.worldMinY, z, yaw, pitch }); };
    window.__viewerEntities = () => entities.list();
    window.__viewerStats = () => ({
      fps: 1000 / times.mean(60), frameP95: times.quantile(0.95), jsMs: script.mean(), gpuMs: gpu.cost,
      latencyAvg: latency.mean(), latencyP95: latency.quantile(0.95), rtt: net.rtt, bytes: net.total,
      sections: scene.count, quads: scene.quads, draws: scene.drawn, gpuBytes: scene.gpuBytes, ...link.stats, entities: entities.crowd.members.size,
      width: frame.width, height: frame.height, inGame: session.inGame, mode: camera.mode, signs: signs(),
      opaqueMs: passes.opaque / Math.max(1, passes.frames), translucentMs: passes.translucent / Math.max(1, passes.frames),
      particles: particles.count, particlesDrawn: particles.drawn, fxLevel: particles.level, particlesMs: { ...particles.cost }, bolts: lightning.bolts.length, crowd: entities.stats,
    });
  }
}
