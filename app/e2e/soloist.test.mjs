// Protocol test without Spotify, a user account, or a Windows desktop.
import assert from 'node:assert/strict';
import { test } from 'node:test';
import { startFakeSpotify } from './lib/fake-spotify.mjs';
import { mkdtemp, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { EventEmitter } from 'node:events';
import { upgrade } from './lib/fake-soloist.mjs';

test('a masked idle keepalive ping receives an identical pong without closing the socket', () => {
  const socket = new EventEmitter();
  const sent = [], commands = [];
  socket.write = x => sent.push(x);
  socket.destroy = () => assert.fail('valid frame closed the connection');
  const mask = Buffer.from([1,2,3,4]);
  const frame = (opcode, content) => {
    const payload = Buffer.from(content);
    return Buffer.concat([Buffer.from([128 | opcode,128 | payload.length]),mask,
      Buffer.from(payload.map((value,i) => value ^ mask[i % 4]))]);
  };
  upgrade({url:'/',headers:{'sec-websocket-key':'dGhlIHNhbXBsZSBub25jZQ=='}},socket,() => cmd => commands.push(cmd));
  socket.emit('data',frame(9,'ping'));
  assert.deepEqual(sent[1],Buffer.from([138,4,112,105,110,103]));
  socket.emit('data',frame(10,'pong'));
  assert.equal(sent.length,2);
  socket.emit('data',frame(1,'{"type":"command","command":"play"}'));
  assert.deepEqual(commands,[{type:'command',command:'play'}]);
});

test('target a connected device at song three and pause via WebSocket', {timeout: 10000}, async t => {
  const certDir = await mkdtemp(join(tmpdir(), 'spotibarx-test-'));
  const clientId = '0123456789abcdef0123456789abcdef';
  const fake = await startFakeSpotify({certDir, clientId});
  t.after(async () => {
    await fake.close();
    await rm(certDir, {recursive:true, force:true});
  });
  const host = '127.0.0.1:' + fake.localPort;
  const socket = new WebSocket('ws://' + host + '/');
  const pending = [], buffered = [];
  socket.onmessage = event => {
    const data = JSON.parse(event.data);
    if (pending.length) pending.shift()(data); else buffered.push(data);
  };
  const next = () => buffered.length ? Promise.resolve(buffered.shift()) : new Promise(resolve => pending.push(resolve));
  const auth = await next();
  assert.equal(auth.logged_in, true);
  assert.equal((await next()).status, 'idle');
  const response = await fetch('http://' + host + '/api/token', {
    method:'POST', headers:{'X-Fixture-Host':'accounts.spotify.com'},
    body:new URLSearchParams({client_id:clientId, grant_type:'refresh_token', refresh_token:fake.issueRefresh()})
  });
  const headers = {'X-Fixture-Host':'api.spotify.com', Authorization:'Bearer ' + (await response.json()).access_token};
  const base = 'http://' + host + '/v1/me/player/';
  const {devices} = await (await fetch(base + 'devices', {headers})).json();
  assert.equal(devices[0].name, auth.device_name);
  const play = id => fetch(base + 'play?device_id=' + id, {
    method:'PUT', headers, body:JSON.stringify({context_uri:'spotify:playlist:pl0000',offset:{position:2}})
  });
  assert.equal((await play('other')).status, 404);
  const playing = next();
  assert.equal((await play(devices[0].id)).status, 204);
  assert.equal((await playing).item.decorations.identity.name, 'Song 1.3');
  socket.send(JSON.stringify({type:'command',command:'pause'}));
  assert.equal((await next()).status, 'paused');
});
