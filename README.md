An extremely slimmed down version of the Spotify client which allows you to listen to selected content via the taskbar.

[Windows download & further info](https://github.com/tristanvibritannia/SpotibarX/releases)

SpotibarX allows you to listen to content within Spotify, without needing to have the full application running. Once set-up you'll be able to select content (via a relevant playlist, or by searching) and control playback via the associated UI, either directly within the taskbar, or within a further panel above.

It uses Spotify 'Soloist' natively, rather than incorporating a web-browser, and relies upon a separately obtained copy of the relevant executable, which isn't distributed with SpotibarX.

## Setup in 30 seconds

![Original MinPlayer setup walkthrough (same setup steps in SpotibarX)](docs/setup.gif)

The screens are simplified illustrations. The written steps are under [Getting started](#getting-started).

## Memory comparison

![Historical MinPlayer benchmark dated December 28th, 2026; SpotibarX has not yet been benchmarked.](docs/memory-comparison.svg)

## Requirements

- Windows 10 or 11.
- A valid Spotify Premium account and a personal Soloist API key.
- [Official Spotify Soloist for Windows](https://developer.spotify.com/personal/documentation/soloist/reference/downloads-and-updates), extracted to a local folder.

### Further information / registration
Once you've obtained a copy of Soloist, and created an account upon Spotify's developer site (which shouldn't take more than a couple of minutes), SpotibarX will walk you through the process the first time you login. [Why do I need my own Spotify app?](#why-do-i-need-my-own-spotify-app)

## Download
Current release: **v3.0.0**. See the [changelog](CHANGELOG.md) for release notes.

Download [SpotibarX.exe](https://github.com/tristanvibritannia/SpotibarX/releases/latest) from the official releases page.

Once obtained, navigate to the above location, and open the relevant executable. As mentioned, this software is 'unsigned', and care should be taken when executing it.

Upon completion SpotibarX will have been installed, and added to the start-menu, appearing upon the taskbar. You may now remove the original download.

### Pin to taskbar
Having launched the above executable once, to achieve installation, locate SpotibarX within the start-menu, and using the windows key, perform a search for the item, and 'pin to taskbar' (on windows 11 this option may be found within 'more')

You should now be able to click upon this item to reveal the relevant UI, including the separate taskbar control-area.

If MinPlayer is installed, quit it before starting SpotibarX. SpotibarX uses separate settings, credentials, local caches and installation paths; sign in and configure Soloist again. Existing MinPlayer data is not migrated.

To quit, simply right-click upon the relevant item upon the taskbar, and select 'Quit SpotibarX'. To re-start, locate SpotibarX within the start-menu, and perform a search.

### Further information
SpotibarX doesn't require a terminal, or additional run-times to operate.

## Getting started

Download [Spotify Soloist for Windows](https://developer.spotify.com/personal/documentation/soloist/reference/downloads-and-updates) and extract it to a folder you'll remember. Use [Spotify's Soloist getting-started guide](https://developer.spotify.com/personal/documentation/soloist/tutorials/getting-started) to get an API key for Soloist.

### Starting SpotibarX

Once this is done, launch SpotibarX. Within the Spotify setup interface, specify the location of the extracted soloist.exe and enter your Soloist API key (SpotibarX will configure this for you, so don't distribute it!)

### Spotify Developer Dashboard

Should there be no saved Client ID, SpotibarX will open the [Spotify Developer Dashboard](https://developer.spotify.com/dashboard), where you should log-in using the same Spotify Premium account as above, and set-up a new Spotify app.

Give it an appropriate name and some commentary (e.g. SpotibarX)

Using the Copy button within SpotibarX, paste `http://127.0.0.1:8990/login` into the Redirect URIs field, and click Add

Select Web API and save the application

Copy the resulting Client ID (but **not** the client secret) into SpotibarX and select Continue.

You'll now be asked to authorize SpotibarX within a web browser. Once this is complete, using Spotify on the same network, open the device picker and select the appropriately-named SpotibarX device. Soloist should now be paired, and you should be able to browse your library and play tracks.

### Changing settings

Should you need to alter the above information (executable, Soloist key, Client ID), this can be done via Settings -> Spotify setup. Altering the Client ID will require you to sign-in to your library again, whereas altering only Soloist will preserve this information. Reconnect library renews library permissions without changing the Client ID.

### What to do if things go wrong

Should Spotify indicate Soloist has 'expired', obtain the latest official build and select Try again. Should your library be unavailable at the time, wait the appropriate amount of time (as indicated by Retry library) before attempting to reconnect.

Spotify may decide to limit availability of your library and associated requests, independent of normal usage.

SpotibarX does not redistribute Soloist, and a 'refresh' token is held within Windows Credential Manager. Do not distribute your Soloist API key.

## How to use it

You should be able to find a representation of SpotibarX on your taskbar, clicking upon this will reveal further controls. Should you not see it, click the associated arrow next to the system clock to reveal further options.

To play a given setlist, simply click upon it, and either click the relevant icon (play/shuffle) at the top, or a particular track. Note that Spotify will only reveal sets you've created, but you're free to play/shuffle others. The 'bars' icon indicates the currently-playing set, and a back-arrow will take you to your own sets. Search can be performed via the appropriate facility, or by starting to type. Results will be taken from your 'Liked Songs', and any sets you've created, before the remainder of Spotify. Further refinement is possible within a given set. Songs belonging to you will continue playing from their associated set, and those not will come from the relevant album. Within a set, only that set is considered. Control of playback is provided via the relevant icons (shuffle/previous/play/pause/next/repeat), movement along the progress indicator, and adjustment of the accompanying speaker (volume).

### Playlist editing

Right-click a song in a playlist or search results (or focus it and press the Menu key or Shift+F10). Choose a destination playlist you own to add the song, or remove it from its source playlist. Removal removes every copy of that exact track URI in the selected playlist, not the playlist itself or the song from Liked Songs.

### Lyrics

Lyrics are optional and off by default. Enable **Lyrics** in Settings, then use the lyrics button next to volume to switch the right-hand panel between your library and lyrics. When timed lyrics are available, select a line to seek to it; scrolling manually pauses automatic following for four seconds. Plain lyrics are shown when timing is unavailable.

### Other options
Liked Songs: these appear at the top of the list, acting as a 'playlist'. If you'd been using SpotibarX prior to them becoming available then you'll need to go to Liked Songs and grant 'Allow' via your browser to view them. Otherwise, provided Spotify allows 'collection' context, you should be able to play them. Should it reject context, SpotibarX will fall-back to allowing access to up to 100 'saved' tracks (requiring library permission).

### Adding to a playlist
If there's no entry for a particular playlist then Spotify will select further tracks to insert there, after the final entry. By clicking the relevant '+' next to the speaker icon you can add the currently-playing track to the appropriate playlist. Again, if you'd used SpotibarX previously then your browser will ask once, allowing SpotibarX to modify your playlists.

### Taskbar
'previous', 'play/pause' and 'next' actions can be performed without invoking the panel. Where there's nothing playing, 'play/pause' will select the most recently-played playlist. You can re-locate the panel elsewhere along the taskbar, or to a different display's taskbar, by dragging it. Enable 'Show my taskbar on all displays' within Windows' Settings (via Personalisation > Taskbar > Taskbar behaviours) to achieve the latter.

Further options are available via your keyboard's 'media' keys, whilst authenticated to SpotibarX. Further customization is possible via Settings > Shortcuts, allowing you to assign particular keys to 'play/pause', 'previous', 'next' and volume control.

### Within the panel
Tab navigates through the available options, Enter/Space selects, the arrow-keys move through options and modify the relevant input (eg the progress indicator, volume) and Esc exits/closes the panel. Suitable support is provided for screen-readers to allow them to identify both the panel, and items on the taskbar.

Settings (accessed via the 'sliders' icon at the top of the panel) allow the following to be configured:
- **Theme:** System, Light, Dark or AMOLED.
- **Glass:** inactive in AMOLED; when enabled in the other themes, makes the entire panel appear as a 'sheet of glass', revealing whatever's on your desktop, albeit faintly. SpotibarX captures an image of said desktop, prior to displaying the panel, which exists solely in memory and is discarded upon closure.
- **Song title:** display the name of the currently-playing track, and associated artist, on the taskbar (default behaviour). Disable to just reveal the relevant icons and buttons
- **Scroll title:** similar to the above, but applicable where the resulting text exceeds the available space on the taskbar (default), irrespective of any associated Windows configuration. Disable to employ an 'ellipsis' indicator
- **Song covers:** display appropriate images for entries within the list, including those retrieved from Liked Songs and results from a 'search' (switched-off by-default)
- **Progress line:** display an indication of current playback position on the taskbar
- **Motion effects:** control the manner in which various aspects of the application are presented/withdrawn
- **Startup:** automatically launch SpotibarX upon Windows
- **Media keys:** allow use of appropriate keys on your keyboard to control playback

Further information and arrangements can be made via Spotify, either via their website, or using an associated mobile application.

## Other information

There's no automatic way of checking for / installing updated versions of SpotibarX; download a fresh copy of the appropriate executable from the 'releases' page, and run it to have it installed.

### What's new in v3.0.0

**Library availability.** SpotibarX keeps the last successful playlist index and previously opened owned
playlist/Liked Songs metadata in account-bound local caches (4 MiB for the index, 2 MiB for track rows,
up to 1,000 tracks per cached list and 16 lists). Cached rows show a saved-copy indicator during temporary
Web API failures; larger lists retain a bounded prefix. The cache expires after seven days. When the panel
is open, failed cached reads can be retried after a quiet interval, subject to Spotify's Retry-After limits.
No background polling is needed while the panel is hidden. Spotify must accept the stored sign-in before
private cached rows are displayed; a completely offline cold start cannot authenticate. Sign-out or a
new Client ID clears both cache files. No audio, raw credentials or search queries are stored in the cache.

**Recently Played.** Open the clock button beside Settings to view up to 50 recent tracks. SpotibarX requests them from Spotify only on demand (or when retrying a visible saved copy). Existing sign-ins may need to allow listening history.

**Favourite playlists.** Right-click a playlist (or focus it and press the menu key) and choose Pin playlist. Pinned playlists appear above the rest; right-click again to unpin. Pins are local preferences, not changes to Spotify. They survive restarts and are not affected by library-cache expiry.

**Mini Queue.** Open the queue icon in the library header to see up to six upcoming tracks or episodes. The read-only list has a refresh button and can refresh on playback changes while visible. It never modifies Spotify's queue, downloads queue artwork or polls in the background. Queue rows are kept in memory only while the view is open.

**Sleep timer.** Select Sleep timer below the seek bar, then choose 1, 5, 15, 30, 60 or 90 minutes. The countdown appears in the player; open the same control to change the duration or cancel. Playback pauses at the deadline even if the flyout is hidden. The timer is local, is not saved across exits or sign-out, and sends only the normal playback pause command when it expires.

## Privacy

SpotibarX contacts Spotify for playback and library access. It does not contact GitHub for updates or collect telemetry.

Favourite playlists are stored only on your PC in `favourites-v1.json`, containing hashed account identifiers and playlist IDs (up to eight accounts, 128 pins each). They are not sent to Spotify or any other service. Pins stay local across sign-out and are shown again only after that account signs in.

Recently Played and library cache files are account-bound, size-limited, expire after seven days and are removed on sign-out. Their locally stored data is not transmitted anywhere.

If you enable Lyrics and open the lyrics view, SpotibarX sends the current song title, artist, album and duration over HTTPS to [LRCLIB](https://lrclib.net/privacy). The service may see your IP address, request metadata and SpotibarX version. No Spotify tokens, Client ID or Soloist key are sent. Lyrics stay in memory for the current song and are not written to disk or logs. Turning Lyrics off prevents these requests.

The Spotify refresh token is stored on your PC using Windows Credential Manager.

Audio output is controlled via Spotify's 'Soloist' facility, and isn't stored by SpotibarX

Any text you enter into the search facility is sent to Spotify ('a moment' after you cease entering more details), and SpotibarX will subsequently forget both this and any results obtained, upon leaving the facility, or closing the relevant panel

Cover images are obtained and decoded by a native worker, and are restricted in size.

Details such as Client ID, setting and volume are stored in the relevant section of the Windows registry on your PC.

If Spotify fails to provide an appropriate track, SpotibarX will note this in a file ('playback.log') located at '%LOCALAPPDATA%\SpotibarX', but won't transmit this to any destination, and removing your details (via signing-out) will remove this information too.
The 'Settings' facility displays the currently running version

## Uninstall

1. Open SpotibarX, go to **Settings**, untick **Startup**, then click **Quit**.
2. Press **Win + R**, paste `%LOCALAPPDATA%\Programs\SpotibarX`, press Enter, and delete the folder that opens. Do
   the same for `%LOCALAPPDATA%\SpotibarX`, which holds the engine's data.
3. Press **Win + R**, paste `%APPDATA%\Microsoft\Windows\Start Menu\Programs`, press Enter, and delete the
   `SpotibarX` shortcut.
4. To remove your sign-in: open **Credential Manager** from the Start menu, choose **Windows Credentials**, and
   remove `SpotibarX/SpotifyRefreshToken`.
5. To remove its settings: press **Win + R**, type `regedit`, press Enter, go to `HKEY_CURRENT_USER\Software\SpotibarX` and
   delete that key.
6. If you won't use it again, delete your app in the [Spotify Developer Dashboard](https://developer.spotify.com/dashboard).

## Questions and problems

### Why do I need my own Spotify app?

Spotify lets each developer app be used by only a handful of people unless Spotify approves it for wide use, which
it doesn't do for personal projects like this one. With your own app, SpotibarX works for you no matter how many other
people use it.

### It says the page has expired, or nothing happens after I paste the Client ID

Click **Sign in** in SpotibarX again to start over. Check that the redirect URI in your Spotify app is exactly
`http://127.0.0.1:8990/login` and that **Web API** is ticked.

### Spotify says "INVALID_CLIENT" or that I'm not registered

The Client ID doesn't match your app, or you signed in with a Spotify account that isn't the app's owner or listed
under **User Management**.

### It says Spotify couldn't play a song

Spotify's own player reported the error, and usually goes on to the next song by itself. Try the same song at
[open.spotify.com](https://open.spotify.com) in Microsoft Edge. If it fails there too, the cause is Spotify, your
connection or your PC rather than SpotibarX. If it plays there, [report it](https://github.com/tristanvibritannia/SpotibarX/issues) with the
last lines of `playback.log`: press **Win + R** and paste `%LOCALAPPDATA%\SpotibarX` to find it. The lines describe the failure
that failed.

Something else not working? [Report it here](https://github.com/tristanvibritannia/SpotibarX/issues). If you've found a
security problem, please follow [SECURITY.md](SECURITY.md) instead of posting it publicly.

Developers: see [building from source](docs/building.md).

## Licence

SpotibarX is a rebrand of [MinPlayer](https://github.com/tristanvibritannia/MinPlayer) v3.0.0 and builds on work by ahizechi, with the original [MIT licence](LICENSE) and copyright notice retained. SpotibarX is free and open source. It uses the [Geist](https://vercel.com/font) font
under the [SIL Open Font License](app/assets/Geist-OFL.txt).

SpotibarX isn't made, endorsed or supported by Spotify. Spotify is a trademark of Spotify AB. It's for personal,
non-commercial use, under Spotify's [Developer Terms](https://developer.spotify.com/terms).
