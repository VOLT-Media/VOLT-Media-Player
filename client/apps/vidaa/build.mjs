import { cpSync, existsSync, mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import { dirname, join, resolve, isAbsolute, relative } from 'node:path';
import { fileURLToPath } from 'node:url';
import { spawnSync } from 'node:child_process';
import { wasmFeatures } from './wasm-features.mjs';

const source = dirname(fileURLToPath(import.meta.url));
const repo = resolve(source, '../../..');
const args = process.argv.slice(2);
if (args.length !== 2 || args[0] !== '--output') throw new Error('Usage: node client/apps/vidaa/build.mjs --output <new output directory>');
const output = resolve(args[1]);
const within = relative(repo, output);
if (!within || within.startsWith('..') || isAbsolute(within) || existsSync(output)) throw new Error('Use a new output folder within the repository. Existing files will not be overwritten.');
const web = join(repo, 'client/apps/web');
if (!existsSync(join(web, 'pkg/volt_client_wasm_bg.wasm'))) throw new Error('Build the current shared WASM runtime first with cargo xtask web build.');
const runtimeFeatures = wasmFeatures(readFileSync(join(web, 'pkg/volt_client_wasm_bg.wasm')));
const probedFeatures = new Set(['mutable-globals', 'nontrapping-fptoint', 'bulk-memory', 'sign-ext', 'reference-types', 'multivalue']);
if (runtimeFeatures.some(feature => !probedFeatures.has(feature))) throw new Error(`Add a TV startup probe for the new WASM requirement: ${runtimeFeatures.join(', ')}`);
mkdirSync(output, { recursive: true });
const build = spawnSync(process.execPath, [join(web, 'node_modules/vite/bin/vite.js'), 'build', '--target', 'chrome77', '--outDir', join(output, 'player')], { cwd: web, stdio: 'inherit' });
if (build.status !== 0) throw new Error('VIDAA player build failed.');
cpSync(join(source, 'launcher'), join(output, 'launcher'), { recursive: true });
cpSync(join(repo, 'resources/brand/volt-mark.svg'), join(output, 'launcher/volt-mark.svg'));
cpSync(join(repo, 'client/packages/web-ui/src/fonts'), join(output, 'launcher/fonts'), { recursive: true });
cpSync(join(source, 'compatibility.css'), join(output, 'player/vidaa-compatibility.css'));
cpSync(join(source, 'bootstrap.js'), join(output, 'player/vidaa-bootstrap.js'));
cpSync(join(source, 'README.md'), join(output, 'README.md'));
writeFileSync(join(output, 'deployment.json'), JSON.stringify({
  application: 'Volt', platform: 'vidaa', packaging: 'hosted-html5',
  launchPath: '/player/', playerBasePath: '/player/',
  launcherPath: '/launcher/index.html', javascriptTarget: 'Chrome 77',
  wasmTargetFeatures: runtimeFeatures, browserCompatibility: 'Requires successful startup probes; Chrome 77 runtime is not claimed.',
  requires: ['WebAssembly', 'Promise', 'HTML5 video', 'network access to your Volt server'],
  certification: 'not-certified', generatedAt: new Date().toISOString(),
}, null, 2));
let index = readFileSync(join(output, 'player/index.html'), 'utf8');
if (!index.includes('/player/assets/')) throw new Error('Unexpected asset base; serve the player at /player/.');
// A classic bootstrap can explain unsupported browser/WASM failures even when
// an old TV cannot execute the main ES module at all.
const entry = /<script\b[^>]*type="module"[^>]*src="([^"]+)"[^>]*><\/script>/;
if (!entry.test(index)) throw new Error('The Vite module entry point was not found.');
index = index.replace(entry, '<script defer src="/player/vidaa-bootstrap.js" data-entry="$1"></script>');
index = index.replace('</head>', '<link rel="stylesheet" href="/player/vidaa-compatibility.css">\n</head>');
writeFileSync(join(output, 'player/index.html'), index);
console.log(`VIDAA hosted app built: ${output}`);
