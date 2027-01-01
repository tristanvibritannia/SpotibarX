# SpotibarX

https://github.com/user-attachments/assets/913b5391-024d-459b-8c21-465accf23b07

A small native implementation of a Spotify player within the Windows taskbar, written in Rust (using Win32 and Direct2D APIs), and not relying upon any external browser/Electron components.

**[Download](https://github.com/tristanvibritannia/SpotibarX/releases/latest)** · [Changelog](CHANGELOG.md) · [Report problems](https://github.com/tristanvibritannia/SpotibarX/issues)

## Functionality

- Taskbar-based control of Spotify playback
- Browse and modify your library/playlist(s)
- Cache local copies of your library
- Support for 'Recently Played' and other user-defined playlists
- Sleep/timer functionality
- Mini queue
- Optionally display synchronized lyrics
- Themes and customizable key-bindings
- Optional compact taskbar mode and individually configurable artwork, text, progress and playback buttons
- No 'telemetry' or extra software requirements

## Installation

1. Download and run [SpotibarX.exe](https://github.com/tristanvibritannia/SpotibarX/releases/latest).
2. Follow the native Spotify setup wizard. Download and extract the official Spotify Soloist Windows archive, then choose its `soloist.exe`.
3. Generate your personal Soloist API key from Spotify and enter it in SpotibarX. It is submitted directly to Soloist, not to the browser.
4. Create a Web API application in the [Spotify Developer Dashboard](https://developer.spotify.com/dashboard), select Web API, and register this exact redirect URI (the wizard includes a Copy button):

   `http://127.0.0.1:8990/login`

5. Paste your application's Client ID (not its Client Secret) and choose Connect Spotify. Authorize in your default browser.
6. In Spotify, choose the SpotibarX device on the same local network. SpotibarX confirms the playback connection before reporting setup complete.

Already configured? SpotibarX continues using your existing saved credentials. Open Settings → Account → Spotify setup to repair or change the configuration.

Open Settings → Taskbar to customize the widget. Compact mode temporarily hides artwork, text, progress and optional controls, leaving the open-player button and essential playback controls. Your custom choices are restored when compact mode is disabled. The optional volume button mutes/restores volume; scrolling over the taskbar player still adjusts it.

Note: Soloist must be obtained separately, and the associated executable is unsigned. Updates should be obtained via GitHub Releases.

Previous settings/credentials obtained via MinPlayer will not be transferred.

## Other information

- Refresh tokens obtained from Spotify are held within Windows Credential Manager
- Any information obtained from Spotify (eg. search/query results, library contents) remains within SpotibarX
- Favourite/playlists remain local
- Optional lyrics are obtained via [LRCLIB](https://lrclib.net/privacy)
- All communications with Spotify occur via the relevant Web API

## Development

Information regarding how to obtain a build from source can be found [here](docs/building.md)

Further information regarding our approach to security can be found [here](SECURITY.md)

## Licensing

Released under the terms of the [MIT License](LICENSE)

The Geist typeface is licensed under the [SIL Open Font License](app/assets/Geist-OFL.txt)

Whilst there is no formal connection between myself and Spotify, SpotibarX is intended for use by individuals in accordance with [Spotify's Developer Terms](https://developer.spotify.com/terms). Non-commercial usage is encouraged.
Requires Spotify Premium and the relevant [Spotify Soloist](https://developer.spotify.com/personal/documentation/soloist/reference/downloads-and-updates) software and API key.
