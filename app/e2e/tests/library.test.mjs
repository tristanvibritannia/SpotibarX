// e2e: the real SpotibarX debug build, signed in, loading its library from a local fake of Spotify's
// Web API, including paging, playlists it can't read, and failures Spotify really returns.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { ID, until, LIBRARY_CACHE, LIBRARY_ROWS_CACHE, FAVOURITES } from '../lib/app.mjs';
import { readFileSync, writeFileSync } from 'node:fs';
import { library, likedSongs, OLD_SCOPE } from '../lib/fake-spotify.mjs';
import { suite } from '../lib/suite.mjs';

const t = suite();
const pages = path => t.fake.find('GET', path).map(r => Number(r.query.offset || 0));
const tokenGrants = () => t.fake.find('POST', '/api/token').length;

test('visible playlist and song rows paint their own artwork, without fetching offscreen covers', async () => {
  const lib = library({ playlists: 60, songs: () => 60 });
  lib.lists[0].img = 'https://mosaic.scdn.co/300/c0';
  lib.tracks.pl0000.forEach((tr, i) => {
    tr.album.images[0].url = `https://i.scdn.co/image/c${1000 + i}`;
  });
  t.fake.state.lib = lib;
  const app = await t.start({ signedIn: true });
  await app.waitFor('Playlist 1, 60 songs');
  const painted = async (point, expected) => {
    const [rgb] = await app.pixels(point);
    return rgb.every((v, i) => Math.abs(v - expected[i]) <= 2);
  };
  await until(() => painted([260, 122], [40, 80, 160]), 'playlist artwork drawn in the library');
  assert.equal(t.fake.find('GET', '/300/c0').length, 1);
  assert.equal(t.fake.find('GET', '/image/c59').length, 0, 'offscreen playlist');
  await app.press('Playlist 1, 60 songs');
  await app.waitFor('Song 1.1 by Artist 1');
  await new Promise(r => setTimeout(r, 800));
  assert.equal(t.fake.find('GET', '/image/c1000').length, 0, 'song art not fetched until enabled');
  await app.press(ID.back);
  await app.press(ID.settings);
  await app.press('Appearance');
  await app.press('Song covers');
  await app.press(ID.back);
  await app.press('Playlist 1, 60 songs');
  await app.waitFor('Song 1.1 by Artist 1');
  await until(() => painted([260, 92], [40, 200, 160]), 'song album artwork drawn in the playlist');
  assert.equal(t.fake.find('GET', '/image/c1059').length, 0, 'offscreen song');
});

test('every playlist is listed when the library spans several pages', async () => {
  t.fake.state.lib = library({ playlists: 120 });
  const app = await t.start({ signedIn: true });
  await app.waitFor('Playlist 1, 5 songs');
  assert.deepEqual(pages('/v1/me/playlists'), [0, 50, 100]);
  await app.wheel(-200);
  await app.waitFor('Playlist 120, 5 songs');
});

test('every song is listed when a playlist spans several pages', async () => {
  t.fake.state.lib = library({ playlists: 1, songs: () => 230 });
  const app = await t.start({ signedIn: true });
  await app.press('Playlist 1, 230 songs');
  await app.waitFor('Song 1.1 by Artist 1');
  assert.deepEqual(pages('/v1/playlists/pl0000/items'), [0, 100, 200]);
  await app.wheel(-250);
  await app.waitFor('Song 1.230 by Artist 230');
});

test('a playlist the user doesn’t own lists no songs but still plays', async () => {
  const app = await t.start({ signedIn: true });
  await until(() => t.fake.device, 'the player to register');
  await app.press('Playlist 2, 5 songs');
  await until(() => t.fake.find('GET', '/v1/playlists/pl0001/items').length, 'the songs to be asked for');
  assert.equal((await app.waitFor('Play playlist')).id, ID.playAll, 'named apart from the player\u2019s Play');
  assert.equal((await app.tree()).controls.some(c => c.id >= 200_000), false, 'no song rows');
  await app.press(ID.playAll);
  await until(() => t.fake.playback?.list === 'pl0001', 'the playlist to play');
});

