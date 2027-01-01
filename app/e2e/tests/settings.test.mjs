// e2e: the real SpotibarX debug build's Settings, as a separate profile (its own registry key and
// Startup entry); signed out, so its media-key hook never takes the keys from an installed copy.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { EXE, RUN_KEY, RUN_NAME, ROLE, STATE_CHECKED, regValue, until } from '../lib/app.mjs';
import { suite } from '../lib/suite.mjs';

const t = suite();
// A press is handled on the app's own thread; the registry is read once it has been.
const saved = (name, want, key) => until(() => regValue(name, key) === want, `${name} to be ${want}`);
const checked = async (app, name) => ((await app.waitFor(name)).state & STATE_CHECKED) !== 0;
const chooseTheme = async (app, name) => {
  await app.press('Theme');
  await app.press(name);
};
const checkTheme = async (app, name) => {
  await app.press('Theme');
  const value = await checked(app, name);
  assert.equal((await app.waitFor(name)).role, ROLE.radio);
  await app.press('Theme');
  return value;
};

test('settings are saved, survive a restart, and Startup starts this copy', async () => {
  let app = await t.start();
  await app.press('Settings');
  await app.press('Appearance');
  assert.equal((await app.names()).some(name => /^Version /.test(name)), false, 'version is not an interactive control');
  assert.equal(await checkTheme(app, 'System theme'), true, 'follows Windows by default');
  const songTitle = await checked(app, 'Song title');
  assert.equal(await checked(app, 'Glass'), false, 'off until asked for');
  assert.equal(await checked(app, 'Progress line'), false, 'off by default');

  await chooseTheme(app, 'Dark theme');
  await app.press('Glass');
  await app.press('Song title');
  await app.press('Progress line');
  await app.press('General');
  await app.press('Media keys');
  await app.press('Startup');
  await saved('Theme', 2);
  await saved('Glass', 1);
  await saved('BandText', songTitle ? 0 : 1);
  await saved('BandProgress', 1);
  await saved('MediaKeys', 1);
  await saved(RUN_NAME, `"${EXE}"`, RUN_KEY);

  app = await t.restart();
  await app.press('Settings');
  await app.press('Appearance');
  assert.equal(await checkTheme(app, 'Dark theme'), true);
  assert.equal(await checkTheme(app, 'System theme'), false);
  assert.equal(await checked(app, 'Glass'), true);
  assert.equal(await checked(app, 'Song title'), !songTitle);
  assert.equal(await checked(app, 'Progress line'), true);
  await app.press('Progress line');
  await saved('BandProgress', 0);
  await app.press('General');
  assert.equal(await checked(app, 'Media keys'), true);
  assert.equal(await checked(app, 'Startup'), true);

  await app.press('Startup');
  await saved(RUN_NAME, null, RUN_KEY);
});


test('Settings exposes Spotify setup instead of the report action', async () => {
  const app = await t.start();
  await app.press('Settings');
  await app.press('Account');
  assert.equal(await app.control('Copy report'), null);
  const setup = await app.waitFor('Spotify setup');
  assert.equal(setup.role, ROLE.button);
  assert.equal(setup.id, 34);
});

test('switches keep checked and unchecked MSAA states with animations enabled', async () => {
  const app = await t.start({ env: { SPOTIBARX_ANIMATIONS: '1' } });
  await app.press('Settings');
  await app.press('Appearance');
  for (const name of ['Glass', 'Song title', 'Scroll title', 'Progress line', 'Song covers', 'Motion effects', 'Startup', 'Media keys']) {
    await app.press(['Startup','Media keys'].includes(name)?'General':'Appearance');
    const first = await app.waitFor(name);
    assert.equal(first.role, ROLE.check);
    const was = (first.state & STATE_CHECKED) !== 0;
    await app.press(name);
    await until(async () => (await checked(app, name)) !== was, name + ' changed state');
    // Reverse without waiting for the visual transition to complete.
    await app.press(name);
    await until(async () => (await checked(app, name)) === was, name + ' restored state');
    assert.equal((await app.waitFor(name)).role, ROLE.check);
  }
  await app.press('Appearance');
  for (const name of ['Dark theme', 'AMOLED theme', 'Light theme', 'System theme']) {
    await chooseTheme(app, name);
    assert.equal(await checkTheme(app, name), true, name + ' selected');
  }
});

