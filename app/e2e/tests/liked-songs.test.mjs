// e2e: the real SpotibarX debug build with the user's Liked Songs, which Spotify keeps apart from their
// playlists: the row, its songs, playing them, and the permission an older sign-in lacks.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { CREDENTIAL, ID, regValue, until } from '../lib/app.mjs';
import { OLD_SCOPE, likedSongs } from '../lib/fake-spotify.mjs';
import { suite } from '../lib/suite.mjs';

const t = suite({ browser: true });
const LIKED = 'spotify:user:e2e-user:collection';
const asked = () => t.fake.find('GET', '/v1/me/tracks');
const lastPlay = () => JSON.parse(t.fake.find('PUT', '/v1/me/player/play').at(-1).body);
const storedToken = async () => (await t.driver.cmd('credread ' + CREDENTIAL)).value;
const extra = { name: 'Extra', uri: 'spotify:track:extra', duration_ms: 180_000, artists: [{ name: 'Someone New' }],
  album: { name: 'Elsewhere', images: [{ url: 'https://i.scdn.co/image/c9', width: 300, height: 300 }] } };

async function start(opts = {}) {
  const app = await t.start({ signedIn: true, ...opts });
  await app.waitFor('Playlist 1, 5 songs');
  await until(() => t.fake.device, 'the player to register its device with Spotify');
  return app;
}

/// Opens the page SpotibarX sent the browser to; resolves to the heading SpotibarX answers with.
async function answerInBrowser(app) {
  const url = (await app.waitPage(/https:/));
  const context = await t.browser.newContext({ ignoreHTTPSErrors: true });
  try {
    const page = await context.newPage();
    await page.goto(url);
    return await page.getByRole('heading').first().innerText();
  } finally { await context.close(); }
}

test('Liked Songs comes first, and its songs play from Liked Songs', async () => {
  t.fake.state.liked = likedSongs(3);
  const app = await start();
  const row = await app.waitFor('Liked Songs, 3 songs');
  assert.ok(row.id < (await app.control('Playlist 1, 5 songs')).id, 'above the playlists');
  await app.press('Liked Songs, 3 songs');
  await app.press('Liked 2 by Singer 2');
  await until(() => t.fake.playback?.list === 'liked' && t.fake.playback.index === 1, 'the second liked song to play');
  await app.waitFor('Liked 2 by Singer 2, playing');
  await app.press(ID.next);
  await app.waitFor('Liked 3 by Singer 3, playing');
  await app.press(ID.playAll);
  await app.waitFor('Liked 1 by Singer 1, playing');
  assert.equal(lastPlay().context_uri, LIKED);
  await app.press(ID.back);
  await app.waitFor('Liked Songs, 3 songs, playing');
});

test('Liked Songs fetches its songs’ covers, and only those in view', async () => {
  t.fake.state.liked = likedSongs(200);
  t.fake.state.liked.forEach((tr, j) => { tr.album.images[0].url = `https://i.scdn.co/image/c${1000 + j}`; });
  const app = await start({ settings: { SongCovers: 1 } });
  const covers = () => t.fake.requests.map(r => Number(/^\/image\/c(1\d{3})$/.exec(r.path)?.[1]) - 1000).filter(j => j >= 0);
  await app.press('Playlist 1, 5 songs');
  await app.waitFor('Song 1.1 by Artist 1');
  assert.deepEqual(covers(), [], 'Liked Songs-specific covers are not requested in other playlists');
  await app.press(ID.back);
  await app.press('Liked Songs, 200 songs');
  await app.waitFor('Liked 1 by Singer 1');
  await until(() => covers().includes(0) && covers().includes(4), 'the first songs’ covers');
  assert.ok(Math.max(...covers()) < 30, 'not those further down');
  // Real rendered row pixels, not merely successful HTTP requests. c1000 is a
  // solid synthetic [40, 200, 160] cover; its centre is (288, 92).
  await until(async () => {
    const [rgb] = await app.pixels([260, 92]);
    return rgb.every((v, i) => Math.abs(v - [40, 200, 160][i]) <= 2);
  }, 'the first album cover to be visible in the Liked Songs row');
});

test('the current song cover can load while a list cover is stalled', async () => {
  t.fake.state.liked = likedSongs(3);
  t.fake.state.liked.forEach((tr, j) => { tr.album.images[0].url = `https://i.scdn.co/image/c${1000 + j}`; });
  const app = await start({ settings: { SongCovers: 1 } });
  const release = t.fake.hold('GET', '/image/c1000', { arrives: true });
  try {
    await app.press('Liked Songs, 3 songs');
    await until(() => t.fake.find('GET', '/image/c1000').length, 'stalled list cover request');
    await app.press('Liked 2 by Singer 2');
    await app.waitFor('Liked 2 by Singer 2, playing');
    await until(() => t.fake.find('GET', '/image/c1001').length, 'priority cover request before the list cover is released');
  } finally { release(); }
});

