//! The flyout's content: what it shows, how it is laid out and drawn, and which control is where.
//! Sizes are in layout units (1/96 inch); the window scales them to the monitor.
//!
//! Compact native panel: a distinct navigation header, dense library rows and an inset
//! transport surface. Drawing and accessibility use the same control rectangles.

use std::collections::{HashMap, HashSet};
use std::time::Instant;

use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::Win32::Graphics::Direct2D::ID2D1Bitmap;

use crate::field::{plain, Field};
use crate::gfx::{self, rect, Align, Font, Gfx, Icon, Line, Paint, Rgb, Theme};
use crate::shortcuts::{self, Shortcuts};
use crate::glass;
use crate::motion::{Fills, Tween};

pub const WIDTH: f32 = 560.0;
pub const HEIGHT: f32 = 380.0;
pub const R_SHEET: f32 = 28.0;
const SPLIT: f32 = 225.0;
const TAB_HEADER: f32 = 91.0;
const SETTINGS_LEFT: f32 = 185.0;
const PLAYER_LEFT: f32 = 17.0;
const HEADER: f32 = 61.0;
const INSET: f32 = 8.0;
const ROW_LEFT: f32 = SPLIT + 8.0;
const ROW_WIDTH: f32 = WIDTH - 1.0 - INSET - ROW_LEFT;
const EDGE: f32 = ROW_LEFT + 12.0;
const ROW_END: f32 = ROW_LEFT + ROW_WIDTH - 12.0;
const CONTENT_W: f32 = ROW_END - EDGE;
const ROW: f32 = 46.0;
const SONG_ROW: f32 = 46.0;
const HEAD_ROW: f32 = 25.0;
pub const SEARCH_MIN: usize = 2;
pub const OWN_SHOWN: usize = 3;
pub const COVER: f32 = 196.0;
const PLAY: f32 = 48.0;
const CTRL: f32 = 44.0;
const POP_W: f32 = 220.0;
const POP_H: f32 = 44.0;
const SLOT: f32 = 30.0;
const TEXT_X: f32 = EDGE + SLOT + 12.0;
const SEARCH_X: f32 = ROW_LEFT + 52.0;
const ICON: f32 = 18.0;
const ALLOW: &str = "Allow in browser";
const SHORTCUTS: &str = "Shortcuts";
const WAITING: &str = "Waiting for your browser";
const BOX_H: f32 = 44.0;
const BOX_TEXT_END: f32 = WIDTH - 11.0 - CTRL;
const R_SMALL: f32 = 9.0;
const R_CTRL: f32 = 16.0;
const R_POP: f32 = 20.0;
const FADE: f32 = 16.0;
const BAR_ZONE: f32 = 14.0;
const BAR: f32 = 3.0;
const BAR_HOT: f32 = 8.0;
const BAR_MIN: f32 = 32.0;
pub const STEP: f32 = ROW;
pub const SLEEP_MINUTES: [u16; 6] = [1, 5, 15, 30, 60, 90];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Act {
    SignIn,
    Retry,
    /// Stop waiting for the browser sign-in.
    Cancel,
    Toggle,
    Prev,
    Next,
    Shuffle,
    Repeat,
    Seek,
    Volume,
    Mute,
    /// Open or close the volume pop-up.
    VolumeMenu,
    /// Add the song playing to the playlist it followed.
    AddSong,
    /// Open a playlist's songs.
    Playlist(usize),
    Back,
    PlayAll,
    ShuffleAll,
    Track(usize),
    /// Play a song a search found in one of the user's own playlists, from that playlist.
    Own(usize),
    /// Show every song found in the user's own playlists.
    AllOwn,
    ScanAll,
    /// Open the search: for any song, or in the playlist open for one of its songs.
    Search,
    /// The box the search is typed in.
    SearchBox,
    ClearSearch,
    Settings,
    SettingsSection(Section),
    PlaylistsTab,
    /// Settings: the theme (0 follows Windows, 1 light, 2 dark).
    Theme(u8),
    ThemeMenu,
    /// Settings: the flyout is one sheet of glass over the screen behind it.
    Glass,
    /// Settings: show the song's name and artist in the taskbar widget.
    BandText,
    BandOption(BandOption),
    /// Settings: scroll long song titles independently of Windows visual effects.
    BandScroll,
    /// Settings: show progress under the taskbar text.
    BandProgress,
    /// Settings: load album thumbnails in song rows.
    SongCovers,
    MotionEffects,
    LyricsEnabled,
    LyricsView,
    LyricLine(usize),
    /// Settings: start with Windows.
    Startup,
    AutoUpdates,
    CheckUpdate,
    /// Settings: media keys.
    MediaKeys,
    /// Settings: opens the user's own keyboard shortcuts.
    Shortcuts,
    /// Waits for the keys of a shortcut (an index into `shortcuts::NAMES`).
    Shortcut(usize),
    /// Leaves the shortcut being recorded without keys.
    ClearShortcut(usize),
    SignOut,
    /// Liked Songs: asks in the browser to let SpotibarX list them.
    AllowLiked,
    SpotifySetup,
    ReloadLibrary,
    Recent,
    RefreshRecent,
    AllowRecent,
    Queue,
    RefreshQueue,
    SleepMenu,
    SleepMinutes(u16),
    SleepCancel,
    SleepEnd,
    SleepAdjust(bool),
    SleepCustom,
    Options,
    Choice(usize),
    QueueRow(usize),
    Quit,
    /// The list's scroll bar: for the pointer only, the keyboard has the rows.
    ScrollBar,
}

impl Act {
    pub fn slider(self) -> bool {
        matches!(self, Act::Seek | Act::Volume)
    }

    fn setting_switch(self) -> bool {
        matches!(self, Act::Glass | Act::BandText | Act::BandScroll | Act::BandProgress | Act::BandOption(_) |
            Act::SongCovers | Act::MotionEffects | Act::LyricsEnabled | Act::Startup | Act::MediaKeys | Act::AutoUpdates)
    }

    /// A list row: the arrow keys move between these.
    fn row(self) -> bool {
        matches!(self, Act::Playlist(_) | Act::Track(_) | Act::Own(_) | Act::LyricLine(_) | Act::QueueRow(_))
    }

    /// The control's id for screen readers (MSAA child id): stable while the list changes.
    pub fn child_id(self) -> i32 {
        match self {
            Act::Playlist(i) => 100_000 + i as i32,
            Act::Track(i) => 200_000 + i as i32,
            Act::Own(i) => 300_000 + i as i32,
            Act::Theme(i) => 200 + i as i32,
            Act::ThemeMenu => 38,
            Act::Shortcut(i) => 400 + i as i32,
            Act::ClearShortcut(i) => 410 + i as i32,
            Act::SignIn => 1,
            Act::Retry => 2,
            Act::Cancel => 3,
            Act::Toggle => 4,
            Act::Prev => 5,
            Act::Next => 6,
            Act::Shuffle => 7,
            Act::Repeat => 8,
            Act::Seek => 9,
            Act::Volume => 10,
            Act::Mute => 11,
            Act::VolumeMenu => 12,
            Act::Back => 13,
            Act::PlayAll => 14,
            Act::ShuffleAll => 15,
            Act::Settings => 16,
            Act::SettingsSection(Section::Taskbar) => 59,
            Act::SettingsSection(section) => 55 + section as i32,
            Act::BandOption(option) => 60 + option as i32,
            Act::PlaylistsTab => 58,
            Act::BandText => 17,
            Act::Startup => 18,
            Act::AutoUpdates => 66,
            Act::CheckUpdate => 67,
            Act::MediaKeys => 19,
            Act::SignOut => 20,
            Act::Quit => 22,
            Act::AddSong => 23,
            Act::AllowLiked => 24,
            Act::Glass => 26,
            Act::Search => 27,
            Act::SearchBox => 28,
            Act::ClearSearch => 29,
            Act::AllOwn => 30,
            Act::ScanAll => 54,
            Act::Shortcuts => 31,
            Act::SpotifySetup => 34,
            Act::ReloadLibrary => 35,
            Act::Recent => 42,
            Act::RefreshRecent => 43,
            Act::AllowRecent => 44,
            Act::Queue => 45,
            Act::RefreshQueue => 46,
            Act::SleepMenu => 47,
            Act::SleepCancel => 48,
            Act::SleepEnd => 49,
            Act::SleepAdjust(up) => 50 + i32::from(up),
            Act::SleepCustom => 52,
            Act::Options => 53,
            Act::Choice(i) => 800_000 + i as i32,
            Act::SleepMinutes(m) => 700_000 + i32::from(m),
            Act::QueueRow(i) => 600_000 + i as i32,
            Act::BandProgress => 33,
            Act::SongCovers => 37,
            Act::MotionEffects => 39,
            Act::LyricsEnabled => 40,
            Act::LyricsView => 41,
            Act::LyricLine(i) => 500_000 + i as i32,
            Act::BandScroll => 36,
            // Not one of the controls: the flyout itself.
            Act::ScrollBar => 0,
        }
    }
}

/// What kind of control a screen reader is told it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ControlKind {
    Button,
    /// One of a set (theme); true when chosen.
    Choice(bool),
    /// An on/off control; true when on.
    Toggle(bool),
    DisabledToggle(bool),
    Slider,
    /// A box to type in.
    Text,
    /// A button that opens a pop-up; true while it is open.
    Menu(bool),
}

/// A drawn control as a screen reader sees it.
#[derive(Clone, PartialEq)]
pub struct Control {
    pub area: D2D_RECT_F,
    pub action: Act,
    pub name: String,
    pub value: Option<String>,
    pub kind: ControlKind,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Status {
    /// The player page is loading.
    Starting,
    SignedOut,
    /// Waiting for the browser sign-in.
    Waiting,
    Connecting,
    /// The local player is listening, but Spotify Connect has not paired it yet.
    Pairing,
    Ready,
    /// The player can't run (Soloist missing, Premium needed, it keeps stopping, …).
    Failed,
}

#[derive(Clone, Debug, Default)]
pub struct Playlist {
    pub id: String,
    pub uri: String,
    pub name: String,
    pub own: bool,
    /// -1 when Spotify didn't say.
    pub count: i64,
    pub img: String,
    /// Spotify's mark for this version of the playlist: another one means its songs changed.
    pub snapshot: String,
}

/// Whether a playlist address is the user's Liked Songs, which plays like a playlist but isn't one.
pub fn is_liked(uri: &str) -> bool {
    uri.starts_with("spotify:user:") && uri.ends_with(":collection")
}

/// Whether Spotify lists a playlist's songs: the user's own, and Liked Songs.
fn is_listed(pl: &Playlist) -> bool {
    pl.own || is_liked(&pl.uri)
}

/// How many songs a search found, in words.
fn songs_found(n: usize) -> String {
    match n {
        0 => NO_SONGS.into(),
        1 => "1 song found".into(),
        _ => format!("{} songs found", thousands(n as u64)),
    }
}

/// How well a song answers a search for `query` (as `plain` gives it), best first; None when a word
/// of it is in neither the name nor the artists.
fn rank(tr: &Track, query: &str) -> Option<u8> {
    let name = plain(&tr.name);
    let artists = plain(&tr.artists);
    if !query.split_whitespace().all(|w| name.contains(w) || artists.contains(w)) {
        return None;
    }
    Some(if name.starts_with(query) { 0 } else if name.contains(query) { 1 } else { 2 })
}

/// What a playlist's screen says in place of songs, when it has none to show.
fn songs_note(pl: &Playlist, tracks: &Tracks) -> Option<String> {
    if tracks.loading || !tracks.ask && tracks.readable && !tracks.items.is_empty() {
        return None;
    }
    let note = match (tracks.ask, tracks.readable) {
        (true, _) => "Spotify needs your OK to show SpotibarX your liked songs. You can play them without it.",
        (_, true) if is_liked(&pl.uri) => "No liked songs yet. Like some in Spotify.",
        (_, true) => "This playlist has no songs.",
        _ => "Spotify only lists the songs of your own playlists. You can still play this one.",
    };
    Some(tracks.msg.clone().unwrap_or_else(|| note.to_string()))
}

#[derive(Clone, Debug, Default)]
pub struct Track {
    pub name: String,
    pub artists: String,
    pub uri: String,
    /// Original playlist URI when Spotify relinks a track to a regional substitute.
    pub original: String,
    pub ms: u64,
    /// Its album artwork, used by optional song thumbnails and the current player.
    pub img: String,
}

impl Track {
    pub fn playlist_uri(&self) -> &str {
        if self.original.is_empty() { &self.uri } else { &self.original }
    }
}

#[derive(Default)]
pub struct Tracks {
    pub items: Vec<Track>,
    pub readable: bool,
    pub loading: bool,
    /// Only the first songs are here, the rest being on their way.
    pub more: bool,
    /// The sign-in may not list them (Liked Songs, before that was asked for): offers to ask.
    pub ask: bool,
    pub msg: Option<String>,
}

/// A song a search found: it plays from its album.
#[derive(Clone, Debug, Default)]
pub struct Found {
    pub track: Track,
    pub album: String,
}

/// A song in one of the user's own playlists: the playlist's id and the song's place in it.
#[derive(Clone, Debug, PartialEq)]
pub struct Own {
    pub list: String,
    pub at: usize,
}

/// The search box and what it found: on its own screen any song, and over an open playlist the
/// songs of that one. Kept only while the box is open.
#[derive(Default)]
pub struct Search {
    pub field: Field,
    /// How far the text has moved left to keep the caret in the box.
    shift: f32,
    /// The caret shows now (it blinks).
    pub caret: bool,
    /// The pointer is selecting text.
    pub selecting: bool,
    /// The first half of a character that is typed in two.
    pub high: Option<u16>,
    /// What was last asked for, and the number of that search: answers to others are dropped.
    pub asked: String,
    pub number: u32,
    pub loading: bool,
    pub found: Vec<Found>,
    pub msg: Option<String>,
    /// What the user's own playlists were looked through for, the songs that have it, and whether
    /// all of them show.
    pub looked: String,
    pub own: Vec<Own>,
    pub all: bool,
    pub scan_all: bool,
    /// Over an open playlist: the places of its songs that have what is typed.
    pub hits: Vec<usize>,
}

impl Search {
    /// What to search for.
    pub fn query(&self) -> String {
        self.field.text().trim().to_string()
    }

    /// The text laid out as it is drawn.
    pub fn line(&self, g: &Gfx) -> Option<Line> {
        g.line(self.field.units(), Font::MenuSearch, BOX_H)
    }

    /// The place in the text under `x`.
    pub fn at(&self, g: &Gfx, x: f32) -> usize {
        self.line(g).map_or(0, |l| l.at(x - SEARCH_X + self.shift))
    }

    /// Drops the results, and the answer to a search on its way.
    pub fn forget(&mut self) {
        self.number += 1;
        self.asked.clear();
        self.loading = false;
        self.msg = None;
        self.looked.clear();
        self.own.clear();
        self.all = false;
        self.found.clear();
    }

    /// Drops the text too.
    pub fn end(&mut self) {
        *self = Search { number: self.number + 1, ..Default::default() };
    }

    /// What shows in place of Spotify's songs, when there are none and none are on their way.
    fn note(&self) -> Option<String> {
        if self.msg.is_some() {
            return self.msg.clone();
        }
        (!self.asked.is_empty() && !self.loading && self.found.is_empty()).then(|| NO_SONGS.to_string())
    }

    /// How many of the user's own songs show.
    fn own_rows(&self) -> usize {
        if self.all { self.own.len() } else { self.own.len().min(OWN_SHOWN) }
    }

    /// Where the results' parts start in the list: the user's own songs, the line over Spotify's
    /// and Spotify's songs.
    fn parts(&self) -> (f32, f32, f32) {
        let own = INSET + HEAD_ROW;
        let line = own + self.own_rows() as f32 * SONG_ROW;
        (own, line, line + HEAD_ROW)
    }
}

/// What the search says before anything is typed.
const SEARCH_HINT: &str = "Songs in your playlists, then any song on Spotify.";
const SEARCH_THIS: &str = "Search this playlist";
const SEARCHING: &str = "Searching";
const NO_SONGS: &str = "No songs found.";

#[derive(Clone)]
pub struct Playing {
    pub active: bool,
    pub paused: bool,
    pub pos_ms: f64,
    pub dur_ms: f64,
    /// When `pos_ms` was reported.
    pub at: Instant,
    pub shuffle: bool,
    /// 0 off, 1 the playlist, 2 the song.
    pub repeat: u8,
    pub ctx: String,
    pub name: String,
    pub artists: String,
    pub album_name: String,
    pub uri: String,
    /// The playlist's copy of the song when Spotify plays a regional stand-in for it.
    pub from: String,
    /// A metadata response is pending; don't offer to add a potential regional duplicate yet.
    pub details_pending: bool,
    pub img: String,
    pub art_quality: crate::covers::Quality,
    pub art_fallback: String,
}

impl Default for Playing {
    fn default() -> Self {
        Playing {
            active: false,
            paused: true,
            pos_ms: 0.0,
            dur_ms: 0.0,
            at: Instant::now(),
            shuffle: false,
            repeat: 0,
            ctx: String::new(),
            name: String::new(),
            artists: String::new(),
            album_name: String::new(),
            uri: String::new(),
            from: String::new(),
            details_pending: false,
            img: String::new(),
            art_quality: Default::default(),
            art_fallback: String::new(),
        }
    }
}

impl Playing {
    pub fn reset_art(&mut self) {
        self.img.clear();
        self.art_fallback.clear();
        self.art_quality = Default::default();
    }

    /// Never downgrade a cover during a track; retain a decoded thumbnail while upgrading.
    pub fn offer_art(&mut self, url: String, quality: crate::covers::Quality, current_ready: bool) -> bool {
        if !crate::covers::valid_url(&url) { return false; }
        if url == self.img {
            self.art_quality.merge_same(quality);
            return false;
        }
        if !self.img.is_empty() && !quality.better_than(self.art_quality) { return false; }
        if current_ready || self.art_fallback.is_empty() { self.art_fallback = std::mem::take(&mut self.img); }
        self.img = url;
        self.art_quality = quality;
        true
    }

    /// Position and its clock anchor change without changing the rest of the UI.
    pub fn same_content(&self, other: &Self) -> bool {
        self.active == other.active && self.paused == other.paused && self.dur_ms == other.dur_ms
            && self.shuffle == other.shuffle && self.repeat == other.repeat && self.ctx == other.ctx
            && self.name == other.name && self.artists == other.artists && self.album_name == other.album_name
            && self.uri == other.uri && self.from == other.from && self.details_pending == other.details_pending
            && self.img == other.img && self.art_quality == other.art_quality && self.art_fallback == other.art_fallback
    }

    pub fn position(&self, now: Instant) -> f64 {
        let run = if self.paused { 0.0 } else { now.saturating_duration_since(self.at).as_secs_f64() * 1000.0 };
        (self.pos_ms + run).clamp(0.0, self.dur_ms.max(0.0))
    }
}

#[derive(Default)]
pub struct Img {
    pub size: u32,
    pub px: Vec<u8>,
    pub bmp: Option<ID2D1Bitmap>,
    /// When fetching it last failed: it is asked for again once `COVER_RETRY` has passed.
    pub failed: Option<Instant>,
    pub urgent: bool,
    pub attempts: u8,
    pub requested: u32,
    pub(crate) last_used: u64,
}

/// A small RAM-only LRU of previously decoded covers. GPU bitmaps and incomplete
/// requests never move here. In addition to the active visible-image cache, at most
/// 12 URL keys and 1 MiB of pixel allocations are retained.
const RECENT_ART_BYTES: usize = 1024 * 1024;
const RECENT_ART_COUNT: usize = 12;

#[derive(Default)]
struct RecentArt {
    items: HashMap<String, Img>,
    bytes: usize,
}

impl RecentArt {
    fn take(&mut self, url: &str) -> Option<Img> {
        let image = self.items.remove(url)?;
        self.bytes -= image.px.capacity();
        Some(image)
    }