test('a library that failed to load says so, and loads when the flyout is opened again', async () => {
  t.fake.fail('GET', '/v1/me/playlists', 500, { times: 2 });
  const app = await t.start({ signedIn: true });
  await until(() => t.fake.find('GET', '/v1/me/playlists').length === 1, 'the first, failing load');
  await new Promise(r => setTimeout(r, 1000));
  assert.equal(t.fake.find('GET', '/v1/me/playlists').length, 1, 'no retry loop while the flyout is closed');
  // Opening asks again; that fails too, and a screen reader hears why the list is empty.
  await app.waitStatus('Couldn’t load your playlists.');
  assert.equal(t.fake.find('GET', '/v1/me/playlists').length, 2, 'opening the flyout asked again');
  await app.hide();
  await app.waitFor('Playlist 1, 5 songs');
  assert.equal((await app.tree()).status, null, 'the note goes once the list is there');
});

test('an expired access token is refreshed and the request retried', async () => {
  const app = await t.start({ signedIn: true });
  await app.waitFor('Playlist 1, 5 songs');
  const before = tokenGrants();
  t.fake.fail('GET', '/v1/playlists/pl0000/items', 401);
  await app.press('Playlist 1, 5 songs');
  await app.waitFor('Song 1.1 by Artist 1');
  assert.equal(tokenGrants(), before + 1, 'one refresh');
});

test('rate limiting waits for Retry-After and then loads', async () => {
  t.fake.fail('GET', '/v1/me/playlists', 429, { headers: { 'Retry-After': '2' } });
  const app = await t.start({ signedIn: true });
  await app.waitFor('Playlist 1, 5 songs');
  const [first, second, more] = t.fake.find('GET', '/v1/me/playlists');
  assert.ok(second && !more, 'asked exactly twice');
  assert.ok(second.at - first.at >= 1900, `waited ${second.at - first.at} ms of the 2 s asked`);
});

test('an account without Premium is told Premium is needed', async () => {
  t.fake.state.user.product = 'free';
  const app = await t.start({ signedIn: true });
  await app.waitStatus('Spotify Premium is needed to play.');
  await app.waitFor('Try again');
});

test('liked songs remain available when playlist access fails and retry restores the playlists', async () => {
  t.fake.state.liked = likedSongs(3);
  t.fake.fail('GET', '/v1/me/playlists', 403, { times: 20 });
  const app = await t.start({ signedIn: true });
  await app.waitFor('Liked Songs, 3 songs');
  await app.waitFor('Retry library');
  await app.press('Liked Songs, 3 songs');
  await app.waitFor('Liked 1 by Singer 1');
  await app.press(ID.back);
  t.fake.state.faults.length = 0;
  await app.press('Retry library');
  await app.waitFor('Playlist 1, 5 songs');
  await app.waitFor('Liked Songs, 3 songs');
});

test('the profile endpoint failing does not prevent ordinary playlists from loading', async () => {
  t.fake.fail('GET', '/v1/me', 500, { times: 20 });
  const app = await t.start({ signedIn: true });
  await app.waitFor('Playlist 1, 5 songs');
  await app.waitFor('Retry library');
  t.fake.state.faults.length = 0;
  await app.press('Retry library');
  await app.waitStatus(null);
  await app.waitFor('Playlist 1, 5 songs');
});

const quota = seconds => ({ headers: { 'Retry-After': String(seconds) },
  body: { error: { status: 429, reason: 'QUOTA_EXCEEDED' } } });

