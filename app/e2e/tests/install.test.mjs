// e2e: the real SpotibarX debug build run as an installed copy, its install and Start menu folders in a
// temp folder (SPOTIBARX_INSTALL_DIR, SPOTIBARX_START_MENU). The widget is otherwise the only way in, so
// without the Start menu entry a user who quits has no way to find SpotibarX and start it again.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { copyFileSync, existsSync, mkdirSync, mkdtempSync, realpathSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { EXE, until } from '../lib/app.mjs';
import { suite } from '../lib/suite.mjs';

const t = suite();

const shortcutTarget = link => execFileSync('powershell', ['-NoProfile', '-Command',
  `(New-Object -ComObject WScript.Shell).CreateShortcut('${link}').TargetPath`]).toString().trim();

test('the installed copy puts "SpotibarX" in the Start menu, pointing at itself', async () => {
  const dir = mkdtempSync(join(tmpdir(), 'spotibarx-install-'));
  const install = join(dir, 'install');
  const menu = join(dir, 'Start Menu', 'Programs');
  const exe = join(install, 'spotibarx.exe');
  mkdirSync(install);
  copyFileSync(EXE, exe);
  try {
    await t.start({ exe, env: { SPOTIBARX_INSTALL_DIR: install, SPOTIBARX_START_MENU: menu } });
    const link = join(menu, 'SpotibarX.lnk');
    await until(() => existsSync(link), 'SpotibarX.lnk in the Start menu');
    assert.equal(realpathSync.native(shortcutTarget(link)).toLowerCase(), realpathSync.native(exe).toLowerCase(), 'the shortcut starts the installed copy');
  } finally {
    await t.app?.stop();
    t.app = null;
    rmSync(dir, { recursive: true, force: true });
  }
});
