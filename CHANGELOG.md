Release History

Detailed information about the features and functionality included in previous releases (newest first)

[3.5.0] - Unreleased

Playback clock corrections no longer trigger whole-widget layout and library work; the existing progress and lyric deadlines continue to follow the real playback position. The flyout progress timer does not run on Settings, and timers are only rearmed when their interval changes.

Recently displayed decoded artwork can be reused from a RAM-only least-recently-used cache capped at 12 entries and one MiB of pixels, with no retained GPU bitmaps. It is cleared on sign-out.

Optional update checks use the project's public GitHub Releases API on startup/open at most once per day. A manual check is always available. Downloads require the user's explicit approval, a verified GitHub release commit, and a matching SHA-256 asset digest; the installed executable's version is checked before replacement. No updater service, new dependencies or telemetry.

[3.4.1] - 2027-01-02

Current-track artwork retains the best available source through Soloist playback updates. Already decoded artwork stays visible while a sharper cover loads, and a failed upgrade receives one bounded retry. Taskbar bitmap caching respects decoded size changes, including DPI changes.

[3.4.0] - 2027-01-01

Decoded artwork passes directly to the native UI, avoiding Base64 conversion and JSON parsing. Reading a cached playlist validates the requested rows without rebuilding unrelated lists, preserving account binding, expiry and cache limits.

Settings now includes a Taskbar section. Compact mode shows a small open-player button with previous, play/pause and next during playback. Individual artwork, title, artist, scrolling, progress, shuffle, repeat and volume/mute preferences are saved independently and restored when compact mode is turned off.

[3.3.0] - 2027-01-01

A native guided Spotify setup separates executable selection, secure Soloist key setup and Web API configuration. Each step explains failures and supports going back without starting over. A completed native configuration opens Spotify authorization directly, reports pairing separately, and displays completion only after the playback connection is confirmed. Existing installations continue using their saved configuration.

The Windows CI startup probe measures the test fixture's time to initial windows, taskbar placement, and connected library, together with the existing idle and playback measurements. It does not measure real Soloist resource usage.

[3.0.0] - 2026-12-30

The 'MinPlayer' project has been renamed 'SpotibarX'. Whilst retaining many of the same functions, this version establishes a distinct application and associated local data store, and does not automatically migrate existing users' data

An 'account bound' local store is used for caching information relating to 'Owned' and 'Liked Songs' playlists, and the overall playlist index, subject to bounded storage and a seven day timeout. This data is cleared upon logout, and provides a backup in the event of transient issues accessing the relevant information via the Spotify Web API

'A Recently Played' listing allows viewing of up to 50 items on-demand, including a local store which acts as a backup in the event of transient issues

'Bounded' stores are used for saving information relating to pinned 'favourite' playlists, which remain per-account and aren't transmitted to Spotify

A 'Mini Queue' provides a read-only listing of up to six future items/episodes, which is updated whilst visible, and doesn't require regular background checks

A 'sleep timer' allows selection of times of 1, 5, 15, 30, 60 and 90 minutes, modification/cancellation of this value and stopping of any associated playback, even if the relevant fly-out isn't visible. This information isn't stored

All other local data resides upon the user's PC, and the resulting application is 'native', with no additional software requirements (no new run-times or WebViews)

[2.0.0] - 2026-12-29

Ability to 'right click' on a track within the display, or utilize a relevant keyboard shortcut, to move items to/from 'owned' playlists

[1.0.1] - 2026-12-29

Optional 'native' Lyrics display, currently disabled, utilizing LRCLIB where appropriate

Support for timed and manually controlled lyrics display, with a standard option available as a fallback

'Bounded' credential-less HTTP access, appropriate error/retry and rate-limiting strategies, and temporary storage of relevant information

Correct implementation of rapid 'play/pause' requests, taking into consideration the desired outcome, rather than simply toggling the current 'Soloist' state

[1.0.0] - 2026-12-28

Improved treatment of 'shuffle' and 'repeat' states within 'Soloist', particularly under adverse conditions

Improved response to 'search' and 'playlist' requests

Better identification of alternative content in certain regions, prior to inclusion within the display

Improved guidance around initial configuration and subsequent loss of credentials

Non-blocking delivery of animated content to the compositor, appropriate use of previously constructed UI elements where applicable, and improved treatment of 'control' row changes

A two panel view of the relevant information, and associated controls, with more 'rounded' elements

Introduction of the 'Motion' setting, independent of 'title' animation, which causes opening to commence once appropriate content is available, with associated scaling and lift. Closing removes these effects

Native treatment of edge-details, tested against the relevant Windows 'preview' configurations (at 100%, 125% and 150% scaling)

Creation of any required 'Run' keys within newly configured profiles

Initial interaction with Spotify includes opening of the relevant developer tools, allowing specification of a suitable redirect-URI, and provision of a 'Copy' facility

Longer messages relating to available quota are displayed in-full

Optional display of song 'thumbnails', and associated artwork where relevant, currently disabled. Only those items which are likely to be visible are requested

An independently controllable 'Scroll' setting, currently enabled, which causes long 'titles' to animate under Windows, irrespective of global settings
