// Starts the real SpotibarX (the debug build, through its normal entry point) as a separate user
// profile beside any installed copy, drives it through driver.ps1, and cleans up what the test
// profile wrote. Spotify is the fake from fake-spotify.mjs, reached through the native loopback fixture.
// Test copies run on the driver's own desktop, never shown: they can't take the user's focus.

import { execFileSync, spawn } from 'node:child_process';
import { existsSync, rmSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { createInterface } from 'node:readline';
import { join, resolve } from 'node:path';
import { BLOCKED } from '../ci-result.mjs';

const HERE = fileURLToPath(new URL('.', import.meta.url));
export const APP_DIR = resolve(HERE, '..', '..');
/// The debug build, or another one named by SPOTIBARX_E2E_EXE (to try the tests on an older version, say).
export const EXE = process.env.SPOTIBARX_E2E_EXE || join(APP_DIR, 'target', 'debug', 'spotibarx.exe');
/// The SpotibarX profile the test copies use: their own settings, sign-in, Startup entry and
/// single-copy lock. run.mjs gives each group of tests it runs at the same time its own.
export const PROFILE = process.env.SPOTIBARX_E2E_PROFILE || 'e2e';
if (!/^[A-Za-z0-9]+$/.test(PROFILE)) throw new Error(`SPOTIBARX_E2E_PROFILE must be letters and digits, not "${PROFILE}"`);
export const REG_KEY = `HKCU\\Software\\SpotibarX-${PROFILE}`;
export const CREDENTIAL = `SpotibarX/SpotifyRefreshToken-${PROFILE}`;
/// The songs that couldn't play, in the profile's data folder.
export const PLAYBACK_LOG = join(process.env.LOCALAPPDATA, `SpotibarX-${PROFILE}`, 'playback.log');
export const LIBRARY_CACHE = join(process.env.LOCALAPPDATA, `SpotibarX-${PROFILE}`, 'library-v1.json');
export const LIBRARY_ROWS_CACHE = join(process.env.LOCALAPPDATA, `SpotibarX-${PROFILE}`, 'library-rows-v1.json');
export const FAVOURITES = join(process.env.LOCALAPPDATA, `SpotibarX-${PROFILE}`, 'favourites-v1.json');
export const RUN_KEY = 'HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Run';
export const RUN_NAME = `SpotibarX-${PROFILE}`;
export const CLIENT_ID = '0123456789abcdef0123456789abcdef';

/// The flyout's fixed control ids (panel.rs, Act::child_id), for controls that share a name:
/// the player's Play and a playlist's Play, the volume button and its slider.
export const ID = { toggle: 4, prev: 5, next: 6, shuffle: 7, repeat: 8, seek: 9, volume: 10, mute: 11, volumeMenu: 12,
  back: 13, playAll: 14, shuffleAll: 15, settings: 16, glass: 26, bandText: 17, startup: 18, mediaKeys: 19, signOut: 20,
  addSong: 23, search: 27, searchBox: 28, clearSearch: 29, allOwn: 30, shortcuts: 31 };

// MSAA roles and states the tests read.
export const ROLE = { button: 43, check: 44, radio: 45, slider: 51, text: 42 };
export const STATE_CHECKED = 0x10;
export const STATE_FOCUSED = 0x4;

// This exception is possible only after CI itself has confirmed the exact same
// initialization failure in both the app under test and the unchanged original app.
export const ciApproved = process.env.CI_WEBVIEW2_APPROVED === 'true';
class WebView2Unavailable extends Error {
  constructor() { super(BLOCKED); this.name = 'WebView2Unavailable'; this.code = BLOCKED; }
}
function initFailure(status) {
  return status === 'WebView2 couldn’t start. Install or repair the Microsoft Edge WebView2 Runtime, then try again.' ||
    status === 'WebView2 couldn’t create the player.';
}

const sleep = ms => new Promise(r => setTimeout(r, ms));

/// Polls `probe` until it returns something truthy; the error says what was awaited and the
/// last value seen.
export async function until(probe, what, { timeout = 15_000, every = 100 } = {}) {
  const end = Date.now() + timeout;
  let last;
  while (Date.now() < end) {
    try { last = await probe(); if (last) return last; } catch (e) { if (e instanceof WebView2Unavailable) throw e; last = e; }
    await sleep(every);
  }
  const seen = last instanceof Error ? last.message : JSON.stringify(last, null, 1);
  throw new Error(`Timed out after ${timeout} ms waiting for ${what}. Last seen: ${seen?.slice(0, 2000)}`);
}

/// The Win32 and accessibility driver, one per test file, with the desktop its test copies run on.
export class Driver {
  static async start() {
    const d = new Driver();
    d.proc = spawn('powershell.exe', ['-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', join(HERE, 'driver.ps1')], { stdio: ['pipe', 'pipe', 'inherit'] });
    d.waiting = [];
    d.procs = new Map();
    d.early = new Map(); // what a copy said before its launch was answered
    createInterface({ input: d.proc.stdout }).on('line', l => d.receive(l));
    // A driver that ends (it didn't compile, say) answers whatever is still being asked.
    d.proc.on('exit', code => { for (const r of d.waiting.splice(0)) r(JSON.stringify({ error: `the driver ended (${code})` })); });
    const first = await new Promise(r => d.waiting.push(r));
    if (!JSON.parse(first).ready) throw new Error('driver did not start: ' + first);
    return d;
  }
  receive(line) {
    let msg = null;
    try { msg = JSON.parse(line); } catch { /* an answer that isn't JSON fails in cmd() */ }
    const pid = msg?.log ?? msg?.exit;
    if (pid !== undefined) {
      const p = this.procs.get(pid);
      if (p) p.receive(msg); else this.early.set(pid, [...(this.early.get(pid) || []), msg]);
      return;
    }
    this.waiting.shift()?.(line);
  }
  async cmd(line) {
    const answer = new Promise(r => this.waiting.push(r));
    this.proc.stdin.write(line + '\n');
    const out = JSON.parse(await answer);
    if (out.error) throw new Error(`driver "${line.split('\t')[0]}": ${out.error}`);
    return out;
  }
  /// Starts `exe` on the test desktop with `env` added to this environment (less any SPOTIBARX_ variable).
  async run(exe, env = {}) {
    if (Object.entries(env).some(([k, v]) => /[\t\n]/.test(k + v))) throw new Error('environment values may not hold tabs or line breaks');
    const { pid } = await this.cmd(['launch', exe, '', ...Object.entries(env).map(([k, v]) => `${k}=${v}`)].join('\t'));
    const p = new TestProcess(this, pid);
    this.procs.set(pid, p);
    for (const msg of this.early.get(pid) || []) p.receive(msg);
    this.early.delete(pid);
    return p;
  }
  stop() { this.proc.stdin.end(); }
}

/// A program the driver started: its stderr lines, and its exit code once it has ended.
class TestProcess {
  constructor(driver, pid) {
    this.driver = driver;
    this.pid = pid;
    this.exitCode = null;
    this.lines = [];
    this.exited = new Promise(r => { this.onExit = r; });
  }
  receive(msg) {
    if ('line' in msg) {
      this.lines.push(msg.line);
      if (process.env.SPOTIBARX_E2E_VERBOSE) console.error('  ' + msg.line);
    } else {
      this.exitCode = msg.code;
      this.onExit(msg.code);
    }
  }
  kill() { return this.driver.cmd('kill ' + this.pid); }
}

function reg(args) {
  try { return execFileSync('reg.exe', args, { encoding: 'utf8', stdio: ['ignore', 'pipe', 'ignore'] }); } catch { return null; }
}

/// A value under the test profile's key (or `key`), as a number or string; null when missing.
export function regValue(name, key = REG_KEY) {
  const out = reg(['query', key, '/v', name]);
  const m = out && new RegExp(`^\\s+${name}\\s+(REG_\\w+)\\s+(.*)$`, 'm').exec(out);
  if (!m) return null;
  return m[1] === 'REG_DWORD' ? Number(m[2]) : m[2].trim();
}

export function setRegValue(name, value) {
  const dword = typeof value === 'number';
  reg(['add', REG_KEY, '/v', name, '/t', dword ? 'REG_DWORD' : 'REG_SZ', '/d', String(value), '/f']);
}

/// Forgets everything the test profile stored: its settings key, its Startup entry and its
/// sign-in. (Its web view folder, %LOCALAPPDATA%\SpotibarX-e2e, is a cache and is kept.)
export async function resetProfile(driver) {
  reg(['delete', REG_KEY, '/f']);
  reg(['delete', RUN_KEY, '/v', RUN_NAME, '/f']);
  await driver.cmd('creddelete ' + CREDENTIAL);
  rmSync(LIBRARY_CACHE, { force: true });
  rmSync(LIBRARY_ROWS_CACHE, { force: true });
  rmSync(FAVOURITES, { force: true });
  for (let i = 0; i < 64; ++i) {
    rmSync(join(process.env.LOCALAPPDATA, `SpotibarX-${PROFILE}`, 'metadata-v1', `${i}.json`), { force: true });
  }
}

/// One run of the app. `signedIn` stores a refresh token from the fake first, as if the user
/// had signed in before. `exe` runs a copy of the build from elsewhere, and `env` adds SPOTIBARX_
/// variables (an install folder, say).
export async function launch({ driver, fake, signedIn = false, settings = {}, exe = EXE, env: extra = {} }) {
  if (!existsSync(EXE)) throw new Error(`${EXE} is missing: run "cargo build" in app/ first.`);
  // Media keys stay with any installed copy unless a test turns them on.
  if (regValue('MediaKeys') === null) setRegValue('MediaKeys', 0);
  for (const [k, v] of Object.entries(settings)) setRegValue(k, v);
  if (signedIn) {
    setRegValue('ClientId', fake.state.clientId);
    await driver.cmd(`credwrite ${CREDENTIAL} ${fake.issueRefresh()}`);
  }
  setRegValue('SoloistName','12345678');
  fake.pages.length = 0;
  const proc = await driver.run(exe, { SPOTIBARX_FIXTURE: String(fake.localPort), ...extra, SPOTIBARX_PROFILE: PROFILE, SPOTIBARX_NO_BROWSER: '1' });
  const app = new App(proc, driver);
  app.fake = fake;
  try {
    await until(async () => proc.exitCode === null && (await driver.cmd('attach ' + proc.pid)).panel, 'SpotibarX to open its windows (is another e2e copy running?)');
  } catch (error) {
    // launch() has not returned an App to the suite yet, so afterEach cannot clean it up.
    // The driver owns this exact process handle; do not leave a live copy holding the profile lock.
    const exit = proc.exitCode;
    if (exit === null) {
      await proc.kill().catch(() => {});
      await until(() => proc.exitCode !== null, 'failed launch to exit', { timeout: 5000 }).catch(() => {});
    }
    throw new Error(error.message + '; exit code before cleanup: ' + (exit ?? 'still running'), { cause: error });
  }
  return app;
}

export class App {
  constructor(proc, driver) { this.proc = proc; this.driver = driver; }
  get pid() { return this.proc.pid; }
  get log() { return this.proc.lines; }

  /// Only for a test explicitly depending on a working player. Do not infer an
  /// infrastructure failure from a timeout, missing window, or any other status.
  async checkPlayerPrerequisite() {
    if (!ciApproved) return;
    await until(async () => {
      const status = (await this.tree()).status;
      if (initFailure(status) && this.fake.state.requests.length === 0) throw new WebView2Unavailable();
      return status !== 'Starting';
    }, 'player initialization status');
  }

  /// Shows the flyout and returns what a screen reader sees: { name, status, controls }.
  async tree() {
    let t = await this.driver.cmd('tree');
    if (!t.visible) { await this.driver.cmd('show'); t = await this.driver.cmd('tree'); }
    if (!t.visible) throw new Error('the flyout would not show');
    return t;
  }
  async control(match) {
    const t = await this.tree();
    const hit = typeof match === 'number' ? c => c.id === match : typeof match === 'string' ? c => c.name === match : c => match.test(c.name || '');
    return t.controls.find(hit) || null;
  }
  /// Waits for a control, by exact name or pattern.
  waitFor(match, opts) {
    return until(async () => {
      const control = await this.control(match);
      if (!control && (match === 'Sign in' || String(match) === '/Connect|Sign in/')) await this.checkPlayerPrerequisite();
      return control;
    }, `a control named ${match}`, opts);
  }
  async press(match, opts) {
    const c = await this.waitFor(match, opts);
    await this.driver.cmd('press ' + c.id);
    return c;
  }
  /// Waits for control `id` to be named `name` (the player's Play/Pause button, say).
  waitName(id, name, opts) { return until(async () => (await this.control(id))?.name === name, `control ${id} to be named ${name}`, opts); }
  async names() { return (await this.tree()).controls.map(c => c.name); }
  /// Waits for the flyout's status (what is wrong or happening); null when ready.
  waitStatus(want, opts) {
    return until(async () => {
      const s = (await this.tree()).status;
      if (want instanceof RegExp ? want.test(s || '') : s === want) return { status: s };
      if (want === 'Signed out') await this.checkPlayerPrerequisite();
      return false;
    }, `status ${want}`, opts);
  }
  waitPage(re) { return until(() => this.fake.pages.find(url => re.test(url)), 'browser navigation'); }
  waitLog(re, opts) { return until(() => this.log.find(l => re.test(l)), `log line ${re}`, opts); }
  key(vk) { return this.driver.cmd('key ' + vk); }
  /// The app's side of a media key (VK.playPause, say): what the keyboard hook posts to it.
  mediaKey(vk) { return this.driver.cmd('mediakey ' + vk); }
  /// Presses a key in the flyout with MOD's modifiers held; `how` is 'sys' (the message Alt and F10
  /// make), 'repeat' (still held down) or 'hold' (not let go after).
  combo(mods, vk, how = '') { return this.driver.cmd(`combo ${mods} ${vk} ${how}`); }
  /// Types `text` as the keyboard would, one UTF-16 unit at a time. (CTRL has what Ctrl with a key types.)
  type(text) { return this.driver.cmd('type ' + Array.from({ length: text.length }, (_, i) => text.charCodeAt(i).toString(16)).join(' ')); }
  /// Presses the mouse on the flyout at the first point, moves it over the others and lets go ([x, y] in layout units).
  mouse(...points) { return this.driver.cmd('mouse ' + points.map(p => p.join(',')).join(' ')); }
  focus(id) { return this.driver.cmd('focus ' + id); }
  wheel(notches) { return this.driver.cmd('wheel ' + notches); }
  hide() { return this.driver.cmd('hide'); }
  showAgain() { return this.driver.cmd('show again'); }
  /// The glass flyout's shadow (see driver.ps1).
  shadow() { return this.driver.cmd('shadow'); }
  /// The flyout's colours at these points ([x, y] in layout units), each as [r, g, b].
  async pixels(...points) { return (await this.driver.cmd('pixels ' + points.map(p => p.join(',')).join(' '))).pixels; }

  /// Quits the way the Quit button does and waits for the process; kills it (this test's own
  /// process, by PID) only if it does not exit.
  async stop() {
    if (this.proc.exitCode !== null) return;
    await this.driver.cmd('attach ' + this.proc.pid).catch(() => {});
    await this.driver.cmd('quit').catch(() => {});
    // A timer that stays set would keep the test file's process alive until it ran out.
    let timer;
    const quit = await Promise.race([this.proc.exited.then(() => true), new Promise(r => { timer = setTimeout(r, 10_000, false); })]);
    clearTimeout(timer);
    if (!quit) { await this.proc.kill(); await this.proc.exited; throw new Error('SpotibarX did not quit within 10 s'); }
  }

  // ---- The taskbar widget (in the driver's stand-in taskbar) ---------------------------------

  /// Where the widget is: { found, inTaskbar, visible, left, right, top, hits } (see driver.ps1).
  band() { return this.driver.cmd('band ' + this.pid); }
  /// Hashes actual rendered band pixels, without forcing another frame.
  async bandHash(x,y,w,h) { return (await this.driver.cmd(`bandhash ${this.pid} ${x} ${y} ${w} ${h}`)).hash; }
  /// Its controls as a screen reader finds them (as in tree()), and pressing one by name.
  async bandControls() { return (await this.driver.cmd('bandtree ' + this.pid)).controls; }
  async bandPress(name) {
    const c = await until(async () => (await this.bandControls()).find(c => c.name === name), `the widget's ${name}`);
    await this.driver.cmd(`bandpress ${this.pid} ${c.id}`);
  }
  /// Waits until the widget is shown in the taskbar, and returns where.
  placed(opts) { return until(async () => { const b = await this.band(); return b.inTaskbar && b.visible && b; }, 'the widget to show in the taskbar', opts); }
  drag(dx) { return this.driver.cmd(`drag ${this.pid} ${dx}`); }
  /// Drags it through these offsets in pixels. `extra`: 'lost' (the last move comes with the button
  /// already up, and no release) or 'rclick' (a right-click halfway).
  dragPath(offsets, extra = '') { return this.driver.cmd(`dragpath ${this.pid} ${offsets.join(',')} ${extra}`); }
  /// Drags it to each of these points on the screen in turn: [x, y, x, y, ...] (see DragTo in driver.ps1).
  dragTo(...points) { return this.driver.cmd(`dragto ${this.pid} ${points.map(Math.round).join(',')}`); }
  /// Drags it by `dx` pixels at once and watches it glide into place (see Glide in driver.ps1).
  glide(dx, extra = '') { return this.driver.cmd(`glide ${this.pid} ${dx} ${extra}`); }
  /// Clicks the widget `at` layout units from its left edge, or from its right edge when negative.
  clickBand(at) { return this.driver.cmd(`click ${this.pid} ${at}`); }
}

export const MOD = { alt: 1, ctrl: 2, shift: 4, win: 8 };
export const CTRL = { a: '\x01', backspace: '\x7f' };
export const VK = { tab: 9, enter: 13, escape: 27, end: 35, home: 36, left: 37, up: 38, right: 39, down: 40, space: 32, delete: 46, next: 0xB0, playPause: 0xB3 };
