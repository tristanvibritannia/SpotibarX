// Native startup reports an actionable pairing step and never waits silently for
// a missing initial authentication message. No real Spotify account is used.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { suite } from '../lib/suite.mjs';

const t = suite();
const pairing = /In Spotify on the same network, select SpotibarX [0-9a-f]{8} in the device picker\./i;

test('unpaired Soloist shows the pairing instruction and library, and becomes ready on pairing', async () => {
  t.fake.state.soloistLoggedIn = false;
  const app = await t.start({ signedIn: true });
  await app.waitStatus(pairing);
  await app.waitFor('Playlist 1, 5 songs');
  await app.waitFor('Try again');
  assert.ok(t.fake.commands.some(c => c.command === 'get_auth_state'));
  t.fake.pairSoloist(true);
  await app.waitStatus(null);
  await app.waitFor('Playlist 1, 5 songs');
  t.fake.pairSoloist(false);
  await app.waitStatus(pairing);
  t.fake.pairSoloist(true);
  await app.waitStatus(null);
});

test('a silent Soloist control socket shows failure and offers Retry instead of endless Connecting', async () => {
  t.fake.state.soloistLoggedIn = null;
  const app = await t.start({ signedIn: true });
  await app.waitStatus('Soloist opened its control socket but did not answer. Choose Retry.', { timeout: 20000 });
  await app.waitFor('Playlist 1, 5 songs');
  await app.waitFor('Try again');
  t.fake.state.soloistLoggedIn = true;
  await app.press('Try again');
  await app.waitStatus(null);
  await app.waitFor('Playlist 1, 5 songs');
});