    fn keep(&mut self, url: String, mut image: Img) {
        let bytes = image.px.capacity();
        if image.px.is_empty() || bytes > RECENT_ART_BYTES { return; }
        image.bmp = None;
        image.failed = None;
        image.requested = image.size;
        image.urgent = false;
        image.attempts = 1;
        let _ = self.take(&url);
        self.bytes += bytes;
        self.items.insert(url, image);
        while self.bytes > RECENT_ART_BYTES || self.items.len() > RECENT_ART_COUNT {
            let Some(oldest) = self.items.iter().min_by_key(|(_, img)| img.last_used).map(|(url, _)| url.clone()) else { break };
            let _ = self.take(&oldest);
        }
    }
}

/// The widest cover asked for, in pixels.
pub const COVER_MAX: u32 = 640;
/// How long a cover whose fetch failed waits before it is asked for again.
const COVER_RETRY: std::time::Duration = std::time::Duration::from_secs(5);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum View {
    Main,
    Playlist(usize),
    Search,
    Recent,
    Queue,
    Settings,
    /// The user's own keyboard shortcuts, opened from Settings.
    Shortcuts,
    Lyrics,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Section {
    #[default]
    General,
    Appearance,
    Account,
    Taskbar,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BandOption { Compact, Artwork, Artist, Shuffle, Repeat, Volume }

impl BandOption {
    pub const ALL: [Self; 6] = [Self::Compact, Self::Artwork, Self::Artist, Self::Shuffle, Self::Repeat, Self::Volume];
    pub fn label(self) -> &'static str {
        match self { Self::Compact => "Compact mode", Self::Artwork => "Artwork", Self::Artist => "Artist",
            Self::Shuffle => "Shuffle button", Self::Repeat => "Repeat button", Self::Volume => "Volume / mute" }
    }
    pub fn key(self) -> &'static str {
        match self { Self::Compact => "BandCompact", Self::Artwork => "BandArtwork", Self::Artist => "BandArtist",
            Self::Shuffle => "BandShuffle", Self::Repeat => "BandRepeat", Self::Volume => "BandVolume" }
    }
}

/// The choices in Settings, as last read or set.
#[derive(Clone, Copy, Debug, Default)]
pub struct Flags {
    pub startup: bool,
    pub auto_updates: bool,
    pub keys: bool,
    /// 0 follows Windows, 1 light, 2 dark.
    pub theme: u8,
    /// The widget shows the song's name and artist (else only the cover and buttons).
    pub band_text: bool,
    pub band_options: [bool; 6],
    pub band_scroll: bool,
    pub band_progress: bool,
    pub song_covers: bool,
    pub motion: bool,
    pub lyrics: bool,
    pub glass: bool,
}

impl Flags {
    pub fn band_option(&self, option: BandOption) -> bool { self.band_options[option as usize] }
    pub fn band_style(&self, light: bool, muted: bool) -> crate::band::Style {
        use BandOption::*;
        crate::band::Style { light, text: self.band_text, artist: self.band_option(Artist),
            artwork: self.band_option(Artwork), progress: self.band_progress, scroll: self.band_scroll,
            compact: self.band_option(Compact), shuffle: self.band_option(Shuffle), repeat: self.band_option(Repeat),
            volume: self.band_option(Volume), muted }.effective()
    }
}

struct QueueKey{
    active:bool,
    uri:String,
    context:String,
    shuffle:bool,
    repeat:u8,
}

pub struct Ui {
    pub status: Status,
    pub status_msg: String,
    /// A sign-in is stored, so the player is expected to connect by itself.
    pub remembered: bool,
    pub playlists: Option<Vec<Playlist>>,
    pins: HashSet<String>,
    pin_order: Vec<usize>,
    pinned_count: usize,
    pub playlists_msg: Option<String>,
    pub playlists_retry_at: Option<Instant>,
    /// The account's Spotify plan as Spotify names it ("premium", "free"), once known.
    pub plan: String,
    pub tracks: HashMap<String, Tracks>,
    pub recent: Tracks,
    pub recent_at: Option<Instant>,
    pub queue: Tracks,
    pub queue_at: Option<Instant>,
    pub queue_generation: u64,
    queue_key: Option<QueueKey>,
    pub search: Search,
    /// The search box is open over the playlist open, for its songs.
    pub sifting: bool,
    /// Where that playlist was scrolled to before.
    pub songs_scroll: f32,
    pub now: Playing,
    /// The last playlist played (its URI), which songs Spotify adds after it can go into.
    pub home: String,
    /// A song is on its way into a playlist.
    pub adding: bool,
    pub volume: f32,
    pub muted_from: Option<f32>,
    /// The volume pop-up is open.
    pub vol_open: bool,
    pub sleep_open: bool,
    pub sleep_until: Option<Instant>,
    pub sleep_track: Option<String>,
    pub minutes: u16,
    pub picker: crate::browse::Picker,
    picker_fade: Tween,
    picker_serial: u64,
    pub theme_open: bool,
    /// The scroll bar is held, this far down from its top.
    pub grab: Option<f32>,
    pub view: View,
    pub section: Section,
    pub settings_return: Option<(View, f32)>,
    pub lyrics: crate::lyrics::Result,
    pub lyric_offsets: Vec<f32>,
    pub lyric_return: Option<(View, f32)>,
    pub lyric_manual: Option<Instant>,
    pub lyric_active: Option<usize>,
    pub flags: Flags,
    pub update: crate::update::State,
    pub update_installed: bool,
    pub shortcuts: Shortcuts,
    pub scroll: f32,
    /// The list's scroll position, kept while a playlist or Settings is open.
    pub main_scroll: f32,
    /// Where the list is gliding to (wheel and arrow keys), in this view; `scroll` follows it a
    /// frame at a time. None when still.
    goal: Option<(View, f32)>,
    pub hover: Option<Act>,
    pub pressed: Option<Act>,
    /// The control the keyboard is on (Tab, the arrow keys); its ring shows while `keyboard`.
    pub focus: Option<Act>,
    /// The keyboard was used last, so the focus ring shows (a click hides it).
    pub keyboard: bool,
    // Bounded visual state: setting switches, a segmented choice, and outgoing pointer fills.
    switches: [Tween; 16],
    fills: Fills<Act>,
    screen: Option<(View, bool, bool)>,
    screen_fade: Tween,
    screen_slide: Tween,
    volume_fade: Tween,
    sleep_fade: Tween,
    volume_level: Tween,
    /// A slider being dragged, and its value (0 to 1).
    pub drag: Option<(Act, f32)>,
    /// The sheet of glass the flyout is made of while open, when Settings asks for it: where it was
    /// last pressed, how strongly it glows there, and Windows' transparency effects being off.
    pub sheet: Option<glass::Sheet>,
    pub touched: (f32, f32),
    pub glow: f32,
    pub frosted: bool,
    pub toast: Option<String>,
    /// The browser is asking whether SpotibarX may list Liked Songs.
    pub allowing: bool,
    pub images: HashMap<String, Img>,
    recent_art: RecentArt,
    art_clock: u64,
    /// Covers to fetch: (url, pixels).
    pub want: Vec<(String, u32, bool)>,
    /// Device pixels per layout unit.
    pub scale: f32,
    /// The window's height in layout units, set by the window.
    pub viewport: f32,
    hits: Vec<(D2D_RECT_F, Act)>,
    vol_bar: (f32, f32),
    seek_bar: (f32, f32),
    /// The volume pop-up while it shows, and where its own hit areas start in `hits`.
    pop: Option<(D2D_RECT_F, usize)>,
    list_top: f32,
    pub list_height: f32,
    dock_top: Option<f32>,
    /// Where the search box's caret was last drawn, for Windows (an input method's window goes there).
    pub caret_at: Option<(f32, f32)>,
}

impl Ui {
    pub fn new(volume: f32, flags: Flags, remembered: bool) -> Ui {
        Ui {
            status: Status::Starting,
            status_msg: String::new(),
            remembered,
            playlists: None,
            pins: HashSet::new(),
            pin_order: Vec::new(),
            pinned_count: 0,
            playlists_msg: None,
            playlists_retry_at: None,
            plan: String::new(),
            tracks: HashMap::new(),
            recent: Tracks::default(),
            recent_at: None,
            queue: Tracks::default(),
            queue_at: None,
            queue_generation: 0,
            queue_key: None,
            search: Search::default(),
            sifting: false,
            songs_scroll: 0.0,
            now: Playing::default(),
            home: String::new(),
            adding: false,
            volume,
            muted_from: None,
            vol_open: false,
            sleep_open: false,
            sleep_until: None,
            sleep_track: None,
            minutes: 20,
            picker: Default::default(),
            picker_fade: Tween::default(),
            picker_serial: 0,
            theme_open: false,
            grab: None,
            view: View::Main,
            section: Section::General,
            settings_return: None,
            lyrics: Default::default(),
            lyric_offsets: Vec::new(),
            lyric_return: None,
            lyric_manual: None,
            lyric_active: None,
            flags,
            update: Default::default(),
            update_installed: false,
            shortcuts: Shortcuts::default(),
            scroll: 0.0,
            main_scroll: 0.0,
            goal: None,
            hover: None,
            pressed: None,
            focus: None,
            keyboard: false,
            switches: Self::switch_targets_for(&flags).map(Tween::at),
            fills: Fills::default(),
            screen: None,
            screen_fade: Tween::at(1.0),
            screen_slide: Tween::default(),
            volume_fade: Tween::default(),
            sleep_fade: Tween::default(),
            volume_level: Tween::at(volume),
            drag: None,
            sheet: None,
            touched: (0.0, 0.0),
            glow: 0.0,
            frosted: !crate::store::transparency_on(),
            toast: None,
            allowing: false,
            images: HashMap::new(),
            recent_art: RecentArt::default(),
            art_clock: 0,
            want: Vec::new(),
            scale: 1.0,
            viewport: HEIGHT,
            hits: Vec::new(),
            vol_bar: (0.0, 1.0),
            seek_bar: (0.0, 1.0),
            pop: None,
            list_top: HEADER,
            list_height: 0.0,
            dock_top: None,
            caret_at: None,
        }
    }

    /// Whether Settings shows the account row (the plan and Sign out).
    fn account(&self) -> bool {
        self.signed_in() || self.remembered
    }

    pub fn signed_in(&self) -> bool {
        matches!(self.status, Status::Connecting | Status::Pairing | Status::Ready)
    }

    /// Whether the flyout shows the playlists and the player (rather than the sign-in screen):
    /// signed in, or expected to be (a stored sign-in while the player starts or is offline).
    pub fn library(&self) -> bool {
        self.signed_in() || (self.remembered && matches!(self.status, Status::Starting | Status::Failed))
    }

    pub fn hit(&self, x: f32, y: f32) -> Option<Act> {
        let x = self.logical_x(x);
        let inside = |r: &D2D_RECT_F| x >= r.left && x < r.right && y >= r.top && y < r.bottom;
        // The volume pop-up covers the list: only its own controls answer under it.
        let from = match self.pop {
            Some((r, from)) if inside(&r) => from,
            _ if self.picker.open => return None,
            _ if self.over_bar(x, y) => return Some(Act::ScrollBar),
            _ => 0,
        };
        self.hits[from..].iter().rev().find(|(r, _)| inside(r)).map(|(_, a)| *a)
    }

    /// The controls the keyboard can reach now, in drawing order: only the volume pop-up's own
    /// while it is open.
    fn reachable(&self) -> &[(D2D_RECT_F, Act)] {
        match self.pop {
            Some((_, from)) if self.vol_open || self.theme_open || self.sleep_open || self.picker.open => &self.hits[from..],
            _ => &self.hits,
        }
    }

    /// Moves the keyboard focus to the next control (Tab) or the previous one (Shift+Tab),
    /// wrapping round. The list counts once: Tab goes from its row to the next control.
    pub fn move_focus(&mut self, backwards: bool) {
        self.keyboard = true;
        let mut order: Vec<Act> = Vec::new();
        for &(_, a) in self.reachable() {
            if a == Act::Glass && self.flags.theme == 3 { continue; }
            // One stop for the list: the focused row, else the first row drawn.
            if a.row() {
                if order.iter().any(|o| o.row()) {
                    continue;
                }
                let here = self.focus.filter(|f| f.row() && self.hits.iter().any(|h| h.1 == *f));
                order.push(here.unwrap_or(a));
            } else {
                order.push(a);
            }
        }
        if order.is_empty() {
            self.focus = None;
            return;
        }
        let at = self.focus.and_then(|f| order.iter().position(|o| *o == f));
        let n = order.len();
        let next = match (at, backwards) {
            (Some(i), false) => (i + 1) % n,
            (Some(i), true) => (i + n - 1) % n,
            (None, false) => 0,
            (None, true) => n - 1,
        };
        self.focus = Some(order[next]);
        self.reveal_focus();
    }

    /// The rows of the list that can be picked, top to bottom.
    fn rows(&self) -> Vec<Act> {
        let playable = |t: &Track| !t.uri.is_empty();
        match self.view {
            View::Main => (0..self.playlists.as_ref().map_or(0, |l| l.len())).map(|row|Act::Playlist(self.list_index(row))).collect(),
            View::Playlist(_) | View::Recent => (0..self.song_rows()).map(|r| self.song_at(r)).filter(|&j| self.song(j).is_some_and(|s| playable(s.0))).map(Act::Track).collect(),
            View::Search => {
                let s = &self.search;
                let found = s.found.iter().enumerate().filter(|(_, f)| playable(&f.track));
                (0..s.own_rows()).map(Act::Own).chain(found.map(|(j, _)| Act::Track(j))).collect()
            }
            View::Lyrics => (0..self.lyrics.lines().len()).map(Act::LyricLine).collect(),
            View::Queue => (0..self.queue.items.len()).map(Act::QueueRow).collect(),
            View::Settings | View::Shortcuts => Vec::new(),
        }
    }

    /// Where a row is in the list, and its height.
    fn row_place(&self, a: Act) -> Option<(f32, f32)> {
        let nth = |n: usize| (INSET + n as f32 * SONG_ROW, SONG_ROW);
        match (a, self.view) {
            (Act::QueueRow(i), View::Queue) => Some(nth(i)),
            (Act::LyricLine(i), View::Lyrics) => Some((*self.lyric_offsets.get(i)?, self.lyric_offsets.get(i+1)? - self.lyric_offsets.get(i)?)),
            (Act::Playlist(i), _) => {
                let row=if self.pin_order.is_empty(){i}else{self.pin_order.iter().position(|&n|n==i)?};
                Some((self.playlist_row_top(row),ROW))
            },
            (Act::Own(j), _) => Some((self.search.parts().0 + j as f32 * SONG_ROW, SONG_ROW)),
            (Act::Track(j), View::Search) => Some((self.search.parts().2 + j as f32 * SONG_ROW, SONG_ROW)),
            (Act::Track(j), _) if self.sifted() => self.search.hits.iter().position(|&h| h == j).map(nth),
            (Act::Track(j), _) => Some(nth(j)),
            _ => None,
        }
    }

    /// Up and Down on a list row: the row above or below (skipping songs that can't play), and
    /// from the first row to the search box. False when the focus isn't on a row.
    pub fn move_row(&mut self, up: bool) -> bool {
        let Some(a) = self.focus.filter(|a| a.row()) else { return false };
        self.keyboard = true;
        let rows = self.rows();
        let next = match rows.iter().position(|r| *r == a) {
            Some(0) if up => self.box_open().then_some(Act::SearchBox),
            Some(i) => rows.get(if up { i - 1 } else { i + 1 }).copied(),
            None => rows.first().copied(),
        };
        if let Some(n) = next {
            self.focus = Some(n);
        }
        self.reveal_focus();
        true
    }

    /// Whether the search box is open: on its own screen, or over the playlist open.
    pub fn box_open(&self) -> bool {
        self.view != View::Lyrics && (self.view == View::Search || self.sifting)
    }

    /// Whether typing goes to the search box.
    pub fn editing(&self) -> bool {
        self.box_open() && self.focus == Some(Act::SearchBox)
    }

    /// Down from the search box: the first song found.
    pub fn first_found(&mut self) {
        if let Some(&first) = self.rows().first() {
            self.keyboard = true;
            self.focus = Some(first);
            self.reveal_focus();
        }
    }

    /// Whether the open playlist shows only the songs that have what is typed.
    fn sifted(&self) -> bool {
        self.sifting && !self.search.query().is_empty()
    }

    /// What a search in the playlist open says when none of the songs here has what is typed.
    fn no_hits(&self) -> &'static str {
        let View::Playlist(i) = self.view else { return NO_SONGS };
        let more = self.playlist(i).and_then(|p| self.tracks.get(&p.id)).is_some_and(|t| t.more);
        if more { SEARCHING } else { NO_SONGS }
    }

    /// The songs of the playlist open.
    fn open_songs(&self) -> &[Track] {
        if self.view == View::Recent { return &self.recent.items; }
        let View::Playlist(i) = self.view else { return &[] };
        self.playlist(i).and_then(|p| self.tracks.get(&p.id)).map_or(&[], |t| &t.items)
    }

    /// How many songs of the playlist open show, and the song in the `row`th place shown.
    fn song_rows(&self) -> usize {
        if self.sifted() { self.search.hits.len() } else { self.open_songs().len() }
    }
    fn song_at(&self, row: usize) -> usize {
        if self.sifted() { self.search.hits.get(row).copied().unwrap_or(usize::MAX) } else { row }
    }

    /// Which places of the playlist open are in view.
    pub fn needs_liked_page(&self) -> bool {
        if self.view==View::Search {
            return self.scan_requested() && self.tracks.get("liked").is_some_and(|t|t.more && !t.loading);
        }
        let View::Playlist(i)=self.view else{return false};
        self.playlist(i).is_some_and(|p|p.id=="liked") &&
            self.tracks.get("liked").is_some_and(|t|t.more && !t.loading &&
                (self.sifted() || self.songs_in_view().end + 8 >= t.items.len()))
    }

    fn songs_in_view(&self) -> std::ops::Range<usize> {
        let first = ((self.scroll - INSET) / SONG_ROW).floor().max(0.0) as usize;
        let last = ((self.scroll + self.list_height) / SONG_ROW).ceil() as usize + 1;
        first..last.min(self.song_rows())
    }

    /// Keeps visible artwork, the playing song and last playlist active; retain a small recent LRU.
    pub fn tidy_art(&mut self, last: &str, visible: bool) {
        let mut keep = HashSet::new();
        if visible && self.view == View::Main {
            let n=self.playlists.as_ref().map_or(0,Vec::len);
            keep.extend(self.visible_playlists(n).filter(|&row|{
                let y=self.playlist_row_top(row);
                y+ROW>self.scroll && y<self.scroll+self.list_height
            }).filter_map(|row|self.playlist(self.list_index(row))).map(|pl|pl.img.clone()));
        } else if visible && self.flags.song_covers && self.view == View::Search {
            let (own, _, found) = self.search.parts();
            let range = |top: f32| {
                let first = ((self.scroll - top) / SONG_ROW).floor().max(0.0) as usize;
                let end = ((self.scroll + self.list_height - top) / SONG_ROW).ceil().max(0.0) as usize;
                first..end
            };
            keep.extend(range(own).filter(|i| *i < self.search.own_rows()).filter_map(|i| self.search.own.get(i)).filter_map(|o| self.own_song(o)).map(|(_,tr)| tr.img.clone()));
            keep.extend(range(found).filter_map(|i|self.search.found.get(i)).map(|f|f.track.img.clone()));
        } else if visible && self.flags.song_covers && matches!(self.view, View::Playlist(_) | View::Recent) {
            keep.extend(self.songs_in_view().filter_map(|at| self.open_songs().get(self.song_at(at))).map(|t|t.img.clone()));
        }
        if self.images.get(&self.now.img).is_some_and(|i| !i.px.is_empty()) {
            self.now.art_fallback.clear();
        }
        let recent = &mut self.recent_art;
        let playing = &self.now.img;
        let fallback = &self.now.art_fallback;
        self.images.retain(|url, img| {
            if url == playing || url == fallback || url == last || keep.contains(url) { return true; }
            if !img.px.is_empty() { recent.keep(url.clone(), std::mem::take(img)); }
            false
        });
    }

