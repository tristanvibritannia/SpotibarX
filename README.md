# SpotibarX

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
- No 'telemetry' or extra software requirements

## Installation

1. Obtain and execute [SpotibarX.exe](https://github.com/tristanvibritannia/SpotibarX/releases/latest)
2. Obtain and unpack Spotify Soloist
3. Configure SpotibarX with the appropriate paths and Soloist API details
4. Set-up a new application within the [Spotify Developer Dashboard](https://developer.spotify.com/dashboard)
5. Enable access to the Web API, and provide the following as a 'redirect uri':

`http://127.0.0.1:8990/login`

6. Provide the resulting Client ID to SpotibarX, and authenticate against Spotify
7. Select SpotibarX when presented with a choice of devices
8. Pin to the taskbar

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

SpotibarX is a rebrand of [MinPlayer](https://github.com/tristanvibritannia/MinPlayer), whose original author (ahizechi) retains all relevant copyright and licensing information.

The Geist typeface is licensed under the [SIL Open Font License](app/assets/Geist-OFL.txt)

Whilst there is no formal connection between myself and Spotify, SpotibarX is intended for use by individuals in accordance with [Spotify's Developer Terms](https://developer.spotify.com/terms). Non-commercial usage is encouraged.
Requires Spotify Premium and the relevant [Spotify Soloist](https://developer.spotify.com/personal/documentation/soloist/reference/downloads-and-updates) software and API key.