test('a throttled profile does not block the playlist endpoint or trigger retry storms', async () => {
  t.fake.fail('GET', '/v1/me', 429, quota(7200));
  const app = await t.start({ signedIn: true });
  await app.waitFor('Playlist 1, 5 songs');
  await app.waitStatus(/^Spotify quota reached\. Retry in (?:2h|1h 59m)/);
  assert.equal(t.fake.find('GET', '/v1/me').length, 1);
  assert.equal(t.fake.find('GET', '/v1/me/playlists').length, 1);
  await app.press('Retry library');
  await app.hide();
  await app.waitFor('Playlist 1, 5 songs');
  assert.equal(t.fake.find('GET', '/v1/me').length, 1);
  assert.equal(t.fake.find('GET', '/v1/me/playlists').length, 1);
});

test('a quota-limited playlist list still lets Liked Songs load and page', async () => {
  t.fake.state.liked = likedSongs(3);
  t.fake.fail('GET', '/v1/me/playlists', 429, quota(7200));
  const app = await t.start({ signedIn: true });
  await app.waitFor('Liked Songs, 3 songs');
  await app.waitStatus(/^Spotify quota reached\. Retry in (?:2h|1h 59m)/);
  await app.press('Liked Songs, 3 songs');
  await app.waitFor('Liked 1 by Singer 1');
  assert.equal(t.fake.find('GET', '/v1/me/playlists').length, 1);
  assert.ok(t.fake.find('GET', '/v1/me/tracks').length >= 2);
});

test('a fresh snapshot survives restart without another library request', async () => {
  let app = await t.start({ signedIn: true });
  await app.waitFor('Playlist 1, 5 songs');
  assert.equal(JSON.parse(readFileSync(LIBRARY_CACHE, 'utf8')).version, 1);
  const count = t.fake.find('GET', '/v1/me/playlists').length;
  app = await t.restart();
  await app.waitFor('Playlist 1, 5 songs');
  assert.equal(t.fake.find('GET', '/v1/me/playlists').length, count);
});

test('an older snapshot stays available when Spotify refuses a refresh', async () => {
  let app = await t.start({ signedIn: true });
  await app.waitFor('Playlist 1, 5 songs');
  const cache = JSON.parse(readFileSync(LIBRARY_CACHE, 'utf8'));
  // Move beyond the 15-minute fresh window so this test actually exercises the 429.
  cache.fetched -= 1200;
  writeFileSync(LIBRARY_CACHE, JSON.stringify(cache));
  t.fake.fail('GET', '/v1/me/playlists', 429, quota(7200));
  const count = t.fake.find('GET', '/v1/me/playlists').length;
  app = await t.restart();
  await app.waitFor('Playlist 1, 5 songs');
  await app.waitStatus(/^Spotify quota reached\. Retry in (?:2h|1h 59m)/);
  assert.equal(t.fake.find('GET', '/v1/me/playlists').length, count + 1);
  const names = await app.names();
  assert.equal(names.filter(n => n === 'Playlist 1, 5 songs').length, 1);
});

test('saved playlist and liked song rows survive restart and API errors', async () => {
  t.fake.state.liked = likedSongs(3);
  let app = await t.start({ signedIn: true });
  await app.press('Playlist 1, 5 songs');
  await app.waitFor('Song 1.1 by Artist 1');
  await app.press(ID.back);
  await app.press('Liked Songs, 3 songs');
  await app.waitFor('Liked 1 by Singer 1');
  const saved = JSON.parse(readFileSync(LIBRARY_ROWS_CACHE, 'utf8'));
  assert.ok(saved.entries.some(r => r.id === 'pl0000' && r.complete));
  assert.ok(saved.entries.some(r => r.id === 'liked' && r.complete));
  const prior = t.fake.find('GET', '/v1/playlists/pl0000/items').length;
  app = await t.restart();
  await app.press('Playlist 1, 5 songs');
  await app.waitFor('Song 1.1 by Artist 1');
  assert.equal(t.fake.find('GET', '/v1/playlists/pl0000/items').length, prior, 'fresh rows require no request');
  // Force the stale fallback path as well as the fresh read above.
  for (const row of saved.entries) row.fetched -= 1200;
  writeFileSync(LIBRARY_ROWS_CACHE, JSON.stringify(saved));
  t.fake.fail('GET', '/v1/playlists/pl0000/items', 503, { times: 20 });
  t.fake.fail('GET', '/v1/me/tracks', 503, { times: 20 });
  app = await t.restart();
  await app.press('Playlist 1, 5 songs');
  await app.waitFor('Song 1.1 by Artist 1');
  await app.waitStatus(/^Saved copy/);
  await app.press(ID.back);
  await app.press('Liked Songs, 3 songs');
  await app.waitFor('Liked 1 by Singer 1');
  await app.waitStatus(/^Saved copy/);
  t.fake.state.faults.length = 0;
  await app.press(ID.back);
  await app.press('Liked Songs, 3 songs');
  await app.waitFor('Liked 1 by Singer 1');
  await app.waitStatus(null);
});