// Independent of Startup, whose Run-key fixture can be unavailable on a hosted desktop.
test('Progress line is an accessible switch, off by default and persisted', async () => {
  let app = await t.start();
  await app.press('Settings');
  await app.press('Appearance');
  const initial = await app.waitFor('Progress line');
  assert.equal(initial.role, ROLE.check);
  assert.equal(initial.state & STATE_CHECKED, 0);
  await app.press('Progress line');
  await saved('BandProgress', 1);
  assert.equal(await checked(app, 'Progress line'), true);
  app = await t.restart();
  await app.press('Settings');
  await app.press('Appearance');
  assert.equal(await checked(app, 'Progress line'), true);
  await app.press('Progress line');
  await saved('BandProgress', 0);
  assert.equal(await checked(app, 'Progress line'), false);
});

test('AMOLED theme is an accessible choice and survives restart', async () => {
  let app = await t.start();
  await app.press('Settings');
  await app.press('Appearance');
  await chooseTheme(app, 'AMOLED theme');
  await saved('Theme', 3);
  assert.equal(await checkTheme(app, 'AMOLED theme'), true);
  app = await t.restart();
  await app.press('Settings');
  await app.press('Appearance');
  assert.equal(await checkTheme(app, 'AMOLED theme'), true);
});

test('Scroll title is on by default and persists independently of Song title', async () => {
  let app = await t.start();
  await app.press('Settings');
  await app.press('Appearance');
  assert.equal((await app.waitFor('Scroll title')).role, ROLE.check);
  assert.equal(await checked(app, 'Scroll title'), true);
  await app.press('Scroll title');
  await saved('BandScroll', 0);
  assert.equal(await checked(app, 'Scroll title'), false);
  app = await t.restart();
  await app.press('Settings');
  await app.press('Appearance');
  assert.equal(await checked(app, 'Scroll title'), false);
  await app.press('Scroll title');
  await saved('BandScroll', 1);
  assert.equal(await checked(app, 'Scroll title'), true);
});

test('Song covers is accessible, off by default, and persisted', async () => {
  let app = await t.start();
  await app.press('Settings');
  await app.press('Appearance');
  assert.equal((await app.waitFor('Song covers')).role, ROLE.check);
  assert.equal(await checked(app, 'Song covers'), false);
  await app.press('Song covers');
  await saved('SongCovers', 1);
  app = await t.restart();
  await app.press('Settings');
  await app.press('Appearance');
  assert.equal(await checked(app, 'Song covers'), true);
  await app.press('Song covers');
  await saved('SongCovers', 0);
  assert.equal(await checked(app, 'Song covers'), false);
});

test('Motion effects follows Windows until changed and never changes title scrolling', async () => {
  let app = await t.start({ env: { SPOTIBARX_ANIMATIONS: '0' } });
  await app.press('Settings');
  await app.press('Appearance');
  assert.equal((await app.waitFor('Motion effects')).role, ROLE.check);
  assert.equal(await checked(app, 'Motion effects'), false);
  assert.equal(await checked(app, 'Scroll title'), true);
  await app.press('Motion effects');
  await saved('MotionEffects', 1);
  assert.equal(await checked(app, 'Motion effects'), true);
  app = await t.restart();
  await app.press('Settings');
  await app.press('Appearance');
  assert.equal(await checked(app, 'Motion effects'), true);
  await app.press('Motion effects');
  await saved('MotionEffects', 0);
  assert.equal(await checked(app, 'Motion effects'), false);
  assert.equal(await checked(app, 'Scroll title'), true);
});

