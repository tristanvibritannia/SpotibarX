//! Where the app lives: `%LOCALAPPDATA%\Programs\SpotibarX\spotibarx.exe`.
//!
//! A release build started from anywhere else (a fresh download, say) copies itself there and
//! starts that copy, so Startup refers to one place. Debug builds never install
//! themselves, unless SPOTIBARX_INSTALL_DIR names a folder to try it in.

use std::path::{Path, PathBuf};
use std::time::Duration;

use windows::Win32::Foundation::{CloseHandle, WAIT_OBJECT_0};
use windows::Win32::System::Threading::{OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE};

use windows::core::HSTRING;
use windows::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW, VS_FIXEDFILEINFO, MoveFileExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH};

pub const EXE_NAME: &str = "spotibarx.exe";

fn install_dir() -> Option<PathBuf> {
    if cfg!(debug_assertions) {
        return std::env::var_os("SPOTIBARX_INSTALL_DIR").map(PathBuf::from);
    }
    std::env::var_os("LOCALAPPDATA").map(|d| PathBuf::from(d).join("Programs").join("SpotibarX"))
}

/// The installed executable's path.
pub fn exe() -> Option<PathBuf> {
    install_dir().map(|d| d.join(EXE_NAME))
}

/// Whether this build installs itself.
pub fn enabled() -> bool {
    install_dir().is_some()
}

fn same_path(a: &Path, b: &Path) -> bool {
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(a), Ok(b)) => a.as_os_str().eq_ignore_ascii_case(b.as_os_str()),
        _ => false,
    }
}

/// True when this process is the installed copy (its exact path, not a folder that looks like it).
pub fn is_installed() -> bool {
    match (std::env::current_exe(), exe()) {
        (Ok(me), Some(target)) => same_path(&me, &target),
        _ => false,
    }
}

/// Copies this executable over the installed one. A running installed copy must have been asked
/// to quit first; if its file is still busy it is renamed aside.
pub fn place_self() -> Result<PathBuf, String> {
    let failed = |what: &str| format!("SpotibarX couldn't install itself ({what}).");
    let target = exe().ok_or_else(|| failed("no install folder"))?;
    let me = std::env::current_exe().map_err(|_| failed("can't read its own file"))?;
    let bytes = std::fs::read(&me).map_err(|_| failed("can't read its own file"))?;
    std::fs::create_dir_all(target.parent().unwrap_or(&target)).map_err(|_| failed("can't create its folder"))?;
    replace(&target, &bytes, Version::current()).map_err(|_| failed("can't write its file"))?;
    Ok(target)
}

/// The Start menu's Programs folder. Debug builds use SPOTIBARX_START_MENU, never the real one.
fn start_menu_dir() -> Option<PathBuf> {
    if cfg!(debug_assertions) {
        return std::env::var_os("SPOTIBARX_START_MENU").map(PathBuf::from);
    }
    unsafe {
        use windows::Win32::UI::Shell::{FOLDERID_Programs, SHGetKnownFolderPath, KF_FLAG_DEFAULT};
        let p = SHGetKnownFolderPath(&FOLDERID_Programs, KF_FLAG_DEFAULT, None).ok()?;
        let dir = p.to_string().ok().map(PathBuf::from);
        windows::Win32::System::Com::CoTaskMemFree(Some(p.0 as _));
        dir
    }
}

/// Puts "SpotibarX" in the Start menu, pointing at the installed copy, so Windows search finds it and
/// it can be started again after Quit (the widget is otherwise the only way in). Made again at
/// the next start if it is removed. Needs COM initialised on this thread.
pub fn add_to_start_menu() {
    use windows::core::{Interface, HSTRING};
    use windows::Win32::System::Com::{CoCreateInstance, IPersistFile, CLSCTX_INPROC_SERVER};
    use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
    let (Some(dir), Some(target)) = (start_menu_dir(), exe()) else { return };
    let link = dir.join("SpotibarX.lnk");
    if link.exists() {
        return;
    }
    let _ = std::fs::create_dir_all(&dir);
    unsafe {
        let Ok(sl) = CoCreateInstance::<_, IShellLinkW>(&ShellLink, None, CLSCTX_INPROC_SERVER) else { return };
        let _ = sl.SetPath(&HSTRING::from(target.as_os_str()));
        if let Some(folder) = target.parent() {
            let _ = sl.SetWorkingDirectory(&HSTRING::from(folder.as_os_str()));
        }
        let _ = sl.SetDescription(&HSTRING::from("Play your Spotify playlists from the taskbar"));
        if let Ok(file) = sl.cast::<IPersistFile>() {
            let _ = file.Save(&HSTRING::from(link.as_os_str()), true);
        }
    }
}

/// Removes what an earlier install left beside the installed copy.
pub fn clean_up() {
    if let Some(target) = exe() {
        let (new, old) = side_files(&target);
        let _ = std::fs::remove_file(new);
        // The copy that was replaced may take a moment to exit.
        for _ in 0..20 {
            if std::fs::remove_file(&old).is_ok() || !old.exists() {
                break;
            }
            std::thread::sleep(Duration::from_millis(250));
        }
    }
}