test('a song is played by itself, not its place, so liking another meanwhile can’t shift it', async () => {
  t.fake.state.liked = likedSongs(3);
  const app = await start();
  await app.press('Liked Songs, 3 songs');
  await app.waitFor('Liked 2 by Singer 2');
  t.fake.state.liked.unshift({ ...extra });
  await app.press('Liked 2 by Singer 2');
  await app.waitFor('Liked 2 by Singer 2, playing');
  assert.equal(t.fake.playback.index, 2);
});

test('a long list shows its first songs while the rest load, then all of them', async () => {
  t.fake.state.liked = likedSongs(180);
  const app = await start();
  await app.waitFor('Liked Songs, 180 songs');
  // The second page waits until the first one's songs have been seen.
  const rest = t.fake.hold('GET', '/v1/me/tracks', { offset: 50 });
  await app.press('Liked Songs, 180 songs');
  await app.waitFor('Liked 1 by Singer 1');
  rest();
  await until(async () => { await app.wheel(-50); return app.control('Liked 180 by Singer 180'); }, 'the last liked song');
  assert.deepEqual(asked().filter(r => r.query.limit === '50').map(r => Number(r.query.offset || 0)), [0, 50, 100, 150]);
  await app.press('Liked 180 by Singer 180');
  await until(() => t.fake.playback?.index === 179, 'the last liked song to play');
});

test('Shuffle in Liked Songs starts on a random song with shuffle on', async () => {
  t.fake.state.liked = likedSongs(180);
  const app = await start();
  await app.press('Liked Songs, 180 songs');
  await app.waitFor('Liked 1 by Singer 1');
  const starts = [];
  for (let i = 0; i < 4; i++) {
    const before = t.fake.find('PUT', '/v1/me/player/play').length;
    await app.press(ID.shuffleAll);
    await until(() => t.fake.find('PUT', '/v1/me/player/play').length > before && t.fake.playback?.shuffle, 'shuffled playback');
    starts.push(t.fake.playback.index);
  }
  assert.ok(new Set(starts).size > 1, `started at ${starts}`);
});

test('the taskbar player remembers Liked Songs', async () => {
  t.fake.state.liked = likedSongs(3);
  const app = await start();
  await app.press('Liked Songs, 3 songs');
  await app.press('Liked 2 by Singer 2');
  await until(() => regValue('LastTrack') === 'spotify:track:liked1', 'the song to be remembered');
  assert.equal(regValue('LastPlaylist'), LIKED);
  assert.equal(regValue('LastName'), 'Liked Songs');
});

test('no plus for what Spotify plays after Liked Songs', async () => {
  t.fake.state.liked = likedSongs(2);
  t.fake.state.after = [extra];
  const app = await start();
  await app.press('Liked Songs, 2 songs');
  await app.press('Liked 2 by Singer 2');
  await app.waitFor('Liked 2 by Singer 2, playing');
  await app.press(ID.next);
  await until(() => t.fake.playback.extra, 'Spotify to go on to a song of its own');
  await new Promise(r => setTimeout(r, 700));
  assert.equal(await app.control(ID.addSong), null);
});

test('no row without liked songs', async () => {
  const app = await start();
  await until(() => asked().length, 'the liked songs to be counted');
  assert.ok(!(await app.names()).some(n => n.startsWith('Liked Songs')));
});

test('unliking them all leaves a Liked Songs screen that says so', async () => {
  t.fake.state.liked = likedSongs(2);
  const app = await start();
  await app.waitFor('Liked Songs, 2 songs');
  t.fake.state.liked = [];
  await app.press('Liked Songs, 2 songs');
  await app.waitStatus('No liked songs yet. Like some in Spotify.');
});

test('Spotify failing to count the liked songs leaves the playlists and a row that still plays', async () => {
  t.fake.state.liked = likedSongs(3);
  t.fake.fail('GET', '/v1/me/tracks', 500);
  const app = await start();
  await app.press('Liked Songs');
  await app.waitFor('Liked 1 by Singer 1');
  await app.press(ID.playAll);
  await until(() => t.fake.playback?.list === 'liked', 'Liked Songs to play');
});

