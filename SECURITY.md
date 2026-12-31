# Security

## Reporting a problem

If you think you've found a security problem, please tell us privately rather than opening a public issue: go to
this repository's **Security** tab and click **Report a vulnerability**.

The things that matter most:

- **Your Spotify sign-in:** anything that could let your Spotify sign-in (the refresh or access token) end up
  anywhere other than Spotify.
- **The local sign-in page:** anything that could let another program or web page use SpotibarX's sign-in listener on
  `127.0.0.1:8990` to sign SpotibarX in to someone else's account or read your sign-in.

## How SpotibarX protects you

- **Sign-in** uses Spotify's own sign-in page in your browser, with PKCE, so SpotibarX never sees your Spotify password.
  The listener on `127.0.0.1:8990` runs only while you're signing in. It answers only on that address, only to the
  page SpotibarX opened (which carries a random key), and only accepts Spotify's reply when it carries the random state
  that sign-in started with.
- **Your sign-in** (Spotify's refresh token) is stored in Windows Credential Manager for your Windows account, on
  your PC only, and is never written to files or logs.
- **Native playback** uses a user-supplied official Soloist executable. SpotibarX controls it via a loopback-only WebSocket on a free port, checks the listener's process ID, and owns the child through a kill-on-close Windows job.
- **Network requests** use WinHTTP; authenticated Web API requests target Spotify's API host, with redirects disabled. Cover requests are restricted to known HTTPS image hosts and capped before decoding.
- **Installation:** there is no automatic updater. The app installs only the executable the user launches, checking its version resource before replacing the installed file.
- It needs no administrator rights and installs no service or driver. It collects nothing about you.

## For reviewers

Relevant code: sign-in in `app/src/auth.rs` and `app/src/spotify.rs`; the sign-in store in `app/src/store.rs`; the
native engine in `app/src/engine.rs`, `app/src/soloist.rs` and `app/src/transport.rs`; manual installation in `app/src/install.rs`.