test('Recently Played is on demand, playable, and cached on API failure', async () => {
  const path = '/v1/me/player/recently-played';
  const song = t.fake.state.lib.tracks.pl0000[0];
  t.fake.state.recent = [{played_at:'2026-12-30T18:00:00Z',track:song}];
  let app = await t.start({signedIn:true});
  await app.waitFor('Playlist 1, 5 songs');
  assert.equal(t.fake.find('GET',path).length,0);
  await app.press('Recently Played');
  await app.waitFor('Song 1.1 by Artist 1');
  assert.equal(t.fake.find('GET',path).length,1);
  assert.equal(t.fake.find('GET',path)[0].query.limit,'50');
  const saved = JSON.parse(readFileSync(LIBRARY_ROWS_CACHE,'utf8'));
  assert.ok(saved.entries.some(r=>r.id==='recently-played' && r.complete));
  await app.press('Song 1.1 by Artist 1');
  await until(()=>t.fake.playback?.list===song.uri,'history track to play');
  await app.waitFor('Song 1.1 by Artist 1, playing');
  await app.press('Playlists');
  await app.press('Recently Played');
  assert.equal(t.fake.find('GET',path).length,1);
  t.fake.fail('GET',path,503,{times:20});
  app = await t.restart();
  await app.waitFor('Playlist 1, 5 songs');
  assert.equal(t.fake.find('GET',path).length,1);
  await app.press('Recently Played');
  await app.waitStatus(/^Saved copy/);
  // The fake Soloist retains its playback state across a restart. A cached current
  // track must still carry the same accessible playing annotation as the live row.
  await app.waitFor('Song 1.1 by Artist 1, playing');
  assert.equal(t.fake.find('GET',path).length,2);
});

test('Recently Played prompts for history permission without automatically opening sign-in', async () => {
  t.fake.state.scope=OLD_SCOPE;
  const app=await t.start({signedIn:true});
  await app.waitFor('Playlist 1, 5 songs');
  await app.press('Recently Played');
  await app.waitFor('Allow listening history');
  assert.equal(t.fake.find('GET','/authorize').length,0);
  assert.equal(t.fake.find('GET','/v1/me/player/recently-played').length,0);
});

