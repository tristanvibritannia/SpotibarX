// e2e: runs four groups at the same time, each on its own hidden desktop:
// browser sign-in (shared loopback port), search, keyboard shortcuts, and all the others.
// In a group the files run one at a time. The first three groups' output is printed at the end.
// With file names, runs just those files.
import { spawn } from 'node:child_process';
import { readdirSync } from 'node:fs';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { appendFileSync } from 'node:fs';
import { result } from './ci-result.mjs';
import { APP_DIR, CLIENT_ID } from './lib/app.mjs';
import { startFakeSpotify } from './lib/fake-spotify.mjs';

const HERE = fileURLToPath(new URL('.', import.meta.url));
const approved = process.env.CI_WEBVIEW2_APPROVED === 'true';
const NODE_ARGS = ['--test', '--test-reporter=tap', '--test-concurrency=1', '--test-timeout=240000'];
const GROUPS = [
  { name: 'browser sign-in', profile: 'e2ebrowser', files: ['add-song.test.mjs', 'liked-songs.test.mjs', 'sign-in.test.mjs'] },
  { name: 'search', profile: 'e2esearch', files: ['search.test.mjs'] },
  { name: 'keyboard shortcuts', profile: 'e2ekeys', files: ['shortcuts.test.mjs'] },
];

/// Runs `node --test` on `files`; resolves to its exit code and, when `quiet`, its output.
function run(files, { profile, quiet = false }) {
  const child = spawn(process.execPath, [...NODE_ARGS, ...files], {
    cwd: HERE,
    env: { ...process.env, SPOTIBARX_E2E_PROFILE: profile },
    stdio: quiet || approved ? ['ignore', 'pipe', 'pipe'] : 'inherit',
  });
  let output = '';
  if (quiet || approved) for (const s of [child.stdout, child.stderr]) s.on('data', d => {
    output += d;
    if (!quiet) process.stdout.write(d);
  });
  return new Promise(r => child.on('close', code => r({ ...result(code ?? 2, output, approved), output })));
}

let blocked = 0;
const named = process.argv.slice(2);
if (named.length) {
  const one = await run(named, { profile: 'e2e' });
  process.exitCode = one.code;
  blocked += one.blocked;
} else {
  // All groups use the fake's certificate; make it once, before they start.
  await (await startFakeSpotify({ certDir: join(APP_DIR, '..', '.tmp', 'e2e', 'cert'), clientId: CLIENT_ID })).close();
  const all = readdirSync(join(HERE, 'tests')).filter(f => f.endsWith('.test.mjs'));
  const paths = files => files.map(f => join('tests', f));
  const side = GROUPS.map(g => run(paths(g.files), { profile: g.profile, quiet: true }));
  const main = await run(paths(all.filter(f => !GROUPS.some(g => g.files.includes(f)))), { profile: 'e2e' });
  process.exitCode = main.code;
  blocked += main.blocked;
  for (const [i, other] of (await Promise.all(side)).entries()) {
    process.stdout.write(`\n--- ${GROUPS[i].name} tests (run at the same time, as the ${GROUPS[i].profile} profile) ---\n` + other.output);
    process.exitCode ||= other.code;
    blocked += other.blocked;
  }
}

if (blocked > 0) console.log('::warning::E2E could not be verified for ' + blocked + ' test(s): the confirmed WebView2 initialization failure prevented the player from starting. All other failures block.');
if (process.env.GITHUB_OUTPUT) appendFileSync(process.env.GITHUB_OUTPUT, 'unverified=' + (blocked > 0) + '\n');
