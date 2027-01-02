// e2e: the real SpotibarX debug build run as an installed copy, its install and Start menu folders in a
// temp folder (SPOTIBARX_INSTALL_DIR, SPOTIBARX_START_MENU). The widget is otherwise the only way in, so
// without the Start menu entry a user who quits has no way to find SpotibarX and start it again.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { copyFileSync, existsSync, readFileSync, mkdirSync, mkdtempSync, realpathSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { EXE, regValue, until } from '../lib/app.mjs';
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


test('optional updater checks verified release metadata, waits for approval, and rejects a bad download', async () => {
  const dir = mkdtempSync(join(tmpdir(), 'spotibarx-update-'));
  const install = join(dir, 'install'), menu = join(dir, 'menu');
  const exe = join(install, 'spotibarx.exe');
  mkdirSync(install); copyFileSync(EXE,exe);
  const original = readFileSync(exe);
  const root = '/repos/tristanvibritannia/SpotibarX/';
  const target = 'a'.repeat(40);
  const asset = Buffer.from('MZnot-a-verified-asset');
  t.fake.state.githubRelease = {draft:false,prerelease:false,tag_name:'v9.0.0',target_commitish:target,
    assets:[{name:'SpotibarX.exe',state:'uploaded',id:42,size:asset.length,digest:'sha256:'+'b'.repeat(64)}]};
  t.fake.state.githubCommit = {sha:target,commit:{committer:{name:'GitHub'},verification:{verified:true,reason:'valid'}}};
  t.fake.state.githubAsset = asset;
  try {
    const app = await t.start({ exe, settings:{AutoUpdates:0},env:{SPOTIBARX_INSTALL_DIR:install,SPOTIBARX_START_MENU:menu} });
    await app.press('Settings');
    assert.equal(t.fake.find('GET',root+'releases/latest').length,0,'opt-out prevents automatic checks');
    await app.press('Check for updates');
    await app.waitFor('Install v9.0.0');
    assert.equal(t.fake.find('GET',root+'commits/v9.0.0').length,1);
    assert.equal(t.fake.find('GET',root+'releases/assets/42').length,0,'no download before confirmation');
    await app.press('Install v9.0.0');
    await app.waitFor('Retry update check');
    assert.equal(t.fake.find('GET',root+'releases/assets/42').length,1);
    assert.deepEqual(readFileSync(exe),original,'bad hash leaves installed executable untouched');
    await app.press('Automatic updates');
    await until(()=>regValue('AutoUpdates')===1,'automatic updates enabled');
    await app.press('Automatic updates');
    await until(()=>regValue('AutoUpdates')===0,'automatic updates disabled');
  } finally {
    await t.app?.stop(); t.app=null;
    rmSync(dir,{recursive:true,force:true});
  }
});
