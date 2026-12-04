import test from 'node:test';
import assert from 'node:assert/strict';
import {copyFileSync, mkdtempSync, readFileSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {spawnSync} from 'node:child_process';
import {copyCliNotices} from './package-third-party.mjs';

test('desktop resources and the packed CLI contain the exact CHM license', t => {
  const root = resolve('.');
  const license = readFileSync(join(root, 'core/vendor/libchm/LICENSE'));
  assert.deepEqual(readFileSync(join(root, 'src-tauri/licenses/LIBCHM.txt')), license);
  const desktop = JSON.parse(readFileSync(join(root, 'src-tauri/tauri.conf.json'), 'utf8'));
  const windows = JSON.parse(readFileSync(join(root, 'src-tauri/tauri.windows.conf.json'), 'utf8'));
  assert.ok(desktop.bundle.resources.includes('licenses/LIBCHM.txt'));
  assert.equal(windows.bundle.resources['licenses/LIBCHM.txt'], 'licenses/LIBCHM.txt');
  const dir = mkdtempSync(join(tmpdir(), 'sag-license-pack-'));
  t.after(() => rmSync(dir, {recursive: true, force: true}));
  copyFileSync(join(root, 'npm/sag/package.json'), join(dir, 'package.json'));
  copyCliNotices(root, dir);
  assert.deepEqual(readFileSync(join(dir, 'licenses/LIBCHM.txt')), license);
  const npm = process.platform === 'win32' ? 'npm.cmd' : 'npm';
  const result = spawnSync(npm, ['pack', '--dry-run', '--json', '--ignore-scripts', '--cache', join(dir, 'cache')], {cwd:dir, encoding:'utf8', shell:process.platform === 'win32'});
  assert.equal(result.status, 0, result.stderr);
  assert.ok(JSON.parse(result.stdout)[0].files.some(file => file.path === 'licenses/LIBCHM.txt'));
});
