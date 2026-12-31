// Only synthetic lyrics through the isolated HTTP fixture; never contacts LRCLIB.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { ID, ROLE, STATE_CHECKED, regValue, until } from '../lib/app.mjs';
import { suite } from '../lib/suite.mjs';
import { library } from '../lib/fake-spotify.mjs';
import { setTimeout as sleep } from 'node:timers/promises';

const t = suite();
const setting = /^Lyrics\. Sends song title/;
const requests = () => t.fake.find('GET','/api/get');

async function playing() {
  const app = await t.start({ signedIn: true });
  await app.waitFor('Playlist 1, 5 songs');
  await app.press('Playlist 1, 5 songs');
  await app.waitFor('Song 1.1 by Artist 1');
  await app.press(ID.playAll);
  await app.waitName(ID.toggle,'Pause');
  return app;
}

test('lyrics are opt-in, preserve the playlist, and seek via the native player', async () => {
  const app = await playing();
  assert.equal(await app.control('Lyrics view'), null);
  assert.equal(requests().length,0);
  await app.press(ID.back);
  await app.press('Settings');
  const initial = await app.waitFor(setting);
  assert.equal(initial.role,ROLE.check);
  assert.equal(initial.state & STATE_CHECKED,0);
  await app.press(setting);
  await until(() => regValue('Lyrics') === 1,'Lyrics persisted');
  await app.press(ID.back);
  await app.press(/Playlist 1, 5 songs/);
  await app.waitFor(/Song 1.1 by Artist 1/);
  assert.equal(requests().length,0,'enabling does not fetch lyrics');
  await app.press('Lyrics view');
  await app.waitFor(/Second synthetic line/);
  const req = requests().at(-1);
  assert.equal(req.host,'lrclib.net');
  assert.deepEqual(Object.keys(req.query).sort(),['album_name','artist_name','duration','track_name']);
  assert.equal(req.query.track_name,'Song 1.1');
  assert.equal(req.query.artist_name,'Artist 1');
  assert.equal(req.query.album_name,'Album 1');
  assert.equal(req.headers.authorization,undefined);
  assert.equal(req.headers.cookie,undefined);
  await app.press(/Second synthetic line/);
  await until(() => t.fake.playback?.position >= 15000,'seek to lyric timestamp');
  await app.waitFor('Current line: Second synthetic line');
  await app.press('Lyrics view');
  await app.waitFor(/Song 1.1 by Artist 1/);
  const count = requests().length;
  await app.press(ID.next);
  await app.waitFor(/Song 1.2 by Artist 2, playing/);
  assert.equal(requests().length,count,'closed lyrics do not request the next song');
});

test('plain lyrics and missing lyrics do not offer timed seeking', async () => {
  const app = await playing();
  await app.press(ID.back);
  await app.press('Settings');
  await app.press(setting);
  await app.press(ID.back);
  t.fake.fail('GET','/api/get',200,{body:{syncedLyrics:null,plainLyrics:'Plain synthetic sample'}});
  await app.press('Lyrics view');
  assert.equal((await app.waitFor('Plain synthetic sample')).role,ROLE.text);
  await app.press('Lyrics view');
  t.fake.fail('GET','/api/get',404);
  await app.press('Lyrics view');
  await app.waitStatus('No lyrics for this song');
});

test('Retry-After prevents further requests across tracks and reopening', async () => {
  const app = await playing();
  await app.press(ID.back);
  await app.press('Settings');
  await app.press(setting);
  await app.press(ID.back);
  t.fake.fail('GET','/api/get',429,{headers:{'Retry-After':'120'}});
  await app.press('Lyrics view');
  await app.waitStatus(/Lyrics rate limited/);
  await app.press('Lyrics view');
  await app.press(ID.next);
  await app.press('Lyrics view');
  await app.waitStatus(/Lyrics rate limited/);
  assert.equal(requests().length,1);
});

test('manual scrolling interrupts auto-follow for four seconds and keeps the library position', async () => {
  t.fake.state.lib = library({playlists:1,songs:()=>40});
  const app = await t.start({signedIn:true,settings:{MotionEffects:0}});
  await app.waitFor('Playlist 1, 40 songs');
  await app.press('Settings');
  await app.press(setting);
  await app.press(ID.back);
  await app.press('Playlist 1, 40 songs');
  await app.waitFor('Song 1.1 by Artist 1');
  await app.press(ID.playAll);
  await app.waitName(ID.toggle,'Pause');
  await app.wheel(-200);
  await app.waitFor('Song 1.40 by Artist 40');
  await app.press('Lyrics view');
  await app.waitFor(/^Current line:/);
  await app.wheel(-200);
  await app.waitFor('Extra synthetic line 39');
  await sleep(1000);
  assert.equal(await app.control(/^Current line:/),null,'manual scroll is not immediately undone');
  await app.waitFor(/^Current line:/,{timeout:7000});
  await app.press('Lyrics view');
  await app.waitFor('Song 1.40 by Artist 40');
});
