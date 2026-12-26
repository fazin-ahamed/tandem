// SPDX-License-Identifier: AGPL-3.0-only
// Make a private build folder for T3's “Use Custom Frontend” menu. The installed
// app and its settings are read-only. Never publish this per-device folder.
import { createHash } from 'node:crypto';
import { mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import ts from 'typescript';

const [archive, state, output] = process.argv.slice(2);
if (!output) throw new Error('Usage: node desktop.mjs APP.ASAR TANDEM_STATE NEW_DIRECTORY');
const code = readFileSync(join(state, 't3.code'), 'utf8');
if (!/^\d{1,5}:[0-9a-f-]{36}$/.test(code)) throw new Error('Run tandem recovery --desktop first');
const [port, key] = code.split(':');
const data = readFileSync(archive);
const offset = 8 + data.readUInt32LE(4);
const root = JSON.parse(data.toString('utf8', 16, 16 + data.readUInt32LE(12))).files;
function bytes(file) {
  const start = offset + Number(file.offset);
  const buf = data.subarray(start, start + file.size);
  if (file.link || file.unpacked || file.integrity?.algorithm !== 'SHA256' ||
      createHash('sha256').update(buf).digest('hex') !== file.integrity.hash)
    throw new Error('Unexpected T3 archive or mismatched checksum');
  return buf;
}
const version = JSON.parse(bytes(root['package.json'])).version;
const client = root.apps.files.server.files.dist.files.client.files;
const index = bytes(client['index.html']).toString();
if (!index.includes('</body>') || client['tandem-trial']) throw new Error('Unsupported frontend');
process.umask(0o077);
mkdirSync(output);
function copy(files, folder) {
  for (const [name, item] of Object.entries(files)) {
    if (name === '.' || name === '..' || !name || /[\\/]/.test(name)) throw new Error('Invalid path');
    if (folder === output && name === 'index.html') continue;
    const dest = join(folder, name);
    if (item.files) {
      mkdirSync(dest);
      copy(item.files, dest);
    } else writeFileSync(dest, bytes(item), {flag: 'wx'});
  }
}
copy(client, output);
const trial = join(output, 'tandem-trial');
mkdirSync(trial);
for (const name of ['recovery', 't3-interactions', 't3-desktop']) {
  const source = readFileSync(new URL('./src/lib/' + name + '.ts', import.meta.url), 'utf8');
  const js = ts.transpileModule(source, {
    compilerOptions: { target: ts.ScriptTarget.ES2022, module: ts.ModuleKind.ESNext },
  }).outputText;
  writeFileSync(join(trial, name + '.js'), js, {flag: 'wx'});
}
writeFileSync(join(trial, 'start.js'),
  "import { connect } from './t3-desktop.js';\nconnect(" + Number(port) + ", " + JSON.stringify(key) + ");\n");
writeFileSync(join(output, 'index.html'), index.replace('</body>',
  '<script type="module" src="/tandem-trial/start.js"></script>\n</body>'));
console.log('Private frontend for T3 Desktop', version, 'ready in', output);
