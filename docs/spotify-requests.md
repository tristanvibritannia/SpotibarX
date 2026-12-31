# Spotify requests in 3.1.0

Baseline is 3.0.0 after PR #1. Counts below come from code paths, not live Spotify traffic. No production credentials are used for CI. A call is one HTTP request. Spotify counts Personal apps under the developer account, keeps bucket memberships and limits private, and can count a multi-ID call per item. A wait of 3h 55m is a server deadline, not evidence of a particular daily allowance.

## Request inventory

| Host or Web API path | Trigger and frequency | Change or retained guard |
|---|---|---|
| accounts.spotify.com/authorize | User starts sign-in or grants missing permissions | Existing PKCE, no new scope requested |
| accounts.spotify.com/api/token | One code exchange, renewal on demand near expiry or on 401 | Existing serialized renewal. Transient network/5xx failures have at most three attempts. A 429 stops immediately and persists its deadline |
| GET /me | Verify profile once per session when refreshing library. Also verify identity on incremental consent | Reuse the profile. Both code paths honor the same cooldown |
| GET /me/playlists | Startup, reopening an expired library, explicit retry or uncertain mutation. One per 50 playlists | Fresh index window increased from 5 to 15 minutes. Concurrent UI loads are suppressed |
| GET /me/tracks?limit=1 | One Liked Songs count and first-item marker per library refresh | Same 15-minute window. Used to invalidate changed rows |
| GET /me/tracks?limit=50 | Liked Songs list, playlist search and explicit playback fallback | Previously fetched every page. Fetch the first 50 and continue near the end, or for filtering. Playback fallback reuses known URIs or reads at most two pages |
| GET /playlists/{id}/items | Opening a playlist, matching the current owned context for autoplay additions, local library search, or shuffle with unknown size | 100 per page. Reuse complete fresh owned rows. No hidden or paused autoplay prefetch. Keep the legacy /tracks fallback on 404 only. No arbitrary pagination hosts |
| GET /search | Global search, 10 tracks, 350 ms after typing stops or Enter | Match loaded library rows locally. No empty-search fan-out. Large missing libraries require Search all. Identical in-flight queries wait for the first result. Successful results reused for 15 minutes |
| GET /tracks/{id} | Missing cover, expanded thumbnail upgrade, relink/lyric metadata or explicit artist/album lookup | One lookup can also supply trusted artwork, album and primary artist identifiers. Cache successful details for 24 hours |
| GET /me/player/recently-played | Open Recently Played, explicit refresh or transient cached recovery | One page of 50, 60-second session reuse, no periodic history poll |
| GET /me/player/queue | Open Mini Queue, explicit refresh, or change in visible playback context | One request. In-flight guard and 10-second automatic change guard, no background queue polling |
| POST or DELETE /playlists/{id}/items | Explicit add/remove | One mutation, no automatic 429 replay. Invalidate affected rows and mark index dirty |
| GET /me/player/devices | Explicit context/offset playback or Spotify Connect menu | Previously one per targeted play. Shared 15-second, memory-only list. Invalidate after transfer or failed target |
| PUT /me/player/play | Start a track by position or URI on Soloist | One per intent. Existing unsupported collection fallback or stale position fallback may make one additional PUT. Short non-quota playback throttles allow one deferred intent |
| PUT /me/player | User selects one available, unrestricted Connect device | One transfer. Omit play to preserve playback state. No remote state polling or automatic transfer back |
| GET /artists/{id}/albums | Browse artist, advance beyond a downloaded page | 10 releases per request, 24-hour reuse |
| GET /albums/{id}/tracks | Browse album, advance beyond a downloaded page | 50 tracks per request, 24-hour reuse. Five rows per UI page |
| Approved Spotify artwork CDNs | Visible thumbnails and current cover, including higher DPI upgrades | Separate from Web API counts. Reuse links and the bounded in-memory decoded bitmap cache. No audio cache |
| Soloist localhost WebSocket | Event-driven state and position, play/pause, skip, shuffle, repeat, seek and volume | Estimate progress from monotonic time while playing. No Web API progress polling. Taskbar wheel sends the final level after a 120 ms quiet period |
| LRCLIB | Optional lyrics only | Separate service and throttle, outside Spotify quota |

## Example budgets

Assume a healthy session, at most 50 playlists, enough permissions, no token refresh, no unrelated playback changes and fresh cache entries retained. Each row is independent. The playlist index is already loaded except for the refresh example.

| Action | Before | After |
|---|---:|---:|
| Open Liked Songs with 1,000 tracks, view first screen only | 20 | 1 |
| Scroll through the entire same cold list | 20 | 20 |
| Open an empty search with ten owned 50-song lists, no Liked Songs or cached rows | 10 | 0 |
| Search that same library for one term, without requesting a full scan | 11 | 1 |
| Repeat one settled Spotify query five times, leaving search between attempts, rows loaded | 5 | 1 |
| Five targeted plays in 15 seconds, valid device throughout | 10 | 6 |
| Reopen after six minutes, profile still verified, index otherwise unchanged | 2 | 0 |
| One hour paused or hidden with complete metadata and unchanged state | 0 | 0 |
| Ten taskbar wheel steps in one burst | Feature absent | 0 Web API calls, one local command |

## Cache and recovery

- The existing authenticated index and owned, liked and recent rows have a seven-day fallback window. Rows retain the existing 16-list, 1,000-row per list, 2 MiB aggregate limits. A partial saved copy is only a prefix. Sign-out clears private caches.
- Search and catalog metadata use 64 direct-mapped slots of at most 64 KiB each. The slot key includes the client and authenticated user. Collisions evict a previous entry. Query text is hashed in the key. Returned titles and metadata are local files. Do not treat these files as encrypted. Expired results may be reused for up to seven days on a network error, 429 or 5xx.
- Each endpoint family has a monotonic in-process wait and an absolute deadline in the local Windows profile. No token or search term is stored with a deadline. Retry, restart and sign-out do not clear it. Unrelated endpoints keep their own waits. Families are conservative local groupings, not Spotify's undisclosed buckets. The system clock and writable local profile are required for restart recovery.
- Only an explicit QUOTA_EXCEEDED reason is treated as quota exhaustion. An ordinary 429 is also blocked until Retry-After. A short ordinary playlist index throttle permits one delayed retry. Missing or invalid headers use a 60-second fallback. No quota retry loop or scheduled replay is created.

## References

[Personal quotas](https://developer.spotify.com/personal/documentation/web-api/concepts/rate-limits-personal) · [July 2026 changes](https://developer.spotify.com/personal/documentation/web-api/references/changes/july-2026) · [Devices](https://developer.spotify.com/personal/documentation/web-api/reference/get-a-users-available-devices) · [Transfer](https://developer.spotify.com/personal/documentation/web-api/reference/transfer-a-users-playback) · [Artist releases](https://developer.spotify.com/personal/documentation/web-api/reference/get-an-artists-albums) · [Album tracks](https://developer.spotify.com/personal/documentation/web-api/reference/get-an-albums-tracks) · [Developer policy](https://developer.spotify.com/policy)

Spotify requires Premium for playback transfer and does not expose every device. The selector is a handoff, not remote control of the other player. No new listening analytics are collected. Spotify's policy prohibits deriving listenership metrics and usage statistics, including profiles. Existing on-demand history remains available.