    pub fn clear_art(&mut self) {
        self.images.clear();
        self.recent_art = RecentArt::default();
        self.want.clear();
    }

    /// Whether there is anything to search: the library, or songs in the playlist open.
    pub fn searchable(&self) -> bool {
        self.library()
            && match self.view {
                View::Main | View::Search => true,
                View::Playlist(_) => !self.open_songs().is_empty(),
                View::Settings | View::Shortcuts | View::Lyrics | View::Recent | View::Queue => false,
            }
    }

    /// The song at `own` and its playlist.
    pub fn own_song(&self, own: &Own) -> Option<(&Playlist, &Track)> {
        let pl = self.playlists.as_ref()?.iter().find(|p| p.id == own.list)?;
        Some((pl, self.tracks.get(&pl.id)?.items.get(own.at)?))
    }

    /// The playlists a search looks through, by their place among all of them, and their songs once
    /// asked for.
    fn own_lists(&self) -> impl Iterator<Item = (usize, &Playlist, Option<&Tracks>)> {
        let lists = self.playlists.iter().flatten().enumerate();
        lists.filter(|(_, p)| is_listed(p) && p.count != 0).map(|(i, p)| (i, p, self.tracks.get(&p.id)))
    }

    /// The next of those whose songs aren't here yet, unless one is on its way: they are asked for
    /// one at a time.
    fn large_search(&self) -> bool {
        self.own_lists().filter(|(_,_,t)|t.is_none_or(|t|t.more)).map(|(_,p,_)|{
            let size=usize::try_from(p.count).unwrap_or(501);
            size.clamp(100,501)
        }).take(6).sum::<usize>()>500
    }
    fn scan_requested(&self)->bool {
        !self.search.asked.is_empty() && self.search.asked==self.search.query() &&
            (self.search.scan_all || !self.large_search())
    }
    pub fn next_unread(&self) -> Option<usize> {
        if !self.scan_requested(){return None}
        if self.own_lists().any(|(_, _, t)| t.is_some_and(|t| t.loading)) {
            return None;
        }
        self.own_lists().find(|(_, _, t)| t.is_none()).map(|(i, _, _)| i)
    }