test('favourite playlists pin locally via mouse and keyboard, persist offline, and can be unpinned', async () => {
  let app=await t.start({signedIn:true});
  await app.waitFor('Playlist 1, 5 songs');
  const third=await app.waitFor('Playlist 3, 5 songs');
  const mutations=()=>t.fake.requests.filter(r=>r.path.startsWith('/v1/') && r.method!=='GET').length;
  const before=mutations();
  assert.deepEqual((await app.driver.cmd('song-menu '+third.id)).items,['Pin playlist']);
  await app.driver.cmd('menu-pick 0');
  const pinned=await app.waitFor('Playlist 3, 5 songs, pinned');
  assert.equal(pinned.id,third.id,'original playlist control identity survives display reordering');
  const names=await app.names();
  assert.ok(names.indexOf('Playlist 3, 5 songs, pinned')<names.indexOf('Playlist 1, 5 songs'));
  const saved=JSON.parse(readFileSync(FAVOURITES,'utf8'));
  assert.deepEqual(saved.accounts.map(a=>a.ids),[['pl0002']]);
  assert.ok(saved.accounts.every(a=>/^[A-Za-z0-9_-]{43}$/.test(a.key)));
  assert.equal(mutations(),before,'pin does not modify Spotify');
  // Opening the new first row still opens its own songs, not the original first playlist.
  await app.press('Playlist 3, 5 songs, pinned');
  await app.waitFor('Song 3.1 by Artist 1');
  await app.press(ID.back);
  const snapshot=JSON.parse(readFileSync(LIBRARY_CACHE,'utf8'));
  snapshot.dirty=true;
  writeFileSync(LIBRARY_CACHE,JSON.stringify(snapshot));
  t.fake.fail('GET','/v1/me/playlists',503,{times:20});
  app=await t.restart();
  await until(()=>t.fake.find('GET','/v1/me/playlists').length>=2,'failed library refresh after restart');
  await app.waitStatus(/Saved copy/);
  const restored=await app.waitFor('Playlist 3, 5 songs, pinned');
  assert.deepEqual((await app.driver.cmd('song-menu '+restored.id+' keyboard')).items,['Unpin playlist']);
  await app.driver.cmd('menu-pick 0');
  await app.waitFor('Playlist 3, 5 songs');
  await app.waitFor('Playlist 1, 5 songs');
  const after=await app.names();
  assert.ok(after.indexOf('Playlist 1, 5 songs')<after.indexOf('Playlist 3, 5 songs'));
  assert.deepEqual(JSON.parse(readFileSync(FAVOURITES,'utf8')).accounts,[]);
  assert.equal(mutations(),before,'unpin also remains local');
});

test('Mini Queue reads six upcoming items on demand, refreshes, and respects quota without modifying playback', async () => {
  const path='/v1/me/player/queue';
  const first=t.fake.state.lib.tracks.pl0000;
  const third=t.fake.state.lib.tracks.pl0002;
  t.fake.state.queue=[...first,...third];
  const app=await t.start({signedIn:true});
  await app.waitFor('Playlist 1, 5 songs');
  assert.equal(t.fake.find('GET',path).length,0);
  const mutations=()=>t.fake.requests.filter(r=>r.path.startsWith('/v1/') && r.method!=='GET').length;
  const before=mutations();
  await app.press('Mini Queue');
  await app.waitFor('Queued: Song 1.1 by Artist 1');
  await app.waitFor('Queued: Song 3.1 by Artist 1');
  const queued=(await app.tree()).controls.filter(c=>c.name.startsWith('Queued: '));
  assert.equal(queued.length,6);
  assert.ok(queued.every(c=>c.role===42),'queue items are read-only accessible text');
  assert.equal(t.fake.find('GET',path).length,1);
  await app.press('Mini Queue');
  assert.equal(t.fake.find('GET',path).length,1,'reselecting the active tab does not refresh');
  assert.equal(mutations(),before);
  t.fake.state.queue=[third[2]];
  await app.press('Refresh queue');
  await app.waitFor('Queued: Song 3.3 by Artist 3');
  assert.equal(await app.control('Queued: Song 1.1 by Artist 1'),null);
  assert.equal(t.fake.find('GET',path).length,2);
  t.fake.fail('GET',path,429,quota(7200));
  await app.press('Refresh queue');
  await app.waitStatus(/quota reached.*Previous queue/);
  await app.waitFor('Queued: Song 3.3 by Artist 3');
  assert.equal(t.fake.find('GET',path).length,3);
  await app.press('Refresh queue');
  await app.waitStatus(/quota reached.*Previous queue/);
  assert.equal(t.fake.find('GET',path).length,3,'refresh cannot bypass the queue cooldown');
  assert.equal(mutations(),before);
  await app.press('Playlists');
  await app.press('Playlist 1, 5 songs');
  await app.waitFor('Song 1.1 by Artist 1');
  await app.press('Song 1.1 by Artist 1');
  await until(()=>t.fake.playback?.list==='pl0000','playlist playback after queue quota');
  assert.equal(t.fake.find('GET',path).length,3,'hidden queue does not fetch');
});


