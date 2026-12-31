import { test } from 'node:test';
import assert from 'node:assert/strict';
import { ID } from '../lib/app.mjs';
import { suite } from '../lib/suite.mjs';

const t = suite();
const first = '/v1/playlists/pl0000/items';
const third = '/v1/playlists/pl0002/items';
async function openPlaylist(count = 5) {
  const app = await t.start({signedIn:true,settings:{MotionEffects:0}});
  await app.press(`Playlist 1, ${count} songs`);
  const row = await app.waitFor('Song 1.1 by Artist 1');
  return {app,row};
}
async function menu(row, keyboard = false) {
  return (await t.driver.cmd('song-menu ' + row.id + (keyboard ? ' keyboard' : ''))).items;
}
test('right-click adds the selected song to another owned playlist without playing it', async () => {
  const {app,row} = await openPlaylist();
  assert.deepEqual(await menu(row), ['Remove from Playlist 1 (all copies)', 'Add to Playlist 3']);
  await t.driver.cmd('menu-pick 1');
  await app.waitStatus('Added to Playlist 3');
  assert.deepEqual(t.fake.find('POST',third).map(r=>JSON.parse(r.body)),[{uris:['spotify:track:t0x0']}]);
  assert.equal(t.fake.playback,null);
  await app.press(ID.back);
  await app.waitFor('Playlist 3, 6 songs');
  assert.equal(t.fake.state.lib.tracks.pl0000.length,5);
});

test('keyboard context menu removes all copies of the selected URI only from its source', async () => {
  const list = t.fake.state.lib.tracks.pl0000;
  list.push({...list[0]});
  t.fake.state.lib.lists[0].total=6;
  const {app,row} = await openPlaylist(6);
  assert.deepEqual(await menu(row,true), ['Remove from Playlist 1 (all copies)', 'Add to Playlist 3']);
  await t.driver.cmd('menu-pick');
  await app.waitStatus('Removed from Playlist 1');
  assert.deepEqual(t.fake.find('DELETE',first).map(r=>JSON.parse(r.body)),[{items:[{uri:'spotify:track:t0x0'}],snapshot_id:'pl0000-v1'}]);
  assert.equal(await app.control('Song 1.1 by Artist 1'),null);
  assert.equal(t.fake.state.lib.tracks.pl0000.length,4);
  assert.equal(t.fake.state.lib.tracks.pl0002.length,5);
  assert.equal(t.fake.playback,null);
  await app.press(ID.back);
  await app.waitFor('Playlist 1, 4 songs');
});

test('a failed playlist removal leaves the song visible and does not change the playlist', async () => {
  const {app,row} = await openPlaylist();
  t.fake.fail('DELETE',first,400);
  await menu(row);
  await t.driver.cmd('menu-pick');
  await app.waitStatus('Couldn’t remove that song. Try again.');
  assert.ok(await app.control('Song 1.1 by Artist 1'));
  assert.equal(t.fake.state.lib.tracks.pl0000.length,5);
});

test('a rate-limited removal shows the wait and blocks repeat DELETE requests', async () => {
  const {app,row} = await openPlaylist();
  t.fake.fail('DELETE',first,429,{headers:{'Retry-After':'60'}});
  for (let attempt=0; attempt<2; attempt++) {
    await menu(row);
    await t.driver.cmd('menu-pick');
    await app.waitStatus(/^Spotify rate limit\. Retry in (?:1m 0s|5\ds)\.$/);
    assert.ok(await app.control('Song 1.1 by Artist 1'));
    assert.equal(t.fake.state.lib.tracks.pl0000.length,5);
  }
  assert.equal(t.fake.find('DELETE',first).length,1);
});