    /// What the line over the user's own songs says when it isn't how many there are.
    fn own_note(&self) -> &'static str {
        if self.large_search() && !self.search.scan_all {return "Search all"}
        let waiting = self.playlists.is_none() || self.own_lists().any(|(_, _, t)| t.is_none_or(|t| t.loading || t.more));
        if waiting && self.status != Status::Failed {
            SEARCHING
        } else if self.playlists.is_none() {
            "Didn\u{2019}t load"
        } else if self.own_lists().any(|(_, _, t)| t.is_none_or(|t| t.msg.is_some())) {
            "Some didn\u{2019}t load"
        } else if self.search.own.is_empty() {
            "None"
        } else {
            ""
        }
    }

    /// Looks for what is typed in the songs already here: the open playlist's, or all of the user's
    /// own playlists'. Done again when songs arrive, keeping the focus and the place in the list.
    pub fn look(&mut self) {
        let query = plain(&self.search.query());
        if self.view == View::Lyrics { return; }
        if self.sifting {
            self.search.hits = if query.is_empty() {
                Vec::new()
            } else {
                self.open_songs().iter().enumerate().filter(|(_, t)| rank(t, &query).is_some()).map(|(j, _)| j).collect()
            };
            return;
        }
        if self.view != View::Search {
            return;
        }
        // One letter is in every song: it is looked for only once asked for with Enter.
        let few = self.search.query().chars().count() < SEARCH_MIN && self.search.query() != self.search.asked;
        let query = if few { String::new() } else { query };
        let mut own: Vec<(u8, Own)> = Vec::new();
        for (_, pl, tracks) in self.own_lists().filter(|_| !query.is_empty()) {
            let mut seen = HashSet::new();
            for (at, tr) in tracks.map_or(&[][..], |t| &t.items).iter().enumerate() {
                if let Some(rank) = rank(tr, &query).filter(|_| !tr.uri.is_empty()) {
                    if seen.insert(tr.uri.as_str()) {
                        own.push((rank, Own { list: pl.id.clone(), at }));
                    }
                }
            }
        }
        own.sort_by_key(|o| o.0); // keeps the playlists' order within a rank
        let own: Vec<Own> = own.into_iter().map(|o| o.1).collect();
        if query != self.search.looked {
            self.search.all = false;
        } else if own == self.search.own {
            return;
        }
        let rows = self.search.own_rows();
        let focused = match self.focus {
            Some(Act::Own(j)) => self.search.own.get(j).cloned(),
            _ => None,
        };
        self.search.looked = query;
        self.search.own = own;
        if let Some(f) = focused {
            let at = self.search.own.iter().position(|o| *o == f).filter(|&j| j < self.search.own_rows());
            self.focus = Some(at.map_or(Act::SearchBox, Act::Own));
        }
        if self.scroll > 0.0 {
            self.scroll = (self.scroll + (self.search.own_rows() as f32 - rows as f32) * SONG_ROW).max(0.0);
        }
        self.hover = None;
        self.pressed = None;
    }

    /// Spotify's songs in the search were replaced: a press on one is off, and a list scrolled into
    /// them goes back to the top. The user's own songs above stay as they are.
    pub fn spotify_changed(&mut self) {
        if self.view == View::Lyrics { return; }
        if self.scroll > self.search.parts().1 {
            self.scroll_to(0.0);
        }
        self.hover = self.hover.filter(|a| !matches!(a, Act::Track(_)));
        self.pressed = self.pressed.filter(|a| !matches!(a, Act::Track(_)));
    }

    /// Whether the song playing is `tr`, from the playlist `pl`.
    fn plays_from(&self, pl: &Playlist, tr: &Track) -> bool {
        self.now.active && self.now.ctx == pl.uri && !tr.uri.is_empty() && tr.uri == self.now.uri
    }

    /// Resolve the exact visible song and its source (if it is a playlist row).
    pub fn song_menu_target(&self, action: Act) -> Option<(&Track, Option<&Playlist>)> {
        match action {
            Act::Track(j) => {
                let (track, _) = self.song(j)?;
                let source = if let View::Playlist(i) = self.view { self.playlist(i) } else { None };
                Some((track, source))
            }
            Act::Own(j) if self.view == View::Search => {
                let (playlist, track) = self.own_song(self.search.own.get(j)?)?;
                Some((track, Some(playlist)))
            }
            _ => None,
        }
    }

    /// The song in row `j` of the list open, and whether it is the one playing.
    fn song(&self, j: usize) -> Option<(&Track, bool)> {
        let now = &self.now;
        match self.view {
            View::Playlist(p) => {
                let pl = self.playlist(p)?;
                let tr = self.tracks.get(&pl.id)?.items.get(j)?;
                Some((tr, self.plays_from(pl, tr)))
            }
            // A song found is that song wherever it plays from, and in the user's region.
            View::Recent => {
                let tr = self.recent.items.get(j)?;
                Some((tr, now.active && !tr.uri.is_empty() && (tr.uri == now.uri || tr.uri == now.from)))
            }
            View::Search => {
                let tr = &self.search.found.get(j)?.track;
                Some((tr, now.active && !tr.uri.is_empty() && (tr.uri == now.uri || tr.uri == now.from)))
            }
            _ => None,
        }
    }

    /// Scrolls the focused list row into view.
    pub fn reveal_focus(&mut self) {
        let Some((y, h)) = self.focus.and_then(|f| self.row_place(f)) else { return };
        if self.view == View::Lyrics { self.lyric_manual_scroll(Instant::now()); }
        // The first row brings what is above it into view too.
        let first = self.rows().first() == self.focus.as_ref();
        let (top, bottom) = (if first { 0.0 } else { y - INSET }, y + h + INSET);
        let at = match self.goal {
            Some((v, g)) if v == self.view => g,
            _ => self.scroll,
        };
        if top < at {
            self.glide_by(top - at);
        } else if bottom > at + self.list_height {
            self.glide_by(bottom - at - self.list_height);
        }
    }

    /// The controls as a screen reader sees them: what each is called, what it is and its value.
    pub fn controls(&self) -> Vec<Control> {
        self.hits.iter()
            .filter(|(_, action)| !self.theme_open || matches!(action, Act::ThemeMenu | Act::Theme(_)))
            .filter(|h| !(self.vol_open || self.sleep_open || self.picker.open) || self.reachable().contains(h))
            .map(|&(area, action)| {
                let (name, kind, value) = self.describe(action);
                let dx = self.screen_offset();
                let area = D2D_RECT_F { left: (area.left + dx).clamp(0.0, WIDTH), right: (area.right + dx).clamp(0.0, WIDTH), ..area };
                Control { area, action, name, value, kind }
            })
            .collect()
    }

    fn describe(&self, a: Act) -> (String, ControlKind, Option<String>) {
        use ControlKind::*;
        let playing_ctx = |uri: &str| self.now.active && self.now.ctx == uri;
        let s = |x: &str| x.to_string();
        let percent = format!("{}%", (self.volume * 100.0).round());
        match a {
            Act::SignIn => (s("Sign in"), Button, None),
            Act::Retry => (s("Try again"), Button, None),
            Act::Cancel => (s("Cancel sign-in"), Button, None),
            Act::Toggle => (s(if self.now.active && !self.now.paused { "Pause" } else { "Play" }), Button, None),
            Act::Prev => (s("Previous"), Button, None),
            Act::Next => (s("Next"), Button, None),
            Act::Shuffle => (s("Shuffle"), Toggle(self.now.shuffle), None),
            Act::Repeat => (s("Repeat"), Button, Some(s(["Off", "Playlist", "Song"][self.now.repeat.min(2) as usize]))),
            Act::Seek => {
                let pos = self.now.position(Instant::now());
                (s("Position"), Slider, Some(format!("{} of {}", clock(pos), clock(self.now.dur_ms))))
            }
            Act::Volume => (s("Volume"), Slider, Some(percent)),
            Act::Mute => (s("Mute"), Toggle(self.muted_from.is_some()), None),
            Act::LyricsEnabled => (s("Lyrics. Sends song title, artist, album and length to lrclib.net"), Toggle(self.flags.lyrics), None),
            Act::LyricsView => (s("Lyrics view"), Toggle(self.view == View::Lyrics), None),
            Act::LyricLine(i) => {
                let Some(line) = self.lyrics.lines().get(i) else { return (s("Lyric"), Text, None); };
                let name = if self.lyric_active == Some(i) { format!("Current line: {}", line.text) } else { line.text.clone() };
                (name, if line.ms.is_some() { Button } else { Text }, line.ms.map(|ms| clock(ms as f64)))
            }
            Act::VolumeMenu => (s("Volume"), Menu(self.vol_open), Some(percent)),
            Act::AddSong => (format!("Add to {}", self.add_to().map_or("playlist", |p| &p.name)), Button, None),
            Act::Playlist(i) => {
                let Some(pl) = self.playlist(i) else { return (s("Playlist"), Button, None) };
                let mut name = pl.name.clone();
                if pl.count >= 0 {
                    name += &format!(", {} songs", thousands(pl.count as u64));
                }
                if self.pins.contains(&pl.id) { name += ", pinned"; }
                if playing_ctx(&pl.uri) {
                    name += ", playing";
                }
                (name, Button, None)
            }
            Act::Track(j) => {
                let Some((tr, playing)) = self.song(j) else { return (s("Song"), Button, None) };
                let mut name = if tr.artists.is_empty() { tr.name.clone() } else { format!("{} by {}", tr.name, tr.artists) };
                if playing {
                    name += ", playing";
                }
                (name, Button, None)
            }
            Act::Own(j) => {
                let Some((pl, tr)) = self.search.own.get(j).and_then(|o| self.own_song(o)) else { return (s("Song"), Button, None) };
                let by = if tr.artists.is_empty() { String::new() } else { format!(" by {}", tr.artists) };
                let playing = if self.plays_from(pl, tr) { ", playing" } else { "" };
                (format!("{}{by}, in {}{playing}", tr.name, pl.name), Button, None)
            }
            Act::ScanAll => (s("Search all playlists"),Button,None),
            Act::AllOwn => (format!("Show all {} in your playlists", thousands(self.search.own.len() as u64)), Button, None),
            Act::AllowLiked => (s(ALLOW), Button, None),
            Act::Back => (s("Back"), Button, None),
            // Not "Play": the player's own button has that name.
            Act::PlayAll => (s("Play playlist"), Button, None),
            Act::ShuffleAll => (s("Shuffle play"), Button, None),
            Act::Search if self.view != View::Main => (s(SEARCH_THIS), Button, None),
            Act::Search => (s("Search"), Button, None),
            Act::SearchBox => (s(self.search_label()), Text, Some(self.search.field.text())),
            Act::ClearSearch => (s("Clear search"), Button, None),
            Act::Settings => (s("Settings"), Button, None),
            Act::SettingsSection(section) => (s(match section { Section::General=>"General", Section::Appearance=>"Appearance", Section::Account=>"Account", Section::Taskbar=>"Taskbar" }), Choice(self.section==section), None),
            Act::PlaylistsTab => (s("Playlists"), Choice(self.view==View::Main), None),
            Act::ThemeMenu => (s("Theme"), Menu(self.theme_open), Some(s(["System", "Light", "Dark", "AMOLED"][self.flags.theme.min(3) as usize]))),
            Act::Theme(i) => {
                let name = ["System theme", "Light theme", "Dark theme", "AMOLED theme"][i.min(3) as usize];
                (s(name), Choice(self.flags.theme == i), None)
            }
            Act::Glass if self.flags.theme == 3 => (s("Glass"), DisabledToggle(false), None),
            Act::Glass => (s("Glass"), Toggle(self.flags.glass), None),
            Act::BandText => (s("Song title"), Toggle(self.flags.band_text), None),
            Act::BandOption(option) => (s(option.label()), Toggle(self.flags.band_option(option)), None),
            Act::BandScroll => (s("Scroll title"), Toggle(self.flags.band_scroll), None),
            Act::BandProgress => (s("Progress line"), Toggle(self.flags.band_progress), None),
            Act::SongCovers => (s("Song covers"), Toggle(self.flags.song_covers), None),
            Act::MotionEffects => (s("Motion effects"), Toggle(self.flags.motion), None),
            Act::Startup => (s("Startup"), Toggle(self.flags.startup), None),
            Act::AutoUpdates => (s("Automatic updates"), Toggle(self.flags.auto_updates), None),
            Act::CheckUpdate => (self.update.label(self.update_installed), Button, Some(self.update.status().to_owned())),
            Act::MediaKeys => (s("Media keys"), Toggle(self.flags.keys), None),
            Act::Shortcuts => (s(SHORTCUTS), Button, None),
            Act::Shortcut(i) => {
                let unavailable = if self.shortcuts.refused(i) { ", unavailable" } else { "" };
                (s(shortcuts::NAMES[i]), Button, Some(self.shortcuts.shown(i) + unavailable))
            }
            Act::ClearShortcut(i) => (format!("Clear {}", shortcuts::NAMES[i].to_lowercase()), Button, None),
            Act::SignOut => (s("Sign out"), Button, None),
            Act::SpotifySetup => (s("Spotify setup"), Button, None),
            Act::ReloadLibrary => (s("Retry library"), Button, None),
            Act::Recent => (s("Recently Played"), Choice(self.view==View::Recent), None),
            Act::RefreshRecent => (s("Refresh Recently Played"), Button, None),
            Act::AllowRecent => (s("Allow listening history"), Button, None),
            Act::Queue => (s("Mini Queue"), Choice(self.view==View::Queue), None),
            Act::RefreshQueue => (s("Refresh queue"), Button, None),
            Act::SleepMenu => (s("Sleep timer"), Menu(self.sleep_open), Some(self.sleep_label(Instant::now()).unwrap_or_else(||s("Off")))),
            Act::SleepMinutes(m) => (format!("{} minute{}",m,if m==1{""}else{"s"}),Button,None),
            Act::SleepCancel => (s("Cancel sleep timer"),Button,None),
            Act::SleepEnd => (s("Pause after current song"),Button,None),
            Act::SleepAdjust(up) => (s(if up {"Add a minute"}else{"Subtract a minute"}),Button,None),
            Act::Options => (s("Player options"),Menu(self.picker.open),Some(self.sleep_label(Instant::now()).unwrap_or_else(||s("Off")))),
            Act::Choice(i) => (self.picker.rows().get(i).map(|r|r.0.clone()).unwrap_or_default(),Button,None),
            Act::SleepCustom => (format!("Start {} minute timer",self.minutes),Button,None),
            Act::QueueRow(i) => {
                let Some(tr)=self.queue.items.get(i)else{return(s("Queued item"),Text,None)};
                let name=if tr.artists.is_empty(){format!("Queued: {}",tr.name)}else{format!("Queued: {} by {}",tr.name,tr.artists)};
                (name,Text,(tr.ms>0).then(||clock(tr.ms as f64)))
            },
            Act::Quit => (s("Quit"), Button, None),
            Act::ScrollBar => (s("Scroll bar"), Slider, None),
        }
    }

    /// What the search box is for.
    fn search_label(&self) -> &'static str {
        if self.sifting { SEARCH_THIS } else { "Search songs" }
    }

    /// What the flyout is called for a screen reader.
    pub fn accessible_name(&self) -> &'static str {
        match self.view {
            View::Settings => "SpotibarX settings",
            View::Shortcuts => "SpotibarX keyboard shortcuts",
            View::Playlist(_) => "SpotibarX playlist",
            View::Search => "SpotibarX search",
            View::Recent => "SpotibarX recently played",
            View::Queue => "SpotibarX queue",
            View::Main => "SpotibarX",
            View::Lyrics => "SpotibarX lyrics",
        }
    }

    fn library_note(&self) -> Option<String> {
        let msg=self.playlists_msg.as_ref()?;
        let Some(at)=self.playlists_retry_at else{return Some(msg.clone())};
        let d=at.saturating_duration_since(Instant::now());
        let seconds=d.as_secs()+u64::from(d.subsec_nanos()!=0);
        let prefix=msg.split(". Retry in ").next().unwrap_or(msg);
        let saved=if msg.ends_with(" · Saved copy") {" · Saved copy"}else{""};
        Some(if seconds==0 {format!("{prefix}. You can retry now.{saved}")}else{format!("{prefix}. Retry in {}.{saved}",crate::spotify::wait_text(seconds))})
    }

    /// The status a screen reader can read out: what is wrong, or what is happening.
    pub fn accessible_status(&self) -> Option<String> {
        if self.picker.open {
            return Some(format!("{} {}",self.picker.title(),self.picker.message()).trim().to_owned());
        }
        if let Some(t) = &self.toast {
            return Some(t.clone());
        }
        if self.view == View::Shortcuts {
            return Some(self.shortcuts.note().0);
        }
        if self.view == View::Lyrics && self.lyrics.lines().is_empty() { return Some(self.lyrics.note().into()); }
        match self.status {
            // The list's own note when the playlists couldn't load: it is all that is shown.
            Status::Ready if self.view == View::Main && self.playlists_msg.is_some() => self.library_note(),
            Status::Ready => match self.view {
                View::Recent => self.recent.msg.clone().or_else(||self.recent.loading.then(||"Loading Recently Played".into())),
                View::Queue => self.queue.msg.clone().or_else(||if self.queue.loading{Some("Loading queue".into())}else{self.queue.items.is_empty().then(||"No upcoming items.".into())}),
                View::Playlist(_) if self.sifted() && self.search.hits.is_empty() => Some(self.no_hits().into()),
                View::Playlist(_) if self.sifted() => Some(songs_found(self.search.hits.len())),
                View::Playlist(i) => self.playlist(i).and_then(|pl| {
                    let tracks = self.tracks.get(&pl.id)?;
                    if tracks.ask && self.allowing { Some(WAITING.into()) } else { tracks.msg.clone().or_else(||songs_note(pl, tracks)) }
                }),
                View::Search if self.search.looked.is_empty() => Some(SEARCH_HINT.into()),
                View::Search if self.search.loading || self.search.asked.is_empty() => Some(SEARCHING.into()),
                View::Search => {
                    let spotify = self.search.note().unwrap_or_else(|| songs_found(self.search.found.len()));
                    let own = self.search.own.len();
                    Some(if own == 0 { spotify } else { format!("{own} in your playlists. {spotify}") })
                }
                _ => None,
            },
            Status::Connecting | Status::Pairing if !self.status_msg.is_empty() => Some(self.status_msg.clone()),
            Status::Connecting => Some("Connecting".into()),
            Status::Pairing => Some("Pair Soloist in Spotify".into()),
            Status::Waiting if !self.status_msg.is_empty() => Some(self.status_msg.clone()),
            Status::Waiting => Some("Finish in your browser".into()),
            Status::Starting => Some("Starting".into()),
            Status::SignedOut | Status::Failed if !self.status_msg.is_empty() => Some(self.status_msg.clone()),
            Status::SignedOut => Some("Signed out".into()),
            Status::Failed => Some("The player can\u{2019}t start".into()),
        }
    }

    /// Whether (x, y) is outside the volume pop-up and its speaker button, so a click there
    /// closes it.
    pub fn off_volume_menu(&self, x: f32, y: f32) -> bool {
        let lx = self.logical_x(x);
        let over = self.pop.is_some_and(|(r, _)| lx >= r.left && lx < r.right && y >= r.top && y < r.bottom);
        !over && !matches!(self.hit(x, y), Some(Act::VolumeMenu | Act::ThemeMenu | Act::SleepMenu))
    }

    /// Whether (x, y) is over the docked player or its volume pop-up (where the wheel sets the
    /// volume).
    pub fn in_dock(&self, x: f32, y: f32) -> bool {
        let x = self.logical_x(x);
        let over_pop = self.pop.is_some_and(|(r, _)| x >= r.left && x < r.right && y >= r.top && y < r.bottom);
        !self.theme_open && (over_pop || self.dock_top.is_some_and(|_| x < SPLIT))
    }

    /// A slider's value at x.
    pub fn slider_value(&self, a: Act, x: f32) -> f32 {
        let (x0, x1) = if a == Act::Seek { self.seek_bar } else { self.vol_bar };
        ((self.logical_x(x) - x0) / (x1 - x0).max(1.0)).clamp(0.0, 1.0)
    }

    /// Puts the list at `y`, ending any glide.
    pub fn scroll_to(&mut self, y: f32) {
        self.scroll = y.clamp(0.0, self.max_scroll());
        self.goal = None;
    }

    /// The scroll bar's top and height, when the list is longer than its space.
    fn bar(&self) -> Option<(f32, f32)> {
        let (content, over) = (self.content_height(), self.max_scroll());
        if over <= 0.5 || self.list_height < BAR_MIN * 2.0 {
            return None;
        }
        let track = self.list_height - 6.0;
        let h = (track * self.list_height / content).max(BAR_MIN);
        Some((self.list_top + 3.0 + (track - h) * (self.scroll / over).clamp(0.0, 1.0), h))
    }

    fn over_bar(&self, x: f32, y: f32) -> bool {
        (WIDTH - BAR_ZONE..WIDTH).contains(&x) && y >= self.list_top && y < self.list_top + self.list_height && self.bar().is_some()
    }

    /// Takes hold of the scroll bar at `y`. Pressed beside it, it comes to the pointer first.
    pub fn grab_bar(&mut self, y: f32) {
        let Some((top, h)) = self.bar() else { return };
        self.grab = Some(if y >= top && y < top + h { y - top } else { h / 2.0 });
        self.drag_bar(y);
    }

    /// Moves the list with the scroll bar held, the pointer now at `y`.
    pub fn drag_bar(&mut self, y: f32) {
        if self.view == View::Lyrics { self.lyric_manual_scroll(Instant::now()); }
        let (Some(grab), Some((_, h))) = (self.grab, self.bar()) else { return };
        let room = (self.list_height - 6.0 - h).max(1.0);
        self.scroll_to((y - grab - self.list_top - 3.0) / room * self.max_scroll());
    }

    /// Keeps the list's position within its content. It leaves a glide going: this runs every
    /// frame, and ending the glide here stopped each wheel notch after one frame's step.
    fn keep_in_range(&mut self) {
        self.scroll = self.scroll.clamp(0.0, self.max_scroll());
    }

    fn max_scroll(&self) -> f32 {
        (self.content_height() - self.list_height).max(0.0)
    }

    /// Starts (or extends) a glide of the list by `dy`.
    pub fn glide_by(&mut self, dy: f32) {
        let from = match self.goal {
            Some((v, g)) if v == self.view => g,
            _ => self.scroll,
        };
        self.goal = Some((self.view, (from + dy).clamp(0.0, self.max_scroll())));
    }

    /// Whether the list is still gliding in this view.
    pub fn gliding(&self) -> bool {
        self.goal.is_some_and(|(v, _)| v == self.view)
    }

    /// Puts the list where it was gliding to, for when Windows' animations are off.
    pub fn glide_end(&mut self) {
        if let Some((_, g)) = self.goal.take_if(|(v, _)| *v == self.view) {
            self.scroll = g;
        }
    }

    /// Moves the list one frame (`dt` seconds) toward where it is gliding. Returns true while it
    /// is still moving.
    pub fn glide_step(&mut self, dt: f32) -> bool {
        let Some((v, g)) = self.goal else { return false };
        if v != self.view {
            self.goal = None;
            return false;
        }
        let g = g.clamp(0.0, self.max_scroll());
        let d = g - self.scroll;
        if d.abs() < 0.5 {
            self.scroll = g;
            self.goal = None;
            return false;
        }
        // Eases out: about 90% of the way in 110 ms, whatever the frame rate.
        self.scroll += d * (1.0 - (-dt / 0.048).exp());
        true
    }

    /// The offset is shared by painting, hit testing, accessible control bounds and text input.
    pub fn screen_offset(&self) -> f32 {
        self.screen_slide.value()
    }

    pub fn logical_x(&self, x: f32) -> f32 {
        x - self.screen_offset()
    }

    /// Opening a fresh flyout has its own existing window animation, not a stale screen animation.
    pub fn reset_motion(&mut self) {
        self.screen = None;
        self.picker.close();
        self.picker_fade=Tween::default();
        self.volume_fade = Tween::default();
        self.sleep_fade = Tween::default();
        self.volume_level = Tween::at(self.volume);
        self.screen_fade = Tween::at(1.0);
        self.screen_slide = Tween::default();
        self.fills = Fills::default();
        self.switches = self.switch_targets().map(Tween::at);
    }

    fn switch_targets(&self) -> [f32; 16] { Self::switch_targets_for(&self.flags) }

    fn switch_targets_for(flags: &Flags) -> [f32; 16] {
        let [compact, artwork, artist, shuffle, repeat, volume] = flags.band_options;
        [flags.glass, flags.band_text, flags.band_progress, flags.startup, flags.keys, flags.band_scroll,
            flags.song_covers, flags.motion, flags.lyrics, compact, artwork, artist, shuffle, repeat, volume, flags.auto_updates]
            .map(|on| f32::from(u8::from(on)))
    }

    fn switch_value(&self, act: Act) -> f32 {
        let i = match act {
            Act::Glass => 0,
            Act::BandText => 1,
            Act::BandProgress => 2,
            Act::Startup => 3,
            Act::MediaKeys => 4,
            Act::BandScroll => 5,
            Act::SongCovers => 6,
            Act::MotionEffects => 7,
            Act::LyricsEnabled => 8,
            Act::BandOption(option) => 9 + option as usize,
            Act::AutoUpdates => 15,
            _ => return 0.0,
        };
        self.switches[i].value()
    }

    #[cfg(debug_assertions)]
    pub fn motion_probe(&self) -> ([f32;9], f32) {
        (std::array::from_fn(|i| self.switches[i].value()), self.hover.map_or(0.0, |a| self.fills.value(a)))
    }

    /// Retarget only on an actual change. No polling, no allocation, no frame requested at rest.
    pub fn motion_step(&mut self, now: Instant, enabled: bool) -> bool {
        let screen = (self.view, self.sifting, !matches!(self.view, View::Settings | View::Shortcuts) && self.library());
        if let Some(old) = self.screen.replace(screen).filter(|old| *old != screen) {
            self.fills = Fills::default();
            if enabled && self.view != View::Lyrics && old.0 != View::Lyrics && !self.screen_fade.moving() && !self.screen_slide.moving() {
                let back = self.view == View::Main || old.0 == View::Shortcuts && self.view == View::Settings || old.1 && !self.sifting;
                self.screen_fade = Tween::at(0.25);
                self.screen_slide = Tween::at(if back { -18.0 } else { 18.0 });
            }
            // A second navigation during the transition keeps the current slide and opacity;
            // the newly requested screen is interactive immediately, without jumping back to zero.
        }
        let mut moving = self.screen_fade.step(now, 1.0, enabled);
        moving |= self.screen_slide.step(now, 0.0, enabled);
        if self.picker.open && self.picker_serial!=self.picker.serial {
            self.picker_serial=self.picker.serial;
            self.picker_fade=Tween::at(0.25);
        }
        moving |= self.picker_fade.step(now,f32::from(u8::from(self.picker.open)),enabled);
        moving |= self.volume_fade.step(now, f32::from(u8::from(self.vol_open)), enabled);
        moving |= self.sleep_fade.step(now, f32::from(u8::from(self.sleep_open)), enabled);
        // Direct manipulation follows the pointer. Ease keyboard, mute and wheel changes.
        let ease = enabled && self.vol_open && !matches!(self.drag, Some((Act::Volume, _)));
        moving |= self.volume_level.step(now, self.volume, ease);
        let targets = self.switch_targets();
        for (t, target) in self.switches.iter_mut().zip(targets) {
            moving |= t.step(now, target, enabled);
        }
        let hot = self.drag.map(|d| d.0).or(self.hover);
        let held = hot.is_some_and(|a| self.held(a));
        moving |= self.fills.step_with(now, hot, held, enabled, |a| if a.setting_switch() { 0.20 } else { 0.15 });
        moving
    }

    /// Moves the light under a press one frame (`dt` seconds) on. Returns true while it is changing.
    pub fn glow_step(&mut self, dt: f32) -> bool {
        if self.sheet.is_none() {
            return false;
        }
        let on = self.drag.is_some() || self.pressed.is_some_and(|a| !a.setting_switch() && self.held(a));
        self.glow = if on { (self.glow + dt / 0.09).min(1.0) } else { (self.glow - dt / 0.4).max(0.0) };
        self.glow != f32::from(u8::from(on))
    }

    fn content_height(&self) -> f32 {
        match self.view {
            View::Main => self.playlists.as_ref().map_or(0.0, |p| p.len() as f32 * ROW + INSET * 2.0 + self.pin_headers(p.len())),
            View::Playlist(_) if self.sifted() && self.search.hits.is_empty() => 0.0,
            View::Playlist(_) | View::Recent => self.song_rows() as f32 * SONG_ROW + INSET * 2.0,
            View::Queue => self.queue.items.len() as f32 * SONG_ROW + INSET * 2.0,
            View::Search if self.search.looked.is_empty() => 0.0,
            // With nothing of Spotify's yet, room for the note.
            View::Search => self.search.parts().2 + (self.search.found.len() as f32 * SONG_ROW).max(56.0) + INSET,
            View::Lyrics => self.lyric_offsets.last().copied().unwrap_or(0.0)+INSET,
            View::Settings | View::Shortcuts => 0.0,
        }
    }

    pub fn is_pinned(&self,id:&str)->bool{self.pins.contains(id)}
    pub fn set_pins(&mut self,ids:Vec<String>){
        self.pins=ids.into_iter().collect();
        self.reorder_pins();
    }
    // Keep the underlying library and its stable IDs untouched. Build a display order
    // only when data/pins change, not on animation frames, and leave the no-pin fast path.
    pub fn reorder_pins(&mut self){
        self.pin_order.clear();
        self.pinned_count=0;
        if self.pins.is_empty(){return}
        let Some(list)=&self.playlists else{return};
        for (i,pl) in list.iter().enumerate(){
            if self.pins.contains(&pl.id){self.pin_order.push(i);}
        }
        self.pinned_count=self.pin_order.len();
        if self.pinned_count==0{return}
        self.pin_order.extend(list.iter().enumerate().filter(|(_,pl)|!self.pins.contains(&pl.id)).map(|(i,_)|i));
    }
    fn list_index(&self,row:usize)->usize{self.pin_order.get(row).copied().unwrap_or(row)}
    fn pin_headers(&self,n:usize)->f32{
        if self.pinned_count==0{0.0}else{HEAD_ROW*if self.pinned_count<n{2.0}else{1.0}}
    }
    fn playlist_row_top(&self,row:usize)->f32{
        let labels=if self.pinned_count==0{0.0}else{HEAD_ROW*if row>=self.pinned_count{2.0}else{1.0}};
        INSET+row as f32*ROW+labels
    }
    fn visible_playlists(&self,n:usize)->std::ops::Range<usize>{
        let first=((self.scroll-INSET-self.pin_headers(n))/ROW).floor().max(0.0) as usize;
        let last=(((self.scroll+self.list_height)/ROW).ceil() as usize+1).min(n);
        first.min(last)..last
    }

    pub fn playlist(&self, i: usize) -> Option<&Playlist> {
        self.playlists.as_ref().and_then(|p| p.get(i))
    }

    /// The user's own playlist the song playing came from or after. When a playlist ends Spotify
    /// goes on with songs of its choosing, at first still naming the playlist and later not.
    pub fn source(&self) -> Option<usize> {
        let l = self.playlists.as_ref().filter(|_| self.now.active)?;
        let at = |uri: &str| l.iter().position(|p| p.uri == uri);
        at(if self.now.ctx.is_empty() { &self.home } else { &self.now.ctx }).filter(|&i| l[i].own)
    }

    /// Whether the song playing is in a playlist; None until its songs are loaded.
    pub fn plays_in(&self, pl: &Playlist) -> Option<bool> {
        let n = &self.now;
        let songs = self.tracks.get(&pl.id).filter(|t| t.readable && !t.loading)?;
        // The same song from another album counts as being there.
        let same = |t: &Track| t.uri == n.uri || (!n.from.is_empty() && t.uri == n.from) || (t.name == n.name && t.artists == n.artists);
        if songs.items.iter().any(same) {Some(true)}
        else if songs.more || songs.msg.is_some() {None}
        else {Some(false)}
    }

    /// The playlist the song playing can be added to: its `source`, when the song isn't in it.
    pub fn add_to(&self) -> Option<&Playlist> {
        if self.now.details_pending{return None}
        let pl = self.source().filter(|_| self.now.uri.starts_with("spotify:track:")).and_then(|i| self.playlist(i))?;
        (self.plays_in(pl) == Some(false)).then_some(pl)
    }

    pub fn drop_bitmaps(&mut self) {
        for i in self.images.values_mut() {
            i.bmp = None;
        }
        if let Some(s) = &mut self.sheet {
            s.drop_bitmap();
        }
    }

    /// Forgets covers and song lists that were asked for but not delivered (the player page
    /// stopped), so they are asked for again.
    pub fn queue_matches_playback(&self)->bool{
        self.queue_key.as_ref().is_some_and(|k|k.active==self.now.active && k.uri==self.now.uri &&
            k.context==self.now.ctx && k.shuffle==self.now.shuffle && k.repeat==self.now.repeat)
    }
    pub fn remember_queue_playback(&mut self){
        self.queue_key=Some(QueueKey{active:self.now.active,uri:self.now.uri.clone(),context:self.now.ctx.clone(),shuffle:self.now.shuffle,repeat:self.now.repeat});
    }
    pub fn clear_queue(&mut self){
        self.queue=Tracks::default();
        self.queue_at=None;
        self.queue_key=None;
        self.queue_generation=self.queue_generation.wrapping_add(1);
    }

    pub fn forget_pending(&mut self) {
        self.clear_queue();
        if self.recent.loading {
            self.recent.loading=false;
            self.recent.msg=Some("Couldn’t load Recently Played. Try again.".into());
        }
        self.recent_at=None;
        self.images.retain(|_, i| !i.px.is_empty());
        self.tracks.retain(|_, t| !t.loading && !t.more);
        if self.search.loading {
            self.search.loading = false;
            self.search.number += 1;
            self.search.msg = Some("Couldn\u{2019}t search. Press Enter to try again.".into());
        }
    }

    /// Asks for url at px pixels unless it is already here or on its way (the taskbar widget).
    pub fn request_cover(&mut self, url: &str, px: u32) {
        self.request_cover_priority(url, px, url == self.now.img);
    }

    pub fn request_cover_priority(&mut self, url: &str, px: u32, urgent: bool) {
        if !crate::covers::valid_url(url) { return; }
        let px=px.clamp(16, if urgent { COVER_MAX } else { 256 });
        self.art_clock = self.art_clock.saturating_add(1);
        if !self.images.contains_key(url) {
            if let Some(image) = self.recent_art.take(url) { self.images.insert(url.to_owned(), image); }
        }
        let mut target = px;
        if let Some(i) = self.images.get_mut(url) {
            i.last_used = self.art_clock;
            let upgrade = urgent && px > i.requested && px > i.size;
            let retry = i.attempts < 2 && i.failed.is_some_and(|t| t.elapsed() >= COVER_RETRY)
                && i.size < i.requested && (i.px.is_empty() || px >= i.requested);
            let promote = urgent && !i.urgent && i.px.is_empty();
            if !upgrade && !retry && !promote { return; }
            target = target.max(i.requested);
            i.requested = target;
            i.urgent |= urgent;
            i.attempts = if upgrade { 1 } else { i.attempts.saturating_add(1) };
            i.failed = None;
        } else {
            self.images.insert(url.to_string(), Img { urgent, attempts: 1, requested: target, last_used: self.art_clock, ..Default::default() });
        }
        self.want.push((url.to_string(), target, urgent));
    }

    /// The cover for `url` drawn `dip` units wide, once it has arrived.
    fn image(&mut self, p: &Paint, url: &str, dip: f32) -> Option<ID2D1Bitmap> {
        if url.is_empty() {
            return None;
        }
        // Dragging the scroll bar passes too many songs to fetch a cover for each: once it is let go.
        if self.grab.is_none() {
            self.request_cover(url, (dip * self.scale).ceil() as u32);
        }
        let i = self.images.get_mut(url)?;
        if i.bmp.is_none() && !i.px.is_empty() {
            i.bmp = gfx::bitmap(p.rt, i.size, &i.px);
        }
        i.bmp.clone()
    }

    fn add(&mut self, r: D2D_RECT_F, a: Act) {
        self.hits.push((r, a));
    }

    fn hot(&self, a: Act) -> bool {
        self.hover == Some(a) || self.drag.is_some_and(|d| d.0 == a)
    }

    /// Under the pointer with the button down: letting go here does it.
    fn held(&self, a: Act) -> bool {
        self.pressed == Some(a) && self.hover == Some(a)
    }

    /// The hover or pressed fill of `a`, if it is either.
    fn wash(&self, p: &Paint, t: &Theme, r: D2D_RECT_F, a: Act) {
        let level = self.fills.value(a);
        if level > 0.0 {
            // A switch has its own bright track. Keep its row wash subtle rather than
            // also flashing the entire row, particularly against pure AMOLED black.
            let opacity = if a.setting_switch() { if t.dark { 0.035 } else { 0.03 } }
                else if t.dark { 0.10 } else { 0.085 };
            p.fill(r, R_CTRL, t.text, level * opacity);
        }
    }

    /// The fill of a solid button on `under`: the text colour, fading towards it under the
    /// pointer and further while pressed.
    fn solid(&self, t: &Theme, under: Rgb, a: Act) -> Rgb {
        t.text.mix(under, self.fills.value(a) * 0.15)
    }

    /// A square icon button: its hover fill (when enabled) and its hit area.
    fn button(&mut self, p: &Paint, t: &Theme, r: D2D_RECT_F, a: Act, enabled: bool) {
        if enabled {
            self.wash(p, t, r, a);
            self.add(r, a);
        }
    }

    /// An outlined text button (Retry, Sign out, Cancel), `r` tall as given.
    fn outlined(&mut self, p: &Paint, t: &Theme, r: D2D_RECT_F, label: &str, font: Font, a: Act) {
        self.wash(p, t, r, a);
        p.outline(r, R_CTRL, t.edge.mix(t.text, 0.12), (t.solid * 1.5).min(1.0), 1.0);
        p.text(label, font, r, t.text, Align::Center, true);
        self.add(r, a);
    }

    /// The width of a small outlined button for `label`.
    fn outlined_w(p: &Paint, label: &str) -> f32 {
        p.g.measure(label, Font::MenuSection, 100.0).0.ceil() + 24.0
    }

    pub fn render(&mut self, p: &Paint, theme: &Theme, now: Instant) {
        let base = theme.menu();
        let clear = Self::on_glass(&base);
        let glass = self.glass_sheet(p, &base);
        let t = if glass { &clear } else { &base };
        self.hits.clear();
        self.dock_top = None;
        self.caret_at = None;
        self.pop = None;
        let lib = self.library();
        if let View::Playlist(i) = self.view {
            if !lib || self.playlist(i).is_none() {
                self.view = View::Main;
                self.sifting = false;
            }
        }
        if matches!(self.view, View::Search | View::Recent | View::Queue) && !lib { self.view = View::Main; }
        if self.view != View::Settings || self.section!=Section::Appearance { self.theme_open = false; }
        let bottom = self.viewport;
        let outer = rect(0.0, 0.0, WIDTH, bottom);
        let clipped = p.clip_round(outer, R_SHEET);
        if glass {
            if self.view!=View::Settings {p.fill(rect(0.0,0.0,SPLIT,bottom),0.0,base.dock,0.14);}
        } else {
            p.fill(outer, R_SHEET, t.bg, 1.0);
            if self.view!=View::Settings {p.fill(rect(0.0,0.0,SPLIT,bottom),0.0,t.dock,1.0);}
        }
        let slide = p.begin_motion(outer, self.screen_offset(), self.screen_fade.value());
        match self.view {
            View::Settings => { self.list_height = 0.0; self.settings(p, t, bottom); },
            View::Shortcuts => {
                self.list_height = 0.0;
                self.dock(p, t, now);
                self.header_back(p, t, SHORTCUTS);
                self.shortcut_rows(p, t, HEADER);
            }
            View::Lyrics => {
                self.dock(p, t, now);
                self.header_back(p, t, "Lyrics");
                self.draw_lyrics(p, t, HEADER, bottom - 8.0);
            }
            _ if !lib => {
                self.list_height = 0.0;
                self.dock(p, t, now);
                let signing_in = matches!(self.status, Status::SignedOut | Status::Waiting);
                self.header_main(p, t, if signing_in { "Sign in" } else { "SpotibarX" }, false);
                self.signin(p, t, HEADER, bottom);
            }
            view => {
                // The native player stays on the left; list headers and rows are confined to the right.
                self.dock(p, t, now);
                match view {
                    View::Recent | View::Queue => self.header_main(p,t,"Playlists",true),
                    View::Playlist(i) if !self.sifting => self.header_songs(p, t, i),
                    View::Playlist(_) | View::Search => self.header_search(p, t),
                    _ => self.header_main(p, t, "Playlists", true),
                }
                let mut top = if matches!(view, View::Main | View::Recent | View::Queue) { TAB_HEADER } else { HEADER };
                if matches!(self.status, Status::Failed | Status::Pairing) ||
                    (self.status == Status::Connecting && !self.status_msg.is_empty()) {
                    top += INSET + self.banner(p, t, top);
                }
                let list_bottom = bottom - 8.0;
                match view {
                    View::Playlist(i) => self.songs(p, t, i, top, list_bottom),
                    View::Recent => self.recent_rows(p,t,top,list_bottom),
                    View::Queue => self.queue_rows(p,t,top,list_bottom),
                    View::Search => self.found(p, t, top, list_bottom),
                    _ => {
                        if let Some(msg) = self.library_note() {
                            let w = Self::outlined_w(p, "Retry");
                            let tw = ROW_WIDTH - w - 29.0;
                            let th = p.g.measure(&msg, Font::MenuLabel, tw).1.ceil();
                            let h = (th + 12.0).max(30.0);
                            let strip = rect(ROW_LEFT, top + INSET, ROW_WIDTH, h);
                            p.fill(strip, R_CTRL, selection(t), 1.0);
                            p.text(&msg, Font::MenuLabel, rect(EDGE, strip.top + (h - th) / 2.0, tw, th + 2.0), t.muted, Align::Left, false);
                            let b = rect(strip.right - w - 4.0, strip.top + (h - 26.0) / 2.0, w, 26.0);
                            self.outlined(p, t, b, "Retry", Font::MenuSection, Act::ReloadLibrary);
                            top = strip.bottom + 3.0;
                        }
                        self.list(p,t,top,list_bottom);
                    }
                }
            }
        }
        if self.dock_top.is_none() { self.vol_open = false; self.sleep_open = false; }
        if !self.signed_in() && !self.sleep_active() { self.sleep_open = false; }
        // Keep a closing popup visible without letting it intercept clicks or keyboard focus.
        if self.dock_top.is_some() {
            for (volume, open, opacity) in [
                (true, self.vol_open, self.volume_fade.value()),
                (false, self.sleep_open, self.sleep_fade.value()),
            ] {
                if !open && (opacity == 0.0 || self.vol_open || self.sleep_open) { continue; }
                let start = self.hits.len();
                let layer = p.begin_motion(outer, 0.0, opacity);
                if volume {
                    self.volume_menu(p, t, 225.0);
                } else {
                    self.sleep_menu(p, &base);
                }
                p.end_motion(layer);
                if !open {
                    self.hits.truncate(start);
                    self.pop = None;
                }
            }
        }
        if self.theme_open { self.theme_menu(p, t); }
        if self.picker.open && !self.signed_in() && !self.sleep_active(){self.picker.close();}
        if self.picker.open {
            let layer=p.begin_motion(outer,0.0,self.picker_fade.value());
            self.player_options(p,&base);
            p.end_motion(layer);
        }
        if self.view==View::Settings && self.section==Section::General && !self.theme_open &&
            (self.hover==Some(Act::LyricsEnabled) || self.keyboard && self.focus==Some(Act::LyricsEnabled)) {
            let r=rect(SETTINGS_LEFT+16.0,216.0,WIDTH-SETTINGS_LEFT-37.0,46.0);
            popover(p,&base,r);
            p.text("Sends song title, artist, album and length to lrclib.net.",Font::MenuSmall,rect(r.left+11.0,r.top+6.0,r.right-r.left-22.0,34.0),base.text,Align::Left,false);
        }
        self.focus_ring(p, t);
        if let Some(msg) = self.toast.clone() {
            let (w, _) = p.g.measure(&msg, Font::MenuSmall, 1000.0);
            let w = (w.ceil() + 24.0).min(ROW_WIDTH);
            let r = rect(ROW_LEFT + (ROW_WIDTH - w) / 2.0, bottom - 44.0, w, 36.0);
            self.popover(p, t, r);
            p.text(&msg, Font::MenuSmall, rect(r.left + 11.0, r.top, w - 22.0, 36.0), t.text, Align::Center, true);
        }
        p.end_motion(slide);
        if !glass { p.outline(outer, R_SHEET, t.edge, 1.0, 1.0); }
        p.unclip_round(clipped);
    }

    /// Draws the sheet of glass and the light under a press, if the flyout is made of it.
    fn glass_sheet(&mut self, p: &Paint, t: &Theme) -> bool {
        let g = self.glass(t, R_SHEET);
        let Some(sheet) = &mut self.sheet else { return false };
        if sheet.draw(p, &g).is_err() {
            self.sheet = None;
            return false;
        }
        if self.glow > 0.0 {
            let a = self.glow * if t.dark { 0.10 } else { 0.45 };
            p.light(rect(0.0, 0.0, WIDTH, self.viewport), R_SHEET, self.touched, 110.0, a);
        }
        true
    }

    /// The keyboard focus: a ring in the text colour just outside the control, round for the
    /// round ones. Shown only while the keyboard is in use, and only for a control drawn now.
    fn focus_ring(&self, p: &Paint, t: &Theme) {
        if !self.keyboard {
            return;
        }
        // The search box has its caret instead.
        let Some(f) = self.focus.filter(|f| *f != Act::SearchBox) else { return };
        let Some(&(r, _)) = self.reachable().iter().find(|h| h.1 == f) else { return };
        let r = D2D_RECT_F { left: r.left - 2.0, top: r.top - 2.0, right: r.right + 2.0, bottom: r.bottom + 2.0 };
        let radius = match f {
            Act::Seek | Act::Volume | Act::Toggle => (r.bottom - r.top) / 2.0,
            _ => R_CTRL + 2.0,
        };
        p.outline(r, radius, t.text, 0.9, 2.0);
    }

    // ---- Headers --------------------------------------------------------------------------------

    fn header_main(&mut self, p: &Paint, t: &Theme, title: &str, status: bool) {
        let gear=rect(WIDTH-53.0,17.0,36.0,36.0);
        if self.library() {
            let r=rect(ROW_LEFT,17.0,gear.left-ROW_LEFT-8.0,36.0);
            p.fill(r,11.0,selection(t),1.0);
            self.button(p,t,r,Act::Search,true);
            p.menu_icon(Icon::Search,r.left+19.0,35.0,15.0,t.muted);
            p.text("Search library",Font::MenuSearch,rect(r.left+36.0,r.top,r.right-r.left-40.0,36.0),t.muted,Align::Left,true);
            for (act,label,x,w,selected) in [
                (Act::PlaylistsTab,"Playlists",ROW_LEFT+4.0,67.0,self.view==View::Main),
                (Act::Queue,"Queue",ROW_LEFT+71.0,54.0,self.view==View::Queue),
                (Act::Recent,"Recent",ROW_LEFT+125.0,61.0,self.view==View::Recent),
            ] {
                let tab=rect(x,61.0,w,27.0);
                self.add(tab,act);
                let ink=if selected || self.hot(act) {t.text} else {t.muted};
                p.text(label,Font::MenuSection,rect(x+4.0,61.0,w-8.0,24.0),ink,Align::Left,true);
                if selected {
                    let width=p.g.measure(label,Font::MenuSection,w).0.ceil();
                    p.fill(rect(x+4.0,87.0,width,1.5),0.75,t.text,1.0);
                }
            }
            if matches!(self.view,View::Queue|View::Recent) {
                let refresh=rect(WIDTH-53.0,58.0,36.0,32.0);
                let act=if self.view==View::Queue {Act::RefreshQueue}else{Act::RefreshRecent};
                self.button(p,t,refresh,act,true);
                p.menu_icon(Icon::Repeat,refresh.left+18.0,74.0,16.0,t.muted);
            }
        } else {
            p.text(title,Font::MenuHeading,rect(EDGE,11.0,gear.left-EDGE-8.0,44.0),t.text,Align::Left,true);
        }
        p.fill(gear,11.0,selection(t),1.0);
        self.button(p,t,gear,Act::Settings,true);
        p.menu_icon(Icon::Sliders,gear.left+18.0,35.0,18.0,if self.hot(Act::Settings){t.text}else{t.muted});
        if status && self.view==View::Main && !matches!(self.status, Status::Ready | Status::Failed) && self.status_msg.is_empty() {
            let word=if self.status==Status::Pairing {"Pair Soloist"}else{"Connecting"};
            p.text(word,Font::MenuLabel,rect(ROW_LEFT+190.0,65.0,ROW_WIDTH-194.0,20.0),t.muted,Align::Right,true);
        }
    }

    fn back_button(&mut self, p: &Paint, t: &Theme) {
        let r = rect(ROW_LEFT, 11.0, CTRL, CTRL);
        self.button(p, t, r, Act::Back, true);
        p.menu_icon(Icon::Back, r.left + 22.0, 33.0, ICON, if self.hot(Act::Back) { t.text } else { t.muted });
    }

    fn header_back(&mut self, p: &Paint, t: &Theme, title: &str) {
        self.back_button(p, t);
        p.text(title, Font::MenuHeading, rect(SEARCH_X, 11.0, ROW_END - SEARCH_X, 44.0), t.text, Align::Left, true);
    }

    fn header_search(&mut self, p: &Paint, t: &Theme) {
        self.back_button(p, t);
        let y = 11.0;
        let r = rect(SEARCH_X - 4.0, y, WIDTH - 11.0 - SEARCH_X + 4.0, BOX_H);
        self.add(r, Act::SearchBox);
        let editing = self.editing();
        let w = BOX_TEXT_END - SEARCH_X;
        if self.search.field.is_empty() {
            p.text(self.search_label(), Font::MenuSearch, rect(SEARCH_X, y, w, BOX_H), if t.dark { Rgb(0x817F7B) } else { t.faint }, Align::Left, true);
        } else {
            let clear = icon_box(WIDTH - 33.0, 33.0);
            self.button(p, t, clear, Act::ClearSearch, true);
            p.menu_icon(Icon::Clear, WIDTH - 33.0, 33.0, ICON, if self.hot(Act::ClearSearch) { t.text } else { t.muted });
        }
        let Some(line) = self.search.line(p.g) else { return };
        let caret = line.x(self.search.field.caret());
        let end = line.x(self.search.field.units().len());
        self.search.shift = self.search.shift.clamp((caret - w + 1.0).max(0.0), caret.max(0.0)).min((end - w + 1.0).max(0.0));
        let x = SEARCH_X - self.search.shift;
        p.clip(rect(SEARCH_X - 1.0, y, w + 2.0, BOX_H));
        let selection = self.search.field.selection();
        if editing && !selection.is_empty() {
            for (left, width) in line.spans(selection) {
                p.fill(rect(x + left, y + 8.0, width, BOX_H - 16.0), 2.0, t.text, 0.25);
            }
        }
        p.line(&line, x, y, t.text);
        if editing && self.search.caret {
            p.fill(rect(self.on_pixel(x + caret), y + 11.0, 1.0, BOX_H - 22.0), 0.0, t.text, 1.0);
        }
        p.unclip();
        self.caret_at = editing.then_some((x + caret, y + 11.0));
    }

    fn on_pixel(&self, x: f32) -> f32 {
        (x * self.scale).round() / self.scale
    }

    /// Back, the playlist's name, then search, play and shuffle play, as icons like every other header's.
    fn header_songs(&mut self, p: &Paint, t: &Theme, i: usize) {
        let name = self.playlist(i).map(|p| p.name.clone()).unwrap_or_default();
        self.back_button(p, t);
        let shuffle = icon_box(WIDTH - 33.0, 33.0);
        let play = rect(shuffle.left - CTRL, shuffle.top, CTRL, CTRL);
        let search = rect(play.left - CTRL, play.top, CTRL, CTRL);
        let first = if self.searchable() { search } else { play };
        p.text(&name, Font::MenuTitle, rect(SEARCH_X, 11.0, first.left - SEARCH_X - 4.0, 44.0), t.text, Align::Left, true);
        if self.searchable() {
            self.button(p, t, search, Act::Search, true);
            p.menu_icon(Icon::Search, search.left + 22.0, 33.0, ICON, t.muted);
        }
        self.button(p, t, play, Act::PlayAll, true);
        p.menu_icon(Icon::Play, play.left + 22.0, 33.0, ICON, t.text);
        self.button(p, t, shuffle, Act::ShuffleAll, true);
        p.menu_icon(Icon::Shuffle, shuffle.left + 22.0, 33.0, ICON, t.muted);
    }

    /// Why the player stopped (or "The player went offline.") with Retry, above the list.
    /// Returns its height.
    fn banner(&mut self, p: &Paint, t: &Theme, top: f32) -> f32 {
        let msg = if self.status_msg.is_empty() { "The player went offline." } else { self.status_msg.as_str() }.to_string();
        let retry = matches!(self.status, Status::Failed | Status::Pairing);
        let w = if retry { Self::outlined_w(p, "Retry") } else { 0.0 };
        let tw = ROW_WIDTH - 16.0 - if retry { w + 6.0 } else { 0.0 };
        let th = p.g.measure(&msg, Font::MenuSmall, tw).1.ceil();
        let h = (th + 20.0).max(ROW);
        let r = rect(ROW_LEFT, top + INSET, ROW_WIDTH, h);
        if self.sheet.is_some() {
            p.fill(r, R_CTRL, t.text, 0.08);
        } else {
            p.fill(r, R_CTRL, t.dock, 1.0);
            p.outline(r, R_CTRL, t.edge, 1.0, 1.0);
        }
        p.text(&msg, Font::MenuSmall, rect(r.left + 8.0, r.top + (h - th) / 2.0, tw, th + 2.0), t.text, Align::Left, false);
        if retry {
            let b = rect(r.right - 6.0 - w, r.top + (h - 28.0) / 2.0, w, 28.0);
            self.outlined(p, t, b, "Retry", Font::MenuSection, Act::Retry);
        }
        h
    }

    // ---- Lists ----------------------------------------------------------------------------------

    /// Grey placeholder rows while the playlists, a playlist's `songs` or a search load, shaped like
    /// the rows that will replace them: with `covers`, or a number in their place.
    fn skeleton(&self, p: &Paint, t: &Theme, top: f32, bottom: f32, songs: bool, covers: bool) {
        const W: [f32; 8] = [120.0, 90.0, 140.0, 100.0, 80.0, 130.0, 70.0, 110.0];
        let row = if songs { SONG_ROW } else { ROW };
        let mut y = top + INSET;
        let mut i = 0;
        while y + row <= bottom {
            let w = W[i % W.len()];
            if covers {
                p.fill(rect(EDGE, y + (row - SLOT) / 2.0, SLOT, SLOT), R_SMALL, t.track, t.solid);
            } else if songs {
                p.fill(rect(EDGE + SLOT / 2.0 - 5.0, y + (row - 8.0) / 2.0, 10.0, 8.0), R_SMALL, t.track, t.solid);
            }
            if songs {
                p.fill(rect(TEXT_X, y + 7.0, w, 9.0), R_SMALL, t.track, t.solid);
                p.fill(rect(TEXT_X, y + 25.0, w * 0.6, 8.0), R_SMALL, t.track, t.solid);
            } else {
                p.fill(rect(if covers { TEXT_X } else { EDGE }, y + 7.0, w, 9.0), R_SMALL, t.track, t.solid);
                p.fill(rect(if covers { TEXT_X } else { EDGE }, y + 24.0, w * 0.35, 8.0), R_SMALL, t.track, t.solid);
            }
            y += row;
            i += 1;
        }
    }

    /// The same status line as the header's Connecting: a dot and a word.
    fn waiting(&self, p: &Paint, t: &Theme, y: f32) {
        p.circle(EDGE + 3.5, y + 8.0, 3.5, t.warn, 1.0);
        p.text(WAITING, Font::MenuSmall, rect(EDGE + 13.0, y, CONTENT_W - 13.0, 16.0), t.muted, Align::Left, true);
    }

    /// A short message where the rows would be.
    fn note(&self, p: &Paint, t: &Theme, msg: &str, top: f32) {
        p.text(msg, Font::MenuBody, rect(EDGE, top + 14.0, CONTENT_W, 80.0), t.muted, Align::Left, false);
    }

    fn list(&mut self, p: &Paint, t: &Theme, top: f32, bottom: f32) {
        self.list_top = top;
        self.list_height = (bottom - top).max(0.0);
        self.keep_in_range();
        let Some(n) = self.playlists.as_ref().map(|l| l.len()) else {
            // An error and retry may already have been shown above.
            if self.playlists_msg.is_none() {
                if self.status == Status::Failed {
                    self.note(p, t, "No playlists loaded yet.", top);
                } else {
                    self.skeleton(p, t, top, bottom, false, true);
                }
            }
            return;
        };
        if n == 0 {
            if self.playlists_msg.is_none(){self.note(p, t, "No playlists yet. Make one in Spotify.", top);}
            return;
        }
        let clip = rect(ROW_LEFT, top, ROW_WIDTH, self.list_height);
        let soft = self.clip_list(p, clip);
        if self.pinned_count>0{
            let y=top+INSET-self.scroll;
            if y+HEAD_ROW>clip.top && y<clip.bottom{
                p.text("Pinned",Font::MenuSection,rect(EDGE,y,CONTENT_W,HEAD_ROW),t.faint,Align::Left,true);
            }
            if self.pinned_count<n{
                let y=y+HEAD_ROW+self.pinned_count as f32*ROW;
                if y+HEAD_ROW>clip.top && y<clip.bottom{
                    p.text("Playlists",Font::MenuSection,rect(EDGE,y,CONTENT_W,HEAD_ROW),t.faint,Align::Left,true);
                }
            }
        }
        for at in self.visible_playlists(n) {
            let i=self.list_index(at);
            let Some(pl) = self.playlist(i).cloned() else { break };
            let y = top + self.playlist_row_top(at) - self.scroll;
            let row = rect(ROW_LEFT, y, ROW_WIDTH, ROW);
            self.wash(p, t, row, Act::Playlist(i));
            let playing = self.now.active && self.now.ctx == pl.uri;
            let right = ROW_END;
            if playing {
                p.fill(row, R_CTRL, selection(t), if self.sheet.is_some() { 0.75 } else { 1.0 });
            }
            if row.bottom > clip.top && row.top < clip.bottom {
                let cover = rect(EDGE, y + (ROW - SLOT) / 2.0, SLOT, SLOT);
                match self.image(p, &pl.img, SLOT) {
                    Some(b) => p.image(&b, cover, R_SMALL),
                    None => {
                        if is_liked(&pl.uri) {
                            p.fill(cover, R_SMALL, if t.dark { Rgb(0xE9E7E3) } else { t.track }, 1.0);
                            p.text("♥", Font::MenuSmall, cover, Rgb(0x151413), Align::Center, true);
                        } else {
                            p.fill(cover, R_SMALL, t.track, t.solid);
                            p.menu_icon(Icon::Note, EDGE + SLOT / 2.0, y + ROW / 2.0, 14.0, t.muted);
                        }
                    }
                }
                let mut text_right = right;
                if pl.count >= 0 {
                    let n = thousands(pl.count as u64);
                    let count = if pl.count == 1 { format!("{n} song") } else { format!("{n} songs") };
                    let cw = (p.g.measure(&count, Font::MenuSmall, 200.0).0.ceil() + 2.0).min(96.0);
                    p.text(&count, Font::MenuSmall, rect(text_right - cw, y, cw, ROW), if playing { t.muted } else { t.faint }, Align::Right, true);
                    text_right -= cw + 10.0;
                }
                p.text(&pl.name, Font::MenuMedium, rect(TEXT_X, y, text_right - TEXT_X, ROW), t.text, Align::Left, true);
                self.add(clip_rect(row, clip), Act::Playlist(i));
            }
        }
        p.unclip_soft(soft);
        self.scrollbar(p, t);
    }

    fn queue_rows(&mut self,p:&Paint,t:&Theme,mut top:f32,bottom:f32){
        self.list_top=top;
        self.list_height=(bottom-top).max(0.0);
        self.keep_in_range();
        if self.queue.loading && self.queue.items.is_empty(){
            self.skeleton(p,t,top,bottom,true,false);
            return;
        }
        if let Some(msg)=self.queue.msg.as_deref().or(self.queue.loading.then_some("Refreshing queue…")){
            let h=p.g.measure(msg,Font::MenuSmall,CONTENT_W).1.ceil();
            p.text(msg,Font::MenuSmall,rect(EDGE,top+8.0,CONTENT_W,h+4.0),t.muted,Align::Left,false);
            top+=h+16.0;
            self.list_top=top;
            self.list_height=(bottom-top).max(0.0);
            self.keep_in_range();
        }
        if self.queue.items.is_empty(){
            if self.queue.msg.is_none(){self.note(p,t,"No upcoming items.",top);}
            return;
        }
        let clip=rect(ROW_LEFT,top,ROW_WIDTH,self.list_height);
        let soft=self.clip_list(p,clip);
        for i in 0..self.queue.items.len(){
            let y=top+INSET+i as f32*SONG_ROW-self.scroll;
            let row=rect(ROW_LEFT,y,ROW_WIDTH,SONG_ROW);
            if row.bottom<=clip.top || row.top>=clip.bottom{continue}
            let tr=&self.queue.items[i];
            let len=if tr.ms>0{clock(tr.ms as f64)}else{String::new()};
            let w=p.g.measure(&len,Font::MenuSmall,100.0).0.ceil()+10.0;
            p.text(&(i+1).to_string(),Font::MenuSmall,rect(EDGE,y,28.0,SONG_ROW),t.faint,Align::Left,true);
            p.text(&tr.name,Font::MenuMedium,rect(EDGE+30.0,y+5.0,CONTENT_W-30.0-w,18.0),t.text,Align::Left,true);
            p.text(&tr.artists,Font::MenuSmall,rect(EDGE+30.0,y+23.0,CONTENT_W-30.0-w,16.0),t.muted,Align::Left,true);
            p.text(&len,Font::MenuSmall,rect(ROW_END-w,y,w,SONG_ROW),t.faint,Align::Right,true);
            self.add(clip_rect(row,clip),Act::QueueRow(i));
        }
        p.unclip_soft(soft);
        self.scrollbar(p,t);
    }

    fn recent_rows(&mut self,p:&Paint,t:&Theme,mut top:f32,bottom:f32){
        self.list_top=top;
        self.list_height=(bottom-top).max(0.0);
        self.keep_in_range();
        if self.recent.ask {
            let msg=self.recent.msg.clone().unwrap_or_else(||"Allow SpotibarX to read your listening history.".into());
            let h=p.g.measure(&msg,Font::MenuBody,CONTENT_W).1.ceil();
            self.note(p,t,&msg,top);
            let label="Allow listening history";
            self.outlined(p,t,rect(EDGE,top+h+28.0,Self::outlined_w(p,label),CTRL),label,Font::MenuSection,Act::AllowRecent);
            return;
        }
        if self.recent.loading && self.recent.items.is_empty(){
            self.skeleton(p,t,top,bottom,true,self.flags.song_covers);
            return;
        }
        if let Some(msg)=self.recent.msg.as_deref(){
            let h=p.g.measure(msg,Font::MenuSmall,CONTENT_W).1.ceil();
            p.text(msg,Font::MenuSmall,rect(EDGE,top+8.0,CONTENT_W,h+4.0),t.muted,Align::Left,false);
            top+=h+16.0;
            self.list_top=top;
            self.list_height=(bottom-top).max(0.0);
            self.keep_in_range();
        }
        if self.recent.items.is_empty(){
            if self.recent.msg.is_none(){self.note(p,t,"No recently played songs.",top);}
            return;
        }
        let clip=rect(ROW_LEFT,top,ROW_WIDTH,self.list_height);
        let soft=self.clip_list(p,clip);
        for j in self.songs_in_view(){
            let Some((tr,current))=self.song(j).map(|(tr,c)|(tr.clone(),c))else{break};
            let y=top+INSET+j as f32*SONG_ROW-self.scroll;
            self.found_row(p,t,clip,y,Act::Track(j),&tr,&tr.artists,&tr.img,current);
        }
        p.unclip_soft(soft);
        self.scrollbar(p,t);
    }

    fn songs(&mut self, p: &Paint, t: &Theme, i: usize, mut top: f32, bottom: f32) {
        let Some(pl) = self.playlist(i).cloned() else { return };
        self.list_top = top;
        self.list_height = (bottom - top).max(0.0);
        self.keep_in_range();
        let Some(tracks) = self.tracks.get(&pl.id) else {
            self.skeleton(p, t, top, bottom, true, self.flags.song_covers);
            return;
        };
        if tracks.loading && tracks.items.is_empty() {
            self.skeleton(p, t, top, bottom, true, self.flags.song_covers);
            return;
        }
        let ask = tracks.ask;
        if let Some(msg) = songs_note(&pl, tracks) {
            self.note(p, t, &msg, top);
            if ask {
                let y = top + 14.0 + p.g.measure(&msg, Font::MenuBody, CONTENT_W).1.ceil() + 14.0;
                self.outlined(p, t, rect(EDGE, y, Self::outlined_w(p, ALLOW), CTRL), ALLOW, Font::MenuSection, Act::AllowLiked);
                if self.allowing {
                    self.waiting(p, t, y + CTRL + 14.0);
                }
            }
            return;
        }
        if let Some(msg)=tracks.msg.as_deref(){
            let h=p.g.measure(msg,Font::MenuSmall,CONTENT_W).1.ceil();
            p.text(msg,Font::MenuSmall,rect(EDGE,top+8.0,CONTENT_W,h+4.0),t.muted,Align::Left,false);
            top+=h+16.0;
            self.list_top=top;
            self.list_height=(bottom-top).max(0.0);
            self.keep_in_range();
        }
        if self.song_rows() == 0 {
            self.note(p, t, self.no_hits(), top);
            return;
        }
        let clip = rect(ROW_LEFT, top, ROW_WIDTH, self.list_height);
        let soft = self.clip_list(p, clip);
        for at in self.songs_in_view() {
            let j = self.song_at(at);
            let Some((tr, current)) = self.song(j).map(|(tr, c)| (tr.clone(), c)) else { break };
            let y = top + INSET + at as f32 * SONG_ROW - self.scroll;
            self.found_row(p, t, clip, y, Act::Track(j), &tr, &tr.artists, &tr.img, current);
        }
        p.unclip_soft(soft);
        self.scrollbar(p, t);
    }

    /// A song row's name, the line `under` it and its length, with the bars in place of the length
    /// when `bars`.
    fn song_text(p: &Paint, t: &Theme, tr: &Track, under: &str, y: f32, bars: bool) {
        let right = ROW_END;
        let side = if bars {
            p.icon(Icon::Bars, right - 6.0, y + SONG_ROW / 2.0, 12.0, t.text);
            12.0
        } else if tr.ms > 0 {
            let len = clock(tr.ms as f64);
            let w = p.g.measure(&len, Font::MenuSmall, 100.0).0.ceil();
            p.text(&len, Font::MenuSmall, rect(right - w - 2.0, y, w + 2.0, SONG_ROW), t.faint, Align::Right, true);
            w
        } else {
            0.0
        };
        let tw = right - side - 12.0 - TEXT_X;
        let ink = if tr.uri.is_empty() { t.faint } else { t.text };
        p.text(&tr.name, Font::MenuMedium, rect(TEXT_X, y + 5.0, tw, 18.0), ink, Align::Left, true);
        p.text(under, Font::MenuSmall, rect(TEXT_X, y + 23.0, tw, 16.0), t.muted, Align::Left, true);
    }

    /// What a search found: the songs in the user's own playlists, each with its playlist's cover
    /// and name, then Spotify's, each with its album's cover. The last results stay while the next
    /// search is on its way.
    fn found(&mut self, p: &Paint, t: &Theme, top: f32, bottom: f32) {
        self.list_top = top;
        self.list_height = (bottom - top).max(0.0);
        self.keep_in_range();
        if self.search.looked.is_empty() {
            self.note(p, t, SEARCH_HINT, top);
            return;
        }
        let clip = rect(ROW_LEFT, top, ROW_WIDTH, self.list_height);
        let soft = self.clip_list(p, clip);
        let (own, line, found) = self.search.parts();
        let from = top - self.scroll;
        self.own_line(p, t, from + INSET, clip);
        for j in 0..self.search.own_rows() {
            let y = from + own + j as f32 * SONG_ROW;
            let Some((pl, tr)) = self.search.own.get(j).and_then(|o| self.own_song(o)) else { break };
            let (tr, current) = (tr.clone(), self.plays_from(pl, tr));
            // The playlist first: it is where the song goes on from.
            let under = if tr.artists.is_empty() { pl.name.clone() } else { format!("{} \u{B7} {}", pl.name, tr.artists) };
            self.found_row(p, t, clip, y, Act::Own(j), &tr, &under, &tr.img, current);
        }
        Self::group_line(p, t, from + line, "Spotify");
        if let Some(msg) = self.search.note() {
            p.text(&msg, Font::MenuBody, rect(EDGE, from + found + 6.0, CONTENT_W, 50.0), t.muted, Align::Left, false);
        } else if self.search.found.is_empty() {
            self.skeleton(p, t, from + found - INSET, bottom, true, self.flags.song_covers);
        }
        for j in 0..self.search.found.len() {
            let y = from + found + j as f32 * SONG_ROW;
            let Some((tr, current)) = self.song(j).map(|(tr, c)| (tr.clone(), c)) else { break };
            self.found_row(p, t, clip, y, Act::Track(j), &tr, &tr.artists, &tr.img, current);
        }
        p.unclip_soft(soft);
        self.scrollbar(p, t);
    }

    /// The line over a group of results.
    fn group_line(p: &Paint, t: &Theme, y: f32, name: &str) {
        p.text(name, Font::MenuSection, rect(EDGE, y, CONTENT_W, HEAD_ROW), t.faint, Align::Left, true);
    }

    /// The line over the user's own songs: at its right, showing all of them when there are more, or
    /// how the search is going.
    fn own_line(&mut self, p: &Paint, t: &Theme, y: f32, clip: D2D_RECT_F) {
        Self::group_line(p, t, y, "Your playlists");
        let more = self.search.own.len() > self.search.own_rows();
        let scan=!self.search.scan_all && self.large_search();
        let word = if more { format!("Show all {}", thousands(self.search.own.len() as u64)) } else { self.own_note().to_string() };
        if word.is_empty() {
            return;
        }
        let w = p.g.measure(&word, Font::MenuSmall, 200.0).0.ceil();
        let r = rect(ROW_END - w - 8.0, y + 3.0, w + 16.0, HEAD_ROW - 6.0);
        let action=if more {Act::AllOwn}else{Act::ScanAll};
        if more || scan {
            self.wash(p, t, r, action);
            if r.bottom > clip.top && r.top < clip.bottom {
                self.add(clip_rect(r, clip), action);
            }
        }
        let ink = if (more || scan) && self.hot(action) { t.text } else { t.muted };
        p.text(&word, Font::MenuSmall, r, ink, Align::Center, true);
    }

    /// A song's row with a cover (a note in its place when there is none), its text and its hit area.
    #[allow(clippy::too_many_arguments)]
    fn found_row(&mut self, p: &Paint, t: &Theme, clip: D2D_RECT_F, y: f32, a: Act, tr: &Track, under: &str, img: &str, current: bool) {
        let row = rect(ROW_LEFT, y, ROW_WIDTH, SONG_ROW);
        if row.bottom <= clip.top || row.top >= clip.bottom {
            return;
        }
        let playable = !tr.uri.is_empty();
        if playable {
            self.wash(p, t, row, a);
        }
        if current {
            p.fill(row, R_CTRL, selection(t), if self.sheet.is_some() { 0.75 } else { 1.0 });
        }
        let numbered = !self.flags.song_covers && matches!(self.view, View::Playlist(_));
        if self.flags.song_covers {
            let cover = rect(EDGE, y + (SONG_ROW - SLOT) / 2.0, SLOT, SLOT);
            match self.image(p, img, SLOT) {
                Some(b) => p.image(&b, cover, R_SMALL),
                None => {
                    p.fill(cover, R_SMALL, t.track, t.solid);
                    p.icon(Icon::Note, cover.left + SLOT / 2.0, y + SONG_ROW / 2.0, 14.0, t.muted);
                }
            }
        } else if let (true, Act::Track(j)) = (numbered, a) {
            if current {
                p.icon(Icon::Bars, EDGE + SLOT / 2.0, y + SONG_ROW / 2.0, 12.0, t.text);
            } else {
                p.text(&(j + 1).to_string(), Font::MenuSmall, rect(EDGE - 6.0, y, SLOT + 12.0, SONG_ROW), t.faint, Align::Center, true);
            }
        } else {
            p.icon(Icon::Note, EDGE + SLOT / 2.0, y + SONG_ROW / 2.0, 14.0, t.muted);
        }
        Self::song_text(p, t, tr, under, y, current && !numbered);
        if playable {
            self.add(clip_rect(row, clip), a);
        }
    }

    /// Clips to the list: on glass it fades out at both ends instead of being cut off.
    fn clip_list(&self, p: &Paint, clip: D2D_RECT_F) -> bool {
        if self.sheet.is_none() {
            p.clip(clip);
            return false;
        }
        p.clip_soft(clip, FADE, (self.scroll / FADE).min(1.0))
    }

    /// The flyout's glass, as a piece with corners of `radius`.
    fn glass(&self, t: &Theme, radius: f32) -> glass::Glass {
        glass::Glass {
            dark: t.dark,
            radius,
            tone: if t.dark { t.dock.mix(Rgb(0), 0.5) } else { t.dock.mix(Rgb(0xFFFFFF), 0.6) },
            frosted: self.frosted,
        }
    }

    /// The colours of what is on glass: whatever is passing behind takes some of their contrast.
    fn on_glass(t: &Theme) -> Theme {
        let ink = t.muted.mix(t.text, 0.5);
        Theme { muted: ink, faint: ink, track: t.text, edge: t.text, solid: 0.14, ..*t }
    }

    /// What floats above the rest (the volume pop-up and messages): glass too when the flyout is.
    fn popover(&self, p: &Paint, t: &Theme, r: D2D_RECT_F) {
        if self.sheet.is_none() || self.screen_fade.moving() || glass::draw(p, r, &self.glass(t, (r.bottom - r.top) / 2.0)).is_err() {
            popover(p, t, r);
        }
    }

    pub fn lyric_reset(&mut self) {
        self.lyrics = Default::default();
        self.lyric_offsets = Vec::new();
        self.lyric_active = None;
        self.lyric_manual = None;
        self.scroll_to(0.0);
    }

    pub fn lyric_layout(&mut self, gfx: &crate::gfx::Gfx) {
        self.lyric_offsets = Vec::with_capacity(self.lyrics.lines().len()+1);
        self.lyric_offsets.push(INSET);
        for line in self.lyrics.lines() {
            let h = gfx.measure(&line.text, Font::MenuMedium, CONTENT_W).1.ceil().max(20.0)+18.0;
            self.lyric_offsets.push(self.lyric_offsets.last().copied().unwrap_or(INSET)+h);
        }
    }

    pub fn lyric_manual_scroll(&mut self, now: Instant) {
        if self.lyrics.lines().first().is_none_or(|line| line.ms.is_none()) { return; }
        if self.lyric_manual.is_none_or(|until| until <= now) {
            // Interrupt the auto-follow target, rather than extending it after the user scrolls.
            self.goal = None;
        }
        self.lyric_manual = Some(now+std::time::Duration::from_secs(4));
    }

    pub fn lyric_follow(&mut self, now: Instant, force: bool) {
        let active = self.lyrics.active(self.now.position(now));
        let changed = self.lyric_active != active;
        self.lyric_active = active;
        if self.lyric_manual.is_some_and(|until| until > now) { return; }
        let resumed = self.lyric_manual.take().is_some();
        if !changed && !force && !resumed { return; }
        if let Some(i) = active {
            if let Some((at, h)) = self.row_place(Act::LyricLine(i)) {
                let target = (at + h/2.0 - self.list_height/2.0).clamp(0.0,self.max_scroll());
                if (target-self.scroll).abs() < 0.5 { return; }
                if self.flags.motion {
                    self.goal = Some((self.view,target));
                } else {
                    self.scroll_to(target);
                }
            }
        }
    }

    fn draw_lyrics(&mut self, p: &Paint, t: &Theme, top: f32, bottom: f32) {
        self.list_top = top;
        self.list_height = (bottom-top).max(0.0);
        self.keep_in_range();
        if self.lyrics.lines().is_empty() {
            self.note(p,t,self.lyrics.note(),top);
            return;
        }
        let clip = rect(ROW_LEFT,top,ROW_WIDTH,self.list_height);
        let soft = self.clip_list(p,clip);
        let first = self.lyric_offsets.partition_point(|&y| y <= self.scroll).saturating_sub(1);
        let n = self.lyrics.lines().len();
        for i in first..n {
            let Some((at,h)) = self.row_place(Act::LyricLine(i)) else { break; };
            let y = top+at-self.scroll;
            if y >= bottom { break; }
            let r = rect(ROW_LEFT,y,ROW_WIDTH,h);
            let a = Act::LyricLine(i);
            let active = self.lyric_active == Some(i);
            let synced = self.lyrics.lines()[i].ms.is_some();
            if synced { self.wash(p,t,r,a); }
            if active { p.fill(r,R_CTRL,selection(t),0.65); }
            let line = &self.lyrics.lines()[i];
            let c = if active || !synced && self.lyrics.lines()[0].ms.is_none() { t.text } else { t.muted };
            p.text(&line.text,Font::MenuMedium,rect(EDGE,y+9.0,CONTENT_W,h-18.0),c,Align::Left,false);
            self.add(clip_rect(r,clip),a);
        }
        p.unclip_soft(soft);
        self.scrollbar(p,t);
    }

    /// The scroll bar: thin at rest, wider under the pointer and while held.
    fn scrollbar(&self, p: &Paint, t: &Theme) {
        let Some((y, h)) = self.bar() else { return };
        let hot = self.grab.is_some() || self.hover == Some(Act::ScrollBar);
        let w = if hot { BAR_HOT } else { BAR };
        p.fill(rect(WIDTH - 2.0 - w, y, w, h), w / 2.0, t.muted, if self.grab.is_some() { 0.9 } else if hot { 0.65 } else { 0.4 });
    }

    // ---- The docked player ----------------------------------------------------------------------

    /// Left column, measured from the 1px inside border of the authored menu.
    fn dock(&mut self, p: &Paint, t: &Theme, now: Instant) {
        self.dock_top = Some(0.0);
        let live = self.now.active && self.library();
        let dur = self.now.dur_ms;
        let off = |c: Rgb| if live { c } else { c.mix(t.dock, 0.55) };
        let cover = rect(PLAYER_LEFT,17.0,COVER,COVER);
        let img=self.now.img.clone();
        let art = self.image(p,&img,COVER).or_else(|| {
            let fallback = self.now.art_fallback.clone();
            self.images.get(&fallback).filter(|i| !i.px.is_empty())?;
            self.image(p,&fallback,COVER)
        });
        match art.filter(|_|live) {
            Some(b)=>p.image(&b,cover,16.0),
            None=>{
                p.fill(cover,16.0,t.track,t.solid);
                p.menu_icon(Icon::Note,PLAYER_LEFT+COVER/2.0,115.0,48.0,t.faint);
            }
        }
        // Keep the optional actions one click away without squeezing the title.
        // A small opaque capsule retains contrast even on very bright artwork.
        let lyrics=self.flags.lyrics && self.library();
        let plus=live && self.add_to().is_some();
        if lyrics || plus {
            let w=if lyrics && plus {72.0}else{36.0};
            let capsule=rect(cover.right-w-6.0,cover.bottom-42.0,w,36.0);
            p.fill(capsule,12.0,popup_background(t),0.96);
            if lyrics {
                let r=rect(capsule.left,capsule.top,36.0,36.0);
                self.button(p,t,r,Act::LyricsView,true);
                let ink=if self.view==View::Lyrics || self.hot(Act::LyricsView){t.text}else{t.muted};
                let x=r.left+10.0;
                for (dy,len) in [(-5.0,16.0),(0.0,11.0),(5.0,16.0)] {
                    p.polyline(&[(x,r.top+18.0+dy),(x+len,r.top+18.0+dy)],ink,1.7);
                }
            }
            if plus {
                let r=rect(capsule.right-36.0,capsule.top,36.0,36.0);
                self.button(p,t,r,Act::AddSong,!self.adding);
                p.menu_icon(Icon::Plus,r.left+18.0,r.top+18.0,18.0,if self.adding{t.faint}else{t.text});
            }
        }
        let (title,sub)=if live {(self.now.name.as_str(),self.now.artists.as_str())}
        else if self.status==Status::Ready {("Nothing playing","Pick a playlist")}else{("Nothing playing","")};
        let options=rect(cover.right-30.0,225.0,30.0,42.0);
        let has_options=self.signed_in() || self.sleep_active();
        let speaker=rect(if has_options{options.left-34.0}else{cover.right-34.0},225.0,34.0,42.0);
        let tw=speaker.left-PLAYER_LEFT-3.0;
        p.text(title,Font::MenuTitle,rect(PLAYER_LEFT,if sub.is_empty(){225.0}else{224.0},tw,if sub.is_empty(){42.0}else{24.0}),t.text,Align::Left,true);
        p.text(sub,Font::MenuSmall,rect(PLAYER_LEFT,248.0,tw,17.0),t.muted,Align::Left,true);
        let vol=match self.drag{Some((Act::Volume,v))=>v,_=>self.volume};
        if self.vol_open && !self.hot(Act::VolumeMenu){wash(p,t,speaker,false);}
        self.button(p,t,speaker,Act::VolumeMenu,true);
        p.menu_icon(if vol<=0.001{Icon::Mute}else{Icon::Volume},speaker.left+17.0,246.0,17.0,if self.vol_open||self.hot(Act::VolumeMenu){t.text}else{t.muted});
        if has_options {
            self.button(p,t,options,Act::Options,true);
            for dx in [-6.0,0.0,6.0] {p.circle(options.left+15.0+dx,246.0,1.6,t.muted,1.0);}
            if self.sleep_active() {
                p.menu_icon(Icon::History,options.right-7.0,options.top+7.0,12.0,t.text);
            }
        }
        let timed=live && dur>0.0;
        let pos=match self.drag{Some((Act::Seek,v))=>v as f64*dur,_=>self.now.position(now)};
        let frac=if timed{(pos/dur).clamp(0.0,1.0) as f32}else{0.0};
        let (elapsed,total)=if timed{(clock(pos),clock(dur))}else{("-:--".into(),"-:--".into())};
        let y=280.0;
        self.seek_bar=(PLAYER_LEFT,cover.right);
        self.slider(p,t,self.seek_bar,y,frac,timed&&self.hot(Act::Seek));
        p.text(&elapsed,Font::MenuTiny,rect(PLAYER_LEFT,286.0,56.0,17.0),off(t.faint),Align::Left,true);
        p.text(&total,Font::MenuTiny,rect(cover.right-56.0,286.0,56.0,17.0),off(t.faint),Align::Right,true);
        if timed{self.add(rect(PLAYER_LEFT-4.0,y-8.0,COVER+8.0,18.0),Act::Seek);}
        let cy=self.viewport-42.0;
        let repeat=if self.now.repeat==2{Icon::RepeatOne}else{Icon::Repeat};
        let middle=PLAYER_LEFT+COVER/2.0;
        for (a,i,cx,ink) in [
            (Act::Shuffle,Icon::Shuffle,middle-82.0,if live&&self.now.shuffle{t.text}else{off(t.faint)}),
            (Act::Prev,Icon::Prev,middle-45.0,off(t.text)),
            (Act::Toggle,if live&&!self.now.paused{Icon::Pause}else{Icon::Play},middle,off(t.text)),
            (Act::Next,Icon::Next,middle+45.0,off(t.text)),
            (Act::Repeat,repeat,middle+82.0,if live&&self.now.repeat>0{t.text}else{off(t.faint)}),
        ] {
            if a==Act::Toggle{
                let r=rect(cx-PLAY/2.0,cy-PLAY/2.0,PLAY,PLAY);
                p.fill(r,PLAY/2.0,if live{self.solid(t,t.bg,a)}else{off(t.text)},1.0);
                p.menu_icon(i,cx,cy,18.0,t.bg);
                if live{self.add(r,a);}
            }else{
                let r=rect(cx-18.0,cy-23.0,36.0,46.0);
                self.button(p,t,r,a,live);
                p.menu_icon(i,cx,cy,17.0,ink);
            }
        }
    }

    pub fn sleep_label(&self, now: Instant) -> Option<String> {
        if self.sleep_track.is_some() {Some("at end".into())} else {self.sleep_until.map(|at| sleep_countdown(at,now))}
    }

    fn player_options(&mut self,p:&Paint,t:&Theme){
        let rows=self.picker.rows();
        let note=self.picker.message();
        let note_h=if note.is_empty(){0.0}else{68.0};
        let h=52.0+note_h+rows.len() as f32*40.0;
        let r=rect(13.0,16.0,286.0,h);
        popover(p,t,r);
        self.pop=Some((r,self.hits.len()));
        p.text(self.picker.title(),Font::MenuSection,rect(31.0,26.0,248.0,26.0),t.text,Align::Left,true);
        if !note.is_empty(){
            p.text(note,Font::MenuSmall,rect(31.0,56.0,248.0,note_h),t.muted,Align::Left,false);
        }
        for (i,(label,action)) in rows.into_iter().enumerate(){
            let y=59.0+note_h+40.0*i as f32;
            let enabled=!matches!(action,crate::browse::Action::Disabled);
            let muted=!enabled || matches!(action,crate::browse::Action::Back|crate::browse::Action::Close);
            let sleep=matches!(action,crate::browse::Action::Sleep);
            let act=if sleep {Act::SleepMenu}else{Act::Choice(i)};
            self.button(p,t,rect(22.0,y,268.0,39.0),act,enabled);
            p.text(&label,Font::MenuBody,rect(31.0,y,if sleep{160.0}else{248.0},39.0),if muted{t.muted}else{t.text},Align::Left,true);
            if sleep {
                let status=self.sleep_label(Instant::now()).unwrap_or_else(||"Off".into());
                p.text(&status,Font::MenuSmall,rect(191.0,y,88.0,39.0),t.muted,Align::Right,true);
            }
        }
    }

    pub fn sleep_active(&self) -> bool {
        self.sleep_until.is_some() || self.sleep_track.is_some()
    }

    fn sleep_menu(&mut self,p:&Paint,t:&Theme){
        let r=rect(13.0,27.0,227.0,306.0);
        // Opaque even on glass, for contrast over artwork.
        popover(p,t,r);
        self.pop=Some((r,self.hits.len()));
        p.text("Pause after",Font::MenuSection,rect(25.0,35.0,203.0,24.0),t.text,Align::Left,true);
        for (i,m) in SLEEP_MINUTES.into_iter().enumerate(){
            let b=rect(23.0+(i%2) as f32*105.0,63.0+(i/2) as f32*40.0,102.0,38.0);
            self.button(p,t,b,Act::SleepMinutes(m),self.signed_in());
            p.text(&format!("{m} min"),Font::MenuBody,b,if self.signed_in(){t.text}else{t.faint},Align::Center,true);
        }
        for (a,b,label) in [
            (Act::SleepAdjust(false),rect(23.0,188.0,42.0,38.0),"−".to_owned()),
            (Act::SleepCustom,rect(66.0,188.0,121.0,38.0),format!("Start {} min",self.minutes)),
            (Act::SleepAdjust(true),rect(188.0,188.0,42.0,38.0),"+".to_owned()),
        ] {
            self.button(p,t,b,a,self.signed_in());
            p.text(&label,Font::MenuBody,b,t.text,Align::Center,true);
        }
        let b=rect(23.0,232.0,207.0,40.0);
        let enabled=self.signed_in() && self.now.active && self.now.dur_ms>0.0;
        self.button(p,t,b,Act::SleepEnd,enabled);
        p.text("End of this song",Font::MenuBody,b,if enabled {t.text}else{t.faint},Align::Center,true);
        if self.sleep_active(){
            let b=rect(23.0,280.0,207.0,42.0);
            self.button(p,t,b,Act::SleepCancel,true);
            p.text("Cancel sleep timer",Font::MenuBody,b,t.text,Align::Center,true);
        }else{
            p.text("Timer is off",Font::MenuSmall,rect(25.0,280.0,203.0,42.0),t.muted,Align::Center,true);
        }
    }

    /// The volume pop-up, above the player's speaker button: mute, the slider and the level.
    fn volume_menu(&mut self, p: &Paint, t: &Theme, dock: f32) {
        let r = rect(13.0, dock - 10.0 - POP_H, POP_W, POP_H);
        self.popover(p, t, r);
        self.pop = Some((r, self.hits.len()));
        let cy = r.top + POP_H / 2.0;
        let vol = match self.drag {
            Some((Act::Volume, v)) => v,
            _ => self.volume,
        };
        let mute = rect(r.left + 5.0, cy - 16.0, 32.0, 32.0);
        self.button(p, t, mute, Act::Mute, true);
        p.icon(if vol <= 0.001 { Icon::Mute } else { Icon::Volume }, mute.left + 16.0, cy, ICON, if self.hot(Act::Mute) { t.text } else { t.muted });
        let (v0, v1) = (mute.right + 6.0, r.right - 12.0 - 30.0 - 6.0);
        self.vol_bar = (v0, v1);
        let level = match self.drag {
            Some((Act::Volume, v)) => v,
            _ => self.volume_level.value(),
        };
        self.slider(p, t, (v0, v1), cy, level.clamp(0.0, 1.0), true);
        self.add(rect(v0 - 6.0, cy - 10.0, v1 - v0 + 12.0, 20.0), Act::Volume);
        let level = format!("{}%", (vol.clamp(0.0, 1.0) * 100.0).round() as u32);
        p.text(&level, Font::MenuTiny, rect(r.right - 12.0 - 30.0, cy - 7.0, 30.0, 14.0), t.faint, Align::Right, true);
    }

    /// A slider from `x.0` to `x.1`, filled to `frac`, with its handle when `handle`.
    fn slider(&self, p: &Paint, t: &Theme, x: (f32, f32), cy: f32, frac: f32, handle: bool) {
        p.fill(rect(x.0, cy - 2.0, x.1 - x.0, 4.0), 2.0, t.track, t.solid);
        let fx = x.0 + (x.1 - x.0) * frac;
        if frac > 0.0 {
            p.fill(rect(x.0, cy - 2.0, (fx - x.0).max(4.0), 4.0), 2.0, t.text, 1.0);
        }
        if handle {
            p.circle(fx.clamp(x.0 + 6.0, x.1 - 6.0), cy, 6.0, t.text, 1.0);
        }
    }

    // ---- Signed out -----------------------------------------------------------------------------

    /// The screen before the library: what signing in takes, waiting for the browser, the player
    /// starting or failing to. Laid out like the other screens: content from the top, under the
    /// header, and the one action pinned to the foot of the flyout.
    fn signin(&mut self, p: &Paint, t: &Theme, top: f32, bottom: f32) {
        let x = EDGE;
        let w = ROW_END - x;
        let mut y = top + 20.0;
        let para = |p: &Paint, y: &mut f32, text: &str, font: Font, ink: Rgb| {
            let h = p.g.measure(text, font, w).1.ceil();
            p.text(text, font, rect(x, *y, w, h + 4.0), ink, Align::Left, false);
            *y += h;
        };
        let failed_msg;
        // Signed out, the header's "Sign in" is the title.
        let (title, body, action): (&str, &str, Option<(&str, Act, bool)>) = match self.status {
            Status::Waiting => (
                if self.status_msg.is_empty() {"Finish in your browser"} else {self.status_msg.as_str()},
                if self.status_msg.is_empty() {"SpotibarX signs in by itself once you\u{2019}re done."} else {"If Spotify reports an app or redirect URI error, cancel and review your Web API app settings."},
                Some(("Cancel", Act::Cancel, false)),
            ),
            Status::Starting => ("Starting\u{2026}", "", None),
            Status::Failed => {
                failed_msg = if self.status_msg.is_empty() { "Something went wrong.".to_string() } else { self.status_msg.clone() };
                ("The player can\u{2019}t start", failed_msg.as_str(), Some(("Try again", Act::Retry, true)))
            }
            _ => ("", "", Some(("Sign in", Act::SignIn, true))),
        };
        if !title.is_empty() {
            p.text(title, Font::MenuTitle, rect(x, y, w, 22.0), t.text, Align::Left, true);
            y += 30.0;
            para(p, &mut y, body, Font::MenuBody, t.muted);
        }

        if self.status == Status::SignedOut {
            // What it takes, as numbered steps like the browser page's.
            p.text("You\u{2019}ll need", Font::MenuSmall, rect(x, y, w, 16.0), t.faint, Align::Left, true);
            y += 26.0;
            let items = [
                ("Spotify Premium", "Free accounts can\u{2019}t play in SpotibarX."),
                ("A Spotify app of your own", "Free. Your browser shows you how."),
            ];
            let (tx, tw) = (TEXT_X, ROW_END - TEXT_X);
            for (i, (head, note)) in items.iter().enumerate() {
                let n = rect(x, y - 3.0, SLOT, SLOT);
                p.fill(n, R_CTRL, t.track, t.solid);
                p.text(&(i + 1).to_string(), Font::MenuSection, n, t.text, Align::Center, true);
                p.text(head, Font::MenuMedium, rect(tx, y, tw, 22.0), t.text, Align::Left, true);
                let nh = p.g.measure(note, Font::MenuSmall, tw).1.ceil();
                p.text(note, Font::MenuSmall, rect(tx, y + 23.0, tw, nh + 4.0), t.muted, Align::Left, false);
                y += 23.0 + nh + 16.0;
            }
            if !self.status_msg.is_empty() {
                y += 2.0;
                let msg = self.status_msg.clone();
                para(p, &mut y, &msg, Font::MenuSmall, t.bad);
            }
        }

        if let Some((label, act, solid)) = action {
            let r = rect(x, bottom - 14.0 - 44.0, w, 44.0);
            if solid {
                p.fill(r, R_CTRL, self.solid(t, t.bg, act), 1.0);
                p.text(label, Font::MenuSection, r, t.bg, Align::Center, true);
                self.add(r, act);
            } else {
                self.outlined(p, t, r, label, Font::MenuSection, act);
            }
        }
    }

    // ---- Settings -------------------------------------------------------------------------------

    fn settings(&mut self, p: &Paint, t: &Theme, bottom: f32) {
        let back=rect(11.0,17.0,31.0,36.0);
        self.button(p,t,back,Act::Back,true);
        p.menu_icon(Icon::Back,back.left+15.5,35.0,16.0,t.text);
        p.text("Settings",Font::MenuHeading,rect(43.0,17.0,130.0,36.0),t.text,Align::Left,true);
        for (i,(section,label)) in [(Section::General,"General"),(Section::Appearance,"Appearance"),(Section::Account,"Account"),(Section::Taskbar,"Taskbar")].into_iter().enumerate(){
            let r=rect(17.0,66.0+i as f32*40.0,148.0,36.0);
            let act=Act::SettingsSection(section);
            if self.section==section {p.fill(r,11.0,selection(t),1.0);}
            self.button(p,t,r,act,true);
            p.text(label,Font::MenuBody,rect(r.left+11.0,r.top,r.right-r.left-22.0,36.0),if self.section==section||self.hot(act){t.text}else{t.muted},Align::Left,true);
        }
        let fy=bottom-43.0;
        p.text(concat!("Version ",env!("CARGO_PKG_VERSION")),Font::MenuLabel,rect(28.0,fy-20.0,139.0,18.0),t.faint,Align::Left,true);
        let quit=rect(17.0,fy-2.0,148.0,32.0);
        self.button(p,t,quit,Act::Quit,true);
        p.text("Quit",Font::MenuBody,rect(28.0,quit.top,128.0,32.0),t.text,Align::Left,true);

        let card=rect(SETTINGS_LEFT,17.0,WIDTH-SETTINGS_LEFT-17.0,bottom-34.0);
        let card_color=if t.bg.0==0 {Rgb(0x101010)}else{t.dock.mix(t.text,0.035)};
        p.fill(card,16.0,card_color,if self.sheet.is_some(){0.35}else{1.0});
        let general=[("Run at startup",Act::Startup),("Media keys",Act::MediaKeys),("Lyrics",Act::LyricsEnabled),("Shortcuts",Act::Shortcuts),("Automatic updates",Act::AutoUpdates),("",Act::CheckUpdate)];
        let appearance=[("Theme",Act::ThemeMenu),("Glass",Act::Glass),("Song title",Act::BandText),("Scroll title",Act::BandScroll),("Progress line",Act::BandProgress),("Song covers",Act::SongCovers),("Motion effects",Act::MotionEffects)];
        let account=[("Spotify setup",Act::SpotifySetup),("Sign out",Act::SignOut)];
        let taskbar=[("Compact mode",Act::BandOption(BandOption::Compact)),("Artwork",Act::BandOption(BandOption::Artwork)),
            ("Song title",Act::BandText),("Artist",Act::BandOption(BandOption::Artist)),("Scroll title",Act::BandScroll),
            ("Progress line",Act::BandProgress),("Shuffle button",Act::BandOption(BandOption::Shuffle)),
            ("Repeat button",Act::BandOption(BandOption::Repeat)),("Volume / mute",Act::BandOption(BandOption::Volume))];
        let rows:&[(&str,Act)]=match self.section {
            Section::General=>&general,Section::Appearance=>&appearance,Section::Account=>&account,Section::Taskbar=>&taskbar,
        };
        let row_h = if self.section == Section::Taskbar { 33.0 } else { 46.0 };
        for (i,&(label,act)) in rows.iter().enumerate(){
            if act==Act::SignOut && !self.account(){continue}
            let r=rect(card.left+8.0,card.top+5.0+i as f32*row_h,card.right-card.left-16.0,row_h);
            let disabled=act==Act::Glass && self.flags.theme==3 || act==Act::CheckUpdate && self.update.busy();
            if !disabled{self.wash(p,t,r,act);}
            if act != Act::CheckUpdate || !disabled { self.add(r,act); }
            let left=r.left+10.0;
            let end=r.right-10.0;
            let update_label = (act == Act::CheckUpdate).then(||self.update.label(self.update_installed));
            let label = update_label.as_deref().unwrap_or(label);
            let trailing = if act == Act::CheckUpdate { 24.0 } else { 116.0 };
            p.text(label,Font::MenuBody,rect(left,r.top,end-left-trailing,row_h),if disabled{t.faint}else{t.text},Align::Left,true);
            if act.setting_switch(){
                switch(p,t,end,r.top+row_h/2.0,if disabled{0.0}else{self.switch_value(act)});
            }else{
                if act==Act::ThemeMenu{
                    let name=["System","Light","Dark","AMOLED"][self.flags.theme.min(3) as usize];
                    p.text(name,Font::MenuBody,rect(end-120.0,r.top,105.0,46.0),secondary(t),Align::Right,true);
                }
                p.text("›",Font::MenuBody,rect(end-12.0,r.top,12.0,46.0),t.muted,Align::Right,true);
            }
        }
        if self.section == Section::General {
            p.text(self.update.status(),Font::MenuSmall,
                rect(card.left+18.0,card.bottom-46.0,card.right-card.left-36.0,38.0),t.muted,Align::Left,false);
        }
        if self.section == Section::Taskbar && self.flags.band_option(BandOption::Compact) {
            p.text("Custom layout restored when compact mode is off.",Font::MenuSmall,
                rect(card.left+18.0,card.bottom-32.0,card.right-card.left-36.0,24.0),t.muted,Align::Left,true);
        }
    }

    fn theme_menu(&mut self,p:&Paint,t:&Theme) {
        let r=rect(WIDTH-181.0,69.0,160.0,174.0);
        popover(p,t,r);
        self.pop=Some((r,self.hits.len()));
        for (i,name) in ["System","Light","Dark","AMOLED"].into_iter().enumerate() {
            let row=rect(r.left+7.0,r.top+7.0+i as f32*40.0,146.0,40.0);
            let act=Act::Theme(i as u8);
            if self.flags.theme==i as u8 {
                p.fill(row,10.0,selection(t),1.0);
                p.text("✓",Font::MenuBody,rect(row.right-30.0,row.top,20.0,40.0),t.text,Align::Right,true);
            }
            self.button(p,t,row,act,true);
            p.text(name,Font::MenuBody,rect(row.left+10.0,row.top,106.0,40.0),t.text,Align::Left,true);
        }
    }

    /// The user's own keyboard shortcuts: what each does and its keys, then a line on how to change
    /// them, or on what is wrong.
    fn shortcut_rows(&mut self, p: &Paint, t: &Theme, top: f32) {
        const HEIGHT_PER_KEY: f32 = 36.0;
        let mut y = top;
        for (i, name) in shortcuts::NAMES.iter().enumerate() {
            let act = Act::Shortcut(i);
            let row = rect(ROW_LEFT, y, ROW_WIDTH, HEIGHT_PER_KEY);
            let cy = y + HEIGHT_PER_KEY / 2.0;
            let waiting = self.shortcuts.waiting(i);
            if waiting && !self.hot(act) {
                wash(p, t, row, false);
            }
            self.wash(p, t, row, act);
            let w = p.g.measure(name, Font::MenuBody, 200.0).0.ceil();
            p.text(name, Font::MenuBody, rect(EDGE, y, w + 2.0, HEIGHT_PER_KEY), t.text, Align::Left, true);
            self.add(row, act);

            let caps = self.shortcuts.caps(i);
            let mut right = ROW_END;
            // The word, not a cross, which could be taken for cancelling. The keys held need its place.
            if waiting && caps.is_empty() && self.shortcuts.is_set(i) {
                let clear = Act::ClearShortcut(i);
                let cw = 8.0 + p.g.measure("Clear", Font::MenuSection, 100.0).0.ceil() + 8.0;
                let b = rect(ROW_END + 8.0 - cw, cy - 18.0, cw, 36.0);
                self.button(p, t, b, clear, true);
                p.text("Clear", Font::MenuSection, b, if self.hot(clear) { t.text } else { t.muted }, Align::Center, true);
                right = b.left - 4.0;
            }
            let left = EDGE + w + 8.0;
            let word = |s: &str, right: f32, ink: Rgb| p.text(s, Font::MenuSection, rect(left, y, right - left, HEIGHT_PER_KEY), ink, Align::Right, true);
            if waiting && caps.is_empty() {
                word("Press keys", right, t.text);
            } else if waiting {
                // More to come after those held.
                word("\u{2026}", right, t.text);
                key_caps(p, t, &caps, left, right - 16.0, cy, false);
            } else if caps.is_empty() {
                word("Add", right, if self.hot(act) { t.text } else { t.muted });
            } else {
                key_caps(p, t, &caps, left, right, cy, self.shortcuts.refused(i));
            }
            y += HEIGHT_PER_KEY;
        }
        let (note, bad) = self.shortcuts.note();
        p.text(&note, Font::MenuSmall, rect(EDGE, y + 4.0, CONTENT_W, 56.0), if bad { t.bad } else { t.muted }, Align::Left, false);
    }
}

