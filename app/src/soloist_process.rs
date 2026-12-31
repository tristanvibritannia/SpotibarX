//! Start the official local engine in a kill-on-close job at process creation.
//! Child output is untrusted: drain it without keeping or printing any raw text.
use std::{ffi::OsStr, fs::File, io::Read, os::windows::{ffi::OsStrExt, io::{AsRawHandle, FromRawHandle, OwnedHandle}}, path::Path, sync::{Arc, atomic::{AtomicU8, Ordering}}, thread, time::{Duration, Instant}};
use windows::{core::{PCWSTR, PWSTR}, Win32::{Foundation::*, Security::SECURITY_ATTRIBUTES, System::{JobObjects::*, Pipes::CreatePipe, Threading::*}}};

fn win_error(stage: &str, e: windows::core::Error) -> String {
    format!("{stage} (Windows error 0x{:08X}).", e.code().0 as u32)
}
fn handle(h: &OwnedHandle) -> HANDLE { HANDLE(h.as_raw_handle()) }

struct Attributes {
    list: LPPROC_THREAD_ATTRIBUTE_LIST,
    _storage: Vec<usize>,
}
impl Attributes {
    fn new() -> Result<Self, String> {
        unsafe {
            let mut size = 0;
            let _ = InitializeProcThreadAttributeList(None, 2, None, &mut size);
            if size == 0 || size > 65536 { return Err("Could not prepare Soloist process attributes.".into()); }
            let mut storage = vec![0usize; size.div_ceil(std::mem::size_of::<usize>())];
            let list = LPPROC_THREAD_ATTRIBUTE_LIST(storage.as_mut_ptr().cast());
            InitializeProcThreadAttributeList(Some(list), 2, None, &mut size).map_err(|e|win_error("Could not prepare Soloist process attributes",e))?;
            Ok(Self { list, _storage: storage })
        }
    }
    fn set(&self, key: u32, handles: &[HANDLE]) -> Result<(),String> {
        unsafe { UpdateProcThreadAttribute(self.list, 0, key as usize, Some(handles.as_ptr().cast()), std::mem::size_of_val(handles), None, None) }
            .map_err(|e|win_error("Cannot secure Soloist process handles",e))
    }
}
impl Drop for Attributes {
    fn drop(&mut self) { unsafe { DeleteProcThreadAttributeList(self.list); } }
}

fn pipe(parent_is_reader: bool) -> Result<(OwnedHandle, OwnedHandle), String> {
    unsafe {
        let attrs = SECURITY_ATTRIBUTES { nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32, bInheritHandle: true.into(), ..Default::default() };
        let (mut r,mut w) = (HANDLE::default(), HANDLE::default());
        CreatePipe(&mut r, &mut w, Some(&attrs), 8192).map_err(|e| win_error("Could not create Soloist input/output pipe",e))?;
        let r = OwnedHandle::from_raw_handle(r.0);
        let w = OwnedHandle::from_raw_handle(w.0);
        SetHandleInformation(handle(if parent_is_reader { &r } else { &w }), HANDLE_FLAG_INHERIT.0, HANDLE_FLAGS(0))
            .map_err(|e|win_error("Could not protect Soloist pipe",e))?;
        Ok((r,w))
    }
}

// Windows command-line quoting, including spaces, quotes and trailing backslashes.
// The API key is never an argument. Paths use their original UTF-16 units.
fn command_line(exe: &Path, args: &[&OsStr]) -> Vec<u16> {
    let mut line = Vec::new();
    for arg in std::iter::once(exe.as_os_str()).chain(args.iter().copied()) {
        if !line.is_empty() { line.push(32); }
        line.push(34);
        let mut slashes = 0;
        for c in arg.encode_wide() {
            if c == 92 { slashes += 1; continue; }
            line.extend(std::iter::repeat_n(92, if c == 34 { slashes * 2 + 1 } else { slashes }));
            slashes = 0;
            line.push(c);
        }
        line.extend(std::iter::repeat_n(92, slashes * 2));
        line.push(34);
    }
    line.push(0);
    line
}
fn wide(s: &OsStr) -> Vec<u16> { s.encode_wide().chain([0]).collect() }

