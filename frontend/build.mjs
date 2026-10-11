import { build } from 'esbuild';
import { execFileSync } from 'node:child_process';
import { mkdirSync, readFileSync } from 'node:fs';
import { createRequire } from 'node:module';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const root = path.dirname(fileURLToPath(import.meta.url));
const output = path.resolve(root, process.argv[2] || '../public/card');
const require = createRequire(import.meta.url);
const cliPackage = require.resolve('@tailwindcss/cli/package.json');
const cli = JSON.parse(readFileSync(cliPackage, 'utf8'));
mkdirSync(output, { recursive: true });

await build({
  entryPoints: [path.join(root, 'src/entry.tsx')],
  outfile: path.join(output, 'comet-card.js'),
  bundle: true,
  minify: true,
  format: 'iife',
  platform: 'browser',
  target: 'es2020',
  tsconfig: path.join(root, 'tsconfig.json'),
  define: { 'process.env.NODE_ENV': '"production"' },
  legalComments: 'eof',
  logLevel: 'info',
});

execFileSync(process.execPath, [
  path.resolve(path.dirname(cliPackage), typeof cli.bin === 'string' ? cli.bin : cli.bin.tailwindcss),
  '--input', path.join(root, 'src/styles.css'),
  '--output', path.join(output, 'comet-card.css'),
  '--minify',
], { cwd: root, stdio: 'inherit' });
