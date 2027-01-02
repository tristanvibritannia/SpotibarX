//! SpotibarX: a tray app that plays your Spotify playlists. Click the icon for the flyout: your playlists, with the
//! player docked below. Spotify Soloist handles audio playback.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod access;
mod auth;
mod band;
mod browse;
mod encoding;
mod engine;
mod soloist;
mod soloist_process;
mod transport;
mod update;
mod lyrics;
mod spotify;
mod library_cache;
mod covers;
mod socket;
mod field;
mod gfx;
mod glass;
mod install;
mod json;
mod keys;
mod motion;
mod panel;
#[cfg(test)]
mod perf_tests;
#[cfg(debug_assertions)]
mod preview;
mod shortcuts;
mod store;

use std::cell::RefCell;
use std::collections::{hash_map::RandomState,VecDeque};
use std::hash::BuildHasher;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use windows::core::{w, PCSTR, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct2D::Common::{D2D1_COLOR_F, D2D_SIZE_U};
use windows::Win32::Graphics::Direct2D::{ID2D1HwndRenderTarget, ID2D1RenderTarget};
use windows::Win32::Graphics::Dwm::{DwmFlush, DwmSetWindowAttribute, DWMWINDOWATTRIBUTE};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::Input::Ime::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

use gfx::{Gfx, Paint, Surface, Theme};
use windows_numerics::Matrix3x2;
use json::Value;
use panel::{Act, Found, Playlist, Section, Status, Track, Tracks, Ui, View};

const WM_TRAY: u32 = WM_APP + 1;
const WM_ENGINE: u32 = WM_APP + 2;
const WM_AUTH: u32 = WM_APP + 3;
const WM_SHOW: u32 = WM_APP + 4;
/// A media key, from the keyboard hook (wParam: the virtual-key code).
const WM_MEDIAKEY: u32 = WM_APP + 5;
/// The taskbar widget's lookup of the taskbar's buttons finished (band.rs).
pub const WM_BUTTONS: u32 = WM_APP + 6;
/// Quit, asked for while the app's state is in use (Settings' Quit button).
const WM_QUIT_APP: u32 = WM_APP + 7;
/// To the flyout, debug builds only: the colour it draws at a pixel (x and y in lParam), after
/// drawing afresh when wParam is 1.
#[cfg(debug_assertions)]
const WM_COLOUR: u32 = WM_APP + 11;
#[cfg(debug_assertions)]
const WM_DRAW_COUNT: u32 = WM_APP + 17;
const WM_FRAME: u32 = WM_APP + 14;
const WM_LYRICS: u32 = WM_APP + 15;
const WM_UPDATE: u32 = WM_APP + 16;
const NIN_KEYSELECT: u32 = NIN_SELECT | 1;
const WM_MOUSELEAVE: u32 = 0x02A3;

/// Repaints the progress while the flyout is open and music plays.
const T_TICK: usize = 1;
const T_TOAST: usize = 2;
const T_FADE: usize = 3;
/// Starts the player again after its browser process ended.
const T_RESTART: usize = 4;
/// Moves the taskbar widget's progress line while music plays.
const T_BAND: usize = 6;
/// Places the taskbar widget again shortly after an app window opened or closed (the taskbar's
/// buttons move then).
const T_RELAYOUT: usize = 7;
/// A cheap check, while the widget shows, for other windows in the taskbar moving.
const T_WATCH: usize = 8;
/// Sends one jump for a burst of skips, once the presses stop.
const T_SKIP: usize = 9;
/// Searches once the typing pauses.
const T_SEARCH: usize = 10;
/// Blinks the search box's caret.
const T_CARET: usize = 11;
/// One delayed retry after a failed visible cover request. Never a repeating poll.
const T_ART_RETRY: usize = 12;
const T_LYRICS: usize = 13;
const T_CACHE_REFRESH: usize = 14;
/// One deadline on the main window, independent of whether the flyout is open.
const T_SLEEP: usize = 15;
const T_WHEEL_VOLUME: usize = 16;

/// How long typing pauses before SpotibarX asks Spotify.
const SEARCH_PAUSE: u32 = 350;

/// How long a change shown ahead of Spotify outlasts Spotify's states that disagree with it.
const AHEAD_FOR: Duration = Duration::from_secs(3);
/// How long the taskbar widget may take to find its place before the tray icon stands in.
const BAND_GRACE: Duration = Duration::from_secs(5);
/// A player that ran this long before its browser process ended had not been crashing in a loop.
const ENGINE_STABLE: Duration = Duration::from_secs(60);

const MAIN_CLASS: PCWSTR = w!("SpotibarXMain");
const PANEL_CLASS: PCWSTR = w!("SpotibarXPanel");
const HOST_CLASS: PCWSTR = w!("SpotibarXHost");
/// The taskbar widget's art is fetched at the docked player's size, so both share one copy.
const COVER_DIP: f32 = 40.0;
/// How many covers are kept while scrolling Liked Songs before those out of view are freed.
const COVERS_KEPT: usize = 64;

const FADE_S: f32 = 0.22;
const CLOSE_S: f32 = 0.12;
const LIFT: f32 = 18.0;

/// What the flyout and widget show ahead of Spotify: a song, shuffle or repeat just asked for.
/// Spotify's states that disagree are passed over until one agrees or the guess is AHEAD_FOR
/// old; the page sends the real state again when a command fails.
#[derive(Default)]
struct Ahead {
    uri: Option<String>,
    shuffle: Option<bool>,
    repeat: Option<u8>,
    at: Option<Instant>,
}

impl Ahead {
    fn touch(&mut self) {
        self.at = Some(Instant::now());
    }
}

/// A song of a playlist and its place there.
struct Jump {
    ctx: String,
    at: usize,
    track: Track,
}

/// What the flyout is drawn on.
enum Canvas {
    Window(ID2D1HwndRenderTarget),
    /// Per-pixel opacity for smooth edges in both plain and glass themes.
    Layered(Surface),
}

struct App {
    main: HWND,
    panel: HWND,
    gfx: Gfx,
    canvas: Option<Canvas>,
    /// The flyout's window uses per-pixel opacity rather than whole-window opacity.
    glass: bool,
    /// The glass flyout's shadow: a window of its own under the flyout, which clicks pass through, and
    /// what it shows.
    shadow: Option<(HWND, Option<Surface>)>,
    theme: Theme,
    taskbar_light: bool,
    ui: Ui,
    /// The playlist played last, for the taskbar widget to start again when nothing plays.
    last: Option<store::LastPlayed>,
    /// At most one metadata fallback request per active track.
    cover_lookup: String,
    lyric_key: Option<lyrics::Key>,
    lyric_request: Option<std::sync::mpsc::Receiver<(lyrics::Key, lyrics::Result)>>,
    lyric_retry: Option<Instant>,
    icon: Option<HICON>,
    taskbar_created: u32,
    /// Shell notifications (app windows opening and closing), for the taskbar widget.
    shell_hook: u32,
    hidden_at: Instant,
    shown_at: Instant,
    anchor: POINT,
    /// The flyout's final place; while it fades in it rises the last few pixels into it.
    target: RECT,
    grow_up: bool,
    fading: bool,
    fade_from: f32,
    fade_to: f32,
    fade_value: f32,
    ui_moving: bool,
    frame_pending: bool,
    frame_generation: usize,
    frame_period: Duration,
    frame_clock: Option<motion::FrameClock>,
    tracking_leave: bool,
    playlists_at: Option<Instant>,
    library_loading: bool,
    /// True only while the new native setup is handing off to authorization and pairing.
    guided_setup: bool,
    // A bounded record of playlist snapshots superseded by acknowledged local additions.
    superseded: VecDeque<(String,String)>,
    restarts: u32,
    /// The tray icon is shown: only when the taskbar widget can't be (it is the way in).
    tray: bool,
    /// When the list last moved a frame of its glide.
    glide_at: Instant,
    /// When the last skip (next or previous) was pressed.
    skip_at: Instant,
    /// During a burst of skips: the jump to make once the presses stop.
    skip_to: Option<Jump>,
    ahead: Ahead,
    /// When the player page was last started.
    engine_at: Instant,
    /// When the taskbar widget was created.
    tip: String,
    /// Where the next flyout opens, when not at the tray icon (the taskbar widget).
    anchor_at: Option<POINT>,
    inst: HINSTANCE,
    /// The taskbar widget, while it is switched on.
    band: Option<band::Band>,
    band_timer: bool,
    tick_interval: Option<u32>,
    update_request: Option<std::sync::mpsc::Receiver<update::Outcome>>,
    update_manual: bool,
    update_notice: bool,
    /// A screen reader has asked for the flyout, so changes are announced to it.
    access_used: bool,
    /// Where Windows was last told the search box's caret is, in the flyout's pixels.
    caret: Option<POINT>,
    /// What screen readers were last told.
    access: access::Announcements,
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

fn with<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    APP.with(|c| c.try_borrow_mut().ok().and_then(|mut a| a.as_mut().map(f)))
}

/// A JSON string literal.
pub fn js(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 || c == '\u{2028}' || c == '\u{2029}' => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn debug_log(s: &str) {
    if cfg!(debug_assertions) {
        eprintln!("[spotibarx] {s}");
    }
}

// ---- Theme and tray ---------------------------------------------------------------------------

/// The flyout's theme from the Settings choices, and whether the taskbar is light (the widget
/// always matches the taskbar it sits on).
fn read_theme(flags: &panel::Flags) -> (Theme, bool) {
    (Theme::for_choice(flags.theme), store::taskbar_light())
}

/// Applies a change of theme (from Settings or from Windows) to the flyout and widget.
fn apply_theme(app: &mut App) {
    let (t, light) = read_theme(&app.ui.flags);
    let glyph = light != app.taskbar_light;
    app.theme = t;
    app.taskbar_light = light;
    app.ui.frosted = !store::transparency_on();
    apply_dwm(app.panel, &app.theme, app.glass);
    if panel_visible(app) && app.ui.sheet.is_some() != (app.ui.flags.glass && app.ui.flags.theme != 3) { remake(app); }
    if glyph && app.tray {
        update_tray(app, false, true);
    }
    invalidate(app.panel);
    sync_band(app);
}

/// The corners and edge Windows gives the flyout; glass has its own.
fn apply_dwm(hwnd: HWND, t: &Theme, _glass: bool) {
    unsafe {
        let corner: u32 = 1; // exact custom panel radius, not DWMWCP_ROUNDSMALL
        let _ = DwmSetWindowAttribute(hwnd, DWMWINDOWATTRIBUTE(33), &corner as *const _ as _, 4);
        let dark: u32 = t.dark as u32;
        let _ = DwmSetWindowAttribute(hwnd, DWMWINDOWATTRIBUTE(20), &dark as *const _ as _, 4);
        let colorref: u32 = 0xFFFF_FFFE; // DWMWA_COLOR_NONE
        let _ = DwmSetWindowAttribute(hwnd, DWMWINDOWATTRIBUTE(34), &colorref as *const _ as _, 4);
    }
}

fn copy_wide(dst: &mut [u16], s: &str) {
    let v: Vec<u16> = s.encode_utf16().take(dst.len() - 1).collect();
    dst[..v.len()].copy_from_slice(&v);
    dst[v.len()] = 0;
}

fn nid(app: &App) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW { cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32, hWnd: app.main, uID: 1, ..Default::default() }
}

fn tray_tip(app: &App) -> String {
    let n = &app.ui.now;
    if n.active && !n.name.is_empty() {
        let s = if n.artists.is_empty() { n.name.clone() } else { format!("{} \u{00B7} {}", n.name, n.artists) };
        if s.encode_utf16().count() > 120 {
            let cut: String = s.chars().take(110).collect();
            format!("{cut}\u{2026}")
        } else {
            s
        }
    } else {
        "SpotibarX".to_string()
    }
}

/// Adds the icon, or refreshes its glyph and tooltip.
fn update_tray(app: &mut App, add: bool, redraw_glyph: bool) {
    if app.icon.is_none() || redraw_glyph {
        let size = unsafe { GetSystemMetricsForDpi(SM_CXSMICON, GetDpiForSystem()) };
        // The app icon (res\spotibarx.ico, resource 1), at the tray's size. A resource number goes in
        // the name's place (MAKEINTRESOURCE), so this pointer is never read.
        #[allow(clippy::manual_dangling_ptr)]
        let id = PCWSTR(1 as *const u16);
        let icon = unsafe { LoadImageW(Some(app.inst), id, IMAGE_ICON, size, size, LR_DEFAULTCOLOR) }
            .ok()
            .map(|h| HICON(h.0));
        if let Some(old) = std::mem::replace(&mut app.icon, icon) {
            unsafe {
                let _ = DestroyIcon(old);
            }
        }
    }
    app.tip = tray_tip(app);
    let mut n = nid(app);
    n.uFlags = NIF_ICON | NIF_TIP | NIF_MESSAGE | NIF_SHOWTIP;
    n.uCallbackMessage = WM_TRAY;
    n.hIcon = app.icon.unwrap_or_default();
    copy_wide(&mut n.szTip, &app.tip);
    unsafe {
        if add {
            let _ = Shell_NotifyIconW(NIM_ADD, &n);
            n.Anonymous.uVersion = NOTIFYICON_VERSION_4;
            let _ = Shell_NotifyIconW(NIM_SETVERSION, &n);
        } else {
            let _ = Shell_NotifyIconW(NIM_MODIFY, &n);
        }
    }
}

/// The tray icon is a fallback: shown only while the taskbar widget can't be, so the app can
/// always be opened.
fn set_tray(app: &mut App, on: bool) {
    if on == app.tray {
        return;
    }
    app.tray = on;
    if on {
        update_tray(app, true, true);
    } else {
        unsafe {
            let _ = Shell_NotifyIconW(NIM_DELETE, &nid(app));
        }
    }
}

fn refresh_tip(app: &mut App) {
    if app.tray && tray_tip(app) != app.tip {
        update_tray(app, false, false);
    }
}

// ---- The flyout -------------------------------------------------------------------------------

fn scale_of(hwnd: HWND) -> f32 {
    let dpi = unsafe { GetDpiForWindow(hwnd) };
    if dpi == 0 { 1.0 } else { dpi as f32 / 96.0 }
}

pub fn panel_scale(hwnd: HWND) -> f32 {
    let mut client = RECT::default();
    if unsafe { GetClientRect(hwnd, &mut client) }.is_ok() && client.right > 0 {
        scale_of(hwnd).min(client.right as f32 / panel::WIDTH).min(client.bottom.max(1) as f32 / panel::HEIGHT)
    } else {
        scale_of(hwnd)
    }
}

fn flyout_rect(work: RECT, point: POINT, scale: f32, content_height: f32) -> (RECT, f32) {
    let avail_w = (work.right - work.left).max(1);
    let avail_h = (work.bottom - work.top).max(1);
    let margin = ((12.0 * scale) as i32).min((avail_w.min(avail_h) - 1) / 2);
    // Fit both axes at once—never crop the split player or settings on a short work area.
    let scale = scale.min((avail_w - margin * 2) as f32 / panel::WIDTH)
        .min((avail_h - margin * 2) as f32 / content_height);
    let w = ((panel::WIDTH * scale).round() as i32).clamp(1, avail_w - margin * 2);
    let h = ((content_height * scale).round() as i32).clamp(1, avail_h - margin * 2);
    let left = work.left + margin;
    let right = work.left + avail_w - w - margin;
    let top = work.top + margin;
    let bottom = work.top + avail_h - h - margin;
    let x = if point.x >= work.right { right } else if point.x <= work.left { left } else { (point.x - w / 2).clamp(left, right) };
    let y = if point.y >= work.bottom { bottom } else if point.y <= work.top { top } else { (point.y - h / 2).clamp(top, bottom) };
    (RECT { left: x, top: y, right: x + w, bottom: y + h }, scale)
}

fn panel_visible(app: &App) -> bool {
    unsafe { IsWindowVisible(app.panel).as_bool() }
}

fn invalidate(hwnd: HWND) {
    unsafe {
        let _ = InvalidateRect(Some(hwnd), None, false);
    }
}

static MOTION: AtomicBool = AtomicBool::new(true);

fn animations_on() -> bool {
    MOTION.load(Ordering::Relaxed)
}

fn motion_preference() -> bool {
    match store::get_u32("MotionEffects", u32::MAX) {
        0 => false,
        1 => true,
        _ => windows_animations_on(),
    }
}

fn windows_animations_on() -> bool {
    // The tests can't turn Windows' own setting on: it is the user's.
    #[cfg(debug_assertions)]
    if let Some(value) = std::env::var_os("SPOTIBARX_ANIMATIONS") {
        return value != "0";
    }
    let mut on = windows::core::BOOL(1);
    unsafe {
        let _ = SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, Some(&mut on as *mut windows::core::BOOL as *mut _),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0));
    }
    on.as_bool()
}

/// Sizes, places and shows the flyout by its anchor (the widget, or the fallback tray icon).
fn panel_region(hwnd: HWND, glass: bool, w: i32, h: i32, scale: f32) {
    unsafe {
        if glass {
            let _ = SetWindowRgn(hwnd, None, false);
        } else {
            let d = (2.0 * panel::R_SHEET * scale).round() as i32;
            let region = CreateRoundRectRgn(0, 0, w+1, h+1, d.max(1), d.max(1));
            if !region.is_invalid() && SetWindowRgn(hwnd, Some(region), false) == 0 {
                let _ = DeleteObject(HGDIOBJ(region.0));
            }
        }
    }
}