/// Waits up to `timeout` for process `pid` to exit. True once it has (or it can't be opened).
pub fn wait_for_exit(pid: u32, timeout: Duration) -> bool {
    unsafe {
        let Ok(h) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) else { return true };
        let done = WaitForSingleObject(h, timeout.as_millis() as u32) == WAIT_OBJECT_0;
        let _ = CloseHandle(h);
        done
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version(u16, u16, u16);

impl Version {
    /// `1.2.3` or `v1.2.3`; no leading zeros, nothing after.
    pub fn parse(text: &str) -> Option<Version> {
        let text = text.strip_prefix('v').unwrap_or(text);
        let mut parts = text.split('.');
        let mut part = || -> Option<u16> {
            let p = parts.next()?;
            let plain = !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()) && (p == "0" || !p.starts_with('0'));
            plain.then(|| p.parse().ok()).flatten()
        };
        let v = Version(part()?, part()?, part()?);
        parts.next().is_none().then_some(v)
    }

    pub fn current() -> Version {
        Version::parse(env!("CARGO_PKG_VERSION")).expect("Cargo.toml's version is MAJOR.MINOR.PATCH")
    }
}

impl std::fmt::Display for Version {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}.{}.{}", self.0, self.1, self.2)
    }
}

/// Install only a strictly newer, already verified download, in the existing install location.
/// Keep the previous image available if the new process cannot be started.
pub fn update_and_restart(bytes: &[u8], version: Version) -> Result<(), String> {
    let target = exe().filter(|_| is_installed()).ok_or("Use the installed copy to update.")?;
    if version <= Version::current() || file_version(&target) != Some(Version::current()) {
        return Err("The installed version changed. Check for updates again.".into());
    }
    replace(&target, bytes, version)?;
    let pid = std::process::id().to_string();
    if std::process::Command::new(&target).args(["--installed", &pid, "--open"]).spawn().is_err() {
        let (_, old) = side_files(&target);
        if rename(&old, &target) {
            return Err("Couldn't start the new version. Your previous version was restored.".into());
        }
        return Err("Couldn't start the new version. The previous executable is beside it as spotibarx.exe.old.".into());
    }
    Ok(())
}

/// The file version in an executable's version resource (major, minor and build parts).
pub fn file_version(path: &Path) -> Option<Version> {
    let path = HSTRING::from(path.as_os_str());
    unsafe {
        let size = GetFileVersionInfoSizeW(&path, None);
        if size == 0 || size > 1024 * 1024 {
            return None;
        }
        // u32s keep the resource aligned for the structure read from it.
        let mut data = vec![0u32; (size as usize).div_ceil(4)];
        GetFileVersionInfoW(&path, None, size, data.as_mut_ptr() as *mut _).ok()?;
        let mut info: *mut VS_FIXEDFILEINFO = std::ptr::null_mut();
        let mut len = 0u32;
        let found = VerQueryValueW(data.as_ptr() as *const _, &HSTRING::from("\\"), &mut info as *mut _ as *mut _, &mut len);
        if !found.as_bool() || info.is_null() || (len as usize) < std::mem::size_of::<VS_FIXEDFILEINFO>() {
            return None;
        }
        let i = &*info;
        Some(Version((i.dwFileVersionMS >> 16) as u16, i.dwFileVersionMS as u16, (i.dwFileVersionLS >> 16) as u16))
    }
}

fn rename(from: &Path, to: &Path) -> bool {
    unsafe {
        MoveFileExW(
            &HSTRING::from(from.as_os_str()),
            &HSTRING::from(to.as_os_str()),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    }
    .is_ok()
}

/// The names used beside `exe` while replacing it.
fn side_files(exe: &Path) -> (PathBuf, PathBuf) {
    (exe.with_extension("exe.new"), exe.with_extension("exe.old"))
}

/// Puts `bytes` (the launching executable of `version`) in place of `exe`. The running copy is renamed
/// aside, since Windows lets a running program be renamed but not replaced; the next start
/// removes it. On any failure `exe` is left as it was.
fn replace(exe: &Path, bytes: &[u8], version: Version) -> Result<(), String> {
    let failed = || "The installation couldn't be installed. Your current version was kept.".to_string();
    let (new, old) = side_files(exe);
    let _ = std::fs::remove_file(&new);
    {
        use std::io::Write;
        let mut f = std::fs::OpenOptions::new().write(true).create_new(true).open(&new).map_err(|_| failed())?;
        f.write_all(bytes).and_then(|_| f.sync_all()).map_err(|_| failed())?;
    }
    if file_version(&new) != Some(version) {
        let _ = std::fs::remove_file(&new);
        return Err("The executable didn't contain the expected version, so it wasn't installed.".into());
    }
    // A first install has nothing to set aside.
    if exe.exists() && !rename(exe, &old) {
        let _ = std::fs::remove_file(&new);
        return Err(failed());
    }
    if !rename(&new, exe) {
        rename(&old, exe);
        let _ = std::fs::remove_file(&new);
        return Err(failed());
    }
    Ok(())
}