test('sleep timer counts down, cancels and pauses once while flyout is hidden', {timeout: 115_000}, async () => {
  let app = await t.start({signedIn:true});
  await app.waitFor('Playlist 1, 5 songs');
  await app.press('Playlist 1, 5 songs');
  await app.press('Song 1.1 by Artist 1');
  await until(()=>t.fake.playback && !t.fake.playback.paused,'playing before sleep timer');
  const pauses=()=>t.fake.commands.filter(c=>c.command==='pause').length;
  const before=pauses();
  assert.equal((await app.waitFor('Player options')).value,'Off');
  await app.press('Player options');
  await app.press('Sleep timer');
  await app.press('1 minute');
  await until(async()=>/^0:5[0-9]$/.test((await app.control('Player options'))?.value??''),'countdown ticks down');
  await app.press('Player options');
  await app.press('Sleep timer');
  await app.press('Cancel sleep timer');
  await until(async()=>(await app.control('Player options'))?.value==='Off','timer cancelled');
  assert.equal(pauses(),before);
  await app.press('Player options');
  await app.press('Sleep timer');
  const started=Date.now();
  await app.press('1 minute');
  await until(async()=>/^\d+(?::\d{2}){1,2}$/.test((await app.control('Player options'))?.value??''),'replacement timer started');
  await app.hide();
  await until(()=>t.fake.playback?.paused,'sleep timer pauses while hidden',{timeout:75_000});
  assert.ok(Date.now()-started>=59_000,'replacement timer must not use the cancelled deadline');
  assert.equal(pauses(),before+1,'one explicit pause');
  await app.showAgain();
  assert.equal((await app.waitFor('Player options')).value,'Off');
  await app.press('Player options');
  await app.press('Sleep timer');
  await app.press('15 minutes');
  await until(async()=>/^\d+(?::\d{2}){1,2}$/.test((await app.control('Player options'))?.value??''),'timer armed before exit');
  app=await t.restart();
  // The paused playlist remains the current playback context after restart.
  await app.waitFor('Playlist 1, 5 songs, playing');
  assert.equal((await app.waitFor('Player options')).value,'Off','timer is not saved across app exit');
});

test('player options expose the custom and end-of-song timer and the active status', async () => {
  const app=await t.start({signedIn:true});
  await app.waitFor('Playlist 1, 5 songs');
  await app.press('Playlist 1, 5 songs');
  await app.press('Song 1.1 by Artist 1');
  await until(()=>t.fake.playback && !t.fake.playback.paused,'playing before sleep timer');
  await app.press('Player options');
  await app.press('Sleep timer');
  await app.press('Add a minute');
  await app.press('Start 21 minute timer');
  await until(async()=>/^2[01]:\d\d$/.test((await app.control('Player options'))?.value??''),'custom timer active');
  await app.press('Player options');
  await app.press('Sleep timer');
  await app.press('Pause after current song');
  await until(async()=>(await app.control('Player options'))?.value==='at end','end-of-song timer active');
  await app.press('Player options');
  await app.press('Sleep timer');
  await app.press('Cancel sleep timer');
  assert.equal((await app.waitFor('Player options')).value,'Off');
});


test('recent decoded playlist covers are reused after closing and reopening the flyout', async () => {
  const app = await t.start({ signedIn: true });
  await app.waitFor('Playlist 1, 5 songs');
  const painted = async () => {
    const [rgb] = await app.pixels([260, 122]);
    return rgb.every((v,i)=>Math.abs(v-[40,80,160][i]) <= 2);
  };
  await until(painted, 'first playlist cover');
  const before = t.fake.find('GET','/image/c0').length;
  assert.ok(before > 0);
  await app.hide();
  await app.showAgain();
  await app.waitFor('Playlist 1, 5 songs');
  await until(painted, 'reused playlist cover');
  assert.equal(t.fake.find('GET','/image/c0').length,before);
});
