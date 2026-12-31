# Building from source

You need [Rust](https://rustup.rs) (stable, MSVC) and Visual Studio Build Tools with **Desktop development with C++**.
Clone the SpotibarX repository:

```powershell
git clone https://github.com/tristanvibritannia/SpotibarX
```

Then in PowerShell, from the `app` folder:

```powershell
. .\scripts\env.ps1
Invoke-ReleaseBuild
```

`Invoke-ReleaseBuild` (from `env.ps1`) is `cargo build --release` with your own folders (cargo's crate cache, your
user profile) replaced by short names in the paths Rust stores in the exe.

`target\release\spotibarx.exe` installs itself to `%LOCALAPPDATA%\Programs\SpotibarX` when run, and the installed
copy adds an `SpotibarX` shortcut to the Start menu if there isn't one. Start it with
`--portable` to run it where it is instead.

## SpotibarX Windows CI

Pull requests and pushes to `main` run the Windows build, strict Clippy, Rust unit tests,
release build, debug visual previews and the existing end-to-end suite in GitHub Actions.
The build's artifacts contain the executable and preview PNGs. A successful push to the default
branch publishes a release for that commit. [Download the latest executable](https://github.com/tristanvibritannia/SpotibarX/releases/latest/download/SpotibarX.exe)
without installing a development toolchain. These are manual downloads; there is no automatic updater.

## Trying changes

`cargo build` makes a debug build, which never installs itself and supports isolated test profiles.

- `target\debug\spotibarx.exe --preview` draws every panel and taskbar state from invented sample data into
  `..\.tmp\preview`, without signing in or playing anything. `--preview bench` times the drawing.
- `--setup-test` runs the browser setup page on its own and prints what it receives, without contacting Spotify.
- `SPOTIBARX_PROFILE=<name>` runs a debug build as a new user beside an installed copy: its own settings, sign-in,
  data folder, Startup entry and single-instance lock. `SPOTIBARX_NO_BROWSER=1` routes browser navigation to the in-memory test fixture when configured.
- A debug build can exercise installation using `SPOTIBARX_INSTALL_DIR` and put its Start menu shortcut in
  `SPOTIBARX_START_MENU` (none without it).
- `cargo clippy --all-targets` should report no warnings.

## Tests

The end-to-end tests in `app/e2e` run the real debug build with isolated test profiles and a local fake Spotify Web API and Soloist WebSocket. The test-only routing accepts synthetic tokens and binds to loopback. The browser sign-in tests use headless Chromium; the application itself does not use it. The flyout is driven the way a screen reader drives it, through its accessibility object
(`lib/driver.ps1`).

The test copies run on a Windows desktop of their own that is never shown, so nothing appears on screen and the
focus stays where it is; after each test the suite checks that no test window reached your desktop. That desktop
has a stand-in taskbar (a `Shell_TrayWnd` window with buttons, a notification area and Windows 11's full-width
content layer) for the taskbar player's tests: where it sits, clicks, dragging, restarts, the taskbar's content
coming in front of it, being taken out of the taskbar, Explorer making the taskbar again, and its Quit menu. Tests
for another display's taskbar (`Shell_SecondaryTrayWnd`) put a second stand-in there, and are skipped on a PC with
one display. The fake Spotify can also carry on with songs of its own after a playlist
ends, for the tests of the player's plus button.

The tests of the keyboard shortcuts register real Windows hot keys, which other programs may then not use for that
moment, so they only use Ctrl+Alt+Shift with F13 to F24. The driver sends SpotibarX the message Windows sends when one is
pressed; it presses no keys.

```powershell
cd app
cargo build
cd e2e
npm ci
npm test
```

They need Node 22 or later, OpenSSL (Git for Windows has it) and Playwright's Chromium build 1243, which
`npx playwright-core install chromium` downloads if it is missing. A run takes about a minute and a half: `run.mjs`
runs four groups at the same time, each as its own test profile: those that sign in through the browser, the search's, the keyboard shortcuts',
and the others. `npm test -- tests/widget.test.mjs` runs just the files named. Set `SPOTIBARX_E2E_VERBOSE=1` to see the
app's log, and `SPOTIBARX_E2E_EXE` to run the tests on another build of SpotibarX.

They don't cover the clipboard and input methods (Chinese or Japanese typing, say) in the search box, the media keys (Windows sends key presses only to the desktop on screen) or how Explorer's real
taskbar and the real Spotify behave: the taskbar and Spotify are stand-ins.

## How it works

- Audio comes from the separately downloaded official Spotify Soloist. The application controls the child through WinHTTP WebSocket messages; the Web API is implemented in Rust. The UI remains Direct2D and DirectWrite. Live functionality and memory savings must be checked on Windows before release.
- Sign-in is Spotify's PKCE flow in the system browser. `src/auth.rs` listens on `127.0.0.1:8990` while signing
  in: `/setup` asks for the Client ID, and `/login` receives Spotify's reply. The refresh token is a Windows
  Credential Manager generic credential named `SpotibarX/SpotifyRefreshToken`; settings and the Client ID live under
  `HKEY_CURRENT_USER\Software\SpotibarX`.
- The taskbar player is a layered child window of the taskbar, the main one or another display's, that keeps to free
  space; the taskbar's buttons are found with UI Automation on a worker thread. A tray icon stands in when the taskbar can't host it.
- The executable does not contact GitHub. Installation only copies the executable the user launches, retaining
  the existing file-version check and replacement procedure.

## Releases

GitHub Actions publishes the manually downloadable executable after successful checks on the default branch.