pub struct Job(OwnedHandle);
impl Job {
    pub fn new() -> Result<Self, String> {
        unsafe {
            let h = CreateJobObjectW(None, PCWSTR::null()).map_err(|e|win_error("Could not create Soloist process job",e))?;
            let job = Self(OwnedHandle::from_raw_handle(h.0));
            let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            SetInformationJobObject(handle(&job.0), JobObjectExtendedLimitInformation, (&info as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(), std::mem::size_of_val(&info) as u32)
                .map_err(|e|win_error("Could not secure Soloist process job",e))?;
            Ok(job)
        }
    }

    pub fn launch(&self, exe: &Path, cwd: &Path, args: &[&OsStr]) -> Result<Child, String> {
        let (child_input, parent_input) = pipe(false)?;
        let (parent_output, child_output) = pipe(true)?;
        let allowed = [handle(&child_input), handle(&child_output)];
        let jobs = [handle(&self.0)];
        let attrs = Attributes::new()?;
        attrs.set(PROC_THREAD_ATTRIBUTE_HANDLE_LIST, &allowed)?;
        attrs.set(PROC_THREAD_ATTRIBUTE_JOB_LIST, &jobs)?;
        let startup = STARTUPINFOEXW {
            StartupInfo: STARTUPINFOW {
                cb: std::mem::size_of::<STARTUPINFOEXW>() as u32,
                dwFlags: STARTF_USESTDHANDLES,
                hStdInput: allowed[0], hStdOutput: allowed[1], hStdError: allowed[1],
                ..Default::default()
            },
            lpAttributeList: attrs.list,
        };
        let mut info = PROCESS_INFORMATION::default();
        let mut cmd = command_line(exe,args);
        let app = wide(exe.as_os_str());
        let cwd = wide(cwd.as_os_str());
        unsafe {
            // No interval in which the daemon can run outside our job. Resume the
            // actual primary thread returned by Windows, not a guessed thread ID.
            CreateProcessW(PCWSTR(app.as_ptr()), Some(PWSTR(cmd.as_mut_ptr())), None, None, true,
                CREATE_SUSPENDED | CREATE_NO_WINDOW | EXTENDED_STARTUPINFO_PRESENT, None, PCWSTR(cwd.as_ptr()), &startup.StartupInfo, &mut info)
                .map_err(|e|win_error("Windows could not launch Soloist in its protected job",e))?;
            let process = OwnedHandle::from_raw_handle(info.hProcess.0);
            let primary = OwnedHandle::from_raw_handle(info.hThread.0);
            drop(child_input);
            drop(child_output);
            let reason = Arc::new(AtomicU8::new(0));
            let reader_reason = reason.clone();
            let reader = thread::Builder::new().name("soloist-output".into()).stack_size(128*1024)
                .spawn(move || drain(File::from(parent_output), &reader_reason));
            let reader = match reader {
                Ok(r) => r,
                Err(_) => {
                    let _ = TerminateProcess(handle(&process), 1);
                    return Err("Could not start Soloist diagnostic reader.".into());
                }
            };
            if ResumeThread(handle(&primary)) != 1 {
                let e = windows::core::Error::from_thread();
                let _ = TerminateProcess(handle(&process), 1);
                return Err(win_error("Could not resume Soloist", e));
            }
            Ok(Child { process, pid: info.dwProcessId, input: Some(File::from(parent_input)), reason, reader })
        }
    }
}

pub struct Child {
    process: OwnedHandle,
    pid: u32,
    pub input: Option<File>,
    reason: Arc<AtomicU8>,
    reader: thread::JoinHandle<()>,
}
impl Child {
    pub fn id(&self) -> u32 { self.pid }
    pub fn try_exit(&self) -> Result<Option<u32>, String> {
        unsafe {
            match WaitForSingleObject(handle(&self.process), 0) {
                WAIT_TIMEOUT => Ok(None),
                WAIT_OBJECT_0 => {
                    let mut code = 0;
                    GetExitCodeProcess(handle(&self.process), &mut code).map_err(|e|win_error("Could not read Soloist exit code",e))?;
                    Ok(Some(code))
                }
                _ => Err(win_error("Could not check Soloist process",windows::core::Error::from_thread())),
            }
        }
    }
    pub fn failure(&self, phase: &str, code: u32) -> String {
        // Give the pipe reader a bounded chance to consume the final line.
        let until = Instant::now() + Duration::from_millis(150);
        while !self.reader.is_finished() && Instant::now() < until { thread::sleep(Duration::from_millis(10)); }
        let hint = match code {
            0xC0000135 => "A required DLL is missing; extract the entire official Windows ZIP.",
            0xC000007B => "The Windows executable or one of its DLLs has the wrong architecture.",
            0xC0000005 => "Soloist crashed. Try the latest official Windows build.",
            _ => match self.reason.load(Ordering::Relaxed) {
                1 => "Soloist reports a missing or rejected API key. Use Get API key, not the Spotify app Client ID.",
                2 => "Soloist reports its data directory is already in use. Close other Soloist instances first.",
                3 => "Soloist reports a storage or permissions problem.",
                4 => "Soloist reports unsupported arguments. Download the latest official build.",
                5 => "Soloist reports an audio output problem.",
                _ => "Soloist did not provide a recognized startup reason.",
            }
        };
        format!("Soloist {phase} exited (0x{code:08X}). {hint}")
    }
}
// Match only fixed symptom classes. No process output, key, path, or address is
// ever passed to the UI, written to a file, included in reports, or logged.
fn classify(line: &[u8]) -> u8 {
    let s = String::from_utf8_lossy(line).to_ascii_lowercase();
    let any = |words: &[&str]| words.iter().any(|w|s.contains(w));
    if any(&["api key","api-key","api_key"]) && any(&["missing","invalid","required","not found","no api","failed","rejected","unauthorized","not set"]) { 1 }
    else if any(&["already running","already in use","another soloist","lock file","lockfile"]) { 2 }
    else if any(&["permission denied","access denied","read-only","cannot write","failed to create directory","failed to open data"]) { 3 }
    else if any(&["unknown option","unknown command","unrecognized option","unexpected argument","invalid argument"]) { 4 }
    else if any(&["audio device","audio output","wasapi"]) && any(&["failed","error","unavailable","not found"]) { 5 }
    else { 0 }
}
fn drain(mut output: File, reason: &AtomicU8) {
    let mut buf = [0u8; 1024];
    let mut line = [0u8; 1024];
    let (mut n, mut overflow) = (0, false);
    let record = |line: &[u8]| {
        let code = classify(line);
        if code != 0 { reason.store(code,Ordering::Relaxed); }
    };
    while let Ok(count) = output.read(&mut buf) {
        if count == 0 { break; }
        for &b in &buf[..count] {
            if b == b'\n' || b == b'\r' {
                if !overflow && n > 0 { record(&line[..n]); }
                line.fill(0);
                n = 0; overflow = false;
            } else if n < line.len() {
                line[n] = b; n += 1;
            } else { overflow = true; }
        }
        buf[..count].fill(0);
    }
    if !overflow && n > 0 { record(&line[..n]); }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    #[test]
    fn quoted_command_line() {
        let line = command_line(Path::new(r"C:\Program Files\soloist.exe"), &[OsStr::new(r"C:\My data\"), OsStr::new("a\"b")]);
        assert_eq!(String::from_utf16(&line[..line.len()-1]).unwrap(), r#""C:\Program Files\soloist.exe" "C:\My data\\" "a\"b""#);
    }
    #[test]
    fn probe_child() {
        if !std::env::args().any(|s|s == "--exact") { return; }
        let mut input = String::new();
        std::io::stdin().read_to_string(&mut input).unwrap();
        assert_eq!(input, "fixture key only\n");
        eprintln!("missing API key, fixture SECRET_DO_NOT_REPORT");
        thread::sleep(Duration::from_secs(30));
    }
    #[test]
    fn actual_windows_child_receives_stdin_and_dies_with_job() {
        let exe = std::env::current_exe().unwrap();
        let job = Job::new().unwrap();
        let mut child = job.launch(&exe, exe.parent().unwrap(), &[OsStr::new("--exact"),OsStr::new("soloist_process::tests::probe_child"),OsStr::new("--nocapture")]).unwrap();
        child.input.take().unwrap().write_all(b"fixture key only\n").unwrap();
        let deadline = Instant::now()+Duration::from_secs(5);
        while child.reason.load(Ordering::Relaxed)==0 && Instant::now()<deadline {
            assert_eq!(child.try_exit().unwrap(),None);
            thread::sleep(Duration::from_millis(25));
        }
        assert_eq!(child.reason.load(Ordering::Relaxed),1);
        drop(job);
        let deadline = Instant::now()+Duration::from_secs(5);
        while child.try_exit().unwrap().is_none() && Instant::now()<deadline { thread::sleep(Duration::from_millis(25)); }
        assert!(child.try_exit().unwrap().is_some());
        let msg = child.failure("test",1);
        assert!(msg.contains("API key"));
        assert!(!msg.contains("SECRET_DO_NOT_REPORT"));
    }
}
