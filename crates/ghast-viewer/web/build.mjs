#!/usr/bin/env node
/**
 * Builds the browser client into dist/ (committed, so the Rust crate embeds it and `cargo build` needs
 * no Node):
 *
 *   dist/page.html    the page template (%APP% %WORKER% are filled in by the server)
 *   dist/app.js       the page script (src/app.ts)
 *   dist/worker.js    the world worker (src/world/worker.ts)
 *
 *   node build.mjs           build
 *   node build.mjs --check   build in memory and fail if dist/ differs (stale bundles)
 *   node build.mjs --dev     unminified bundles with inline source maps (not for committing)
 */
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import * as esbuild from 'esbuild';

const HERE = path.dirname(fileURLToPath(import.meta.url));
const DIST = path.join(HERE, 'dist');
const check = process.argv.includes('--check');
const dev = process.argv.includes('--dev');

async function bundle(entry) {
  const r = await esbuild.build({
    entryPoints: [path.join(HERE, 'src', entry)], bundle: true, write: false, format: 'iife',
    minify: !dev, sourcemap: dev ? 'inline' : false,
    target: ['es2020', 'safari15'], legalComments: 'none', logLevel: 'warning', charset: 'utf8',
  });
  return Buffer.from(r.outputFiles[0].contents);
}

const [app, worker] = await Promise.all([bundle('app.ts'), bundle('world/worker.ts')]);
const out = {
  'page.html': fs.readFileSync(path.join(HERE, 'page.html')),
  'app.js': app,
  'worker.js': worker,
};

if (check) {
  const stale = Object.entries(out).filter(([name, body]) => {
    const f = path.join(DIST, name);
    return !fs.existsSync(f) || !fs.readFileSync(f).equals(body);
  }).map(([name]) => name);
  if (stale.length) {
    console.error(`dist/ is stale (${stale.join(', ')}): run \`npm run build\` and commit dist/`);
    process.exit(1);
  }
  console.log('dist/ is up to date');
} else {
  fs.mkdirSync(DIST, { recursive: true });
  for (const [name, body] of Object.entries(out)) fs.writeFileSync(path.join(DIST, name), body);
  const kb = (b) => `${(b.length / 1024).toFixed(0)} KB`;
  console.log(`dist/: app.js ${kb(app)}, worker.js ${kb(worker)}${dev ? ' (dev)' : ''}`);
}