/// The keys of a shortcut as caps ending at `right`, outlined when Windows won't give them to SpotibarX. If
/// they don't fit after `left`, one cap has them all, cut short.
fn key_caps(p: &Paint, t: &Theme, keys: &[String], left: f32, right: f32, cy: f32, bad: bool) {
    const H: f32 = 20.0;
    const PAD: f32 = 5.0;
    const GAP: f32 = 3.0;
    // The unavailable state has an outline as well as the explanatory status below the rows.
    let (ink, a) = if bad { (t.bad, 0.04) } else { (t.text, 0.08) };
    let cap = |s: &str, x: f32, w: f32| {
        let r = rect(x, cy - H / 2.0, w, H);
        p.fill(r, R_SMALL, ink, if t.dark { 0.12 } else { a });
        if bad {
            p.outline(r, R_SMALL, t.muted, 1.0, 1.0);
        }
        p.text(s, Font::MenuSmall, r, ink, Align::Center, true);
    };
    // A letter's cap is as wide as it is high.
    let widths: Vec<f32> = keys.iter().map(|k| (p.g.measure(k, Font::MenuSmall, 200.0).0.ceil() + PAD * 2.0).max(H)).collect();
    let all = widths.iter().sum::<f32>() + GAP * (keys.len() - 1) as f32;
    if all > right - left {
        let name = keys.join("+");
        let w = (p.g.measure(&name, Font::MenuSmall, 400.0).0.ceil() + PAD * 2.0).min(right - left);
        return cap(&name, right - w, w);
    }
    let mut x = right - all;
    for (k, w) in keys.iter().zip(widths) {
        cap(k, x, w);
        x += w + GAP;
    }
}