test('liked songs that fail to load say so and load when opened again', async () => {
  t.fake.state.liked = likedSongs(3);
  const app = await start();
  await app.waitFor('Liked Songs, 3 songs');
  t.fake.fail('GET', '/v1/me/tracks', 500);
  await app.press('Liked Songs, 3 songs');
  await until(() => asked().some(r => r.query.limit === '50'), 'the songs to be asked for');
  await new Promise(r => setTimeout(r, 500));
  assert.equal(await app.control('Liked 1 by Singer 1'), null);
  await app.press(ID.back);
  await app.press('Liked Songs, 3 songs');
  await app.waitFor('Liked 1 by Singer 1');
});

test('an older sign-in plays Liked Songs, and lists them once allowed in the browser, without signing in again', async () => {
  t.fake.state.scope = OLD_SCOPE;
  t.fake.state.liked = likedSongs(3);
  const app = await start();
  assert.equal(asked().length, 0, 'not asked for what the sign-in can’t have');
  await app.press('Liked Songs');
  await app.waitFor(ID.playAll);
  await app.press(ID.playAll);
  await until(() => t.fake.playback?.list === 'liked', 'Liked Songs to play without the permission');
  const before = await storedToken();
  await app.press('Allow in browser');
  // Past the message that shows for 4 s, and with the button still there to open the page again.
  await new Promise(r => setTimeout(r, 4500));
  await app.waitStatus('Waiting for your browser');
  assert.ok(await app.control('Allow in browser'));
  assert.equal(await answerInBrowser(app), 'SpotibarX can show your liked songs');
  await app.waitFor('Liked 1 by Singer 1, playing');
  assert.equal(await app.control('Allow in browser'), null);
  await app.press(ID.back);
  await app.waitFor('Liked Songs, 3 songs, playing');
  assert.notEqual(await storedToken(), before, 'the new permission is kept');
  assert.equal(t.fake.playback.paused, false, 'the music went on');
});

test('refusing it in the browser changes nothing', async () => {
  t.fake.state.scope = OLD_SCOPE;
  t.fake.state.liked = likedSongs(3);
  const app = await start();
  const before = await storedToken();
  await app.press('Liked Songs');
  t.fake.state.authorize = 'deny';
  await app.press('Allow in browser');
  assert.equal(await answerInBrowser(app), 'Nothing was changed');
  await app.waitFor('Allow in browser');
  await until(async () => !/Waiting/.test((await app.tree()).status || ''), 'the waiting line to go');
  assert.equal(await storedToken(), before);
});

test('another account allowing it changes nothing', async () => {
  t.fake.state.scope = OLD_SCOPE;
  t.fake.state.liked = likedSongs(3);
  const app = await start();
  const before = await storedToken();
  await app.press('Liked Songs');
  t.fake.state.browserUser = { id: 'someone-else', display_name: 'Someone Else', product: 'premium' };
  await app.press('Allow in browser');
  await answerInBrowser(app);
  await app.waitStatus('That was a different Spotify account. Nothing was changed.');
  assert.equal(await storedToken(), before);
  await app.waitFor('Allow in browser');
});

test('a rejected collection context falls back to an explicit ordered track list', async () => {
  t.fake.state.liked = likedSongs(3);
  const app = await start();
  await app.press('Liked Songs, 3 songs');
  await app.waitFor('Liked 2 by Singer 2');
  t.fake.fail('PUT', '/v1/me/player/play', 400);
  await app.press('Liked 2 by Singer 2');
  await until(() => t.fake.find('PUT', '/v1/me/player/play').length >= 2, 'explicit playback fallback');
  assert.deepEqual(lastPlay().uris, ['spotify:track:liked1', 'spotify:track:liked2']);
  assert.equal(lastPlay().context_uri, undefined);
  await until(() => t.fake.playback?.index === 1, 'selected liked song to play');
});


test('a temporarily failed Liked Songs cover appears without scrolling or playing a song', async () => {
  t.fake.state.liked = likedSongs(1);
  t.fake.state.liked[0].album.images[0].url = 'https://i.scdn.co/image/c1000';
  t.fake.fail('GET', '/image/c1000', 503);
  const app = await start({ settings: { SongCovers: 1 } });
  await app.press('Liked Songs, 1 songs');
  await app.waitFor('Liked 1 by Singer 1');
  await until(() => t.fake.find('GET', '/image/c1000').length === 2, 'one automatic artwork retry', { timeout: 15000 });
  await until(async () => {
    const [rgb] = await app.pixels([260, 92]);
    return rgb.every((v, i) => Math.abs(v - [40, 200, 160][i]) <= 2);
  }, 'the retried cover to be drawn');
  assert.equal(t.fake.find('GET', '/image/c1000').length, 2);
});
