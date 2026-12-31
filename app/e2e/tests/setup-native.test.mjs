// Native setup runs on the driver's private desktop with unique debug registry/data profiles.
// The browser request is intercepted by the debug build; no real Spotify credentials are used.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { rmSync } from 'node:fs';
import { join } from 'node:path';
import { App, CLIENT_ID, Driver, EXE, regValue, until } from '../lib/app.mjs';

test('native first-time setup opens the dashboard once and exposes a copyable redirect URI', async () => {
  const driver = await Driver.start();
  const profile = 'setup' + process.pid + Date.now();
  const key = 'HKCU\\Software\\SpotibarX-' + profile;
  const existing = profile + 'saved';
  const savedKey = 'HKCU\\Software\\SpotibarX-' + existing;
  const uri = 'http://127.0.0.1:8990/login';
  const processes = [];
  const ready = app => app.lines.filter(l => l.startsWith('setup-test: dialog ready, dashboard='));
  const start = async p => {
    const app = await driver.run(EXE, { SPOTIBARX_PROFILE: p, SPOTIBARX_NO_BROWSER: '1' });
    processes.push(app);
    await until(() => ready(app).length === 1, 'native setup dialog initialized');
    await until(async () => (await driver.cmd('setup-visible ' + app.pid)).visible, 'native setup dialog');
    return app;
  };
  const control = (app, id) => driver.cmd('setup-control ' + app.pid + ' ' + id);
  const dashboard = app => ready(app).filter(l => l.endsWith('=true')).length;
  const stop = async app => { await app.kill(); await app.exited; };
  try {
    let app = await start(profile);
    await until(() => dashboard(app) === 1, 'one automatic dashboard request');
    assert.equal(regValue('DashboardOpened', key), 1);
    const field = await control(app, 211);
    assert.equal(field.name, 'Redirect URI');
    assert.equal(field.value, uri);
    assert.equal(field.role, 42); // native text control
    assert.ok(field.state & 0x40, 'read-only but selectable text');
    assert.equal((await control(app, 212)).role, 43); // native push button
    await driver.cmd('setup-key ' + app.pid + ' 212');
    await until(async () => (await control(app, 212)).name === 'Copied', 'keyboard copy feedback');
    assert.equal((await driver.cmd('clipboard-text')).text, uri);
    await until(async () => (await control(app, 212)).name === 'Copy', 'copy feedback resets');
    await driver.cmd('setup-press ' + app.pid + ' 212');
    await until(async () => (await control(app, 212)).name === 'Copied', 'accessible copy action');
    assert.equal((await driver.cmd('clipboard-text')).text, uri);
    // Cancel without saving a Client ID and retry in the same process.
    await driver.cmd('setup-press ' + app.pid + ' 2');
    await until(async () => !(await driver.cmd('setup-visible ' + app.pid)).visible, 'setup cancelled');
    await driver.cmd('attach ' + app.pid);
    const panel = new App(app, driver);
    await panel.press('Sign in');
    await until(() => ready(app).length === 2, 'setup retried');
    assert.equal(dashboard(app), 1, 'retry does not reopen the dashboard');
    await stop(app);

    app = await start(profile);
    assert.equal(regValue('DashboardOpened', key), 1);
    assert.equal(dashboard(app), 0, 'restart with no Client ID does not reopen the browser');
    await stop(app);

    execFileSync('reg.exe', ['add', savedKey, '/v', 'ClientId', '/t', 'REG_SZ', '/d', CLIENT_ID, '/f']);
    app = await start(existing); // missing Soloist path still opens setup, but not the dashboard
    assert.equal(dashboard(app), 0, 'saved Client ID never opens the dashboard automatically');
    assert.equal(regValue('DashboardOpened', savedKey), null);
    assert.equal(regValue('ClientId', savedKey), CLIENT_ID);
    await stop(app);
  } finally {
    for (const app of processes) if (app.exitCode === null) await stop(app);
    driver.stop();
    for (const p of [profile, existing]) {
      try { execFileSync('reg.exe', ['delete', 'HKCU\\Software\\SpotibarX-' + p, '/f'], { stdio: 'ignore' }); } catch {}
      rmSync(join(process.env.LOCALAPPDATA, 'SpotibarX-' + p), { recursive: true, force: true });
    }
  }
});