/// The one hover fill, for rows and buttons on any surface, and its stronger one while pressed.
fn wash(p: &Paint, t: &Theme, r: D2D_RECT_F, held: bool) {
    let a = if t.dark { 0.07 } else { 0.06 };
    p.fill(r, R_CTRL, t.text, if held { a * 2.0 } else { a });
}

/// The square an icon button takes up, centred on (cx, cy).
fn icon_box(cx: f32, cy: f32) -> D2D_RECT_F {
    rect(cx - CTRL / 2.0, cy - CTRL / 2.0, CTRL, CTRL)
}

/// What floats above the rest (the volume pop-up and messages): a raised surface with an edge and
/// a soft shadow.
fn popup_background(t: &Theme) -> Rgb {
    if t.bg.0 == 0 { t.bg } else if t.dark { t.dock.mix(t.text, 0.05) } else { Rgb(0xFFFFFF) }
}

fn popover(p: &Paint, t: &Theme, r: D2D_RECT_F) {
    for s in 1..=4 {
        let s = s as f32 * 1.5;
        let shadow = D2D_RECT_F { left: r.left - s, top: r.top - s + 3.0, right: r.right + s, bottom: r.bottom + s + 3.0 };
        p.fill(shadow, R_POP + s, Rgb(0), if t.dark { 0.06 } else { 0.035 });
    }
    p.fill(r, R_POP, popup_background(t), 1.0);
    p.outline(r, R_POP, t.edge.mix(t.text, 0.06), 1.0, 1.0);
}

