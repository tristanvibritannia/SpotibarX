// Runs on the hosted runner using the real test desktop, fake HTTPS Spotify and actual app.
// No timeout, missing window, or generic startup error is evidence of the approved exception.
import { join } from 'node:path';
import { APP_DIR, CLIENT_ID, Driver, launch, resetProfile, until } from './lib/app.mjs';
import { startFakeSpotify } from './lib/fake-spotify.mjs';
import { appendFileSync } from 'node:fs';
import { execFile } from 'node:child_process';
import { promisify } from 'node:util';

const fake = await startFakeSpotify({ certDir: join(APP_DIR, '..', '.tmp', 'e2e', 'cert'), clientId: CLIENT_ID });
let driver, app, result;
try {
  driver = await Driver.start();
  await resetProfile(driver);
  // Use the same isolated stand-in taskbar that widget.test.mjs creates; otherwise
  // the private desktop has no taskbar to measure placement against.
  await driver.cmd('taskbar');
  // Include the fixture's credential preparation and desktop attach in this reproducible
  // harness-to-window timing; this is not a real Spotify or cold OS startup benchmark.
  const startupStart = performance.now();
  app = await launch({ driver, fake, signedIn: true });
  const windowsReadyMs = Math.round(performance.now() - startupStart);
  await app.placed();
  const taskbarReadyMs = Math.round(performance.now() - startupStart);
  result = await until(async () => {
    const status = (await app.tree()).status;
    if (fake.device) return 'ready';
    if (status && /Could not start Soloist|did not open its local control socket/.test(status)) {
      throw new Error('Native player initialization failed');
    }
    return false;
  }, 'native Soloist connection');
  if (process.env.SPOTIBARX_CI_MEASURE === '1') {
    await app.waitFor('Playlist 1, 5 songs');
    await app.waitStatus(null);
    const connectionReadyMs = Math.round(performance.now() - startupStart);
    const startup = `Fixture startup (debug, includes harness preparation): windows=${windowsReadyMs} ms; taskbar=${taskbarReadyMs} ms; playlist + ready=${connectionReadyMs} ms`;
    console.log(startup);
    if (process.env.GITHUB_STEP_SUMMARY) appendFileSync(process.env.GITHUB_STEP_SUMMARY, startup + '\n');
    await app.hide();
    if ((await driver.cmd('tree')).visible) throw new Error('Cannot measure with the panel still visible');
    // The fake player runs on this Node event loop. Never block it during a sample.
    const { stdout: output } = await promisify(execFile)('pwsh.exe', ['-NoProfile', '-NonInteractive', '-File',
      join(APP_DIR, 'scripts', 'measure.ps1'), '-ProcessId', String(app.pid), '-Seconds', '60'],
      { encoding: 'utf8', timeout: 100_000, maxBuffer: 65536 });
    if (!/processes: [1-9][0-9]*/.test(output)) throw new Error('No process measurement was available');
    const label = process.env.SPOTIBARX_CI_MEASURE_LABEL === 'baseline' ? 'Recovery baseline' : 'Current build';
    const report = label + ' — debug app, fake Soloist, panel hidden, 60s idle (no actual Soloist process)\n' + output;
    console.log(report);
    if (process.env.GITHUB_STEP_SUMMARY) appendFileSync(process.env.GITHUB_STEP_SUMMARY, '~~~~\n' + report + '\n~~~~\n');
    if (process.env.SPOTIBARX_CI_MEASURE_LABEL !== 'baseline' && process.env.SPOTIBARX_CI_LYRICS === '1') {
      await app.press('Playlist 1, 5 songs');
      await app.waitFor('Song 1.1 by Artist 1');
      await app.press(14);
      await until(() => fake.playback && !fake.playback.paused, 'fixture playback to start');
      await app.waitName(4,'Pause');
      const measure = async label => {
        const { stdout } = await promisify(execFile)('pwsh.exe', ['-NoProfile','-NonInteractive','-File',
          join(APP_DIR,'scripts','measure.ps1'),'-ProcessId',String(app.pid),'-Seconds','30'],
        { encoding:'utf8',timeout:70_000,maxBuffer:65536 });
        if (!/processes: [1-9][0-9]*/.test(stdout)) throw new Error('Missing lyrics measurement');
        if (!(await driver.cmd('tree')).visible || !fake.playback || fake.playback.paused) throw new Error('Playback or the panel stopped during the measurement');
        const report = label + ' — debug app, fake Soloist playback, panel visible, 30 seconds (no real Soloist process)\n' + stdout;
        console.log(report);
        if (process.env.GITHUB_STEP_SUMMARY) appendFileSync(process.env.GITHUB_STEP_SUMMARY,'~~~~\n'+report+'\n~~~~\n');
      };
      await measure('Lyrics off');
      await app.press(13);
      await app.press('Settings');
      await app.press(/^Lyrics\. Sends song title/);
      await app.press(13);
      await app.press('Lyrics view');
      await app.waitFor(/synthetic line/);
      await measure('Lyrics open');
    }
  }
} finally {
  try { await app?.stop(); }
  finally {
    if (driver) { await resetProfile(driver); driver.stop(); }
    await fake.close();
  }
}
console.log('Native player probe: ' + result + '; fake HTTP requests=' + fake.state.requests.length);
if (!process.env.GITHUB_OUTPUT) throw new Error('CI probe requires GITHUB_OUTPUT');
appendFileSync(process.env.GITHUB_OUTPUT, 'result=' + result + '\n');
