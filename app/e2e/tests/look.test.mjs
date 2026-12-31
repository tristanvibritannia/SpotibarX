// e2e: the optional Glass setting, read from what the real SpotibarX draws.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { ID, until } from '../lib/app.mjs';
import { library } from '../lib/fake-spotify.mjs';
import { suite } from '../lib/suite.mjs';

const t = suite();
/// In a test SpotibarX takes red and blue stripes, 60 pixels wide, for the desktop behind it: how far apart
/// the colours along a line across the flyout are shows whether they come through there.
const across = async (app, y) => {
  const px = await app.pixels(...Array.from({ length: 22 }, (_, i) => [20 + i * 10, y]));
  const blue = px.map(([r, , b]) => b - r);
  return Math.max(...blue) - Math.min(...blue);
};
/// Lines clear of text and covers: the header, and the player's top and foot.
const LINES = { header: 9, player: 270, foot: 315 };
const glassy = async (app, lines = LINES) => {
  const seen = {};
  for (const [name, y] of Object.entries(lines)) seen[name] = await across(app, y) > 20; // solid gives 0, light glass about 37
  return seen;
};
const all = (on, lines = LINES) => Object.fromEntries(Object.keys(lines).map(k => [k, on]));

// The native Settings and Glass toggle must also work without a registered player.
test('Glass toggles live in monochrome Settings without a player', async () => {
  const app = await t.start();
  await app.press(ID.settings);
  await app.press('Appearance');
  const settings = { header: 9, foot: 304 };
  for (const theme of ['Light theme', 'Dark theme']) {
    await app.press('Theme');
    await app.press(theme);
    assert.deepEqual(await glassy(app, settings), all(false, settings));
    await app.press('Glass');
    await until(async () => (await app.shadow()).visible, 'native glass shadow');
    assert.deepEqual(await glassy(app, settings), all(true, settings));
    await app.press('Glass');
    assert.deepEqual(await glassy(app, settings), all(false, settings));
    assert.equal((await app.shadow()).visible, false);
  }
});

for (const [name, theme] of [['light', 1], ['dark', 2]]) {
  test(`Glass makes the whole flyout one sheet, ${name}, and only when it is on`, async () => {
    t.fake.state.lib = library({ playlists: 30 });
    let app = await t.start({ signedIn: true, settings: { Theme: theme } });
    await until(() => t.fake.device, 'the player to register');
    await app.waitFor('Playlist 1, 5 songs');
    assert.deepEqual(await glassy(app), all(false), 'solid until it is turned on');
    assert.equal((await app.shadow()).visible, false);

    // Turned on while open, it changes at once, on every screen.
    await app.press(ID.settings);
  await app.press('Appearance');
    await app.press('Glass');
    const settings = { header: 9, foot: 304 };
    await until(async () => (await app.shadow()).visible, 'the shadow');
    assert.deepEqual(await glassy(app, settings), all(true, settings), 'Settings');
    await app.press(ID.back);
    assert.deepEqual(await glassy(app), all(true), 'the playlists and the player');

    // The shadow is beneath the flyout, the same all round, and a click on it isn't SpotibarX's.
    const shadow = await app.shadow();
    assert.ok(shadow.past[0] > 0 && shadow.past.every(p => p === shadow.past[0]), `even all round: ${shadow.past}`);
    assert.deepEqual([shadow.beneath, shadow.outside, shadow.inside], [true, 'other', 'flyout']);

    // It still works as before: a playlist opens and plays.
    await app.press('Playlist 1, 5 songs');
    await app.press('Song 1.1 by Artist 1');
    await app.waitFor('Song 1.1 by Artist 1, playing');
    assert.deepEqual(await glassy(app), all(true), 'the songs');

    // Closed, the shadow goes too; the next time it opens it is glass from the start.
    await app.hide();
    assert.equal((await app.shadow()).visible, false);
    app = await t.restart();
    await app.waitFor('Playlist 1, 5 songs, playing');
    assert.deepEqual(await glassy(app), all(true), 'after a restart');

    await app.press(ID.settings);
  await app.press('Appearance');
    await app.press('Glass');
    await app.press(ID.back);
    assert.deepEqual(await glassy(app), all(false), 'solid again once off');
    assert.equal((await app.shadow()).visible, false);
  });
}

test('Glass opens, closes and changes with Windows\' animations on', async () => {
  t.fake.state.lib = library({ playlists: 3 });
  const app = await t.start({ signedIn: true, settings: { Theme: 2, Glass: 1 }, env: { SPOTIBARX_ANIMATIONS: '1' } });
  for (let i = 0; i < 3; i++) {
    await app.waitFor('Playlist 1, 5 songs');
    assert.deepEqual(await glassy(app), all(true), `opened ${i + 1} times`);
    assert.equal((await app.shadow()).visible, true);
    await app.hide();
    assert.equal((await app.shadow()).visible, false);
  }
});

test('Glass, asked to open while it is already open, comes back solid enough to click', async () => {
  // It goes clear for the picture of what is behind it, and must not stay so.
  t.fake.state.lib = library({ playlists: 3 });
  const app = await t.start({ signedIn: true, settings: { Theme: 2, Glass: 1 } });
  await app.waitFor('Playlist 1, 5 songs');
  for (let i = 0; i < 3; i++) {
    await app.showAgain();
    // Before its colours are read, which draws it again.
    const shadow = await app.shadow();
    assert.deepEqual([shadow.visible, shadow.beneath, shadow.inside], [true, true, 'flyout'], `shown again ${i + 1} times`);
    assert.deepEqual(await glassy(app), all(true));
  }
  await app.press('Playlist 1, 5 songs');
  await app.waitFor('Song 1.1 by Artist 1');
});

test('AMOLED stays pure black even with Glass enabled, then restores Glass', async () => {
  const app = await t.start();
  await app.press(ID.settings);
  await app.press('Appearance');
  await app.press('Glass');
  await until(async () => (await app.shadow()).visible, 'glass shadow');
  await app.press('Theme');
  await app.press('AMOLED theme');
  await until(async () => !(await app.shadow()).visible, 'opaque AMOLED');
  assert.deepEqual(await app.pixels([150, 6]), [[0, 0, 0]]);
  await app.press('Theme');
  await app.press('Dark theme');
  await until(async () => (await app.shadow()).visible, 'saved glass setting restored');
});