test('mouse switches reverse in Dark, Light and AMOLED without losing accessibility', async () => {
  const app = await t.start({ settings: { MotionEffects: 1 }, env: { SPOTIBARX_ANIMATIONS: '0' } });
  await app.press('Settings');
  await app.press('Appearance');
  for (const theme of ['Dark theme', 'Light theme', 'AMOLED theme']) {
    await app.press('Appearance');
    await chooseTheme(app, theme);
    for (const name of ['Glass', 'Song title', 'Scroll title', 'Progress line', 'Song covers', 'Startup', 'Media keys', 'Motion effects']) {
      await app.press(['Startup','Media keys'].includes(name)?'General':'Appearance');
    const first = await app.waitFor(name);
      assert.equal(first.role, ROLE.check, theme + ': ' + name);
      const was = (first.state & STATE_CHECKED) !== 0;
      if (theme === 'AMOLED theme' && name === 'Glass') {
        assert.ok(first.state & 1, 'Glass is unavailable in AMOLED');
        await app.driver.cmd('mouse-control ' + first.id);
        assert.equal(await checked(app, name), was, 'disabled Glass did not activate');
        continue;
      }
      await app.driver.cmd('mouse-control ' + first.id);
      await until(async () => (await checked(app, name)) !== was, theme + ': ' + name + ' toggled');
      await app.driver.cmd('mouse-control ' + first.id);
      await until(async () => (await checked(app, name)) === was, theme + ': ' + name + ' reversed');
    }
  }
});

test('sidebar sections expose their own settings and keyboard access to the other sections', async () => {
  const app=await t.start();
  await app.press('Settings');
  assert.ok(await app.control('Startup'));
  assert.ok(await app.control(/^Lyrics\. Sends song title/));
  assert.equal(await app.control('Theme'),null);
  await app.press('Appearance');
  assert.ok(await app.control('Theme'));
  assert.equal(await app.control('Startup'),null);
  await app.press('Account');
  assert.ok(await app.control('Spotify setup'));
  assert.equal(await app.control('Song title'),null);
  assert.equal(await app.control('Sign out'),null,'sign out is hidden without an account');
  assert.ok(await app.control('Quit'));
  await app.press('General');
  await app.press('Shortcuts');
  await app.press('Back');
  assert.ok(await app.control('Startup'));
});

test('taskbar switches preserve separate choices, including compact mode, after restart', async () => {
  let app = await t.start({ settings: { BandText: 0 } });
  await app.press('Settings');
  await app.press('Taskbar');
  assert.equal(await checked(app, 'Artist'), false, 'migrate the previous hidden title and artist');
  assert.equal(await checked(app, 'Artwork'), true);
  assert.equal(await checked(app, 'Compact mode'), false);
  for (const [name, key, value] of [
    ['Song title', 'BandText', 1], ['Artwork','BandArtwork',0], ['Artist','BandArtist',1],
    ['Shuffle button','BandShuffle',1], ['Repeat button','BandRepeat',1],
    ['Volume / mute','BandVolume',1], ['Compact mode','BandCompact',1],
    ['Progress line','BandProgress',1],
  ]) {
    const c = await app.waitFor(name);
    assert.equal(c.role, ROLE.check);
    await app.press(name);
    await saved(key, value);
    assert.equal(await checked(app, name), Boolean(value));
  }
  app = await t.restart();
  await app.press('Settings');
  await app.press('Taskbar');
  for (const name of ['Compact mode','Song title','Artist','Shuffle button','Repeat button','Volume / mute','Progress line']) {
    assert.equal(await checked(app, name), true, name + ' persisted');
  }
  assert.equal(await checked(app, 'Artwork'), false);
  await app.press('Compact mode');
  await saved('BandCompact', 0);
  assert.equal(await checked(app, 'Shuffle button'), true, 'compact mode preserves the custom layout');
  assert.equal(await checked(app, 'Artwork'), false);
});