fn place_panel(app: &mut App) {
    unsafe {
        let mon = MonitorFromPoint(app.anchor, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        if !GetMonitorInfoW(mon, &mut info).as_bool() {
            return;
        }
        // Read the refresh rate of the same monitor that contains the taskbar anchor.
        app.frame_period = display_period(mon);
        let (mut dx, mut dy) = (96, 96);
        let scale = if GetDpiForMonitor(mon, MDT_EFFECTIVE_DPI, &mut dx, &mut dy).is_ok() { dx as f32 / 96.0 } else { scale_of(app.panel) };
        let (r, layout_scale) = flyout_rect(info.rcWork, app.anchor, scale, panel::HEIGHT);
        app.target = r;
        app.grow_up = app.anchor.y > (info.rcWork.top + info.rcWork.bottom) / 2;
        app.ui.viewport = panel::HEIGHT;
        app.ui.scale = layout_scale;
        app.ui.scroll_to(app.ui.scroll);
        let already_visible = panel_visible(app);
        app.fading = !already_visible && animations_on();
        app.fade_to = 1.0;
        app.fade_from = if app.fading { 0.0 } else { 1.0 };
        app.fade_value = app.fade_from;
        app.ui.glow = 0.0;
        app.ui.sheet = look_behind(app, r, layout_scale);
        if app.ui.sheet.is_none() { hide_shadow(app); }
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        // Pre-render before starting the animation clock. Moving across DPI boundaries can
        // generate a suggested Windows size, so establish the intended dimensions twice.
        for _ in 0..2 {
            let _ = SetWindowPos(app.panel, Some(HWND_TOPMOST), r.left, r.top, w, h, SWP_NOACTIVATE);
        }
        app.canvas = None;
        draw(app);
        if app.canvas.is_none() {
            // Retry a lost render target once before showing.
            draw(app);
        }
        app.shown_at = Instant::now();
        let _ = SetWindowPos(app.panel, Some(HWND_TOPMOST), r.left, r.top, w, h, SWP_SHOWWINDOW);
        // The first frame is already drawn; wait for the next compositor frame rather
        // than immediately redrawing it at almost exactly the same opacity.
    }
}

fn show_panel(app: &mut App) {
    close_lyrics(app);
    app.ui.clear_queue();
    app.gfx.cache_layouts(true);
    stop_recording(app);
    end_search(app); // it can be asked to show while it is open on the search
    app.ui.view = View::Main;
    app.ui.vol_open = false;
    app.ui.sleep_open = false;
    app.ui.theme_open = false;
    app.ui.scroll_to(0.0);
    app.ui.main_scroll = 0.0;
    app.ui.hover = None;
    app.ui.pressed = None;
    app.ui.focus = None;
    app.ui.keyboard = false;
    app.ui.drag = None;
    app.ui.flags.startup = store::starts_with_windows();
    app.ui.reset_motion();
    unsafe {
        let ident = NOTIFYICONIDENTIFIER { cbSize: std::mem::size_of::<NOTIFYICONIDENTIFIER>() as u32, hWnd: app.main, uID: 1, ..Default::default() };
        let icon = Shell_NotifyIconGetRect(&ident).map(|r| POINT { x: (r.left + r.right) / 2, y: (r.top + r.bottom) / 2 });
        app.anchor = app.anchor_at.take().map(Ok).unwrap_or(icon).unwrap_or_else(|_| {
            let mut point = POINT::default();
            let _ = GetCursorPos(&mut point);
            point
        });
        place_panel(app);
        start_fade(app);
        let _ = SetForegroundWindow(app.panel);
        let _ = SetFocus(Some(app.panel));
        show_shadow(app);
    }
    // Playlists change rarely; check again when the flyout opens after a while.
    if app.ui.signed_in() && app.playlists_at.is_none_or(|t| t.elapsed() > Duration::from_secs(library_cache::FRESH_FOR)) {
        request_library(app, false);
    }
    know_songs(app);
    lookup_playing_track(app);
    sync_tick(app);
    schedule_cache_refresh(app);
    check_update(app, false);
    if std::mem::take(&mut app.update_notice) && matches!(app.ui.update, update::State::Available(_)) {
        toast(app, "A new SpotibarX version is available in Settings.");
    }
    invalidate(app.panel);
}

/// A single refresh at a time. Never queue another request before Spotify's Retry-After.
fn request_library(app: &mut App, force: bool) {
    if app.library_loading || app.ui.playlists_retry_at.is_some_and(|at| at > Instant::now()) {return}
    if engine::try_send(format!(r#"{{"t":"playlists","force":{force}}}"#)) {
        app.library_loading = true;
        app.playlists_at = Some(Instant::now());
        app.ui.playlists_retry_at = None;
        if force { app.ui.playlists_msg = None; }
    } else if force {
        app.ui.playlists_msg = Some("Couldn’t load your playlists. Try again.".into());
        app.playlists_at = None;
    }
}

fn request_recent(app:&mut App,force:bool){
    if app.ui.recent.loading || (!force && app.ui.recent_at.is_some_and(|at|at.elapsed()<Duration::from_secs(60))){return}
    if engine::try_send(r#"{"t":"recent"}"#.into()){
        app.ui.recent.loading=true;
        app.ui.recent_at=Some(Instant::now());
    }else{
        app.ui.recent.msg=Some("Couldn’t load Recently Played. Try again.".into());
    }
}

fn request_queue(app:&mut App,force:bool){
    if app.ui.view!=View::Queue || !app.ui.signed_in() || !panel_visible(app) || app.fade_to==0.0 || app.ui.queue.loading{return}
    if !force{
        if app.ui.queue_matches_playback() || app.ahead.uri.is_some(){return}
        // Skips in a burst do not hammer the API. The next playback event may
        // refresh after the quiet interval; the user can explicitly refresh too.
        if app.ui.queue_at.is_some_and(|at|at.elapsed()<Duration::from_secs(10)){
            if app.ui.queue.msg.is_none(){app.ui.queue.msg=Some("Queue changed. Refresh to update.".into());}
            return
        }
    }
    let n=app.ui.queue_generation.wrapping_add(1);
    if engine::try_send(format!(r#"{{"t":"queue","n":{n}}}"#)){
        app.ui.queue_generation=n;
        app.ui.queue_at=Some(Instant::now());
        app.ui.remember_queue_playback();
        app.ui.queue.loading=true;
        app.ui.queue.msg=None;
    }else{
        app.ui.queue.msg=Some("Couldn’t load the queue. Try again.".into());
        app.ui.remember_queue_playback();
    }
}

/// A visible cached library gets one retry after a quiet interval (and never before Retry-After).
/// Hidden panels do not keep a cache polling timer alive.
fn schedule_cache_refresh(app: &App) {
    unsafe {
        let _ = KillTimer(Some(app.panel), T_CACHE_REFRESH);
        if !panel_visible(app) || app.fade_to == 0.0 || !app.ui.signed_in() { return; }
        let library = app.ui.playlists_retry_at.is_none() && !app.library_loading && app.ui.playlists_msg.as_ref().is_some_and(|m|m.ends_with(" · Saved copy"));
        let list = if let View::Playlist(i)=app.ui.view {
            app.ui.playlist(i).and_then(|p|app.ui.tracks.get(&p.id)).is_some_and(|t|
                !t.loading && t.msg.as_ref().is_some_and(|m|m.starts_with("Saved copy")))
        } else {false};
        let recent=app.ui.view==View::Recent && !app.ui.recent.loading && app.ui.recent.msg.as_ref().is_some_and(|m|m.starts_with("Saved copy"));
        if !library && !list && !recent {return}
        let seconds=if library && !list && !recent {
            app.ui.playlists_retry_at.map_or(300,|at|at.saturating_duration_since(Instant::now()).as_secs().saturating_add(1).max(300))
        } else {300};
        let ms=seconds.saturating_mul(1000).min(2_147_483_647) as u32;
        SetTimer(Some(app.panel),T_CACHE_REFRESH,ms,None);
    }
}

fn hide_panel(app: &mut App) {
    close_lyrics(app);
    app.ui.clear_queue();
    app.fading = false;
    app.fade_value = 1.0;
    app.fade_to = 1.0;
    app.ui_moving = false;
    app.frame_pending = false;
    app.frame_generation = app.frame_generation.wrapping_add(1);
    app.frame_clock = None;
    app.gfx.cache_layouts(false);
    app.canvas = None; // released while hidden, and the picture of the screen with it
    app.ui.sheet = None;
    app.ui.drop_bitmaps();
    hide_shadow(app);
    app.ui.view = View::Main;
    stop_recording(app);
    end_search(app);
    app.ui.hover = None;
    app.ui.drag = None;
    app.ui.grab = None;
    app.ui.vol_open = false;
    app.ui.sleep_open = false;
    app.ui.theme_open = false;
    app.ui.reset_motion();
    unsafe {
        let _ = KillTimer(Some(app.panel), T_TICK);
        app.tick_interval = None;
        let _ = KillTimer(Some(app.panel), T_CACHE_REFRESH);
        let _ = KillTimer(Some(app.panel), T_FADE);
        // Only its own: the taskbar widget may hold the mouse, for the drag that closed this.
        if GetCapture() == app.panel {
            let _ = ReleaseCapture();
        }
        let _ = ShowWindow(app.panel, SW_HIDE);
    }
    tidy_art(app);
    app.hidden_at = Instant::now();
    save_volume(app);
}

/// Monitor-specific fallback pacing if the compositor cannot provide a vertical-blank wait.
fn display_period(mon: HMONITOR) -> Duration {
    unsafe {
        let mut info = MONITORINFOEXW::default();
        info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
        let mut mode = DEVMODEW { dmSize: std::mem::size_of::<DEVMODEW>() as u16, ..Default::default() };
        let hz = if GetMonitorInfoW(mon, &mut info.monitorInfo).as_bool()
            && EnumDisplaySettingsW(PCWSTR(info.szDevice.as_ptr()), ENUM_CURRENT_SETTINGS, &mut mode).as_bool()
            && (24..=500).contains(&mode.dmDisplayFrequency) { mode.dmDisplayFrequency } else { 60 };
        Duration::from_secs_f64(1.0 / f64::from(hz))
    }
}

fn start_fade(app: &mut App) {
    if !panel_visible(app) || (!app.fading && !app.ui_moving) || app.frame_pending { return; }
    if app.frame_clock.is_none() {
        app.frame_clock = motion::FrameClock::new(app.panel.0 as usize, WM_FRAME, app.frame_generation);
    }
    app.frame_pending = app.frame_clock.as_ref().is_some_and(|clock| clock.request(app.frame_period));
    if !app.frame_pending {
        // Fail-safe if the native worker could not be created: one timer, killed on delivery.
        unsafe { app.frame_pending = SetTimer(Some(app.panel), T_FADE, app.frame_period.as_millis().max(1) as u32, None) != 0; }
    }
}

fn animation_frame(app: &mut App) {
    app.frame_pending = false;
    if !panel_visible(app) { return; }
    if app.fading { fade_step(app); }
    else if app.ui_moving { draw(app); }
}

/// The displayed animation value, shared by painting and input geometry.
fn opening(app: &App) -> (u8, i32) {
    let p = app.fade_value.clamp(0.0, 1.0);
    let lift = ((LIFT * (1.0 - p) - 7.0 * (std::f32::consts::PI * p).sin() * p * p) * app.ui.scale).round() as i32;
    ((p * 255.0).round() as u8, if app.grow_up { lift } else { -lift })
}

fn popup_transform(app: &App) -> (f32, f32, f32) {
    let zoom = if app.ui.sheet.is_none() && matches!(&app.canvas, Some(Canvas::Layered(_))) {
        0.94 + 0.06 * app.fade_value
    } else { 1.0 };
    let x = panel::WIDTH * (1.0 - zoom) * 0.5;
    let y = panel::HEIGHT * (1.0 - zoom) * if app.grow_up { 1.0 } else { 0.0 };
    (zoom, x, y)
}

fn popup_point(app: &App, x: f32, y: f32) -> (f32, f32) {
    let (zoom, dx, dy) = popup_transform(app);
    ((x - dx) / zoom, (y - dy) / zoom)
}

fn popup_screen_point(app: &App, x: f32, y: f32) -> (f32, f32) {
    let (zoom, dx, dy) = popup_transform(app);
    (x * zoom + dx, y * zoom + dy)
}

fn retarget_fade(app: &mut App, target: f32) {
    app.fade_from = app.fade_value;
    app.fade_to = target;
    if target != 0.0 { sync_lyrics(app); }
    app.shown_at = Instant::now();
    app.fading = animations_on() && app.fade_from != target;
    if !app.fading { app.fade_value = target; }
    start_fade(app);
    fade_step(app);
}

fn close_panel(app: &mut App) {
    if app.ui.view == View::Lyrics { unsafe { let _ = KillTimer(Some(app.panel), T_LYRICS); } }
    if !animations_on() || app.canvas.is_none() {
        hide_panel(app);
    } else if app.fade_to != 0.0 {
        retarget_fade(app, 0.0);
    }
}

/// One event-driven step. Reversing uses the last displayed value, not a new jump.
fn fade_step(app: &mut App) {
    if app.fading {
        let t = (app.shown_at.elapsed().as_secs_f32() / if app.fade_to == 0.0 { CLOSE_S } else { FADE_S }).min(1.0);
        let eased = 1.0 - (1.0 - t).powi(3);
        app.fade_value = app.fade_from + (app.fade_to - app.fade_from) * eased;
        if t >= 1.0 || !animations_on() {
            app.fade_value = app.fade_to;
            app.fading = false;
        }
    }
    if !app.fading && app.fade_to == 0.0 {
        hide_panel(app);
        return;
    }
    let (alpha, dy) = opening(app);
    let r = app.target;
    if matches!(&app.canvas, Some(Canvas::Layered(_))) {
        // Glass keeps its desktop aligned and has no scale transform. Reuse the
        // completed surface while only its opacity and position are changing.
        if app.ui.sheet.is_some() && !app.ui_moving {
            #[cfg(debug_assertions)]
            let frame_start = Instant::now();
            if let Some(Canvas::Layered(s)) = &app.canvas {
                s.show(app.panel, Some(POINT { x: r.left, y: r.top + dy }), alpha);
            }
            #[cfg(debug_assertions)]
            preview::record_frame(frame_start, app.fade_value, app.ui.screen_offset(), app.ui.scroll, app.ui.motion_probe());
        } else {
            draw(app);
        }
        show_shadow(app);
    } else {
        unsafe {
            let _ = SetLayeredWindowAttributes(app.panel, COLORREF(0), alpha, LWA_ALPHA);
            let _ = SetWindowPos(app.panel, None, r.left, r.top + dy, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
        }
    }
    start_fade(app);
}

/// Sets the flyout's window up for glass, or back. Windows won't take pixels with their own opacity
/// from a window that was given one for the whole of it, until it stops being layered.
fn dress(app: &mut App, glass: bool) {
    if app.glass == glass {
        return;
    }
    app.glass = glass;
    let layered = WS_EX_LAYERED.0 as isize;
    unsafe {
        let style = GetWindowLongPtrW(app.panel, GWL_EXSTYLE);
        SetWindowLongPtrW(app.panel, GWL_EXSTYLE, style & !layered);
        SetWindowLongPtrW(app.panel, GWL_EXSTYLE, style | layered);
        if !glass {
            let _ = SetLayeredWindowAttributes(app.panel, COLORREF(0), opening(app).0, LWA_ALPHA);
            hide_shadow(app);
        }
    }
    apply_dwm(app.panel, &app.theme, glass);
}

/// The glass for a flyout at `r`, if it is to be made of it. A flyout already showing is made clear
/// first, or it would be in the picture of what is behind it.
fn look_behind(app: &mut App, r: RECT, scale: f32) -> Option<glass::Sheet> {
    if !app.ui.flags.glass || app.ui.flags.theme == 3 {
        return None;
    }
    if panel_visible(app) {
        unsafe {
            match &app.canvas {
                Some(Canvas::Layered(s)) => s.show(app.panel, None, 0),
                _ => _ = SetLayeredWindowAttributes(app.panel, COLORREF(0), 0, LWA_ALPHA),
            }
            hide_shadow(app);
            let _ = DwmFlush();
            let _ = DwmFlush();
        }
    }
    glass::Sheet::over(r, scale)
}

/// Glass was turned on or off in Settings, or the flyout changed size: makes the flyout again where it
/// is, fading in as when it opens.
fn remake(app: &mut App) {
    // Use the final anchor rectangle, not an intermediate animation position.
    app.ui.sheet = look_behind(app, app.target, panel_scale(app.panel));
    if app.ui.sheet.is_none() { hide_shadow(app); }
    app.canvas = None;
    draw(app);
    fade_step(app);
    invalidate(app.panel);
}

/// The glass flyout's shadow follows it, just beneath it.
fn show_shadow(app: &App) {
    let Some((hwnd, Some(s))) = &app.shadow else { return };
    if !panel_visible(app) {
        return;
    }
    let (alpha, dy) = opening(app);
    let m = glass::Sheet::around(app.ui.scale);
    s.show(*hwnd, Some(POINT { x: app.target.left - m, y: app.target.top - m + dy }), alpha);
    unsafe {
        let _ = SetWindowPos(*hwnd, Some(app.panel), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW);
    }
}

fn hide_shadow(app: &mut App) {
    if let Some((hwnd, surface)) = &mut app.shadow {
        *surface = None;
        unsafe {
            let _ = ShowWindow(*hwnd, SW_HIDE);
        }
    }
}

/// Gives the shadow new pixels, making its window the first time.
fn change_shadow(app: &mut App, w: i32, h: i32, px: &[[u8; 4]]) {
    if app.shadow.is_none() {
        let style = WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE;
        let made = unsafe { CreateWindowExW(style, HOST_CLASS, w!("SpotibarX shadow"), WS_POPUP, 0, 0, w, h, None, None, Some(app.inst), None) };
        app.shadow = made.ok().map(|hwnd| (hwnd, None));
    }
    let Some((_, surface)) = &mut app.shadow else { return };
    if surface.as_ref().is_none_or(|s| (s.w, s.h) != (w, h)) {
        *surface = Surface::new(&app.gfx, w, h);
    }
    if let Some(s) = surface {
        s.fill(px);
    }
    show_shadow(app);
}

/// Keeps the progress ticking only while it can be seen and is moving.
fn sync_tick(app: &mut App) {
    let progress = app.ui.view != View::Settings && app.ui.now.active && !app.ui.now.paused;
    let retry = app.ui.view != View::Settings && app.ui.playlists_retry_at.is_some_and(|t| t > Instant::now());
    let sleep = app.ui.view != View::Settings && app.ui.sleep_until.is_some();
    let desired = if panel_visible(app) {
        if progress || retry { Some(500) } else if sleep { Some(1000) } else { None }
    } else { None };
    if desired != app.tick_interval {
        unsafe {
            let _ = KillTimer(Some(app.panel), T_TICK);
            app.tick_interval = desired.filter(|&ms| SetTimer(Some(app.panel), T_TICK, ms, None) != 0);
        }
    }
}

#[cfg(test)]
#[test]
fn timer_bounds_are_inclusive(){
    let mut ui=Ui::new(0.6,panel::Flags::default(),false);
    adjust_minutes(&mut ui,-1000);
    assert_eq!(ui.minutes,1);
    adjust_minutes(&mut ui,1000);
    assert_eq!(ui.minutes,720);
}

fn adjust_minutes(ui:&mut Ui,delta:i32){
    ui.minutes=(i32::from(ui.minutes)+delta).clamp(1,720) as u16;
}

fn cancel_sleep(app:&mut App){
    app.ui.sleep_track=None;
    app.ui.sleep_until=None;
    app.ui.sleep_open=false;
    unsafe {let _=KillTimer(Some(app.main),T_SLEEP);}
    sync_tick(app);
}

fn arm_sleep(app:&mut App,at:Instant)->bool{
    let remaining=at.saturating_duration_since(Instant::now());
    let delay=remaining.as_millis().saturating_add(1).clamp(1,u128::from(u32::MAX)) as u32;
    if unsafe {SetTimer(Some(app.main),T_SLEEP,delay,None)}==0{
        cancel_sleep(app);
        if panel_visible(app){toast(app,"Could not start sleep timer.");}
        return false
    }
    app.ui.sleep_until=Some(at);
    sync_tick(app);
    true
}

// Re-anchor only on player events, never by polling Spotify.
fn sync_song_timer(app:&mut App) {
    let Some(uri)=&app.ui.sleep_track else{return};
    let n=&app.ui.now;
    if !n.active || n.uri!=*uri {
        let playing=n.active && !n.paused;
        cancel_sleep(app);
        if playing && !engine::try_send(r#"{"t":"pause"}"#.into()) {
            toast(app,"Could not pause at song end.");
        }
        return;
    }
    if n.paused || n.dur_ms<=0.0 {
        unsafe {let _=KillTimer(Some(app.main),T_SLEEP);}
        app.ui.sleep_until=None;
        return;
    }
    let now=Instant::now();
    let left=(n.dur_ms-n.position(now)).ceil() as u64;
    if let Some(at)=now.checked_add(Duration::from_millis(left)){
        arm_sleep(app,at);
    }
}

fn sleep_elapsed(app:&mut App){
    let Some(at)=app.ui.sleep_until else{return};
    let now=Instant::now();
    // An early/stale timer message must not pause playback after a replacement.
    if now<at{arm_sleep(app,at);return}
    cancel_sleep(app);
    drop_jump(app);
    // Never toggle: if music is already paused, an explicit pause stays paused.
    let sent=app.ui.signed_in() && engine::ready() && engine::try_send(r#"{"t":"pause"}"#.into());
    if sent && app.ui.now.active && !app.ui.now.paused{
        let pos=app.ui.now.position(now);
        app.ui.now.pos_ms=pos;
        app.ui.now.at=now;
        app.ui.now.paused=true;
    }
    if !sent && panel_visible(app){toast(app,"Sleep timer ended, but the player could not be paused.");}
    now_changed(app);
}

/// What's playing changed: the flyout, the widget, the progress timers and the tray tooltip
/// all follow it.
fn now_changed(app: &mut App) {
    sync_song_timer(app);
    know_songs(app);
    lookup_playing_track(app);
    sync_lyrics(app);
    request_queue(app,false);
    refresh_tip(app);
    sync_tick(app);
    sync_band(app);
    invalidate(app.panel);
}

/// A clock correction does not change the song, library, taskbar layout or tray tooltip.
fn position_changed(app: &mut App, previous: f64) {
    sync_song_timer(app);
    sync_lyrics(app);
    let delta = (app.ui.now.position(Instant::now()) - previous).abs();
    let corrected = delta >= 500.0 || app.ui.now.paused && delta > 0.0;
    if corrected {
        if panel_visible(app) && app.ui.view != View::Settings { invalidate(app.panel); }
        if app.ui.flags.band_style(app.taskbar_light, app.ui.volume <= 0.001).progress { redraw_band(app); }
    }
}

fn close_lyrics(app: &mut App) {
    if let Some((view, scroll)) = app.ui.lyric_return.take() {
        let other_scroll = app.ui.scroll;
        app.ui.lyric_reset();
        if app.ui.view == View::Lyrics {
            app.ui.view = view;
            // The previous list's geometry is reconstructed on its next draw.
            app.ui.scroll = scroll;
            app.ui.look();
            app.ui.focus = Some(Act::LyricsView);
        } else { app.ui.scroll = other_scroll; }
        app.gfx.cache_layouts(panel_visible(app));
    }
    app.lyric_key = None;
    unsafe { let _ = KillTimer(Some(app.panel), T_LYRICS); }
}

fn lyrics_open(app: &App) -> bool {
    app.ui.flags.lyrics && app.ui.view == View::Lyrics && panel_visible(app) && app.fade_to != 0.0 && app.ui.library()
}

fn sync_lyrics(app: &mut App) {
    if app.ui.lyric_return.is_none() && app.lyric_key.is_none() { return; }
    unsafe { let _ = KillTimer(Some(app.panel), T_LYRICS); }
    if !lyrics_open(app) {
        if app.ui.lyric_return.is_some() && (app.ui.view != View::Lyrics || !app.ui.library()) { close_lyrics(app); }
        return;
    }
    let n = &app.ui.now;
    let key = (n.active && app.ahead.uri.is_none() && n.dur_ms.is_finite() && n.uri.len()<=512 &&
        [&n.name,&n.artists,&n.album_name].iter().all(|s|s.len()<=512)).then(|| lyrics::Key {
        uri: n.uri.clone(),title: n.name.clone(),artist: n.artists.clone(),album: n.album_name.clone(),duration: (n.dur_ms/1000.0).round() as u64
    }).filter(lyrics::Key::valid);
    let now = Instant::now();
    if app.lyric_key != key {
        app.ui.lyric_reset();
        app.gfx.cache_layouts(true);
        app.lyric_key = key.clone();
        if key.is_some() { app.ui.lyrics = lyrics::Result::Loading; }
    }
    if let Some(key) = key {
        if let Some(until) = app.lyric_retry.filter(|&t| t>now) {
            app.ui.lyrics = lyrics::Result::Limited(until);
        } else {
            if matches!(app.ui.lyrics,lyrics::Result::Limited(_)) { app.ui.lyrics = lyrics::Result::Loading; }
            if matches!(app.ui.lyrics,lyrics::Result::Loading) && app.lyric_request.is_none() {
                let (tx,rx) = std::sync::mpsc::channel();
                let hwnd = app.main.0 as usize;
                if std::thread::Builder::new().name("lyrics".into()).spawn(move || {
                    let result = lyrics::fetch(&key);
                    let _ = tx.send((key,result));
                    unsafe { let _ = PostMessageW(Some(HWND(hwnd as *mut _)),WM_LYRICS,WPARAM(0),LPARAM(0)); }
                }).is_ok() {
                    app.lyric_request = Some(rx);
                } else { app.ui.lyrics = lyrics::Result::Unavailable; }
            }
        }
    }
    if !app.ui.gliding() { app.glide_at = now; }
    app.ui.lyric_follow(now,false);
    if !app.ui.now.active || app.ui.now.paused { return; }
    let pos = app.ui.now.position(now);
    let next = app.ui.lyrics.next(pos).and_then(|ms|now.checked_add(Duration::from_secs_f64(((ms as f64-pos)/1000.0).max(0.001))));
    let deadline = [next,app.ui.lyric_manual,app.lyric_retry.filter(|&t|t>now)].into_iter().flatten().min();
    if let Some(at) = deadline {
        // A Windows timer is one-shot here (killed in its handler), never periodic polling.
        let delay = at.saturating_duration_since(now).as_nanos().div_ceil(1_000_000).clamp(1,0x7fff_ffff) as u32;
        unsafe { SetTimer(Some(app.panel),T_LYRICS,delay,None); }
    }
}

fn lyrics_ready(app: &mut App) {
    let Some(rx) = app.lyric_request.take() else { return; };
    if let Ok((key,result)) = rx.try_recv() {
        if let lyrics::Result::Limited(until) = &result {
            app.lyric_retry = Some(*until);
        }
        if lyrics_open(app) && app.lyric_key.as_ref() == Some(&key) {
            app.ui.lyrics = result;
            app.ui.lyric_layout(&app.gfx);
            app.ui.list_height = panel::HEIGHT-69.0;
            app.glide_at = Instant::now();
            app.ui.lyric_follow(app.glide_at,true);
        }
    } else if lyrics_open(app) { app.ui.lyrics = lyrics::Result::Unavailable; }
    sync_lyrics(app);
    invalidate(app.panel);
}

/// Resolve a missing cover or the original URI of a possible autoplay addition.
fn lookup_playing_track(app: &mut App) {
    let n=&app.ui.now;
    if n.active && n.uri != app.cover_lookup && n.uri.starts_with("spotify:track:") &&
        ((n.img.is_empty() && (panel_visible(app) || !n.paused && app.band.is_some() && app.ui.flags.band_style(app.taskbar_light, app.ui.volume <= 0.001).artwork)) || panel_visible(app) && (n.art_quality.needs_lookup((panel::COVER * app.ui.scale).ceil() as u64) || app.ui.add_to().is_some() || app.ui.view == View::Lyrics && n.album_name.is_empty())) &&
        engine::try_send(format!(r#"{{"t":"trackCover","uri":{}}}"#,js(&n.uri))) {
        app.cover_lookup.clone_from(&n.uri);
        app.ui.now.details_pending=true;
    }
}

/// Glides the list by `dy` (wheel and arrow keys) instead of jumping. The glide moves a step
/// each time the flyout is drawn and asks for the next frame until it arrives (see paint), so it
/// keeps to compositor pacing rather than a fixed UI-thread timer.
fn glide(app: &mut App, dy: f32) {
    if app.ui.view == View::Lyrics { app.ui.lyric_manual_scroll(Instant::now()); }
    if !app.ui.gliding() {
        app.glide_at = Instant::now();
    }
    app.ui.glide_by(dy);
    if !animations_on() {
        app.ui.glide_end();
    }
    invalidate(app.panel);
}

/// How far one wheel notch moves a list: Windows' "lines to scroll" setting (3 unless changed), a
/// row per line, and a whole list's height for its "one screen at a time" choice.
fn wheel_step(app: &App) -> f32 {
    let mut lines = 3u32;
    unsafe {
        let _ = SystemParametersInfoW(SPI_GETWHEELSCROLLLINES, 0, Some(&mut lines as *mut u32 as *mut _),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0));
    }
    if lines == u32::MAX { app.ui.list_height.max(panel::STEP) } else { panel::STEP * lines.clamp(1, 10) as f32 }
}

/// Hover follows the list as it moves under a still pointer.
fn hover_at_cursor(app: &mut App) {
    if app.ui.drag.is_some() {
        return;
    }
    let s = app.ui.scale.max(0.1);
    let mut p = POINT::default();
    unsafe {
        app.ui.hover = if GetCursorPos(&mut p).is_ok() && ScreenToClient(app.panel, &mut p).as_bool() {
            let (x, y) = popup_point(app, p.x as f32 / s, p.y as f32 / s);
            app.ui.hit(x, y)
        } else {
            None
        };
    }
}

/// Asks for a playlist's songs unless they are loaded or loading.
fn load_tracks(app: &mut App, i: usize) {
    let Some(pl) = app.ui.playlist(i).cloned() else { return };
    let stale = app.ui.tracks.get(&pl.id).is_none_or(|t| !t.loading && (t.msg.is_some() || t.ask || !t.readable && pl.own));
    if stale && engine::try_send(format!("{{\"t\":\"tracks\",\"id\":{}}}", js(&pl.id))) {
        app.ui.tracks.entry(pl.id.clone()).or_default().loading = true;
    }
}

/// While the flyout is open, loads the songs of the playlist playing (once), so it can tell a song
/// Spotify added after them. A list that failed to load is left for opening the playlist to retry.
fn know_songs(app: &mut App) {
    if !app.ui.now.ctx.is_empty() {
        app.ui.home = app.ui.now.ctx.clone();
    } else if app.ui.home.is_empty() {
        app.ui.home = app.last.as_ref().map(|l| l.uri.clone()).unwrap_or_default();
    }
    if !panel_visible(app) || app.fade_to == 0.0 || app.ui.now.paused || app.ui.picker.open || matches!(app.ui.view,View::Settings|View::Shortcuts) {
        return;
    }
    let Some(i) = app.ui.source() else { return };
    if app.ui.playlist(i).is_some_and(|p| p.id != "liked" && !app.ui.tracks.contains_key(&p.id)) {
        load_tracks(app, i);
    }
}

/// Shows a song as playing at once, before Spotify confirms it (that takes up to a second or
/// two while the audio loads). Spotify's next state replaces this guess.
fn show_playing(app: &mut App, ctx: &str, tr: &Track) {
    let now = &mut app.ui.now;
    if now.uri != tr.uri { app.cover_lookup.clear(); now.details_pending=false; now.reset_art(); }
    now.active = true;
    now.paused = false;
    now.pos_ms = 0.0;
    now.at = Instant::now();
    now.dur_ms = tr.ms as f64;
    now.name = tr.name.clone();
    now.artists = tr.artists.clone();
    now.album_name.clear();
    now.uri = tr.uri.clone();
    now.from.clear();
    now.ctx = ctx.to_string();
    let ready = app.ui.images.get(&now.img).is_some_and(|i| !i.px.is_empty());
    now.offer_art(tr.img.clone(), Default::default(), ready);
    tidy_art(app);
    app.ahead.uri = Some(tr.uri.clone());
    app.ahead.touch();
}

/// Frees the covers that nothing shows any more.
fn tidy_art(app: &mut App) {
    let last = app.last.as_ref().map_or("", |l| &l.img);
    let visible = panel_visible(app);
    app.ui.tidy_art(last, visible);
}

/// Next (`step` 1) or previous (-1). The first press goes straight to Spotify. Presses that
/// follow within a moment show each song at once but send nothing until they stop; then one
/// jump goes to the last song, so a burst costs Spotify one song load instead of one each.
fn skip(app: &mut App, step: isize) {
    let burst = app.skip_to.is_some() || app.skip_at.elapsed() < Duration::from_millis(400);
    app.skip_at = Instant::now();
    match neighbour(app, step) {
        Some(j) if burst => {
            show_playing(app, &j.ctx, &j.track);
            app.skip_to = Some(j);
            unsafe {
                SetTimer(Some(app.main), T_SKIP, 300, None);
            }
        }
        // The end of the playlist, mid-burst: stay on the last song shown.
        _ if app.skip_to.is_some() => unsafe {
            SetTimer(Some(app.main), T_SKIP, 300, None);
        },
        guess => {
            engine::send(if step > 0 { "{\"t\":\"next\"}" } else { "{\"t\":\"prev\"}" }.into());
            if let Some(j) = guess {
                show_playing(app, &j.ctx, &j.track);
            }
        }
    }
}

/// Makes the jump a burst of skips ended on.
fn jump(app: &mut App) {
    let Some(j) = app.skip_to.take() else { return };
    app.ahead.touch();
    // By its address, which still finds it if the playlist has changed since; a song in there twice
    // only by its place.
    let twice = songs_of(app, &j.ctx).is_some_and(|s| s.iter().filter(|t| t.uri == j.track.uri).count() > 1);
    play(app, &j.ctx, if twice { From::Index(j.at) } else { From::Song(&j.track.uri) });
}

/// Drops the jump a burst of skips is waiting to make: something newer was asked for. What plays
/// is shown again with Spotify's next state.
fn drop_jump(app: &mut App) {
    if app.skip_to.take().is_some() {
        app.ahead.uri = None;
        unsafe {
            let _ = KillTimer(Some(app.main), T_SKIP);
        }
    }
}

/// The loaded songs of the playlist with this address.
fn songs_of<'a>(app: &'a App, ctx: &str) -> Option<&'a [Track]> {
    let pl = app.ui.playlists.as_ref()?.iter().find(|p| p.uri == ctx)?;
    // Cached rows can be stale or partial; let Spotify handle skips instead of guessing.
    app.ui.tracks.get(&pl.id).filter(|t| !t.more && t.msg.is_none() && t.readable).map(|t| t.items.as_slice())
}

/// The song `step` places from the current one in its playlist, passing over those that can't
/// play, when that is certain: the playlist's songs are loaded, shuffle and repeat-one are off, and
/// the current song is in there once, or is one a burst of skips has come to.
fn neighbour(app: &App, step: isize) -> Option<Jump> {
    let n = &app.ui.now;
    if !n.active || n.shuffle || n.repeat == 2 {
        return None;
    }
    let items = songs_of(app, &n.ctx)?;
    let mut at = match &app.skip_to {
        Some(j) if j.ctx == n.ctx => j.at,
        _ => {
            let mut places = items.iter().enumerate().filter(|(_, t)| t.uri == n.uri).map(|(i, _)| i);
            match (places.next(), places.next()) {
                (Some(i), None) => i,
                _ => return None,
            }
        }
    } as isize;
    for _ in 0..items.len() {
        at += step;
        if n.repeat == 1 {
            at = at.rem_euclid(items.len() as isize);
        }
        let track = items.get(usize::try_from(at).ok()?)?;
        if !track.uri.is_empty() {
            return Some(Jump { ctx: n.ctx.clone(), at: at as usize, track: track.clone() });
        }
    }
    None
}

// ---- Searching for songs ----------------------------------------------------------------------

/// Empties the search and forgets what it found: nothing of it outlives its screen.
fn end_search(app: &mut App) {
    unsafe {
        let _ = KillTimer(Some(app.panel), T_SEARCH);
        let _ = KillTimer(Some(app.panel), T_CARET);
    }
    app.ui.search.end();
    app.ui.sifting = false;
    tidy_art(app);
    app.ui.caret_at = None;
    tell_caret(app);
}

/// While the search is open, loads the songs of the user's own playlists that aren't here yet, one
/// playlist at a time, so they can be searched. They stay until SpotibarX closes or the playlist changes.
fn read_library(app: &mut App) {
    if app.ui.view != View::Search || !panel_visible(app) || app.fade_to==0.0 {
        return;
    }
    if let Some(i) = app.ui.next_unread() {
        load_tracks(app, i);
    }
}

/// Plays the `j`th song of a playlist, which then goes on from there.
fn play_song(app: &mut App, pl: &Playlist, j: usize) {
    let tr = app.ui.tracks.get(&pl.id).and_then(|t| t.items.get(j)).cloned();
    // A newly liked song goes to the top and moves the others down, but each is in there once. A
    // playlist may have a song twice, so there its place counts.
    let from = match &tr {
        Some(tr) if panel::is_liked(&pl.uri) => From::Song(&tr.uri),
        _ => From::Index(j),
    };
    play(app, &pl.uri, from);
    if let Some(tr) = tr {
        show_playing(app, &pl.uri, &tr);
    }
}

/// The text in the search box changed: looks through the songs already here at once, and asks
/// Spotify once the typing pauses.
fn typed(app: &mut App) {
    let query = app.ui.search.query();
    app.ui.look();
    app.ui.scroll_to(0.0);
    app.ui.hover = None;
    if app.ui.sifting {
        return;
    }
    unsafe {
        let _ = KillTimer(Some(app.panel), T_SEARCH);
        if query == app.ui.search.asked {
            return;
        }
        if query.chars().count() < panel::SEARCH_MIN {
            app.ui.search.forget();
            tidy_art(app);
        } else {
            SetTimer(Some(app.panel), T_SEARCH, SEARCH_PAUSE, None);
        }
    }
}

/// Searches for what is typed, unless that is what was asked for last.
fn search(app: &mut App) {
    unsafe {
        let _ = KillTimer(Some(app.panel), T_SEARCH);
    }
    if app.ui.sifting {
        return; // playlist filtering is local, and the renderer pages a partial list as needed
    }
    let s = &mut app.ui.search;
    let query = s.query();
    if query.is_empty() || (query == s.asked && s.msg.is_none()) {
        return;
    }
    s.number += 1;
    s.loading = true;
    s.msg = None;
    if !engine::try_send(format!("{{\"t\":\"search\",\"n\":{},\"q\":{}}}", s.number, js(&query))) {
        s.loading = false;
        s.msg = Some("Couldn’t search. Press Enter to try again.".into());
    }
    s.asked = query;
    read_library(app);
    app.ui.look();
    if app.ui.status == Status::Failed && !engine::ready() {
        app.ui.forget_pending(); // there is no player page to answer
    }
    invalidate(app.panel);
}

/// The caret moved: it shows, and starts its blink again.
fn caret_moved(app: &mut App) {
    app.ui.search.caret = true;
    unsafe {
        let blink = GetCaretBlinkTime();
        if blink == u32::MAX || blink == 0 {
            let _ = KillTimer(Some(app.panel), T_CARET);
        } else {
            SetTimer(Some(app.panel), T_CARET, blink, None);
        }
    }
    invalidate(app.panel);
}

/// Tells Windows where the caret is: input methods open their windows there, and Magnifier follows
/// it. Windows' own caret stays hidden; the flyout draws one.
fn tell_caret(app: &mut App) {
    let s = app.ui.scale;
    let at = app.ui.caret_at.filter(|_| app.ui.editing()).map(|(x, y)| {
        let (x, y) = popup_screen_point(app, x + app.ui.screen_offset(), y);
        POINT { x: (x * s).round() as i32, y: (y * s).round() as i32 }
    });
    if at == app.caret {
        return;
    }
    unsafe {
        match at {
            Some(p) => {
                if app.caret.is_none() {
                    caret_moved(app);
                    let _ = CreateCaret(app.panel, None, 1, (18.0 * s) as i32);
                }
                let _ = SetCaretPos(p.x, p.y);
                let context = ImmGetContext(app.panel);
                if !context.is_invalid() {
                    let _ = ImmSetCompositionWindow(context, &COMPOSITIONFORM { dwStyle: CFS_POINT, ptCurrentPos: p, ..Default::default() });
                    let _ = ImmReleaseContext(app.panel, context);
                }
            }
            None => {
                let _ = KillTimer(Some(app.panel), T_CARET);
                let _ = DestroyCaret();
            }
        }
    }
    app.caret = at;
}

/// A key in the search box that moves the caret, deletes or searches. False for the keys that do
/// what they do everywhere (Tab, Escape, the page keys).
fn box_key(app: &mut App, key: VIRTUAL_KEY, shift: bool, ctrl: bool) -> bool {
    let line = app.ui.search.line(&app.gfx);
    let f = &mut app.ui.search.field;
    let step = |f: &field::Field, back: bool| match &line {
        _ if ctrl => f.word(back),
        Some(l) => l.step(f.caret(), back),
        None => f.caret(),
    };
    match key {
        VK_TAB | VK_ESCAPE | VK_PRIOR | VK_NEXT | VK_F12 => return false,
        VK_LEFT | VK_RIGHT => {
            let back = key == VK_LEFT;
            let selection = f.selection();
            // Without Shift, an arrow goes to that end of what was selected.
            let to = match (selection.is_empty() || shift || ctrl, back) {
                (true, _) => step(f, back),
                (false, true) => selection.start,
                (false, false) => selection.end,
            };
            f.go(to, shift);
        }
        VK_HOME => f.go(0, shift),
        VK_END => f.go(usize::MAX, shift),
        VK_DELETE => {
            let to = step(f, false);
            f.delete(to);
            typed(app);
        }
        VK_RETURN => search(app),
        VK_DOWN => app.ui.first_found(),
        _ => return true,
    }
    caret_moved(app);
    true
}

/// A character typed in the flyout. Letters go to the search box from anywhere a list shows, opening
/// it first; Space stays play and pause until the box is in use.
fn panel_char(app: &mut App, unit: u16) {
    if app.ui.sleep_open || app.ui.picker.open{return}
    let text = unit >= 0x20 && unit != 0x7F;
    if !app.ui.editing() {
        let searches = app.ui.searchable() && !app.ui.vol_open && !app.ui.theme_open;
        if !text || unit == 0x20 || !searches {
            return;
        }
        if !app.ui.box_open() {
            act(app, Act::Search);
        }
        app.ui.focus = Some(Act::SearchBox);
    }
    let hwnd = app.panel;
    let line = app.ui.search.line(&app.gfx);
    let s = &mut app.ui.search;
    let high = s.high.take();
    let f = &mut s.field;
    match unit {
        // Ctrl+A, C, V and X, Backspace, and Ctrl+Backspace, as Windows sends them.
        0x01 => f.select_all(),
        0x03 => field::copy(hwnd, f.selected()),
        0x16 => f.insert(&field::paste(hwnd)),
        0x18 if !f.selection().is_empty() => {
            field::copy(hwnd, f.selected());
            f.delete(0);
        }
        0x08 => {
            let to = line.map_or(0, |l| l.step(f.caret(), true));
            f.delete(to);
        }
        0x7F => {
            let to = f.word(true);
            f.delete(to);
        }
        0xD800..0xDC00 => {
            s.high = Some(unit);
            return;
        }
        0xDC00..0xE000 => match high {
            Some(high) => f.insert(&[high, unit]),
            None => return,
        },
        // Not the Space that pressed the button which opened or emptied the box.
        0x20 if f.is_empty() => return,
        _ if text => f.insert(&[unit]),
        _ => return,
    }
    typed(app);
    caret_moved(app);
}

fn toast(app: &mut App, msg: impl Into<String>) {
    app.ui.toast = Some(msg.into());
    unsafe {
        SetTimer(Some(app.panel), T_TOAST, 4000, None);
    }
    invalidate(app.panel);
}

fn paint(app: &mut App) {
    unsafe {
        let _ = ValidateRect(Some(app.panel), None);
    }
    if panel_visible(app) {
        draw(app);
    }
}

fn draw(app: &mut App) {
    #[cfg(debug_assertions)]
    let frame_start = Instant::now();
    let hwnd = app.panel;
    unsafe {
        let mut rc = RECT::default();
        let _ = GetClientRect(hwnd, &mut rc);
        let (w, h) = ((rc.right - rc.left).max(1) as u32, (rc.bottom - rc.top).max(1) as u32);
        let scale = panel_scale(hwnd);
        app.ui.scale = scale;
        app.ui.allowing &= auth::under_way();
        app.ui.viewport = panel::HEIGHT;
        let dpi = scale * 96.0;
        if app.ui.sheet.as_ref().is_some_and(|s| !s.fits(w, h, scale)) {
            app.ui.sheet = None;
        }
        let glass = app.ui.sheet.is_some();
        let fits = match &app.canvas {
            Some(Canvas::Layered(s)) => (s.w, s.h) == (w as i32, h as i32),
            Some(Canvas::Window(_)) => !glass,
            None => false,
        };
        if !fits {
            app.ui.drop_bitmaps();
            app.canvas = Surface::new(&app.gfx, w as i32, h as i32).filter(|s| s.begin()).map(Canvas::Layered);
            if app.canvas.is_some() {
                panel_region(hwnd, true, w as i32, h as i32, scale);
                dress(app, true);
            } else if !glass {
                panel_region(hwnd, false, w as i32, h as i32, scale);
                dress(app, false);
                let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), opening(app).0, LWA_ALPHA);
                app.canvas = app.gfx.target(hwnd, w, h, dpi).ok().map(Canvas::Window);
            }
        }
        let rt: ID2D1RenderTarget = match &app.canvas {
            Some(Canvas::Window(rt)) => {
                let size = rt.GetPixelSize();
                if size.width != w || size.height != h {
                    let _ = rt.Resize(&D2D_SIZE_U { width: w, height: h });
                }
                (**rt).clone()
            }
            Some(Canvas::Layered(s)) if s.begin() => (*s.rt).clone(),
            _ => {
                // Glass can't be drawn: the plain flyout next time.
                if app.ui.sheet.take().is_some() {
                    app.canvas = None;
                    invalidate(hwnd);
                }
                return;
            }
        };
        rt.SetDpi(dpi, dpi);
        // A glide moves on by the time since the last frame.
        // Time spent idle before a new input is not time spent animating.
        let dt = if app.ui_moving { app.glide_at.elapsed().as_secs_f32() } else { 0.0 };
        app.glide_at = Instant::now();
        let animated = animations_on();
        if !animated {
            app.ui.glide_end();
        }
        let gliding = app.ui.glide_step(dt);
        // Only moving visual state asks for another frame. Windows' preference applies to all of it.
        let changing = app.ui.glow_step(if animated { dt.min(0.05) } else { 1.0 });
        let moving = app.ui.motion_step(Instant::now(), animated);
        app.ui_moving = gliding || changing || moving;
        if gliding {
            hover_at_cursor(app);
        }
        rt.BeginDraw();
        let per_pixel = matches!(&app.canvas, Some(Canvas::Layered(_)));
        rt.Clear(Some(&if per_pixel { D2D1_COLOR_F::default() } else { app.theme.menu().bg.f(1.0) }));
        let (zoom, dx, dy) = popup_transform(app);
        rt.SetTransform(&(Matrix3x2::scale(zoom, zoom) * Matrix3x2::translation(dx, dy)));
        if let Ok(p) = Paint::new(&rt, &app.gfx) {
            app.ui.render(&p, &app.theme, Instant::now());
        }
        rt.SetTransform(&Matrix3x2::identity());
        #[cfg(debug_assertions)]
        if !per_pixel { preview::keep_frame(&rt); }
        // Present once, then request the next compositor-paced frame only while animating.
        let failed = rt.EndDraw(None, None).is_err() || glass && app.ui.sheet.is_none();
        if failed {
            app.canvas = None;
        } else if per_pixel {
            if let Some(Canvas::Layered(s)) = &app.canvas {
                #[cfg(debug_assertions)]
                preview::keep_surface(s);
                let (alpha, dy) = opening(app);
                s.show(hwnd, Some(POINT { x: app.target.left, y: app.target.top + dy }), alpha);
            }
            if let Some((w, h, px)) = app.ui.sheet.as_mut().and_then(|s| s.take_shadow()) {
                change_shadow(app, w, h, &px);
            }
        }
        if failed { invalidate(hwnd); }
    }
    // Pull one page near the end, or complete the local list for an explicit filter.
    if app.fade_to > 0.0 && app.ui.needs_liked_page() {
        if let Some(t)=app.ui.tracks.get_mut("liked") {
            t.loading=engine::try_send(format!(r#"{{"t":"tracks","id":"liked","offset":{}}}"#,t.items.len()));
            if !t.loading {t.more=false; t.msg=Some("Reopen to load more songs.".into());}
        }
    }
    flush_images(app);
    tell_caret(app);
    access::publish(app);
    start_fade(app);
    #[cfg(debug_assertions)]
    preview::record_frame(frame_start, app.fade_value, app.ui.screen_offset(), app.ui.scroll, app.ui.motion_probe());
}

/// Opens the flyout, or closes it if open. A click that closed it by taking the focus away
/// doesn't open it again straight after.
fn toggle_panel(app: &mut App) {
    if panel_visible(app) {
        if app.fade_to == 0.0 { retarget_fade(app, 1.0); }
        else { close_panel(app); }
    } else if app.hidden_at.elapsed() > Duration::from_millis(300) {
        show_panel(app);
    }
}

// ---- The taskbar widget -------------------------------------------------------------------------

fn displayed_band_art(app: &App, shown: &mut band::Shown) {
    if shown.mode == band::Mode::Song && !app.ui.images.get(&shown.img).is_some_and(|i| !i.px.is_empty())
        && app.ui.images.get(&app.ui.now.art_fallback).is_some_and(|i| !i.px.is_empty()) {
        shown.img.clone_from(&app.ui.now.art_fallback);
    }
}

fn band_shows(app: &App) -> band::Shown {
    band::shown(&app.ui.now, app.last.as_ref(), !app.ui.library())
}

/// A press on one of the widget's controls.
fn band_act(app: &mut App, hit: band::Hit) {
    if !app.band.as_ref().is_some_and(|b| b.has_hit(hit)) { return; }
    match hit {
        band::Hit::Toggle => act(app, Act::Toggle),
        band::Hit::Prev => act(app, Act::Prev),
        band::Hit::Next => act(app, Act::Next),
        band::Hit::Resume => resume_last(app),
        band::Hit::Shuffle => act(app, Act::Shuffle),
        band::Hit::Repeat => act(app, Act::Repeat),
        band::Hit::Volume => {
            if app.ui.volume <= 0.001 && app.ui.muted_from.is_none() {
                set_volume(app, 0.05);
                save_volume(app);
            } else {
                act(app, Act::Mute);
            }
        }
        band::Hit::Open => {
            let r = app.band.as_ref().map(|b| b.screen_rect()).unwrap_or_default();
            app.anchor_at = Some(POINT { x: (r.left + r.right) / 2, y: r.top });
            toggle_panel(app);
        }
    }
    sync_band(app);
}

/// Shows and draws the taskbar widget to match what's playing. It is always there: it is how
/// the app is opened (the tray icon stands in only while it can't be shown).
fn sync_band(app: &mut App) {
    if app.band.as_ref().is_none_or(|b| !b.alive()) {
        let saved = store::get_u32("BandX", u32::MAX);
        app.band = band::Band::create(app.inst, app.main, WM_BUTTONS, (saved != u32::MAX).then_some(saved), store::band_display());
        unsafe {
            SetTimer(Some(app.main), T_WATCH, 3000, None);
        }
    } else if app.band.as_ref().is_some_and(|b| !b.visible() && !b.knows_buttons()) {
        if let Some(b) = app.band.as_mut() {
            b.relayout();
        }
    }
    let mut shown = band_shows(app);
    let px = (COVER_DIP * app.band.as_ref().map_or(1.0, |b| b.scale())).ceil() as u32;
    let style = app.ui.flags.band_style(app.taskbar_light, app.ui.volume <= 0.001);
    if style.artwork { app.ui.request_cover_priority(&shown.img, px, true); }
    displayed_band_art(app, &mut shown);
    let cover = app.ui.images.get(&shown.img).filter(|i| !i.px.is_empty()).map(|i| (i.size, i.px.as_slice()));
    if let Some(b) = app.band.as_mut() {
        b.update(&app.gfx, &app.ui.now, &shown, cover, style);
    }
    // The widget is placed once the taskbar's buttons are known (so it never covers them). If
    // that takes too long, or it can't be made, the tray icon stands in so the app can be opened.
    let placed = app.band.as_ref().is_some_and(|b| b.alive() && (b.placed() || b.arrived_within(BAND_GRACE)));
    set_tray(app, !placed);
    flush_images(app);
    sync_band_timer(app);
}

fn sync_band_timer(app: &mut App) {
    // Only the optional taskbar progress line needs a once-a-second redraw.
    let style = app.ui.flags.band_style(app.taskbar_light, app.ui.volume <= 0.001);
    let tick = style.progress
        && app.ui.now.active && !app.ui.now.paused && app.ui.now.dur_ms > 0.0
        && app.band.as_ref().is_some_and(|b| b.on_screen());
    if tick != app.band_timer {
        unsafe {
            if tick {
                app.band_timer = SetTimer(Some(app.main), T_BAND, 1000, None) != 0;
            } else {
                let _ = KillTimer(Some(app.main), T_BAND);
                app.band_timer = false;
            }
        }
    }
}

/// An animation frame never runs placement, UI Automation, or image requests.
fn redraw_band(app: &mut App) {
    let mut shown = band_shows(app);
    displayed_band_art(app, &mut shown);
    let cover = app.ui.images.get(&shown.img).filter(|i| !i.px.is_empty()).map(|i| (i.size, i.px.as_slice()));
    if let Some(b) = app.band.as_mut() {
        let style = app.ui.flags.band_style(app.taskbar_light, app.ui.volume <= 0.001);
        b.redraw(&app.gfx, &app.ui.now, &shown, cover, style);
    }
}

/// Where a playlist starts.
enum From<'a> {
    Index(usize),
    /// The song with this URI.
    Song(&'a str),
    /// The song it was on last, or its first song if Spotify refuses that one (it may have left
    /// the playlist, or never have been in it).
    Last(&'a str),
    /// The song in this place, with shuffle on. Without one (the playlist's length isn't known)
    /// the page goes on from the first song to a random one.
    Shuffled(Option<usize>),
}

/// A random place in a playlist to start shuffling from: of a song that can play, once they are all
/// loaded. None when its length isn't known.
fn random_start(pl: &Playlist, songs: Option<&Tracks>) -> Option<usize> {
    let count = usize::try_from(pl.count).unwrap_or(0);
    let pick = |n: usize| (n > 0).then(|| (RandomState::new().hash_one(n) % n as u64) as usize);
    match songs.filter(|t| t.readable && !t.items.is_empty() && t.items.len() >= count) {
        Some(t) => {
            let can: Vec<usize> = (0..t.items.len()).filter(|&i| !t.items[i].uri.is_empty()).collect();
            // When the count wasn't provided, avoid starting on the first song if possible.
            let can = if count == 0 && can.len() > 1 && can[0] == 0 { &can[1..] } else { &can[..] };
            pick(can.len()).map(|i| can[i])
        }
        None => pick(count),
    }
}

/// Asks the page to play a playlist.
fn play(app: &mut App, playlist: &str, from: From) {
    drop_jump(app);
    let from = match from {
        From::Index(i) => format!("\"offset\":{i}"),
        From::Song(uri) => format!("\"uri\":{}", js(uri)),
        From::Last(uri) => format!("\"uri\":{},\"last\":true", js(uri)),
        From::Shuffled(Some(i)) => format!("\"shuffle\":true,\"offset\":{i}"),
        From::Shuffled(None) => "\"shuffle\":true".to_string(),
    };
    engine::send(format!("{{\"t\":\"play\",\"context\":{},{from}}}", js(playlist)));
}

/// The widget's play button while nothing plays: the last playlist again, from the song it was
/// on. Before the player is ready it opens the flyout instead, where the state shows.
fn resume_last(app: &mut App) {
    match app.last.clone() {
        Some(l) if app.ui.status == Status::Ready => play(app, &l.uri, if l.track.is_empty() { From::Index(0) } else { From::Last(&l.track) }),
        _ => show_panel(app),
    }
}

/// Keeps the last playlist up to date: the one playing (when it is one of the user's), with its
/// name and cover from the library and the song it is on. Spotify still names the playlist while
/// it plays songs of its own choice after it, so a song known not to be in it isn't kept. Written
/// only when something changed.
fn remember_last(app: &mut App) {
    let now = &app.ui.now;
    if !now.active || now.ctx.is_empty() {
        return;
    }
    let Some(pl) = app.ui.playlists.as_ref().and_then(|l| l.iter().find(|p| p.uri == now.ctx)) else { return };
    let track = match app.ui.plays_in(pl) {
        Some(false) => app.last.as_ref().filter(|l| l.uri == pl.uri && l.track != now.uri).map(|l| l.track.clone()).unwrap_or_default(),
        _ => now.uri.clone(),
    };
    let l = store::LastPlayed { uri: pl.uri.clone(), name: pl.name.clone(), img: pl.img.clone(), track };
    if app.last.as_ref() != Some(&l) {
        l.save();
        app.last = Some(l);
    }
}

fn save_band_place(app: &App) {
    let Some(b) = app.band.as_ref() else { return };
    if let Some(x) = b.left_dip() {
        store::set_u32("BandX", x);
        store::set_band_display(b.home());
    }
}

/// In a mouse message's wParam: the left button is down.
const MK_LBUTTON: usize = 1;

extern "system" fn band_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe {
        let x = (lparam.0 & 0xFFFF) as i16 as i32;
        // The pointer on screen when this message was made (GetCursorPos would say where it is
        // by now). A drag follows it in screen terms, as the widget moves under it.
        let screen = || {
            let mut p = POINT { x, y: (lparam.0 >> 16 & 0xFFFF) as i16 as i32 };
            let _ = ClientToScreen(hwnd, &mut p);
            p
        };
        match msg {
            #[cfg(debug_assertions)]
            WM_DRAW_COUNT => LRESULT(band::DRAW_COUNT.load(Ordering::Relaxed) as isize),
            #[cfg(debug_assertions)]
            WM_COLOUR => {
                let xy=lparam.0 as u32;
                let wh=wparam.0 as u32;
                LRESULT(with(|a|a.band.as_ref()
                    .and_then(|b|b.frame_hash(xy & 0xffff,xy >> 16,wh & 0xffff,wh >> 16))
                    .unwrap_or(-1)).unwrap_or(-1))
            }
            WM_MOUSEWHEEL => {
                let delta=((wparam.0>>16) as i16) as f32/120.0;
                with(|a|{
                    if !a.ui.signed_in() || GetCapture()==hwnd {return}
                    let v=(a.ui.volume+0.05*delta).clamp(0.0,1.0);
                    if a.ui.volume==v {return}
                    a.ui.volume=v;
                    if v>0.001 {a.ui.muted_from=None;}
                    invalidate(a.panel);
                    if a.ui.flags.band_style(a.taskbar_light, v <= 0.001).volume { redraw_band(a); }
                    // A trailing edge debounce combines a wheel burst into one local socket message.
                    if SetTimer(Some(a.main),T_WHEEL_VOLUME,120,None)==0 {flush_volume(a);}
                });
                LRESULT(0)
            }
            WM_MOUSEMOVE => {
                let p = screen();
                // The button is up but its release never came (another program took it): without
                // this the widget would follow the pointer until the next click.
                if wparam.0 & MK_LBUTTON == 0 && with(|a| a.band.as_ref().is_some_and(|b| b.pressed())) == Some(true) {
                    let _ = ReleaseCapture(); // ends the press, in WM_CAPTURECHANGED
                }
                with(|a| {
                    if a.band.as_mut().is_some_and(|b| b.mouse_move(x, p)) {
                        // Lifted: the flyout, open where the widget was, would be left behind.
                        if panel_visible(a) && a.band.as_ref().is_some_and(|b| b.dragging) {
                            hide_panel(a);
                        }
                        sync_band(a);
                    }
                });
                LRESULT(0)
            }
            WM_MOUSELEAVE => {
                with(|a| {
                    if a.band.as_mut().is_some_and(|b| b.mouse_leave()) {
                        sync_band(a);
                    }
                });
                LRESULT(0)
            }
            WM_LBUTTONDOWN => {
                let p = screen();
                with(|a| {
                    if let Some(b) = a.band.as_mut() {
                        b.mouse_down(x, p);
                        sync_band(a);
                    }
                });
                LRESULT(0)
            }
            WM_LBUTTONUP => {
                let p = screen();
                with(|a| {
                    let Some((hit, dragged)) = a.band.as_mut().map(|b| b.mouse_up(x, p)) else { return };
                    if dragged {
                        save_band_place(a);
                    }
                    match hit {
                        Some(hit) => band_act(a, hit),
                        None => sync_band(a),
                    }
                });
                LRESULT(0)
            }
            WM_CAPTURECHANGED => {
                // Capture was taken away mid-press: forget the press (a drag is let go where it got to),
                // or the next pointer move over the widget would start dragging it.
                with(|a| {
                    let Some((pressed, dragged)) = a.band.as_mut().map(|b| b.cancel_press()) else { return };
                    if dragged {
                        save_band_place(a);
                    }
                    if pressed {
                        sync_band(a);
                    }
                });
                LRESULT(0)
            }
            WM_GETOBJECT if lparam.0 as i32 == OBJID_CLIENT.0 && !band::LOOKING.load(Ordering::SeqCst) => {
                with(|a| access::object_result(a, hwnd, wparam)).unwrap_or(LRESULT(0))
            }
            access::WM_ACCESS_ACTION => {
                if let Some(hit) = band::Hit::ALL.into_iter().find(|h| h.child_id() == wparam.0 as i32) {
                    with(|a| band_act(a, hit));
                }
                LRESULT(0)
            }
            WM_TIMER if wparam.0 == band::T_GLIDE => {
                with(|a| {
                    if a.band.as_mut().is_some_and(|b| b.glide_step()) {
                        sync_band(a);
                    }
                });
                LRESULT(0)
            }
            WM_TIMER if wparam.0 == band::T_SCROLL => {
                with(|a| {
                    if a.band.as_mut().is_some_and(|b| b.scroll_timer_elapsed()) {
                        redraw_band(a);
                    }
                });
                LRESULT(0)
            }
            WM_TIMER if wparam.0 == band::T_HOVER => {
                with(sync_band);
                LRESULT(0)
            }
            // Right-click offers only Quit. Handled here: left to DefWindowProc, it would reach
            // the taskbar's own menu.
            WM_RBUTTONUP => {
                // Not in the middle of a press or drag.
                if with(|a| a.band.as_ref().is_some_and(|b| b.pressed())) == Some(false) {
                    quit_menu();
                }
                LRESULT(0)
            }
            WM_RBUTTONDOWN | WM_CONTEXTMENU => LRESULT(0),
            // Left to DefWindowProc, a click would activate the taskbar and take the keyboard from
            // the program in use. Opening the flyout activates that by itself.
            WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
            WM_SETCURSOR => {
                SetCursor(LoadCursorW(None, IDC_ARROW).ok());
                LRESULT(1)
            }
            WM_PAINT => {
                let _ = ValidateRect(Some(hwnd), None);
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }
}

fn cover_failed(app: &mut App, url: &str, size: u32) {
    let retry=if let Some(i)=app.ui.images.get_mut(url).filter(|i|i.requested == size && (i.px.is_empty() || i.size < size)){
        i.failed=Some(Instant::now());
        i.attempts<2
    }else{false};
    if retry && (panel_visible(app) || url == band_shows(app).img) {
        unsafe { SetTimer(Some(app.main), T_ART_RETRY, 5100, None); }
    }
}

fn flush_images(app: &mut App) {
    for (url, size, urgent) in std::mem::take(&mut app.ui.want) {
        if let Err(url) = engine::request_image(url, size, urgent) {
            cover_failed(app, &url, size);
        }
    }
    if app.ui.images.len() > COVERS_KEPT { tidy_art(app); }
}

/// Ignore evicted covers and late thumbnails that would replace a sharper image.
fn on_cover(app: &mut App, key: &str, size: u32, pixels: Vec<u8>) {
    let Some(img) = app.ui.images.get_mut(key) else { return };
    if covers::pixel_bytes(size) != Some(pixels.len()) {
        cover_failed(app, key, size);
        invalidate(app.panel);
        return;
    }
    if !img.px.is_empty() && img.size > size { return; }
    img.size = size;
    img.px = pixels;
    img.bmp = None;
    if size >= img.requested { img.failed = None; }
    invalidate(app.panel);
    if key == app.ui.now.img && !app.ui.now.art_fallback.is_empty() || app.ui.images.len() > COVERS_KEPT || app.ui.images.values().map(|i| i.px.len()).sum::<usize>() > 4 * 1024 * 1024 {
        tidy_art(app);
    }
    if key == band_shows(app).img || key == app.ui.now.art_fallback {
        sync_band(app);
    }
}

// ---- Messages from the player ---------------------------------------------------------------

/// A song as the page sends it.
fn track(v: &Value) -> Track {
    Track {
        name: text(v, "name"),
        artists: text(v, "artists"),
        uri: text(v, "uri"),
        original: text(v, "original"),
        ms: v.get("ms").and_then(Value::f64).unwrap_or(0.0) as u64,
        img: text(v, "img"),
    }
}

fn text(v: &Value, k: &str) -> String {
    v.get(k).and_then(Value::str).unwrap_or("").to_string()
}

fn pin_ids(v:Option<&Value>)->Vec<String>{
    let Some(Value::Array(items))=v else{return Vec::new()};
    if items.len()>library_cache::PIN_LIMIT{return Vec::new()}
    items.iter().filter_map(Value::str).filter(|id|!id.is_empty() && id.len()<=128 && id.bytes().all(|b|b.is_ascii_alphanumeric())).map(str::to_owned).collect()
}

fn on_engine(app: &mut App, raw: &str) {
    let Some(v) = json::parse(raw) else { return };
    let kind = text(&v, "t");
    match kind.as_str() {
        "loaded" => {
            let refresh = store::refresh_token();
            let init = format!(
                "{{\"t\":\"init\",\"refresh\":{},\"client\":{},\"volume\":{},\"autoplay\":{}}}",
                refresh.as_deref().map(js).unwrap_or_else(|| "null".into()),
                js(&store::client_id()),
                app.ui.volume,
                // Debug builds only: SPOTIBARX_AUTOPLAY=1 plays the first playlist once the player
                // is ready, so playback can be checked without clicking.
                cfg!(debug_assertions) && std::env::var_os("SPOTIBARX_AUTOPLAY").is_some()
            );
            // Ahead of anything asked for while the page loaded, which needs the sign-in.
            engine::set_ready(init);
        }
        "status" => {
            let msg = text(&v, "msg");
            let s = text(&v, "s");
            app.ui.status_msg = msg.clone();
            match s.as_str() {
                "signedOut" => {
                    cancel_sleep(app);
                    // A sign-in still open in the browser keeps "Waiting" unless it failed.
                    if !(app.ui.status == Status::Waiting && msg.is_empty()) {
                        app.ui.status = Status::SignedOut;
                    }
                    app.ui.remembered = false;
                    app.ui.playlists = None;
                    app.ui.set_pins(Vec::new());
                    app.ui.playlists_msg = None;
                    app.ui.tracks.clear();
                    app.ui.clear_queue();
                    app.ui.recent=Tracks::default();
                    app.ui.recent_at=None;
                    app.superseded.clear();
                    end_search(app);
                    app.ui.now = panel::Playing::default();
                    app.ui.clear_art();
                    app.ui.adding = false;
                    app.playlists_at = None;
                    app.ui.playlists_retry_at = None;
                    app.library_loading = false;
                }
                "setup" => app.ui.status = Status::Starting,
                "connecting" => {
                    if app.guided_setup && !msg.is_empty(){app.ui.status_msg=format!("Step 5 of 6: {msg}");}
                    if app.ui.status != Status::Ready {
                        app.ui.status = Status::Connecting;
                    }
                }
                // Spotify dropped the player for a moment; the SDK connects it again.
                "reconnecting" => app.ui.status = Status::Connecting,
                "pairing" => {
                    app.ui.status = Status::Pairing;
                    if app.guided_setup {app.ui.status_msg=format!("Step 6 of 6: {msg}");}
                }
                // The player can't run (no Premium, or this PC can't run it): say why and offer Retry.
                "failed" => app.ui.status = Status::Failed,
                "ready" => {
                    app.ui.status = Status::Ready;
                    if std::mem::take(&mut app.guided_setup){toast(app,"Setup complete — Spotify playback connected.");}
                }
                _ => {
                    // An error from the player: keep the panel usable and say what happened.
                    if app.ui.signed_in() {
                        toast(app, msg);
                    } else {
                        app.ui.status = Status::Failed;
                    }
                }
            }
            if app.ui.status == Status::Connecting && app.playlists_at.is_none() {
                app.playlists_at = Some(Instant::now());
                app.library_loading = true;
            }
            sync_keys(app);
            now_changed(app);
        }
        "setupComplete" => {
            cancel_sleep(app);
            close_lyrics(app);
            app.last = store::LastPlayed::load();
            app.ui.remembered = false;
            app.ui.playlists = None;
            app.ui.set_pins(Vec::new());
            app.ui.playlists_msg = None;
            app.ui.tracks.clear();
            app.ui.clear_queue();
            app.ui.recent=Tracks::default();
            app.ui.recent_at=None;
            app.superseded.clear();
            app.playlists_at = None;
            app.ui.playlists_retry_at = None;
            app.library_loading = false;
            app.ui.view = View::Main;
            app.guided_setup=true;
            start_guided_authorization(app);
        }
        "refresh" => {
            let token = v.get("token").and_then(Value::str);
            if token.is_none(){cancel_sleep(app);}
            app.ui.remembered = token.is_some();
            store::set_refresh_token(token);
        }
        "authUrl" => {
            // The setup page is waiting to send the browser on to Spotify.
            let url = text(&v, "url");
            // It goes into a reply's header and to the browser, so nothing that could end either early.
            let plain = url.bytes().all(|b| b.is_ascii_graphic() && !matches!(b, b'"' | b'\\'));
            if !plain || !url.starts_with("https://accounts.spotify.com/authorize?") {
                return;
            }
            let (more, msg) = match text(&v, "more").as_str() {
                "add" => (auth::More::AddSongs, "Allow adding songs in your browser"),
                "liked" => (auth::More::LikedSongs, "Allow liked songs in your browser"),
                "recent" => (auth::More::Recent, "Allow listening history in your browser"),
                _ => {
                    if auth::provide_url(&url){open_in_browser(&url);}
                    return;
                }
            };
            if auth::begin_more(app.main, WM_AUTH, &store::client_id(), &url, more) {
                app.ui.allowing = more == auth::More::LikedSongs;
                toast(app, msg);
                open_in_browser(&url);
            } else {
                toast(app, format!("Another program is using {}.", auth::ADDR));
            }
        }
        "queue" => {
            if app.ui.view!=View::Queue || !app.ui.signed_in() || !panel_visible(app) || app.fade_to==0.0 ||
                v.get("n").and_then(Value::u64)!=Some(app.ui.queue_generation){return}
            app.ui.queue.loading=false;
            if let Some(Value::Array(rows))=v.get("items").filter(|a|a.array().len()<=spotify::QUEUE_LIMIT){
                app.ui.queue.items=rows.iter().filter_map(|row|{
                    let name=row.get("name")?.str()?;
                    let artists=row.get("artists")?.str()?;
                    if name.is_empty() || name.len()>512 || artists.len()>1024 || name.chars().chain(artists.chars()).any(char::is_control){return None}
                    Some(Track{name:name.to_owned(),artists:artists.to_owned(),ms:row.get("ms").and_then(Value::u64).unwrap_or(0).min(86_400_000),..Default::default()})
                }).collect();
                app.ui.queue.msg=None;
            }else{
                if matches!(v.get("status").and_then(Value::u64),Some(401|403)){app.ui.queue.items.clear();}
                let msg=v.get("msg").and_then(Value::str).filter(|s|s.len()<=256).unwrap_or("Couldn’t load the queue. Try again.");
                app.ui.queue.msg=Some(if app.ui.queue.items.is_empty(){msg.to_owned()}else{format!("{msg} · Previous queue")});
            }
            request_queue(app,false);
            invalidate(app.panel);
        }
        "recent" => {
            let readable=v.get("readable").and_then(Value::bool)==Some(true);
            let ask=v.get("ask").and_then(Value::bool)==Some(true);
            let items=if readable {
                v.get("items").and_then(|v|if let Value::Array(rows)=v{Some(rows)}else{None})
                    .filter(|rows|rows.len()<=50).map(|rows|rows.iter().map(track).filter(|tr|spotify::track_uri(&tr.uri)).collect()).unwrap_or_default()
            }else{Vec::new()};
            app.ui.recent=Tracks{items,readable,ask,loading:false,more:false,msg:v.get("msg").and_then(Value::str).map(str::to_owned)};
            app.ui.recent_at=Some(Instant::now());
            schedule_cache_refresh(app);
            invalidate(app.panel);
        }
        "added" => {
            app.ui.adding = false;
            if v.get("ok").and_then(Value::bool) == Some(true) {
                let id = text(&v, "id");
                // The playlists may have loaded again with the song in them before this came.
                let snapshot = text(&v, "snapshot");
                let counted = app.ui.playlists.iter().flatten().any(|p| p.id == id && !snapshot.is_empty() && p.snapshot == snapshot);
                let removed = v.get("removed").and_then(Value::bool) == Some(true);
                let mut removed_count = None;
                if let Some(t) = app.ui.tracks.get_mut(&id).filter(|t| !counted && t.readable && !t.loading) {
                    if removed {
                        let uri = text(&v, "uri");
                        let before = t.items.len();
                        t.items.retain(|tr| tr.playlist_uri() != uri);
                        removed_count = Some(before - t.items.len());
                    } else {
                        t.items.push(track(&v));
                    }
                    app.ui.look();
                }
                if let Some(p) = app.ui.playlists.as_mut().and_then(|l| l.iter_mut().find(|p| p.id == id)) {
                    if !counted {
                        if removed {
                            if let Some(n) = removed_count {
                                if p.count >= 0 { p.count = (p.count - n as i64).max(0); }
                            } else {
                                p.count = -1;
                            }
                        } else if p.count >= 0 {p.count+=1;}
                        if !p.snapshot.is_empty() && !snapshot.is_empty() && p.snapshot.len()<=512 && p.id.len()<=128 {
                            if app.superseded.len()>=16{app.superseded.pop_front();}
                            app.superseded.push_back((p.id.clone(),p.snapshot.clone()));
                        }
                    }
                    p.snapshot = snapshot;
                    let msg = format!("{} {}", if removed { "Removed from" } else { "Added to" }, p.name);
                    toast(app, msg);
                }
                if removed && !counted && removed_count.is_none() {
                    request_library(app, true);
                }
            } else if let Some(msg) = v.get("msg").and_then(Value::str).filter(|m| !m.is_empty()) {
                toast(app, msg);
            }
            invalidate(app.panel);
        }
        "pins" => {
            if !app.ui.signed_in(){return}
            if v.get("ok").and_then(Value::bool)==Some(true){
                app.ui.set_pins(pin_ids(v.get("items")));
                app.ui.hover=None;
                app.ui.pressed=None;
                if app.ui.view==View::Main{app.ui.reveal_focus();}
                tidy_art(app);
                invalidate(app.panel);
            }else if let Some(msg)=v.get("msg").and_then(Value::str){
                toast(app,msg);
            }
        }
        "playlists" => {
            let msg = v.get("msg").and_then(Value::str).map(str::to_owned);
            let lists_failed = v.get("lists_failed").and_then(Value::bool)==Some(true);
            let profile_failed = v.get("profile_failed").and_then(Value::bool)==Some(true);
            let liked_failed = v.get("liked_failed").and_then(Value::bool)==Some(true);
            let refreshing=v.get("refreshing").and_then(Value::bool)==Some(true);
            app.library_loading = refreshing;
            let retry = v.get("retry_after").and_then(Value::u64).unwrap_or(0);
            app.ui.playlists_retry_at = if retry>0 {Instant::now().checked_add(Duration::from_secs(retry))}else{None};
            sync_tick(app);
            app.ui.playlists_msg = msg.clone();
            app.playlists_at = if msg.is_some() && !refreshing{None}else{Some(Instant::now())};
            if let Some(Value::Array(items)) = v.get("items") {
                app.ui.plan = text(&v, "plan");
                // An open playlist is followed by id: the new list may be in another order.
                let open = match app.ui.lyric_return.map_or(app.ui.view, |(v,_)|v) {
                    View::Playlist(i) => app.ui.playlist(i).map(|p| p.id.clone()),
                    _ => None,
                };
                let mut fresh: Vec<Playlist> = items
                        .iter()
                        .map(|p| Playlist {
                            id: text(p, "id"),
                            uri: text(p, "uri"),
                            name: text(p, "name"),
                            own: p.get("own").and_then(Value::bool).unwrap_or(false),
                            count: p.get("count").and_then(Value::f64).map(|n| n as i64).unwrap_or(-1),
                            img: text(p, "img"),
                            snapshot: text(p, "snapshot"),
                        })
                        .collect();
                // Preserve richer in-memory rows over a stale disk fallback, with no duplicate IDs.
                if let Some(previous) = &app.ui.playlists {
                    if profile_failed || liked_failed {
                        if let Some(liked) = previous.iter().find(|p| p.id=="liked") {
                            fresh.retain(|p| p.id!="liked");
                            fresh.insert(0, liked.clone());
                        }
                    }
                    if lists_failed {
                        // The last complete in-memory list may include songs added since disk was saved.
                        let mut old: Vec<_> = previous.iter().filter(|p|p.id!="liked").cloned().collect();
                        if !old.is_empty() {
                            fresh.retain(|p|p.id=="liked");
                            fresh.append(&mut old);
                        }
                    } else if profile_failed {
                        for p in &mut fresh {
                            if let Some(old)=previous.iter().find(|old|old.id==p.id){p.own=old.own;}
                        }
                    }
                }
                if let Some(previous)=&app.ui.playlists {
                    for p in &mut fresh {
                        if app.superseded.iter().any(|(id,snapshot)|*id==p.id && *snapshot==p.snapshot) {
                            if let Some(old)=previous.iter().find(|old|old.id==p.id){
                                p.count=old.count;
                                p.snapshot.clone_from(&old.snapshot);
                            }
                        }else{
                            app.superseded.retain(|(id,_)|*id!=p.id);
                        }
                    }
                }
                let before = app.ui.playlists.replace(fresh);
                if v.get("pins").is_some(){app.ui.set_pins(pin_ids(v.get("pins")));}
                else{app.ui.reorder_pins();}
                // Songs changed elsewhere (on a phone, say) are loaded again when next needed.
                for p in app.ui.playlists.iter().flatten() {
                    if !p.snapshot.is_empty() && before.iter().flatten().any(|b| b.id == p.id && b.snapshot != p.snapshot) {
                        app.ui.tracks.remove(&p.id);
                    }
                }
                // The last playlist takes its current name and cover, and is forgotten once it
                // is no longer in the library.
                if let Some(l) = app.last.take() {
                    let found = app.ui.playlists.as_ref().and_then(|ls| ls.iter().find(|p| p.uri == l.uri));
                    match found {
                        Some(p) => {
                            let fresh = store::LastPlayed { name: p.name.clone(), img: p.img.clone(), ..l.clone() };
                            if fresh != l {
                                fresh.save();
                            }
                            app.last = Some(fresh);
                        }
                        None if msg.is_some() || lists_failed || profile_failed || liked_failed => app.last=Some(l),
                        None => store::LastPlayed::forget(),
                    }
                }
                remember_last(app);
                sync_band(app);
                if let Some(id) = open {
                    let at = app.ui.playlists.as_ref().and_then(|l| l.iter().position(|p| p.id == id));
                    let view = at.map_or(View::Main, View::Playlist);
                    if let Some((v, _)) = app.ui.lyric_return.as_mut() { *v = view; } else { app.ui.view = view; }
                    app.ui.hover = None;
                    app.ui.pressed = None;
                    match at {
                        Some(i) => load_tracks(app, i),
                        None => end_search(app),
                    }
                }
                app.ui.look();
                read_library(app);
                know_songs(app);
            }
            schedule_cache_refresh(app);
            invalidate(app.panel);
        }
        "tracks" => {
            let id = text(&v, "id");
            let items = v
                .get("items")
                .map(|a| a.array())
                .unwrap_or(&[])
                .iter()
                .map(track)
                .collect();
            let msg = v.get("msg").and_then(Value::str).map(str::to_string);
            let readable = v.get("readable").and_then(Value::bool).unwrap_or(false);
            let ask = v.get("ask").and_then(Value::bool).unwrap_or(false);
            let more = v.get("more").and_then(Value::bool).unwrap_or(false);
            let offset = v.get("offset").and_then(Value::u64).unwrap_or(0) as usize;
            if id == "liked" && offset > 0 {
                let Some(t)=app.ui.tracks.get_mut(&id).filter(|t|t.more && t.items.len()==offset) else{return};
                t.loading=false;
                t.items.extend(items);
                t.more=more;
                t.ask=ask;
                t.msg=msg;
                if !readable && t.msg.is_none(){t.msg=Some("Couldn’t load the remaining songs. Reopen to retry.".into());}
            } else if !readable && msg.is_some() && app.ui.tracks.get(&id).is_some_and(|t|t.readable && !t.items.is_empty()) {
                if let Some(t)=app.ui.tracks.get_mut(&id) { t.loading=false; t.more=false; t.msg=msg; }
            } else {
                app.ui.tracks.insert(id.clone(), Tracks { items, readable, loading: false, more, ask, msg });
            }

            app.ui.look();
            read_library(app);
            lookup_playing_track(app);
            remember_last(app);
            schedule_cache_refresh(app);
            invalidate(app.panel);
        }
        "found" => {
            let s = &mut app.ui.search;
            if v.get("n").and_then(Value::u64) != Some(s.number as u64) || !s.loading {
                return;
            }
            s.loading = false;
            s.msg = v.get("msg").and_then(Value::str).map(str::to_string);
            let song = |f: &Value| Found { track: track(f), album: text(f, "album") };
            s.found = v.get("items").map(|a| a.array()).unwrap_or(&[]).iter().map(song).collect();
            app.ui.spotify_changed();
            tidy_art(app);
            invalidate(app.panel);
        }
        "state" => {
            if app.ahead.at.is_some_and(|t| t.elapsed() > AHEAD_FOR) {
                app.ahead = Ahead::default();
            }
            // A song is shown ahead of Spotify: states for other songs (the one before, or those
            // passed on the way in a burst of skips) would flick back to them.
            let arrived = |u: &String| v.get("active").and_then(Value::bool) == Some(true) && (*u == text(&v, "uri") || *u == text(&v, "from"));
            if app.ahead.uri.as_ref().is_some_and(|u| !arrived(u)) {
                return;
            }
            let confirmed = app.ahead.uri.take().is_some();
            let n = &mut app.ui.now;
            let before = n.clone();
            let previous = before.position(Instant::now());
            n.active = v.get("active").and_then(Value::bool).unwrap_or(false);
            if n.active {
                n.paused = v.get("paused").and_then(Value::bool).unwrap_or(true);
                n.pos_ms = v.get("pos").and_then(Value::f64).unwrap_or(0.0);
                n.dur_ms = v.get("dur").and_then(Value::f64).unwrap_or(0.0);
                n.at = Instant::now();
                n.shuffle = v.get("shuffle").and_then(Value::bool).unwrap_or(false);
                n.repeat = v.get("repeat").and_then(Value::f64).unwrap_or(0.0) as u8;
                n.ctx = text(&v, "ctx");
                n.name = text(&v, "name");
                n.artists = text(&v, "artists");
                let uri = text(&v, "uri");
                if n.uri != uri { app.cover_lookup.clear(); n.album_name.clear(); n.reset_art(); }
                if let Some(album) = v.get("album_name").and_then(Value::str).filter(|s|lyrics::metadata_ok(s)) { n.album_name = album.to_owned(); }
                let img = text(&v, "img");
                if covers::valid_url(&img) {
                    let ready = app.ui.images.get(&n.img).is_some_and(|i| !i.px.is_empty());
                    n.offer_art(img, covers::Quality::playback(spotify::num(&v, "img_side")), ready);
                } else if n.uri != uri {
                    let thumbnail = app.ui.tracks.values().flat_map(|t| &t.items).find(|t| t.uri == uri).map_or_else(String::new, |t| t.img.clone());
                    n.offer_art(thumbnail, Default::default(), false);
                }
                if n.uri != uri { n.from.clear(); n.details_pending=false; }
                n.uri = uri;
                let from=text(&v, "from");
                if !from.is_empty(){n.from=from;}
            } else {
                n.paused = true;
            }
            if let Some(s) = app.ahead.shuffle {
                if n.shuffle == s {
                    app.ahead.shuffle = None;
                } else {
                    n.shuffle = s;
                }
            }
            if let Some(r) = app.ahead.repeat {
                if n.repeat == r {
                    app.ahead.repeat = None;
                } else {
                    n.repeat = r;
                }
            }
            if app.ui.now.img != before.img {
                tidy_art(app);
            }
            if confirmed || !app.ui.now.same_content(&before) {
                remember_last(app);
                now_changed(app);
            } else {
                position_changed(app, previous);
            }
        }
        "browse" => {
            app.ui.picker.receive(&v);
            invalidate(app.panel);
        }
        "trackCover" => {
            app.ui.picker.details(&v);
            if app.ui.picker.open {invalidate(app.panel);}
            let url = text(&v, "img");
            if app.ui.now.active && app.ui.now.uri == text(&v,"uri") {
                app.ui.now.details_pending=false;
                if let Some(album) = v.get("album_name").and_then(Value::str).filter(|s|lyrics::metadata_ok(s)) { app.ui.now.album_name = album.to_owned(); }
                let ready = app.ui.images.get(&app.ui.now.img).is_some_and(|i| !i.px.is_empty());
                if app.ui.now.offer_art(url, covers::Quality::metadata(spotify::num(&v, "img_side")), ready) {
                    tidy_art(app);
                }
                let from=text(&v,"from");
                if !from.is_empty(){app.ui.now.from=from;}
                now_changed(app);
            }
        }
        "position" if app.ui.now.active && app.ahead.uri.is_none() => {
            // A Soloist position anchor can arrive without a new full playback snapshot.
            if let Some(pos) = v.get("pos").and_then(Value::u64) {
                let previous = app.ui.now.position(Instant::now());
                app.ui.now.pos_ms = (pos as f64).min(app.ui.now.dur_ms.max(0.0));
                app.ui.now.at = Instant::now();
                position_changed(app, previous);
            }
        }
        // A command failed; the page sends the real state next, which replaces any guess.
        "error" => {
            app.ahead = Ahead::default();
            toast(app, text(&v, "msg"));
        }
        // Spotify's player couldn't play a song: the guess goes at once, and a moment later the page
        // says what came of it.
        "playFailing" => app.ahead = Ahead::default(),
        "playFailed" => {
            toast(app, text(&v, "msg"));
            log_line(PLAYBACK_LOG, "Soloist reported a playback failure.");
        }
        // The debug fixture can inject malformed JSON images to exercise the same bounds.
        #[cfg(debug_assertions)]
        "image" => {
            let key = text(&v, "key");
            let size = v.get("size").and_then(Value::u64).and_then(|s| u32::try_from(s).ok()).unwrap_or(0);
            let px = covers::pixel_bytes(size).and_then(|len| {
                v.get("px")?.str().filter(|s| s.len() <= len.div_ceil(3) * 4).and_then(encoding::base64)
            });
            on_cover(app, &key, size, px.unwrap_or_default());
        }
        "log" => debug_log(&text(&v, "msg")),
        "engineFailed" => {
            engine::stop();
            app.ui.status = Status::Failed;
            app.ui.status_msg = text(&v, "msg");
            app.ui.forget_pending();
            sync_keys(app);
            now_changed(app);
        }
        "engineCrashed" => {
            if app.ui.status == Status::SignedOut { return; }
            debug_log("player process ended; restarting");
            // Only crashes in quick succession count towards giving up.
            if app.engine_at.elapsed() > ENGINE_STABLE {
                app.restarts = 0;
            }
            app.restarts += 1;
            // A dead playback socket does not invalidate the separate OAuth transaction.
            // Keep the Web API worker alive so a pending permission grant can still finish.
            app.ui.status = Status::Connecting;
            app.ui.status_msg.clear();
            app.ui.now = panel::Playing::default();
            app.cover_lookup.clear();
            app.ahead = Ahead::default();
            app.skip_to = None;
            if app.restarts <= 5 {
                unsafe {
                    SetTimer(Some(app.main), T_RESTART, 2000 * app.restarts, None);
                }
            } else {
                app.ui.status = Status::Failed;
                app.ui.status_msg = "The player keeps stopping. Try again in a moment.".into();
            }
            sync_keys(app);
            now_changed(app);
        }
        _ => {}
    }
}

fn start_engine(app: &mut App) {
    app.engine_at = Instant::now();
    engine::start(app.main, WM_ENGINE, false);
}

/// Closes the player page. Nothing it was doing survives: what's playing is cleared, and covers
/// and songs on their way are asked for again once it is back.
fn stop_engine(app: &mut App) {
    cancel_sleep(app);
    unsafe { let _=KillTimer(Some(app.main),T_RESTART); }
    engine::stop();
    if app.ui.status == Status::Waiting {
        // The sign-in's secret was in the page.
        auth::cancel();
    }
    if app.ui.status != Status::SignedOut {
        app.ui.status = Status::Starting;
    }
    app.ui.now = panel::Playing::default();
    app.cover_lookup.clear();
    app.superseded.clear();
    app.ui.adding = false;
    app.ui.forget_pending();
    app.ahead = Ahead::default();
    app.skip_to = None;
    app.playlists_at = None;
    app.ui.playlists_retry_at = None;
    app.library_loading = false;
}

/// The app takes the media keys while signed in, unless they are switched off in Settings, and the
/// user's own shortcuts.
fn sync_keys(app: &mut App) {
    let on = app.ui.signed_in();
    keys::set_live(on && app.ui.flags.keys);
    app.ui.shortcuts.sync(app.main, on);
}

/// Leaves a shortcut that was waiting for its keys as it was.
fn stop_recording(app: &mut App) {
    if app.ui.shortcuts.recording() {
        app.ui.shortcuts.stop();
        sync_keys(app);
        invalidate(app.panel);
    }
}

/// A key pressed while the flyout has the focus: true when a shortcut being recorded took it.
fn record_key(app: &mut App, key: VIRTUAL_KEY, repeat: bool) -> bool {
    let recording = app.ui.shortcuts.recording();
    let taken = app.ui.shortcuts.key(app.main, key, repeat);
    if recording {
        sync_keys(app);
        invalidate(app.panel);
    }
    taken
}

/// A key let go in the flyout: true on the shortcuts screen, which shows the modifiers held.
fn key_let_go(app: &mut App) -> bool {
    if app.ui.shortcuts.released() {
        invalidate(app.panel);
    }
    app.ui.view == View::Shortcuts
}

/// One of the user's own shortcuts was pressed, in any program.
fn shortcut(app: &mut App, i: usize) {
    match i {
        shortcuts::PLAY => media_key(app, VK_MEDIA_PLAY_PAUSE),
        shortcuts::NEXT => media_key(app, VK_MEDIA_NEXT_TRACK),
        shortcuts::PREVIOUS => media_key(app, VK_MEDIA_PREV_TRACK),
        shortcuts::BACK_10 | shortcuts::FORWARD_10 => {
            let n=&mut app.ui.now;
            if !n.active || n.dur_ms<=0.0 {return}
            let now=Instant::now();
            let offset=if i==shortcuts::BACK_10 {-10000.0}else{10000.0};
            let ms=(n.position(now)+offset).clamp(0.0,n.dur_ms).round();
            if engine::try_send(format!(r#"{{"t":"seek","ms":{ms}}}"#)){
                n.pos_ms=ms;
                n.at=now;
                now_changed(app);
            }
        }
        _ => {
            nudge_volume(app, if i == shortcuts::VOLUME_UP { 1.0 } else { -1.0 });
            // Closing the flyout saves the volume, but here it may not be open.
            save_volume(app);
        }
    }
}

fn media_key(app: &mut App, key: VIRTUAL_KEY) {
    match key {
        // With nothing playing it plays the last playlist again, like the widget.
        VK_MEDIA_PLAY_PAUSE if !app.ui.now.active && app.last.is_some() && app.ui.status == Status::Ready => resume_last(app),
        VK_MEDIA_PLAY_PAUSE => act(app, Act::Toggle),
        VK_MEDIA_NEXT_TRACK => act(app, Act::Next),
        VK_MEDIA_PREV_TRACK => act(app, Act::Prev),
        VK_MEDIA_STOP if app.ui.now.active && !app.ui.now.paused => act(app, Act::Toggle),
        _ => {}
    }
}

// ---- Actions ----------------------------------------------------------------------------------

/// Send synthetic browser navigation to the isolated test harness without logging URLs.
fn open_in_browser(url: &str) {
    #[cfg(debug_assertions)]
    if std::env::var_os("SPOTIBARX_NO_BROWSER").is_some() {
        transport::test_browser(url.to_owned());
        return;
    }
    auth::open_browser(url);
}

/// A one-shot worker per explicit check/download; no permanent updater or polling timer.
fn update_worker(app: &mut App, task: impl FnOnce() -> update::Outcome + Send + 'static) -> bool {
    if app.update_request.is_some() { return false; }
    let (tx, rx) = std::sync::mpsc::channel();
    let hwnd = app.main.0 as usize;
    if std::thread::Builder::new().name("release-update".into()).spawn(move || {
        let result = task();
        let _ = tx.send(result);
        unsafe { let _ = PostMessageW(Some(HWND(hwnd as *mut _)), WM_UPDATE, WPARAM(0), LPARAM(0)); }
    }).is_err() { return false; }
    app.update_request = Some(rx);
    true
}

fn check_update(app: &mut App, manual: bool) {
    if app.update_request.is_some() { return; }
    if !manual {
        if !app.ui.flags.auto_updates || matches!(app.ui.update, update::State::Available(_)) { return; }
        let now = library_cache::now();
        let last = u64::from(store::get_u32("LastUpdateCheck", 0));
        if now >= last && now - last < update::CHECK_EVERY { return; }
    }
    if update_worker(app, || update::Outcome::Checked(update::check())) {
        app.update_manual = manual;
        store::set_u32("LastUpdateCheck", library_cache::now().min(u64::from(u32::MAX)) as u32);
        app.ui.update = update::State::Checking;
    } else {
        app.ui.update = update::State::Error("Couldn't start update check. Try again.".into());
    }
    invalidate(app.panel);
}

fn update_act(app: &mut App) {
    if app.update_request.is_some() { return; }
    if let update::State::Available(release) = &app.ui.update {
        if !app.ui.update_installed {
            open_in_browser(update::RELEASES);
            return;
        }
        let release = release.clone();
        // Clicking Install vX.Y.Z is the explicit approval to download and restart.
        if update_worker(app, move || update::Outcome::Downloaded(update::download(release))) {
            app.ui.update = update::State::Downloading;
        } else {
            app.ui.update = update::State::Error("Couldn't start download. Try again.".into());
        }
    } else {
        check_update(app, true);
    }
}

fn update_ready(app: &mut App) {
    let Some(rx) = app.update_request.take() else { return };
    match rx.try_recv() {
        Ok(update::Outcome::Checked(result)) => {
            if !app.update_manual && !app.ui.flags.auto_updates {
                app.ui.update = update::State::Idle;
            } else {
                app.ui.update = match result {
                    Ok(None) => update::State::Current,
                    Ok(Some(release)) => {
                        if panel_visible(app) { toast(app, "A new SpotibarX version is available in Settings."); }
                        else { app.update_notice = true; }
                        update::State::Available(release)
                    }
                    Err(error) => update::State::Error(error),
                };
            }
        }
        Ok(update::Outcome::Downloaded(result)) => {
            match result.and_then(|(release, bytes)| install::update_and_restart(&bytes, release.version)) {
                Ok(()) => unsafe { let _ = PostMessageW(Some(app.main), WM_QUIT_APP, WPARAM(0), LPARAM(0)); },
                Err(error) => app.ui.update = update::State::Error(error),
            }
        }
        Err(_) => app.ui.update = update::State::Error("Update request failed. Try again.".into()),
    }
    invalidate(app.panel);
}

fn choose_option(app:&mut App,i:usize){
    use browse::Action;
    let Some((_,action))=app.ui.picker.rows().into_iter().nth(i) else{return};
    let ui=&mut app.ui;
    match action {
        Action::Close=>ui.picker.close(),
        Action::Back=>ui.picker.back(),
        Action::More=>ui.picker.more(),
        Action::Copy=>{
            let copied=browse::song_link(&ui.now.uri).is_some_and(|s|
                field::copy_checked(app.panel,&s.encode_utf16().collect::<Vec<_>>()));
            ui.picker.close();
            toast(app,if copied {"Song link copied"} else {"Could not copy song link."});
        }
        Action::Lookup(kind)=>ui.picker.resolve(kind,&ui.now.uri,ui.now.details_pending),
        Action::Devices=>ui.picker.load("devices","","Spotify Connect",0),
        Action::Sleep=>{act(app,Act::SleepMenu);return;}
        Action::Transfer(id)=>ui.picker.load("connect",&id,"Spotify Connect",0),
        Action::Album(id,name)=>ui.picker.load("album",&id,&name,0),
        Action::Play(album,id)=>{
            ui.picker.close();
            play(app,&format!("spotify:album:{album}"),From::Song(&format!("spotify:track:{id}")));
        }
        Action::Disabled=>return,
    }
    app.ui.focus=Some(if app.ui.picker.open {Act::Choice(0)}else{Act::Options});
    app.ui.hover=None;
    invalidate(app.panel);
}

/// The native wizard already collected the Client ID; reuse it without the
/// duplicate form, while retaining the same PKCE and loopback callback.
fn start_guided_authorization(app:&mut App) {
    let client=store::client_id();
    if auth::begin_direct(app.main, WM_AUTH, &client) {
        app.ui.status=Status::Waiting;
        app.ui.status_msg="Step 5 of 6: Finish in your browser.".into();
        engine::send(format!(r#"{{"t":"authUrl","client":{}}}"#,js(&client)));
    } else {
        app.ui.status=Status::SignedOut;
        app.ui.status_msg=format!("Could not start Spotify authorization on {}. Check that the port is available and try Sign in again.",auth::ADDR);
    }
}

fn act(app: &mut App, a: Act) {
    if matches!(a, Act::Toggle | Act::SignOut) {
        drop_jump(app);
    }
    let n = &app.ui.now;
    match a {
        Act::SignIn => {
            if soloist::initial_needed() {
                app.ui.status = Status::Starting;
                engine::send(r#"{"t":"setup"}"#.into());
                invalidate(app.panel);
                return;
            }
            if app.guided_setup {start_guided_authorization(app);return;}
            // The browser opens SpotibarX's setup page, which asks for the person's own Spotify app
            // (filled in with the one saved) and then goes on to Spotify's sign-in.
            match auth::begin(app.main, WM_AUTH, &store::client_id()) {
                Some(url) => {
                    open_in_browser(&url);
                    app.ui.status = Status::Waiting;
                    app.ui.status_msg.clear();
                }
                None => {
                    app.ui.status = Status::SignedOut;
                    app.ui.status_msg = format!("Another program is using {}. Close it and try again.", auth::ADDR);
                }
            }
        }
        Act::Retry => {
            let configure = app.ui.status != Status::Pairing;
            app.restarts = 0;
            stop_engine(app);
            app.ui.status = Status::Starting;
            engine::start(app.main, WM_ENGINE, configure);
        }
        Act::Toggle => {
            // A second press can arrive before Soloist publishes the previous playback state.
            // Send the action matching the optimistic UI, rather than toggling the engine's stale state.
            engine::send(if !n.active { r#"{"t":"toggle"}"# } else if n.paused { r#"{"t":"resume"}"# } else { r#"{"t":"pause"}"# }.into());
            if n.active {
                // Show the change at once; Spotify's state confirms it a moment later.
                let pos = n.position(Instant::now());
                let now = &mut app.ui.now;
                now.pos_ms = pos;
                now.at = Instant::now();
                now.paused = !now.paused;
                sync_tick(app);
            }
        }
        // Early in a song, previous goes to the song before; later it may restart this one, so
        // only the first case is shown ahead of Spotify.
        Act::Prev if n.active && n.position(Instant::now()) >= 3000.0 && app.skip_to.is_none() => {
            engine::send("{\"t\":\"prev\"}".into());
        }
        Act::Prev if n.active => skip(app, -1),
        Act::Next if n.active => skip(app, 1),
        // Shown at once and sent as the value shown, so the app alone decides what comes next.
        Act::Shuffle if n.active => {
            let on = !n.shuffle;
            app.ui.now.shuffle = on;
            app.ahead.shuffle = Some(on);
            app.ahead.touch();
            engine::send(format!("{{\"t\":\"shuffle\",\"on\":{on}}}"));
        }
        Act::Repeat if n.active => {
            // Off, the playlist, the song.
            let mode = (n.repeat + 1) % 3;
            app.ui.now.repeat = mode;
            app.ahead.repeat = Some(mode);
            app.ahead.touch();
            engine::send(format!("{{\"t\":\"repeat\",\"mode\":{mode}}}"));
        }
        Act::LyricsView if app.ui.flags.lyrics => {
            if app.ui.view == View::Lyrics {
                close_lyrics(app);
            } else if !matches!(app.ui.view,View::Settings|View::Shortcuts) {
                app.ui.lyric_return = Some((app.ui.view,app.ui.scroll));
                if app.ui.view==View::Queue{app.ui.clear_queue();}
                unsafe { let _ = KillTimer(Some(app.panel), T_CARET); }
                app.ui.view = View::Lyrics;
                app.ui.lyric_reset();
                app.ui.focus = Some(Act::LyricsView);
                app.ui.vol_open = false;
                app.ui.hover = None;
                app.ui.pressed = None;
            }
        }
        Act::LyricLine(i) if app.ui.view == View::Lyrics && n.active => {
            if let Some(ms) = app.ui.lyrics.lines().get(i).and_then(|l| l.ms).filter(|&ms| ms as f64 <= n.dur_ms) {
                engine::send(format!(r#"{{"t":"seek","ms":{ms}}}"#));
                app.ui.now.pos_ms = ms as f64;
                app.ui.now.at = Instant::now();
                app.ui.lyric_manual = None;
            }
        }
        Act::Options if app.ui.signed_in() || app.ui.sleep_active() => {
            app.ui.sleep_open=false;
            app.ui.vol_open=false;
            let signed_in=app.ui.signed_in();
            app.ui.picker.show(signed_in && n.active && spotify::track_uri(&n.uri),signed_in);
            app.ui.focus=Some(if signed_in {Act::Choice(0)}else{Act::SleepMenu});
            app.ui.hover=None;
            invalidate(app.panel);
            return;
        }
        Act::Choice(i) if app.ui.picker.open => {
            choose_option(app,i);
            return;
        }
        Act::VolumeMenu => {
            app.ui.sleep_open=false;
            app.ui.vol_open = !app.ui.vol_open;
        }
        Act::SleepMenu if app.ui.signed_in() || app.ui.sleep_active() => {
            app.ui.picker.close();
            app.ui.vol_open=false;
            app.ui.sleep_open = !app.ui.sleep_open;
            app.ui.focus=Some(if !app.ui.sleep_open{Act::Options}else if app.ui.signed_in(){Act::SleepMinutes(15)}else{Act::SleepCancel});
            if app.ui.sleep_open{unsafe{let _=KillTimer(Some(app.panel),T_CARET);}}
        }
        Act::SleepAdjust(up) if app.ui.sleep_open && app.ui.signed_in() => {
            adjust_minutes(&mut app.ui,if up {1}else{-1});
        }
        Act::SleepCustom if app.ui.sleep_open && app.ui.signed_in() => {
            app.ui.sleep_track=None;
            arm_sleep(app,Instant::now()+Duration::from_secs(u64::from(app.ui.minutes)*60));
            app.ui.sleep_open=false;
            app.ui.focus=Some(Act::Options);
        }
        Act::SleepEnd if app.ui.sleep_open && app.ui.signed_in() && n.active && n.dur_ms>0.0 => {
            app.ui.sleep_track=Some(n.uri.clone());
            app.ui.sleep_open=false;
            app.ui.focus=Some(Act::Options);
        }
        Act::SleepMinutes(m) if app.ui.sleep_open && app.ui.signed_in() && panel::SLEEP_MINUTES.contains(&m) => {
            app.ui.sleep_track=None;
            arm_sleep(app,Instant::now()+Duration::from_secs(u64::from(m)*60));
            app.ui.sleep_open=false;
            app.ui.focus=Some(Act::Options);
        }
        Act::SleepCancel if app.ui.sleep_open => {
            cancel_sleep(app);
            app.ui.focus=Some(Act::Options);
        }
        Act::AllowLiked => engine::send("{\"t\":\"liked\"}".into()),
        Act::AddSong if !app.ui.adding => {
            if let Some(pl) = app.ui.add_to() {
                engine::send(format!(
                    "{{\"t\":\"add\",\"id\":{},\"uri\":{},\"name\":{},\"artists\":{},\"ms\":{}}}",
                    js(&pl.id), js(&n.uri), js(&n.name), js(&n.artists), n.dur_ms.round()
                ));
                app.ui.adding = true;
            }
        }
        Act::Mute => {
            let v = match app.ui.muted_from.take() {
                Some(before) if app.ui.volume <= 0.001 => before.max(0.05),
                _ => {
                    app.ui.muted_from = Some(app.ui.volume);
                    0.0
                }
            };
            set_volume(app, v);
        }
        Act::Playlist(i) => {
            if app.ui.playlist(i).is_none() {
                return;
            }
            app.ui.main_scroll = app.ui.scroll;
            app.ui.scroll_to(0.0);
            app.ui.view = View::Playlist(i);
            load_tracks(app, i);
        }
        Act::PlaylistsTab => {
            if app.ui.view==View::Main{return}
            if app.ui.view==View::Queue{app.ui.clear_queue();}
            end_search(app);
            app.ui.view=View::Main;
            app.ui.scroll_to(app.ui.main_scroll);
        }
        Act::Queue => {
            if app.ui.view==View::Queue{return}
            if app.ui.view==View::Main{app.ui.main_scroll=app.ui.scroll;}
            end_search(app);
            app.ui.clear_queue();
            app.ui.view=View::Queue;
            app.ui.scroll_to(0.0);
            request_queue(app,true);
        }
        Act::RefreshQueue => request_queue(app,true),
        Act::Recent => {
            if app.ui.view==View::Recent{return}
            if app.ui.view==View::Main{app.ui.main_scroll=app.ui.scroll;}
            if app.ui.view==View::Queue{app.ui.clear_queue();}
            end_search(app);
            app.ui.view=View::Recent;
            app.ui.scroll_to(0.0);
            request_recent(app,false);
        }
        Act::RefreshRecent => request_recent(app,true),
        Act::AllowRecent => engine::send(r#"{"t":"allowRecent"}"#.into()),
        Act::Search => {
            if let View::Playlist(_) = app.ui.view {
                app.ui.songs_scroll = app.ui.scroll;
                app.ui.sifting = true;
            } else {
                if app.ui.view==View::Main{app.ui.main_scroll=app.ui.scroll;}
                if app.ui.view==View::Queue{app.ui.clear_queue();}
                app.ui.view = View::Search;
                // The playlists that didn't load last time are tried again.
                app.ui.tracks.retain(|_, t| t.readable || t.msg.is_none());
            }
            app.ui.scroll_to(0.0);
            app.ui.focus = Some(Act::SearchBox);
            caret_moved(app);
        }
        Act::ClearSearch => {
            app.ui.search.field = field::Field::default();
            app.ui.focus = Some(Act::SearchBox);
            typed(app);
            caret_moved(app);
        }
        Act::Back if app.ui.view == View::Lyrics => close_lyrics(app),
        Act::Back if app.ui.view == View::Queue => {
            app.ui.clear_queue();
            app.ui.view=View::Main;
            end_search(app);
            app.ui.scroll_to(app.ui.main_scroll);
        }
        Act::Back if app.ui.view == View::Shortcuts => {
            stop_recording(app);
            app.ui.view = View::Settings;
        }
        Act::Back if app.ui.view == View::Settings => {
            let (view,scroll)=app.ui.settings_return.take().unwrap_or((View::Main,app.ui.main_scroll));
            app.ui.view=view;
            app.ui.theme_open=false;
            app.ui.scroll_to(scroll);
            if view==View::Queue{request_queue(app,false);}
        }
        // From the search in a playlist to all of its songs.
        Act::Back if app.ui.sifting => {
            end_search(app);
            app.ui.scroll_to(app.ui.songs_scroll);
        }
        Act::Back => {
            app.ui.view = View::Main;
            end_search(app);
            app.ui.scroll_to(app.ui.main_scroll);
        }
        Act::PlayAll => {
            // From the first song.
            if let View::Playlist(i) = app.ui.view {
                if let Some(uri) = app.ui.playlist(i).map(|p| p.uri.clone()) {
                    play(app, &uri, From::Index(0));
                }
            }
        }
        Act::ShuffleAll => {
            if let View::Playlist(i) = app.ui.view {
                if let Some(pl) = app.ui.playlist(i).cloned() {
                    let start = random_start(&pl, app.ui.tracks.get(&pl.id));
                    play(app, &pl.uri, From::Shuffled(start));
                }
            }
        }
        Act::Settings => {
            if app.ui.view == View::Main {
                app.ui.main_scroll = app.ui.scroll;
            }
            app.ui.settings_return=Some((app.ui.view,app.ui.scroll));
            app.ui.scroll_to(0.0);
            app.ui.flags.startup = store::starts_with_windows();
            app.ui.section=Section::General;
            app.ui.view = View::Settings;
        }
        Act::SettingsSection(section) if app.ui.view==View::Settings => {
            app.ui.section=section;
            app.ui.theme_open=false;
            app.ui.hover=None;
            app.ui.focus=Some(Act::SettingsSection(section));
        }
        Act::ThemeMenu => {
            app.ui.theme_open = !app.ui.theme_open;
            app.ui.focus = if app.ui.theme_open { Some(Act::Theme(app.ui.flags.theme.min(3))) } else { Some(Act::ThemeMenu) };
        }
        Act::Theme(i) => {
            app.ui.theme_open = false;
            app.ui.focus = Some(Act::ThemeMenu);
            app.ui.flags.theme = i;
            store::set_u32("Theme", i as u32);
            apply_theme(app);
        }
        Act::Glass if app.ui.flags.theme == 3 => {}
        Act::Glass => {
            app.ui.flags.glass = !app.ui.flags.glass;
            store::set_u32("Glass", app.ui.flags.glass as u32);
            remake(app);
        }
        Act::BandText => {
            app.ui.flags.band_text = !app.ui.flags.band_text;
            store::set_u32("BandText", app.ui.flags.band_text as u32);
            // Preserve the migrated choice when the new title and artist switches diverge.
            store::set_u32("BandArtist", app.ui.flags.band_option(panel::BandOption::Artist) as u32);
        }
        Act::BandOption(option) => {
            let value = !app.ui.flags.band_option(option);
            app.ui.flags.band_options[option as usize] = value;
            store::set_u32(option.key(), value as u32);
        }
        Act::BandScroll => {
            app.ui.flags.band_scroll = !app.ui.flags.band_scroll;
            store::set_u32("BandScroll", app.ui.flags.band_scroll as u32);
        }
        Act::SongCovers => {
            app.ui.flags.song_covers = !app.ui.flags.song_covers;
            store::set_u32("SongCovers", app.ui.flags.song_covers as u32);
            if !app.ui.flags.song_covers { tidy_art(app); }
        }
        Act::LyricsEnabled => {
            app.ui.flags.lyrics = !app.ui.flags.lyrics;
            store::set_u32("Lyrics", app.ui.flags.lyrics as u32);
            if !app.ui.flags.lyrics { close_lyrics(app); }
        }
        Act::MotionEffects => {
            app.ui.flags.motion = !app.ui.flags.motion;
            store::set_u32("MotionEffects", app.ui.flags.motion as u32);
            MOTION.store(app.ui.flags.motion, Ordering::Relaxed);
            if !app.ui.flags.motion && app.fading {
                fade_step(app);
            }
        }
        Act::BandProgress => {
            app.ui.flags.band_progress = !app.ui.flags.band_progress;
            store::set_u32("BandProgress", app.ui.flags.band_progress as u32);
        }
        Act::AutoUpdates => {
            app.ui.flags.auto_updates = !app.ui.flags.auto_updates;
            store::set_u32("AutoUpdates", u32::from(app.ui.flags.auto_updates));
            if app.ui.flags.auto_updates { check_update(app, false); }
        }
        Act::CheckUpdate => update_act(app),
        Act::Startup => {
            store::set_start_with_windows(!store::starts_with_windows());
            app.ui.flags.startup = store::starts_with_windows();
        }
        Act::MediaKeys => {
            app.ui.flags.keys = !app.ui.flags.keys;
            store::set_u32("MediaKeys", app.ui.flags.keys as u32);
            sync_keys(app);
        }
        Act::Shortcuts => {
            app.ui.view = View::Shortcuts;
            sync_keys(app); // tries again those another program had
        }
        Act::Shortcut(i) => {
            app.ui.shortcuts.record(i);
            sync_keys(app);
        }
        Act::ClearShortcut(i) => {
            app.ui.shortcuts.clear(i);
            app.ui.focus = Some(Act::Shortcut(i));
            sync_keys(app);
        }
        Act::SignOut => {
            app.guided_setup=false;
            app.ui.settings_return=None;
            cancel_sleep(app);
            app.ui.clear_queue();
            app.ui.set_pins(Vec::new());
            app.ui.recent=Tracks::default();
            app.ui.recent_at=None;
            close_lyrics(app);
            app.ui.view = View::Main;
            // Forgotten here as well as in the page, which may be restarting and would otherwise
            // be handed the old sign-in when it is back.
            store::set_refresh_token(None);
            store::LastPlayed::forget();
            let _ = std::fs::remove_file(store::data_dir().join(PLAYBACK_LOG));
            app.last = None;
            app.ui.remembered = false;
            app.ui.clear_art();
            engine::stop();
            start_engine(app);
        }
        Act::Cancel => {
            app.guided_setup=false;
            // Stop waiting for the browser: the listener lets go of its port.
            auth::cancel();
            app.ui.status = Status::SignedOut;
            app.ui.status_msg.clear();
        }
        Act::SpotifySetup => {
            app.guided_setup=false;
            app.ui.settings_return=None;
            auth::cancel();
            app.ui.view = View::Main;
            app.restarts = 0;
            stop_engine(app);
            app.ui.status = Status::Starting;
            engine::start(app.main, WM_ENGINE, true);
        }
        Act::ReloadLibrary => request_library(app, true),
        Act::Quit => unsafe {
            // Posted: the window's teardown needs the app's state, which is in use here.
            let _ = PostMessageW(Some(app.main), WM_QUIT_APP, WPARAM(0), LPARAM(0));
        },
        // From its album: the only list a found song is known to be in.
        Act::Track(j) if app.ui.view == View::Recent => {
            if let Some(tr)=app.ui.recent.items.get(j).cloned().filter(|tr|spotify::track_uri(&tr.uri)){
                drop_jump(app);
                engine::send(format!(r#"{{"t":"play","context":{}}}"#,js(&tr.uri)));
                show_playing(app,&tr.uri,&tr);
            }
        }
        Act::Track(j) if app.ui.view == View::Search => {
            if let Some(f) = app.ui.search.found.get(j).cloned() {
                play(app, &f.album, From::Song(&f.track.uri));
                show_playing(app, &f.album, &f.track);
            }
        }
        Act::Track(j) => {
            if let View::Playlist(i) = app.ui.view {
                if let Some(pl) = app.ui.playlist(i).cloned() {
                    play_song(app, &pl, j);
                }
            }
        }
        Act::Own(j) => {
            if let Some(o) = app.ui.search.own.get(j).cloned() {
                if let Some(pl) = app.ui.own_song(&o).map(|s| s.0.clone()) {
                    play_song(app, &pl, o.at);
                }
            }
        }
        Act::ScanAll if app.ui.view==View::Search => {
            app.ui.search.scan_all=true;
            read_library(app);
        }
        Act::AllOwn => {
            app.ui.search.all = true;
            // The button is gone: the keyboard goes on from the first song it showed.
            app.ui.focus = app.ui.keyboard.then_some(Act::Own(panel::OWN_SHOWN));
            app.ui.reveal_focus();
        }
        _ => {}
    }
    now_changed(app);
}

/// The volume a step up or down (or several): 5%.
fn nudge_volume(app: &mut App, steps: f32) {
    set_volume(app, app.ui.volume + steps * 0.05);
}

fn save_volume(app: &App) {
    store::set_u32("Volume", (app.ui.volume * 100.0).round() as u32);
}

fn flush_volume(app:&mut App){
    if app.ui.signed_in(){
        set_volume(app,app.ui.volume);
        save_volume(app);
    }
}

fn set_volume(app: &mut App, v: f32) {
    unsafe {let _=KillTimer(Some(app.main),T_WHEEL_VOLUME);}
    let v = v.clamp(0.0, 1.0);
    app.ui.volume = v;
    if v > 0.001 {
        app.ui.muted_from = None;
    }
    engine::send(format!("{{\"t\":\"volume\",\"v\":{v}}}"));
    invalidate(app.panel);
    if app.ui.flags.band_style(app.taskbar_light, v <= 0.001).volume { redraw_band(app); }
}

/// The flyout's keys. Tab and Shift+Tab move between the controls, Up and Down between the rows
/// of a list, Enter presses the focused control and Space too (play or pause when nothing is
/// focused). Left and Right move a focused slider, else go to the previous or next song; Home and
/// End go to the first and last control; Escape closes the volume pop-up, empties the search box,
/// goes back or hides. While the search box has the focus its own keys come first. Held down
/// (`repeat`), a key moves or scrolls on, but presses nothing again.
fn panel_key(a: &mut App, key: VIRTUAL_KEY, shift: bool, ctrl: bool, repeat: bool) {
    if a.ui.picker.open {
        match key {
            VK_ESCAPE=>{a.ui.picker.back();a.ui.focus=Some(if a.ui.picker.open{Act::Choice(0)}else{Act::Options});}
            VK_TAB=>a.ui.move_focus(shift),
            VK_LEFT|VK_UP=>a.ui.move_focus(true),
            VK_RIGHT|VK_DOWN=>a.ui.move_focus(false),
            VK_RETURN|VK_SPACE if !repeat=>{
                match a.ui.focus {Some(Act::Choice(i))=>choose_option(a,i),Some(Act::SleepMenu)=>act(a,Act::SleepMenu),_=>{}}
            }
            _=>{}
        }
        invalidate(a.panel);
        return
    }
    if a.ui.sleep_open {
        match key {
            VK_ESCAPE => {a.ui.sleep_open=false;a.ui.focus=Some(Act::Options);}
            VK_TAB => a.ui.move_focus(shift),
            VK_LEFT | VK_UP => a.ui.move_focus(true),
            VK_RIGHT | VK_DOWN => a.ui.move_focus(false),
            VK_RETURN | VK_SPACE if !repeat => {if let Some(f)=a.ui.focus.filter(|f|matches!(f,Act::SleepMinutes(_)|Act::SleepCancel|Act::SleepEnd|Act::SleepCustom|Act::SleepAdjust(_))){act(a,f);}}
            _ => {}
        }
        invalidate(a.panel);
        return
    }
    if a.ui.editing() && !a.ui.vol_open && box_key(a, key, shift, ctrl) {
        return;
    }
    match key {
        VK_RETURN | VK_SPACE if repeat => {}
        VK_ESCAPE => {
            if a.ui.theme_open {
                a.ui.theme_open = false;
                a.ui.focus = Some(Act::ThemeMenu);
            } else if a.ui.vol_open {
                a.ui.vol_open = false;
                a.ui.focus = Some(Act::VolumeMenu);
            } else if a.ui.box_open() && !a.ui.search.field.is_empty() {
                act(a, Act::ClearSearch);
            } else if a.ui.view != View::Main {
                act(a, Act::Back);
                a.ui.focus = None;
            } else {
                close_panel(a);
            }
        }
        VK_TAB => a.ui.move_focus(shift),
        VK_DOWN | VK_UP | VK_LEFT | VK_RIGHT if a.ui.theme_open => {
            a.ui.move_focus(key == VK_UP || key == VK_LEFT);
        }
        VK_RETURN | VK_SPACE => match a.ui.focus.filter(|f| !f.slider()) {
            Some(f) if a.ui.keyboard => {
                act(a, f);
                // The view changed under the focus: the new one starts at its first control.
                if matches!(f, Act::Playlist(_) | Act::Back | Act::Settings | Act::Shortcuts | Act::Queue | Act::Recent | Act::PlaylistsTab) {
                    a.ui.focus = None;
                } else if f == Act::VolumeMenu && a.ui.vol_open {
                    a.ui.focus = None;
                    a.ui.move_focus(false);
                }
            }
            _ if key == VK_SPACE => act(a, Act::Toggle),
            _ => {}
        },
        VK_DOWN | VK_UP if a.ui.keyboard && a.ui.move_row(key == VK_UP) => {}
        VK_DOWN => glide(a, panel::STEP),
        VK_UP => glide(a, -panel::STEP),
        VK_NEXT => {
            let d = a.ui.viewport * 0.6;
            glide(a, d);
        }
        VK_PRIOR => {
            let d = -a.ui.viewport * 0.6;
            glide(a, d);
        }
        VK_RIGHT | VK_LEFT => {
            let sign = if key == VK_RIGHT { 1.0 } else { -1.0 };
            match a.ui.focus.filter(|f| f.slider() && a.ui.keyboard) {
                Some(Act::Seek) if a.ui.now.dur_ms > 0.0 => {
                    let pos = a.ui.now.position(Instant::now());
                    let ms = (pos + sign * 5000.0).clamp(0.0, a.ui.now.dur_ms);
                    engine::send(format!("{{\"t\":\"seek\",\"ms\":{}}}", ms.round()));
                    a.ui.now.pos_ms = ms;
                    a.ui.now.at = Instant::now();
                    sync_song_timer(a);
                }
                Some(Act::Volume) => nudge_volume(a, sign as f32),
                Some(_) => {}
                None if repeat => {}
                None => act(a, if key == VK_RIGHT { Act::Next } else { Act::Prev }),
            }
        }
        VK_HOME | VK_END => {
            a.ui.focus = None;
            a.ui.move_focus(key == VK_END);
        }

        _ => return,
    }
    sync_lyrics(a);
    invalidate(a.panel);
}

fn finish_drag(app: &mut App) {
    let Some((a, v)) = app.ui.drag.take() else { return };
    unsafe {
        let _ = ReleaseCapture();
    }
    match a {
        Act::Seek => {
            let ms = v as f64 * app.ui.now.dur_ms;
            engine::send(format!("{{\"t\":\"seek\",\"ms\":{}}}", ms.round()));
            app.ui.now.pos_ms = ms;
            app.ui.now.at = Instant::now();
            sync_song_timer(app);
        }
        Act::Volume => set_volume(app, v),
        _ => {}
    }
    sync_lyrics(app);
    invalidate(app.panel);
}

/// Native playlist menu, keeping the stable ID across Windows' modal menu loop.
fn favourite_menu(hwnd:HWND,pointer:Option<(f32,f32)>,mut pt:POINT)->bool{
    let Some(Some((id,on,dark,anchor,epoch)))=with(|a|{
        if !a.ui.signed_in() || a.ui.view!=View::Main || a.ui.picker.open || a.ui.vol_open || a.ui.sleep_open || a.ui.theme_open || a.ui.drag.is_some() || a.ui.grab.is_some(){return None}
        let action=if let Some((x,y))=pointer{a.ui.hit(x,y)?}else{a.ui.focus?};
        let Act::Playlist(i)=action else{return None};
        let control=a.ui.controls().into_iter().find(|c|c.action==action)?;
        let pl=a.ui.playlist(i)?;
        if pl.id.is_empty() || pl.id.len()>128 || !pl.id.bytes().all(|b|b.is_ascii_alphanumeric()){return None}
        let id=pl.id.clone();
        let on=!a.ui.is_pinned(&id);
        a.ui.focus=Some(action);
        a.ui.keyboard=pointer.is_none();
        a.ui.pressed=None;
        invalidate(hwnd);
        let anchor=POINT{x:(control.area.left*a.ui.scale) as i32,y:(control.area.bottom*a.ui.scale) as i32};
        Some((id,on,a.theme.dark,anchor,a.engine_at))
    }) else{return false};
    unsafe{
        if pointer.is_none(){
            pt=anchor;
            if !ClientToScreen(hwnd,&mut pt).as_bool(){return true}
        }
        menu_theme(dark);
        let Ok(menu)=CreatePopupMenu() else{return true};
        let label=if on{w!("Pin playlist")}else{w!("Unpin playlist")};
        if AppendMenuW(menu,MF_STRING,1,label).is_err(){
            let _=DestroyMenu(menu);
            return true;
        }
        let _=SetForegroundWindow(hwnd);
        let cmd=TrackPopupMenu(menu,TPM_RETURNCMD|TPM_RIGHTBUTTON,pt.x,pt.y,None,hwnd,None);
        let _=PostMessageW(Some(hwnd),WM_NULL,WPARAM(0),LPARAM(0));
        let _=DestroyMenu(menu);
        if cmd.0==1{
            with(|a|{
                if a.engine_at!=epoch || !a.ui.signed_in() || !a.ui.playlists.iter().flatten().any(|p|p.id==id){return}
                if !engine::try_send(format!(r#"{{"t":"pin","id":{},"on":{on}}}"#,js(&id))){
                    toast(a,"Couldn’t save favourites. Try again.");
                }
            });
        }
    }
    true
}

/// Native song menu; never hold the app RefCell borrow across TrackPopupMenu.
fn song_menu(hwnd: HWND, pointer: Option<(f32, f32)>, mut pt: POINT) {
    if favourite_menu(hwnd,pointer,pt){return}
    let Some(Some((song, choices, dark, anchor, epoch))) = with(|a| {
        if !a.ui.signed_in() || a.ui.adding || a.ui.picker.open || a.ui.vol_open || a.ui.sleep_open || a.ui.theme_open || a.ui.drag.is_some() || a.ui.grab.is_some() { return None; }
        let action = if let Some((x,y)) = pointer { a.ui.hit(x,y)? } else { a.ui.focus? };
        let control = a.ui.controls().into_iter().find(|c| c.action == action)?;
        let (song, source) = a.ui.song_menu_target(action)?;
        if !spotify::track_uri(&song.uri) { return None; }
        let song = song.clone();
        let source = source.cloned();
        let mut choices = Vec::new();
        if let Some(pl) = source.as_ref().filter(|p| p.own && !panel::is_liked(&p.uri) && !p.snapshot.is_empty()) {
            choices.push((pl.clone(),true));
        }
        for pl in a.ui.playlists.iter().flatten().filter(|p| p.own && !panel::is_liked(&p.uri)) {
            if source.as_ref().is_some_and(|p| p.id == pl.id) ||
                a.ui.tracks.get(&pl.id).is_some_and(|t| t.readable && t.items.iter().any(|tr| tr.uri == song.uri || tr.playlist_uri() == song.playlist_uri())) { continue; }
            choices.push((pl.clone(),false));
        }
        if choices.is_empty() { return None; }
        a.ui.focus = Some(action);
        a.ui.keyboard = pointer.is_none();
        a.ui.pressed = None;
        invalidate(hwnd);
        let anchor = POINT { x: (control.area.left*a.ui.scale) as i32, y: (control.area.bottom*a.ui.scale) as i32 };
        Some((song,choices,a.theme.dark,anchor,a.engine_at))
    }) else { return };
    unsafe {
        if pointer.is_none() {
            pt = anchor;
            if !ClientToScreen(hwnd,&mut pt).as_bool() { return; }
        }
        menu_theme(dark);
        let Ok(menu) = CreatePopupMenu() else { return };
        for (i,(pl,remove)) in choices.iter().enumerate() {
            // Names are remote input. A literal ampersand must not become a mnemonic.
            let name: String = pl.name.chars().filter(|c| !c.is_control() && !matches!(*c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')).take(100).collect();
            let name = name.replace('&',"&&");
            let label = if *remove { format!("Remove from {name} (all copies)") } else { format!("Add to {name}") };
            let wide: Vec<u16> = label.encode_utf16().chain([0]).collect();
            if AppendMenuW(menu, MF_STRING, i+1, PCWSTR(wide.as_ptr())).is_err() {
                let _ = DestroyMenu(menu);
                return;
            }
        }
        let _ = SetForegroundWindow(hwnd);
        let cmd = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON, pt.x, pt.y, None, hwnd, None);
        let _ = PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0));
        let _ = DestroyMenu(menu);
        let Some((pl,remove)) = (cmd.0 as usize).checked_sub(1).and_then(|i| choices.get(i)) else { return };
        with(|a| {
            if a.engine_at != epoch || !a.ui.signed_in() || a.ui.adding { return; }
            let Some(current) = a.ui.playlists.iter().flatten().find(|p| p.id == pl.id && p.own && !panel::is_liked(&p.uri)) else { return };
            // If the source changed while the menu was open, do not remove from a stale snapshot.
            if *remove && current.snapshot != pl.snapshot {
                toast(a,"Playlist changed. Open the menu again.");
                return;
            }
            let uri = if *remove { song.playlist_uri() } else { &song.uri };
            if !spotify::track_uri(uri) { return; }
            let name: String = song.name.chars().take(512).collect();
            let artists: String = song.artists.chars().take(512).collect();
            let img = if covers::valid_url(&song.img) { song.img.as_str() } else { "" };
            let msg = format!(r#"{{"t":"add","remove":{remove},"id":{},"uri":{},"name":{},"artists":{},"ms":{},"img":{},"snapshot":{}}}"#,
                js(&pl.id),js(uri),js(&name),js(&artists),song.ms,js(img),js(&pl.snapshot));
            if engine::try_send(msg) { a.ui.adding = true; }
            else { toast(a,"Spotify is busy. Try again."); }
            invalidate(hwnd);
        });
    }
}

/// The widget's and tray icon's right-click menu, which holds only Quit. A native menu, like the
/// taskbar's own, drawn light or dark to match the taskbar. Not called while the app's state is
/// borrowed: the menu runs its own message loop.
fn quit_menu() {
    let Some((main, dark)) = with(|a| {
        if panel_visible(a) {
            hide_panel(a);
        }
        (a.main, !a.taskbar_light)
    }) else {
        return;
    };
    const QUIT: usize = 1;
    unsafe {
        menu_theme(dark);
        let Ok(menu) = CreatePopupMenu() else { return };
        let _ = AppendMenuW(menu, MF_STRING, QUIT, w!("Quit SpotibarX"));
        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        // The menu closes when focus leaves it only if its owner is in front.
        let _ = SetForegroundWindow(main);
        let cmd = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_BOTTOMALIGN, pt.x, pt.y, None, main, None);
        let _ = PostMessageW(Some(main), WM_NULL, WPARAM(0), LPARAM(0));
        let _ = DestroyMenu(menu);
        if cmd.0 as usize == QUIT {
            let _ = PostMessageW(Some(main), WM_QUIT_APP, WPARAM(0), LPARAM(0));
        }
    }
}

/// Sets the app's popup menus light or dark. Windows has no public switch for this: uxtheme's
/// SetPreferredAppMode (ordinal 135) and FlushMenuThemes (136), present since Windows 10 1903.
/// Where they are missing the menu keeps Windows' light look.
fn menu_theme(dark: bool) {
    use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32};
    unsafe {
        let Ok(ux) = LoadLibraryExW(w!("uxtheme.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32) else { return };
        let mode = GetProcAddress(ux, PCSTR(135 as *const u8));
        let flush = GetProcAddress(ux, PCSTR(136 as *const u8));
        if let (Some(mode), Some(flush)) = (mode, flush) {
            let mode: extern "system" fn(i32) -> i32 = std::mem::transmute(mode);
            let flush: extern "system" fn() = std::mem::transmute(flush);
            mode(if dark { 2 } else { 3 }); // ForceDark, ForceLight
            flush();
        }
    }
}

// ---- Window procedures ------------------------------------------------------------------------

extern "system" fn main_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_TRAY => {
                let event = (lparam.0 & 0xFFFF) as u32;
                match event {
                    // A click opens the flyout; right-click offers Quit, as on the widget.
                    NIN_SELECT | NIN_KEYSELECT => {
                        with(toggle_panel);
                    }
                    WM_CONTEXTMENU => quit_menu(),
                    _ => {}
                }
                LRESULT(0)
            }
            WM_UPDATE => {
                with(update_ready);
                LRESULT(0)
            }
            WM_LYRICS => {
                with(lyrics_ready);
                LRESULT(0)
            }
            WM_ENGINE => {
                while let Some(event) = engine::next_message() {
                    with(|a| match event {
                        engine::Event::Message(raw) => on_engine(a, &raw),
                        engine::Event::Cover { url, size, pixels } => on_cover(a, &url, size, pixels),
                    });
                }
                LRESULT(0)
            }
            WM_AUTH => {
                let events = std::mem::take(&mut *auth::EVENTS.lock().unwrap());
                for e in events {
                    match e {
                        auth::Event::ClientId(id) => {
                            store::set_client_id(&id);
                            engine::send(format!("{{\"t\":\"authUrl\",\"client\":{}}}", js(&id)));
                        }
                        auth::Event::Redirect(r) => {
                            engine::send(format!(
                                "{{\"t\":\"code\",\"code\":{},\"state\":{},\"error\":{}}}",
                                js(&r.code),
                                js(&r.state),
                                js(&r.error)
                            ));
                            // The browser has the focus now, so Windows wouldn't let the flyout take
                            // it (and it could not close by itself). The taskbar widget shows the
                            // progress.
                            with(|a| {
                                // (Already signed in, letting SpotibarX add songs: nothing connects again.)
                                if r.error.is_empty() && a.ui.status != Status::Ready {
                                    a.ui.status = Status::Connecting;
                                }
                                a.ui.allowing = false;
                                invalidate(a.panel);
                            });
                        }
                    }
                }
                LRESULT(0)
            }
            WM_SHOW => {
                with(show_panel);
                LRESULT(0)
            }
            WM_QUIT_APP => {
                let _ = DestroyWindow(hwnd);
                LRESULT(0)
            }
            WM_BUTTONS => {
                with(|a| {
                    let landing = a.band.as_ref().is_some_and(|b| b.landing);
                    if a.band.as_mut().is_some_and(|b| b.take_buttons()) {
                        if landing {
                            save_band_place(a); // only now is it known where that is
                        }
                        sync_band(a);
                    }
                });
                LRESULT(0)
            }
            WM_MEDIAKEY => {
                with(|a| media_key(a, VIRTUAL_KEY(wparam.0 as u16)));
                LRESULT(0)
            }
            WM_HOTKEY => {
                with(|a| {
                    if let Some(i) = a.ui.shortcuts.pressed(wparam.0, lparam.0 as u32) {
                        shortcut(a, i);
                    }
                });
                LRESULT(0)
            }
            WM_TIMER => {
                if wparam.0 == T_WHEEL_VOLUME {
                    let _=KillTimer(Some(hwnd),T_WHEEL_VOLUME);
                    with(flush_volume);
                } else if wparam.0 == T_SLEEP {
                    let _=KillTimer(Some(hwnd),T_SLEEP);
                    with(sleep_elapsed);
                } else if wparam.0 == T_SKIP {
                    let _ = KillTimer(Some(hwnd), T_SKIP);
                    with(jump);
                } else if wparam.0 == T_RESTART {
                    let _ = KillTimer(Some(hwnd), T_RESTART);
                    with(|a|{
                        if engine::ready(){
                            a.engine_at=Instant::now();
                            engine::send(r#"{"t":"reconnect"}"#.into());
                        }else{start_engine(a);}
                    });
                } else if wparam.0 == T_ART_RETRY {
                    let _ = KillTimer(Some(hwnd), T_ART_RETRY);
                    with(|a| {
                        if panel_visible(a) { invalidate(a.panel); }
                        let key=band_shows(a).img;
                        if a.band.as_ref().is_some_and(|b|b.on_screen()) &&
                            a.ui.images.get(&key).is_some_and(|i|i.failed.is_some() && i.attempts<2) {
                            sync_band(a);
                        }
                    });
                } else if wparam.0 == T_BAND {
                    with(|a| {
                        sync_band_timer(a);
                        if a.band_timer { redraw_band(a); }
                    });
                } else if wparam.0 == T_RELAYOUT || wparam.0 == T_WATCH {
                    if wparam.0 == T_RELAYOUT {
                        let _ = KillTimer(Some(hwnd), T_RELAYOUT);
                    }
                    with(|a| {
                        let watch = wparam.0 == T_WATCH;
                        if let Some(b) = a.band.as_mut().filter(|b| b.placed()) {
                            if !watch || b.taskbar_changed() {
                                b.relayout();
                                sync_band(a);
                            } else if b.visibility_changed() {
                                sync_band(a);
                            }
                        } else if watch && !a.band.as_ref().is_some_and(|b| b.placed()) {
                            // Not placed yet: past the grace time the tray icon stands in.
                            sync_band(a);
                        }
                        if watch && a.ui.flags.band_style(a.taskbar_light, a.ui.volume <= 0.001).artwork && a.ui.images.get(&band_shows(a).img).is_some_and(|i| i.attempts<2 && i.failed.is_some_and(|t| t.elapsed() > Duration::from_secs(5)) && (i.px.is_empty() || i.requested <= (COVER_DIP * a.band.as_ref().map_or(1.0, |b| b.scale())).ceil() as u32)) { sync_band(a); }
                    });
                }
                LRESULT(0)
            }
            WM_SETTINGCHANGE | WM_DISPLAYCHANGE => {
                with(|a| {
                    a.ui.flags.motion = motion_preference();
                    MOTION.store(a.ui.flags.motion, Ordering::Relaxed);
                    if !a.ui.flags.motion && a.fading {
                        fade_step(a);
                    }
                    apply_theme(a);
                    if panel_visible(a) && (msg == WM_DISPLAYCHANGE || wparam.0 == SPI_SETWORKAREA.0 as usize) { place_panel(a); start_fade(a); }
                });
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
            // Only Quit (in Settings) ends the app: a stray WM_CLOSE, such as Alt+F4 while this hidden
            // window has the focus, would otherwise quit without a word.
            WM_CLOSE => LRESULT(0),
            WM_ENDSESSION => {
                if wparam.0 != 0 {
                    let _ = DestroyWindow(hwnd);
                }
                LRESULT(0)
            }
            WM_DESTROY => {
                with(|a| {
                    cancel_sleep(a);
                    save_volume(a);
                    a.ui.shortcuts.sync(hwnd, false);
                    if a.tray {
                        let _ = Shell_NotifyIconW(NIM_DELETE, &nid(a));
                    }
                });
                engine::stop();
                PostQuitMessage(0);
                LRESULT(0)
            }
            _ => {
                let (created, shell) = with(|a| (a.taskbar_created, a.shell_hook)).unwrap_or((0, 0));
                if shell != 0 && msg == shell {
                    // An app window opened, closed or was replaced: its taskbar button came or
                    // went, after a short animation.
                    if matches!(wparam.0 as u32, HSHELL_WINDOWCREATED | HSHELL_WINDOWDESTROYED | HSHELL_WINDOWREPLACED) {
                        SetTimer(Some(hwnd), T_RELAYOUT, 600, None);
                    }
                    return LRESULT(0);
                }
                if created != 0 && msg == created {
                    // Explorer restarted: the taskbar widget (or the fallback icon) goes back in.
                    with(|a| {
                        if a.tray {
                            update_tray(a, true, false);
                        }
                        if let Some(b) = a.band.as_mut().filter(|b| b.alive()) {
                            b.attach();
                        }
                        sync_band(a);
                    });
                    return LRESULT(0);
                }
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
        }
    }
}

fn dip_point(hwnd: HWND, lparam: LPARAM) -> (f32, f32) {
    let x = (lparam.0 & 0xFFFF) as i16 as f32;
    let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
    let s = panel_scale(hwnd);
    with(|a| popup_point(a, x / s, y / s)).unwrap_or((x / s, y / s))
}

extern "system" fn panel_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_PAINT => {
                if with(paint).is_none() {
                    let _ = ValidateRect(Some(hwnd), None);
                }
                LRESULT(0)
            }
            #[cfg(debug_assertions)]
            WM_COLOUR => {
                if wparam.0 == 1 {
                    preview::want_frame();
                    with(paint);
                }
                LRESULT(preview::colour_at(lparam.0 as u32 & 0xFFFF, lparam.0 as u32 >> 16))
            }
            WM_ERASEBKGND => LRESULT(1),
            WM_CLOSE => {
                if with(hide_panel).is_none() {
                    let _ = ShowWindow(hwnd, SW_HIDE);
                }
                LRESULT(0)
            }
            WM_ACTIVATE => {
                if (wparam.0 & 0xFFFF) as u32 == WA_INACTIVE {
                    with(|a| {
                        if panel_visible(a) {
                            hide_panel(a);
                        }
                    });
                }
                LRESULT(0)
            }
            WM_MOUSEMOVE => {
                let (x, y) = dip_point(hwnd, lparam);
                with(|a| {
                    if !a.tracking_leave {
                        let mut tme = TRACKMOUSEEVENT {
                            cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                            dwFlags: TME_LEAVE,
                            hwndTrack: hwnd,
                            dwHoverTime: 0,
                        };
                        let _ = TrackMouseEvent(&mut tme);
                        a.tracking_leave = true;
                    }
                    if a.ui.drag.is_some() || a.ui.pressed.is_some() {
                        a.ui.touched = (x, y);
                    }
                    if let Some((d, _)) = a.ui.drag {
                        let v = a.ui.slider_value(d, x);
                        a.ui.drag = Some((d, v));
                        if d == Act::Volume {
                            set_volume(a, v);
                        }
                        invalidate(hwnd);
                        return;
                    }
                    if a.ui.grab.is_some() {
                        a.ui.drag_bar(y);
                        sync_lyrics(a);
                        invalidate(hwnd);
                        return;
                    }
                    if a.ui.search.selecting {
                        let to = a.ui.search.at(&a.gfx, a.ui.logical_x(x));
                        a.ui.search.field.go(to, true);
                        caret_moved(a);
                        return;
                    }
                    if wparam.0 & 1 == 0 {
                        // Let go outside the flyout, which isn't told of that.
                        a.ui.pressed = None;
                    }
                    let h = a.ui.hit(x, y);
                    if h != a.ui.hover {
                        a.ui.hover = h;
                        // Pointing at a playlist starts loading its songs, so they are usually
                        // there by the time it is clicked.
                        if let Some(Act::Playlist(i)) = h {
                            load_tracks(a, i);
                        }
                        invalidate(hwnd);
                    }
                });
                LRESULT(0)
            }
            WM_MOUSELEAVE => {
                with(|a| {
                    a.tracking_leave = false;
                    if a.ui.drag.is_none() && a.ui.hover.take().is_some() {
                        invalidate(hwnd);
                    }
                });
                LRESULT(0)
            }
            WM_SETCURSOR => {
                let shape = with(|a| match a.ui.hover {
                    _ if a.ui.search.selecting => IDC_IBEAM,
                    Some(Act::SearchBox) => IDC_IBEAM,
                    Some(Act::ScrollBar | Act::QueueRow(_)) => IDC_ARROW,
                    None if a.ui.drag.is_none() => IDC_ARROW,
                    _ => IDC_HAND,
                });
                let cur = LoadCursorW(None, shape.unwrap_or(IDC_ARROW)).ok();
                SetCursor(cur);
                LRESULT(1)
            }
            WM_RBUTTONUP => {
                let (x,y) = dip_point(hwnd,lparam);
                let mut pt = POINT { x: (lparam.0 & 0xffff) as i16 as i32, y: ((lparam.0 >> 16) & 0xffff) as i16 as i32 };
                if ClientToScreen(hwnd,&mut pt).as_bool() { song_menu(hwnd,Some((x,y)),pt); }
                LRESULT(0)
            }
            WM_CONTEXTMENU => {
                if lparam.0 == -1 { song_menu(hwnd,None,POINT::default()); }
                LRESULT(0)
            }
            WM_LBUTTONDOWN => {
                let (x, y) = dip_point(hwnd, lparam);
                with(|a| {
                    if a.fade_to == 0.0 { retarget_fade(a, 1.0); }
                    // A press on a shortcut starts again as it is let go; one on its clear button is for it.
                    let clearing = matches!(a.ui.hit(x, y), Some(Act::ClearShortcut(_)));
                    if !clearing {
                        stop_recording(a);
                    }
                    // The pointer is in use: the focus ring hides (the focus moves to what was
                    // clicked, so Tab goes on from there).
                    a.ui.keyboard = false;
                    a.ui.touched = (x, y);
                    if let Some(h) = a.ui.hit(x, y).filter(|h| *h != Act::ScrollBar && !clearing) {
                        a.ui.focus = Some(h);
                    }
                    // A click away from the volume pop-up only closes it.
                    if (a.ui.picker.open || a.ui.vol_open || a.ui.sleep_open || a.ui.theme_open) && a.ui.off_volume_menu(x, y) {
                        a.ui.vol_open = false;
                        a.ui.sleep_open = false;
                        a.ui.picker.close();
                        a.ui.theme_open = false;
                        a.ui.hover = a.ui.hit(x, y);
                        invalidate(hwnd);
                        return;
                    }
                    let h = a.ui.hit(x, y);
                    match h {
                        Some(s) if s.slider() => {
                            let v = a.ui.slider_value(s, x);
                            a.ui.drag = Some((s, v));
                            SetCapture(hwnd);
                            if s == Act::Volume {
                                set_volume(a, v);
                            }
                        }
                        Some(Act::ScrollBar) => {
                            a.ui.grab_bar(y);
                            sync_lyrics(a);
                            SetCapture(hwnd);
                        }
                        Some(Act::SearchBox) => {
                            let to = a.ui.search.at(&a.gfx, a.ui.logical_x(x));
                            a.ui.search.field.go(to, wparam.0 & 4 != 0); // MK_SHIFT
                            a.ui.search.selecting = true;
                            SetCapture(hwnd);
                            caret_moved(a);
                        }
                        _ => a.ui.pressed = h,
                    }
                    invalidate(hwnd);
                });
                LRESULT(0)
            }
            WM_LBUTTONUP => {
                let (x, y) = dip_point(hwnd, lparam);
                with(|a| {
                    if a.ui.drag.is_some() {
                        finish_drag(a);
                        return;
                    }
                    if a.ui.grab.take().is_some() {
                        let _ = ReleaseCapture();
                        a.ui.hover = a.ui.hit(x, y);
                        invalidate(hwnd);
                        return;
                    }
                    if std::mem::take(&mut a.ui.search.selecting) {
                        let _ = ReleaseCapture();
                        return;
                    }
                    let pressed = a.ui.pressed.take();
                    if let Some(hit) = a.ui.hit(x, y).filter(|&h| pressed == Some(h)) {
                        act(a, hit);
                        a.ui.hover = a.ui.hit(x, y);
                    }
                    invalidate(hwnd);
                });
                LRESULT(0)
            }
            WM_CAPTURECHANGED => {
                with(|a| {
                    a.ui.search.selecting = false;
                    if a.ui.grab.take().is_some() {
                        invalidate(hwnd);
                    }
                    if a.ui.drag.is_some() {
                        finish_drag(a);
                    }
                });
                LRESULT(0)
            }
            WM_MOUSEWHEEL => {
                let delta = ((wparam.0 >> 16) & 0xFFFF) as i16 as f32 / 120.0;
                let mut pt = POINT { x: (lparam.0 & 0xFFFF) as i16 as i32, y: ((lparam.0 >> 16) & 0xFFFF) as i16 as i32 };
                let _ = ScreenToClient(hwnd, &mut pt);
                let s = panel_scale(hwnd);
                with(|a| {
                    let (x, y) = popup_point(a, pt.x as f32 / s, pt.y as f32 / s);
                    if a.ui.picker.open{return}
                    if a.ui.sleep_open{
                        if matches!(a.ui.hit(x,y),Some(Act::SleepCustom|Act::SleepAdjust(_))) {
                            adjust_minutes(&mut a.ui,delta.round() as i32);
                            invalidate(hwnd);
                        }
                        return
                    }
                    if a.ui.in_dock(x, y) {
                        // Over the player: the wheel sets the volume, a step a notch.
                        nudge_volume(a, delta);
                    } else {
                        let step = wheel_step(a);
                        glide(a, -delta * step);
                        sync_lyrics(a);
                    }
                });
                LRESULT(0)
            }
            // With Alt, and for F10, the message is the SYS one.
            WM_KEYDOWN | WM_SYSKEYDOWN if with(|a| record_key(a, VIRTUAL_KEY(wparam.0 as u16), lparam.0 >> 30 & 1 != 0)) == Some(true) => LRESULT(0),
            // What follows those: Windows would beep, or look for a menu.
            WM_SYSCHAR | WM_SYSKEYUP | WM_KEYUP if with(key_let_go) == Some(true) => LRESULT(0),
            WM_KILLFOCUS => {
                with(stop_recording);
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
            WM_KEYDOWN => {
                let key = VIRTUAL_KEY(wparam.0 as u16);
                let shift = GetKeyState(VK_SHIFT.0 as i32) < 0;
                let ctrl = GetKeyState(VK_CONTROL.0 as i32) < 0;
                let repeat = lparam.0 >> 30 & 1 != 0;
                if !repeat && (key == VK_APPS || key == VK_F10 && shift) {
                    song_menu(hwnd,None,POINT::default());
                } else {
                    with(|a| panel_key(a, key, shift, ctrl, repeat));
                }
                LRESULT(0)
            }
            WM_CHAR => {
                with(|a| panel_char(a, wparam.0 as u16));
                LRESULT(0)
            }
            WM_GETOBJECT if lparam.0 as i32 == OBJID_CLIENT.0 => {
                with(|a| access::object_result(a, hwnd, wparam)).unwrap_or(LRESULT(0))
            }
            access::WM_ACCESS_ACTION | access::WM_ACCESS_FOCUS => {
                with(|a| {
                    if a.fade_to == 0.0 { retarget_fade(a, 1.0); }
                    let id = wparam.0 as i32;
                    let Some(c) = a.ui.controls().into_iter().find(|c| c.action.child_id() == id) else { return };
                    if matches!(c.kind, panel::ControlKind::DisabledToggle(_)) { return; }
                    a.ui.focus = Some(c.action);
                    if msg == access::WM_ACCESS_ACTION && !c.action.slider() {
                        act(a, c.action);
                    }
                    invalidate(a.panel);
                });
                LRESULT(0)
            }
            WM_FRAME => {
                with(|a| { if wparam.0 == a.frame_generation { animation_frame(a); } });
                LRESULT(0)
            }
            WM_TIMER => {
                match wparam.0 {
                    T_TICK => { invalidate(hwnd); with(|app| sync_tick(app)); },
                    T_CACHE_REFRESH => {
                        let _ = KillTimer(Some(hwnd),T_CACHE_REFRESH);
                        with(|app| {
                            if !panel_visible(app) || app.fade_to==0.0 || !app.ui.signed_in(){return}
                            if app.ui.playlists_retry_at.is_none() && app.ui.playlists_msg.as_ref().is_some_and(|m|m.ends_with(" · Saved copy")) {
                                request_library(app,false);
                            }
                            if let View::Playlist(i)=app.ui.view {
                                if app.ui.playlist(i).and_then(|p|app.ui.tracks.get(&p.id)).is_some_and(|t|t.msg.as_ref().is_some_and(|m|m.starts_with("Saved copy"))){
                                    load_tracks(app,i);
                                }
                            }
                            if app.ui.view==View::Recent && app.ui.recent.msg.as_ref().is_some_and(|m|m.starts_with("Saved copy")){request_recent(app,false);}
                            schedule_cache_refresh(app);
                        });
                    },
                    T_LYRICS => {
                        let _ = KillTimer(Some(hwnd), T_LYRICS);
                        with(|app| { sync_lyrics(app); invalidate(hwnd); });
                    }
                    T_FADE => {
                        let _ = KillTimer(Some(hwnd), T_FADE);
                        with(animation_frame);
                    }
                    T_TOAST => {
                        let _ = KillTimer(Some(hwnd), T_TOAST);
                        with(|a| a.ui.toast = None);
                        invalidate(hwnd);
                    }
                    T_SEARCH => {
                        with(search);
                    }
                    T_CARET => {
                        with(|a| {
                            a.ui.search.caret = !a.ui.search.caret;
                            invalidate(hwnd);
                        });
                    }
                    _ => {}
                }
                LRESULT(0)
            }
            WM_DPICHANGED => {
                // The anchor and monitor work area, rather than the suggested unconstrained
                // rectangle, are authoritative for this taskbar-attached window.
                with(|a| {
                    if panel_visible(a) { place_panel(a); start_fade(a); }
                });
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }
}

extern "system" fn host_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_CLOSE => LRESULT(0),
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }
}

/// Release builds abort on a panic; record it first.
fn log_panics() {
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        log_line("crash.log", &info.to_string());
        default(info);
    }));
}

/// The songs Spotify's player couldn't play, and what may be why. It stays on this PC, for the user
/// to look at or attach to a report, and goes with the sign-in.
const PLAYBACK_LOG: &str = "playback.log";

/// Adds a line to a log in the data folder, which starts again at 64 KB.
fn log_line(file: &str, line: &str) {
    let path = store::data_dir().join(file);
    let _ = std::fs::create_dir_all(store::data_dir());
    let append = std::fs::metadata(&path).map_or(true, |m| m.len() < 64 * 1024);
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).write(true).append(append).truncate(!append).open(&path) {
        use std::io::Write;
        let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        let _ = writeln!(f, "{secs} spotibarx {} {line}", env!("CARGO_PKG_VERSION"));
    }
}

/// A copy started from anywhere but the install folder installs itself there and starts that
/// copy instead. True when this process should now exit.
fn install_self() -> bool {
    let Some(target) = install::exe() else { return false };
    // Never replace a newer installed copy with this one.
    let newer = target.exists() && install::file_version(&target).is_some_and(|v| v > install::Version::current());
    if !newer {
        stop_running_copy(&target);
        if let Err(e) = install::place_self() {
            message_box(&format!("{e} It will run from where it is for now."));
            return false;
        }
    }
    let me = unsafe { windows::Win32::System::Threading::GetCurrentProcessId() }.to_string();
    std::process::Command::new(&target).args(["--installed", &me, "--open"]).spawn().is_ok()
}

/// Asks a running copy of the installed app to quit, so its file can be replaced. Only a copy
/// whose window answers and whose file is `exe` is asked.
fn stop_running_copy(exe: &std::path::Path) {
    unsafe {
        let Ok(h) = FindWindowW(MAIN_CLASS, PCWSTR::null()) else { return };
        let mut pid = 0u32;
        GetWindowThreadProcessId(h, Some(&mut pid));
        let running = process_image(pid);
        if running.is_some_and(|p| p.as_os_str().eq_ignore_ascii_case(exe.as_os_str())) {
            let _ = PostMessageW(Some(h), WM_QUIT_APP, WPARAM(0), LPARAM(0));
            install::wait_for_exit(pid, Duration::from_secs(10));
        }
    }
}

/// The executable a process runs.
fn process_image(pid: u32) -> Option<std::path::PathBuf> {
    use windows::Win32::System::Threading::*;
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, windows::core::PWSTR(buf.as_mut_ptr()), &mut len);
        let _ = CloseHandle(h);
        ok.ok()?;
        Some(String::from_utf16_lossy(&buf[..len as usize]).into())
    }
}

fn message_box(text: &str) {
    let text = windows::core::HSTRING::from(text);
    unsafe {
        MessageBoxW(None, &text, w!("SpotibarX"), MB_OK | MB_ICONWARNING);
    }
}

fn main() {
    log_panics();
    let args: Vec<String> = std::env::args().collect();
    // After an install, the copy that started this one is still on its way out.
    if let Some(pid) = args.iter().position(|a| a == "--installed").and_then(|i| args.get(i + 1)?.parse().ok()) {
        install::wait_for_exit(pid, Duration::from_secs(10));
    }
    let tool = args.iter().any(|a| a == "--preview" || a == "--setup-test");
    if install::enabled() && !tool {
        if install::is_installed() {
            install::clean_up();
            // Startup set from a copy that ran from elsewhere now starts the installed one.
            store::repoint_start_with_windows();
        } else if !args.iter().any(|a| a == "--portable") && install_self() {
            return;
        }
    }
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED);
        if install::enabled() && !tool && install::is_installed() {
            install::add_to_start_menu();
        }
        #[cfg(debug_assertions)]
        {
            let args: Vec<String> = std::env::args().collect();
            if let Some(i) = args.iter().position(|a| a == "--preview") {
                preview::run(args.get(i + 1));
                return;
            }
            // The browser setup page and the sign-in listener, with this mode standing in for the
            // player and Spotify: the Client ID it is given "signs in" straight back to /login.
            if args.iter().any(|a| a == "--setup-test") {
                let saved = args.iter().position(|a| a == "--setup-test").and_then(|i| args.get(i + 1)).cloned();
                let Some(url) = auth::begin(HWND::default(), 0, saved.as_deref().unwrap_or("")) else {
                    println!("setup-test: port in use");
                    return;
                };
                println!("setup-test: {url}");
                let start = Instant::now();
                while start.elapsed() < Duration::from_secs(300) {
                    for e in std::mem::take(&mut *auth::EVENTS.lock().unwrap()) {
                        match e {
                            auth::Event::ClientId(id) => {
                                println!("setup-test: client id {id}");
                                auth::provide_url(&format!("{}?code=test-code&state=test-state", auth::REDIRECT_URI));
                            }
                            auth::Event::Redirect(r) => {
                                println!("setup-test: redirect code={} state={} error={}", r.code, r.state, r.error);
                                std::thread::sleep(Duration::from_secs(1));
                                return;
                            }
                        }
                    }
                    std::thread::sleep(Duration::from_millis(100));
                }
                return;
            }
        }
        // One copy only: a second launch opens the running copy's flyout.
        let _mutex = CreateMutexW(None, true, &windows::core::HSTRING::from(format!("Local\\SpotibarXTrayApp-5C1E{}", store::profile_suffix())));
        if GetLastError() == ERROR_ALREADY_EXISTS {
            if let Ok(h) = FindWindowW(MAIN_CLASS, PCWSTR::null()) {
                let _ = PostMessageW(Some(h), WM_SHOW, WPARAM(0), LPARAM(0));
            }
            return;
        }
        let inst: HINSTANCE = GetModuleHandleW(None).map(|m| m.into()).unwrap_or_default();
        let arrow = LoadCursorW(None, IDC_ARROW).unwrap_or_default();
        for (class, proc_) in [
            (MAIN_CLASS, main_proc as unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT),
            (PANEL_CLASS, panel_proc),
            (HOST_CLASS, host_proc),
            (band::CLASS, band_proc),
        ] {
            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(proc_),
                hInstance: inst,
                lpszClassName: class,
                hCursor: arrow,
                ..Default::default()
            };
            RegisterClassExW(&wc);
        }
        let Ok(main) = CreateWindowExW(WINDOW_EX_STYLE(0), MAIN_CLASS, w!("SpotibarX"), WS_OVERLAPPED, 0, 0, 0, 0, None, None, Some(inst), None)
        else {
            return;
        };
        let Ok(panel) = CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_LAYERED, PANEL_CLASS, w!("SpotibarX"), WS_POPUP, 0, 0, 300, 600,
            None, None, Some(inst), None)
        else {
            return;
        };
        let Ok(gfx) = Gfx::new() else { return };
        let motion = motion_preference();
        MOTION.store(motion, Ordering::Relaxed);
        let flags = panel::Flags {
            auto_updates: store::get_u32("AutoUpdates", u32::from(!cfg!(debug_assertions))) != 0,
            motion,
            startup: store::starts_with_windows(),
            keys: store::get_u32("MediaKeys", 1) != 0,
            theme: store::theme(),
            band_text: store::get_u32("BandText", 1) != 0,
            band_options: panel::BandOption::ALL.map(|option| {
                let default = match option {
                    panel::BandOption::Artwork => 1,
                    panel::BandOption::Artist => store::get_u32("BandText", 1),
                    _ => 0,
                };
                store::get_u32(option.key(), default) != 0
            }),
            band_scroll: store::get_u32("BandScroll", 1) != 0,
            band_progress: store::get_u32("BandProgress", 0) != 0,
            song_covers: store::get_u32("SongCovers", 0) != 0,
            lyrics: store::get_u32("Lyrics", 0) != 0,
            glass: store::get_u32("Glass", 0) != 0,
        };
        let (theme, light) = read_theme(&flags);
        apply_dwm(panel, &theme, false);
        let volume = store::get_u32("Volume", 60).min(100) as f32 / 100.0;
        let mut app = App {
            main,
            panel,
            gfx,
            canvas: None,
            glass: false,
            shadow: None,
            theme,
            taskbar_light: light,
            last: store::LastPlayed::load(),
            cover_lookup: String::new(),
            lyric_key: None,
            lyric_request: None,
            lyric_retry: None,
            ui: Ui::new(
                volume,
                flags,
                store::refresh_token().is_some(),
            ),
            icon: None,
            taskbar_created: RegisterWindowMessageW(w!("TaskbarCreated")),
            shell_hook: if RegisterShellHookWindow(main).as_bool() { RegisterWindowMessageW(w!("SHELLHOOK")) } else { 0 },
            hidden_at: Instant::now() - Duration::from_secs(1),
            shown_at: Instant::now(),
            anchor: POINT::default(),
            target: RECT::default(),
            grow_up: true,
            fading: false,
            fade_from: 1.0,
            fade_to: 1.0,
            fade_value: 1.0,
            ui_moving: false,
            frame_pending: false,
            frame_generation: 0,
            frame_period: Duration::from_secs_f64(1.0/60.0),
            frame_clock: None,
            tracking_leave: false,
            playlists_at: None,
            library_loading: false,
            guided_setup: false,
            superseded: VecDeque::new(),
            restarts: 0,
            tray: false,
            glide_at: Instant::now(),
            skip_at: Instant::now() - Duration::from_secs(1),
            skip_to: None,
            ahead: Ahead::default(),
            engine_at: Instant::now(),
            tip: String::new(),
            anchor_at: None,
            inst,
            band: None,
            band_timer: false,
            tick_interval: None,
            update_request: None,
            update_manual: false,
            update_notice: false,
            access_used: false,
            caret: None,
            access: access::Announcements::default(),
        };
        app.ui.shortcuts = shortcuts::Shortcuts::load();
        app.ui.update_installed = install::is_installed();
        APP.with(|c| *c.borrow_mut() = Some(app));
        with(|a| {
            start_engine(a);
            sync_band(a);
            check_update(a, false);
        });
        let _hook = keys::install(main, WM_MEDIAKEY);
        if std::env::args().any(|a| a == "--open") {
            with(show_panel);
        }
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        // Release the windows' Direct2D objects now, while the process is whole. Left to the
        // thread-local's destructor, they are released during process exit, after Direct3D's
        // worker threads have gone, and that release fails (0xC000000D, logged as a crash).
        APP.with(|c| drop(c.borrow_mut().take()));
    }
}

#[cfg(test)]
mod flyout_placement_tests {
    use super::*;

    #[test]
    fn fits_work_area_on_every_edge_and_scale() {
        for work in [
            RECT { left: -1920, top: -900, right: 0, bottom: 100 },
            RECT { left: 25, top: 25, right: 425, bottom: 245 },
        ] {
            for scale in [1.0, 1.25, 1.5, 2.0, 3.0] {
                for point in [
                    POINT { x: work.left - 10, y: work.top + 100 },
                    POINT { x: work.right + 10, y: work.top + 100 },
                    POINT { x: work.left + 100, y: work.top - 10 },
                    POINT { x: work.left + 100, y: work.bottom + 10 },
                ] {
                    let (r, k) = flyout_rect(work, point, scale, panel::HEIGHT);
                    assert!(r.left >= work.left && r.right <= work.right);
                    assert!(r.top >= work.top && r.bottom <= work.bottom);
                    assert!(k > 0.0 && k <= scale);
                    assert_eq!(r.right - r.left, (panel::WIDTH * k).round() as i32);
                    assert_eq!(r.bottom - r.top, (panel::HEIGHT * k).round() as i32);
                }
            }
        }
    }
}