/// The exact 32×18 switch with 3px padding and a 12px knob.
fn switch(p: &Paint, t: &Theme, right: f32, cy: f32, on: f32) {
    let r=rect(right-32.0,cy-9.0,32.0,18.0);
    let off=if t.dark {Rgb(0x3D3A38)} else {t.track};
    let knob=if t.dark {Rgb(0xC7C5C1)} else {Rgb(0x77736E)};
    p.fill(r,9.0,off.mix(t.text,on),1.0);
    p.circle(r.left+9.0+14.0*on,cy,6.0,knob.mix(t.bg,on),1.0);
}

fn selection(t:&Theme)->Rgb {
    if t.dark {Rgb(0x2B2927)} else {Rgb(0xE3E0DD)}
}
fn secondary(t:&Theme)->Rgb {
    if t.dark {Rgb(0xB9B7B3)} else {t.muted}
}

fn clip_rect(r: D2D_RECT_F, c: D2D_RECT_F) -> D2D_RECT_F {
    D2D_RECT_F { left: r.left, right: r.right, top: r.top.max(c.top), bottom: r.bottom.min(c.bottom) }
}

fn thousands(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// m:ss, or h:mm:ss for an hour or more.
fn sleep_countdown(at:Instant,now:Instant)->String{
    let d=at.saturating_duration_since(now);
    let seconds=d.as_secs()+u64::from(d.subsec_nanos()!=0);
    clock(seconds as f64*1000.0)
}

pub fn clock(ms: f64) -> String {
    let s = (ms.max(0.0) / 1000.0).floor() as u64;
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, (s / 60) % 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}

#[cfg(test)]
mod sleep_tests {
    use super::*;
    #[test]
    fn liked_pages_wait_for_demand_and_large_scans_need_consent(){
        let mut ui=Ui::new(0.5,Flags::default(),false);
        ui.playlists=Some(vec![Playlist{id:"liked".into(),count:1000,own:true,..Default::default()}]);
        assert!(ui.large_search());
        assert!(ui.next_unread().is_none());
        ui.tracks.insert("liked".into(),Tracks{more:true,readable:true,items:vec![Track::default();50],..Default::default()});
        ui.list_height=200.0;
        ui.view=View::Playlist(0);
        assert!(!ui.needs_liked_page());
        ui.scroll=46.0*SONG_ROW;
        assert!(ui.needs_liked_page());
        ui.tracks.get_mut("liked").unwrap().loading=true;
        assert!(!ui.needs_liked_page());
        ui.view=View::Main;
        assert!(!ui.needs_liked_page());
    }

    #[test]
    fn playback_clock_updates_are_not_content_changes() {
        let a = Playing::default();
        let mut b = a.clone();
        b.pos_ms = 5000.0;
        b.at += std::time::Duration::from_secs(1);
        assert!(a.same_content(&b));
        b.paused = false;
        assert!(!a.same_content(&b));
    }

    #[test]
    fn recent_art_reuses_and_enforces_pixel_and_entry_limits() {
        let mut ui = Ui::new(0.5, Flags::default(), false);
        let url = "https://i.scdn.co/image/recent";
        ui.request_cover_priority(url, 196, true);
        let img = ui.images.get_mut(url).unwrap();
        img.size = 196;
        img.px = vec![0;196 * 196 * 4];
        ui.want.clear();
        ui.tidy_art("", false);
        assert!(!ui.images.contains_key(url));
        ui.request_cover_priority(url, 196, true);
        assert!(ui.want.is_empty());
        assert_eq!(ui.images[url].size, 196);
        for i in 0..30 {
            ui.recent_art.keep(format!("https://i.scdn.co/image/{i}"), Img { size:128, px:vec![0;128*128*4], last_used:i, ..Default::default() });
            assert!(ui.recent_art.bytes <= RECENT_ART_BYTES);
            assert!(ui.recent_art.items.len() <= RECENT_ART_COUNT);
        }
        assert!(!ui.recent_art.items.contains_key("https://i.scdn.co/image/0"));
        assert!(ui.recent_art.items.contains_key("https://i.scdn.co/image/29"));
        ui.clear_art();
        assert!(ui.images.is_empty() && ui.recent_art.items.is_empty());
    }

    #[test]
    fn artwork_keeps_hd_across_playback_updates_and_resets_on_new_track() {
        use crate::covers::Quality;
        let low = "https://i.scdn.co/image/low";
        let high = "https://i.scdn.co/image/high";
        let mut now = Playing::default();
        assert!(now.offer_art(low.into(), Quality::playback(64), false));
        assert!(now.art_quality.needs_lookup(196));
        assert!(now.offer_art(high.into(), Quality::metadata(640), true));
        assert_eq!(now.art_fallback, low);
        assert!(!now.offer_art(low.into(), Quality::playback(64), false));
        assert!(!now.offer_art(low.into(), Quality::playback(0), true));
        assert!(!now.offer_art(low.into(), Quality::default(), true));
        assert!(!now.offer_art(String::new(), Quality::playback(640), true));
        assert_eq!(now.img, high);
        assert!(!now.art_quality.needs_lookup(392));
        now.reset_art();
        assert!(now.art_fallback.is_empty());
        assert!(now.offer_art(low.into(), Quality::playback(64), false));
        assert_eq!(now.img, low);
    }

    #[test]
    fn failed_upgrade_retries_once_without_discarding_thumbnail() {
        let mut ui = Ui::new(0.5, Flags::default(), false);
        let url = "https://i.scdn.co/image/test";
        ui.request_cover_priority(url, 40, true);
        let image = ui.images.get_mut(url).unwrap();
        image.size = 40;
        image.px = vec![255; 40 * 40 * 4];
        ui.request_cover_priority(url, 60, true);
        assert_eq!(ui.want.len(), 2);
        ui.images.get_mut(url).unwrap().failed = Some(Instant::now() - COVER_RETRY);
        ui.request_cover_priority(url, 40, true);
        assert_eq!(ui.want.len(), 2);
        ui.request_cover_priority(url, 60, true);
        assert_eq!(ui.want.len(), 3);
        let image = ui.images.get_mut(url).unwrap();
        assert_eq!(image.size, 40);
        assert_eq!(image.px.len(), 40 * 40 * 4);
        assert_eq!(image.attempts, 2);
        image.failed = Some(Instant::now() - COVER_RETRY);
        ui.request_cover_priority(url, 60, true);
        assert_eq!(ui.want.len(), 3);
    }

    #[test]
    fn current_art_upgrades_once_at_double_scale() {
        let mut ui = Ui::new(0.5, Flags::default(), false);
        let url = "https://i.scdn.co/image/test";
        ui.request_cover_priority(url, 40, true);
        ui.now.img = url.to_owned();
        ui.request_cover(url, 368);
        ui.request_cover(url, 368);
        assert_eq!(ui.want.len(), 2);
        assert_eq!(ui.want[1].1, 368);
        ui.request_cover("https://i.scdn.co/image/row", 368);
        assert_eq!(ui.want[2].1, 256);
    }

    #[test]
    fn popup_palette_and_motion() {
        assert_eq!(popup_background(&Theme::amoled().menu()).0, 0);
        assert_ne!(popup_background(&Theme::new(true).menu()).0, 0);
        assert_eq!(popup_background(&Theme::new(false).menu()).0, 0xFFFFFF);
        let mut ui = Ui::new(0.5, Flags::default(), false);
        let now = Instant::now();
        ui.vol_open = true;
        ui.volume = 1.0;
        ui.motion_step(now, true);
        let mid = now + std::time::Duration::from_millis(60);
        ui.motion_step(mid, true);
        assert!(ui.volume_fade.value() > 0.0 && ui.volume_fade.value() < 1.0);
        assert!(ui.volume_level.value() > 0.5 && ui.volume_level.value() < 1.0);
        ui.vol_open = false;
        ui.sleep_open = true;
        ui.motion_step(mid, false);
        assert_eq!(ui.volume_fade.value(), 0.0);
        assert_eq!(ui.sleep_fade.value(), 1.0);
    }

    #[test]
    fn countdown_rounds_up_and_never_underflows(){
        use std::time::Duration;
        let now=Instant::now();
        let at=now+Duration::from_secs(90*60);
        assert_eq!(sleep_countdown(at,now),"1:30:00");
        assert_eq!(sleep_countdown(at,at-Duration::from_millis(1)),"0:01");
        assert_eq!(sleep_countdown(at,at),"0:00");
        assert_eq!(sleep_countdown(at,at+Duration::from_secs(1)),"0:00");
    }
}
