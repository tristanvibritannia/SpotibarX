//! Synchronous WinHTTP on workers only. Handles close in reverse order.
use std::ffi::c_void;
use std::ptr::{null, null_mut};
type Handle = *mut c_void;
#[link(name="winhttp")]
extern "system" {
    fn WinHttpOpen(agent:*const u16, access:u32, proxy:*const u16, bypass:*const u16, flags:u32)->Handle;
    fn WinHttpConnect(s:Handle, host:*const u16, port:u16, reserved:u32)->Handle;
    fn WinHttpSetTimeouts(s:Handle, resolve:i32, connect:i32, send:i32, receive:i32)->i32;
    fn WinHttpOpenRequest(c:Handle, verb:*const u16, path:*const u16, version:*const u16, referer:*const u16, accept:*const *const u16, flags:u32)->Handle;
    fn WinHttpSetOption(h:Handle, option:u32, data:*const c_void, size:u32)->i32;
    fn WinHttpSendRequest(h:Handle, headers:*const u16, len:u32, body:*const u8, n:u32, total:u32, ctx:usize)->i32;
    fn WinHttpReceiveResponse(h:Handle, reserved:*mut c_void)->i32;
    fn WinHttpQueryHeaders(h:Handle, level:u32, name:*const u16, buf:*mut c_void, n:*mut u32, index:*mut u32)->i32;
    fn WinHttpReadData(h:Handle, buf:*mut u8, n:u32, read:*mut u32)->i32;
    fn WinHttpCloseHandle(h:Handle)->i32;
    fn WinHttpTimeToSystemTime(time:*const u16, result:*mut u16)->i32;
    fn WinHttpWebSocketCompleteUpgrade(h:Handle, ctx:usize)->Handle;
    fn WinHttpWebSocketReceive(h:Handle, buf:*mut u8, n:u32, read:*mut u32, kind:*mut u32)->u32;
    fn WinHttpWebSocketSend(h:Handle, kind:u32, buf:*const u8, n:u32)->u32;
}
#[link(name="kernel32")]
extern "system" {
    fn SystemTimeToFileTime(time:*const u16, result:*mut u32)->i32;
}
fn wide(s:&str)->Vec<u16>{s.encode_utf16().chain([0]).collect()}
struct Owned(Handle);
impl Owned {
    fn new(h:Handle)->Option<Self>{(!h.is_null()).then_some(Self(h))}
}
impl Drop for Owned {fn drop(&mut self){if !self.0.is_null(){unsafe{WinHttpCloseHandle(self.0);}}}}
struct Request { h:Owned, _conn:Owned, _session:Owned, status:u32 }
fn open(endpoint:(&str,u16,&str), path:&str, method:&str, headers:&str, body:&[u8], socket:bool)->Option<Request>{
    let (host,port,agent)=endpoint;
    if !path.starts_with('/') || path.len()>8192 || !path.bytes().all(|b|b.is_ascii_graphic() && !matches!(b,b'#'|b'\\')) || body.len()>65536 {return None}
    unsafe {
        let s=Owned::new(WinHttpOpen(wide(agent).as_ptr(),1,null(),null(),0))?;
        if WinHttpSetTimeouts(s.0,5000,5000,10000,if socket{0}else{15000})==0{return None}
        let c=Owned::new(WinHttpConnect(s.0,wide(host).as_ptr(),port,0))?;
        let h=Owned::new(WinHttpOpenRequest(c.0,wide(method).as_ptr(),wide(path).as_ptr(),null(),null(),null(),if socket || host=="127.0.0.1"{0}else{0x00800000}))?;
        // Disable cookies, redirects and automatic authentication. No proxy for loopback.
        let flags=1u32|2|4;
        if WinHttpSetOption(h.0,63,(&flags as *const u32).cast(),4)==0 || (socket &&
            (WinHttpSetOption(h.0,114,null(),0)==0 || WinHttpSetTimeouts(h.0,5000,5000,5000,5000)==0)){return None}
        let n=body.len() as u32;
        if WinHttpSendRequest(h.0,wide(headers).as_ptr(),u32::MAX,if n==0{null()}else{body.as_ptr()},n,n,0)==0 ||
            WinHttpReceiveResponse(h.0,null_mut())==0{return None}
        let mut status=0u32;
        if WinHttpQueryHeaders(h.0,19|0x20000000,null(),(&mut status as *mut u32).cast(),&mut 4,null_mut())==0{return None}
        Some(Request{h,_conn:c,_session:s,status})
    }
}
pub fn http(host:&str,path:&str,method:&str,token:&str,body:&str)->Option<(u32,Vec<u8>,u64)>{
    let mut headers=String::new();
    match host {
        "accounts.spotify.com" if path=="/api/token" && method=="POST" && token.is_empty()=>headers.push_str("Content-Type: application/x-www-form-urlencoded\r\n"),
        "api.spotify.com" if path.starts_with("/v1/") && !token.is_empty() && token.len()<=8192 && token.bytes().all(|b|b.is_ascii_graphic())=>{
            headers=format!("Authorization: Bearer {token}\r\nContent-Type: application/json\r\nCache-Control: no-cache\r\n");
        }
        "i.scdn.co"|"mosaic.scdn.co"|"image-cdn-ak.spotifycdn.com"|"image-cdn-fa.spotifycdn.com" if token.is_empty() && method=="GET" && body.is_empty()=>{},
        _=>return None,
    }
    let endpoint=(host,443);
    #[cfg(debug_assertions)]
    let endpoint=if matches!(crate::store::profile_suffix().as_str(), "-e2e" | "-e2ebrowser" | "-e2ekeys" | "-e2esearch" | "-ciprobe"){
        let port=fixture()?;
        if !token.is_empty() && !token.starts_with("fixture-"){return None}
        if host=="accounts.spotify.com" && (!body.contains("client_id=0123456789abcdef0123456789abcdef&") || !(body.contains("&code=fixture-") || body.contains("&refresh_token=fixture-"))){return None}
        headers.push_str(&format!("X-Fixture-Host: {host}\r\n"));
        ("127.0.0.1",port)
    }else{endpoint};
    let req=open((endpoint.0,endpoint.1,"SpotibarX"),path,method,&headers,body.as_bytes(),false)?;
    let mut buf=[0u8;16384];let mut bytes=Vec::new();
    let mut retry=60u64;
    unsafe{
        if req.status==429 {
            // Retry-After is a text header (it can also be an HTTP date). Read Spotify's
            // decimal seconds explicitly instead of asking WinHTTP to convert it to DWORD.
            let mut header=[0u16;64];
            let mut len=(header.len()*2) as u32;
            if WinHttpQueryHeaders(req.h.0,65535,wide("Retry-After").as_ptr(),header.as_mut_ptr().cast(),&mut len,null_mut())!=0 {
                let count=(len as usize/2).min(header.len());
                let value=String::from_utf16_lossy(&header[..count]);
                retry=lyrics_retry_after(&value);
            }
        }
        loop{
            let mut n=0;
            if WinHttpReadData(req.h.0,buf.as_mut_ptr(),buf.len() as u32,&mut n)==0{return None}
            if n==0{break}
            if bytes.len()+n as usize>4*1024*1024{return None}
            bytes.extend_from_slice(buf.get(..n as usize)?);
        }
    }
    Some((req.status,bytes,retry))
}
fn lyrics_retry_after(value: &str) -> u64 {
    let value = value.trim_matches('\0').trim();
    if let Ok(seconds) = value.parse::<u64>() {
        return seconds.clamp(1, u64::from(u32::MAX));
    }
    // Retry-After may also contain an HTTP date. Use WinHTTP's native parser.
    let mut system = [0u16; 8]; // SYSTEMTIME, eight WORD fields
    let mut file = [0u32; 2]; // FILETIME, low and high DWORD
    if unsafe { WinHttpTimeToSystemTime(wide(value).as_ptr(), system.as_mut_ptr()) } != 0 &&
        unsafe { SystemTimeToFileTime(system.as_ptr(), file.as_mut_ptr()) } != 0 {
        let ticks = ((u64::from(file[1]) << 32) | u64::from(file[0])).saturating_sub(116444736000000000);
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
        let delay = std::time::Duration::from_nanos(ticks.saturating_mul(100)).saturating_sub(now);
        return (delay.as_secs()+u64::from(delay.subsec_nanos()!=0)).clamp(1,u64::from(u32::MAX));
    }
    60
}
/// Dedicated anonymous GET: no caller-supplied host, credentials, headers or redirects.
pub fn lyrics(path: &str) -> Option<(u32, Vec<u8>, u64)> {
    if !path.starts_with("/api/get?track_name=") { return None; }
    let agent = concat!("SpotibarX/", env!("CARGO_PKG_VERSION"), " (https://github.com/tristanvibritannia/SpotibarX)");
    let endpoint = ("lrclib.net", 443, agent);
    let headers = "Accept: application/json\r\n";
    #[cfg(debug_assertions)]
    let (endpoint, headers) = if matches!(crate::store::profile_suffix().as_str(), "-e2e" | "-e2ebrowser" | "-e2ekeys" | "-e2esearch" | "-ciprobe") {
        (("127.0.0.1", fixture()?, agent), "Accept: application/json\r\nX-Fixture-Host: lrclib.net\r\n")
    } else { (endpoint, headers) };
    let req = open(endpoint, path, "GET", headers, &[], false)?;
    let mut retry = 60;
    let mut bytes = Vec::new();
    unsafe {
        if matches!(req.status, 429 | 503) {
            let mut header = [0u16; 64];
            let mut len = (header.len() * 2) as u32;
            if WinHttpQueryHeaders(req.h.0, 65535, wide("Retry-After").as_ptr(), header.as_mut_ptr().cast(), &mut len, null_mut()) != 0 {
                let value = String::from_utf16_lossy(&header[..(len as usize / 2).min(header.len())]);
                retry = lyrics_retry_after(&value);
            }
        }
        if req.status == 200 {
            let start = std::time::Instant::now();
            let mut buf = [0u8; 4096];
            loop {
                let mut n = 0;
                if start.elapsed().as_secs() >= 20 || WinHttpReadData(req.h.0, buf.as_mut_ptr(), buf.len() as u32, &mut n) == 0 {
                    return None;
                }
                if n == 0 { break; }
                if bytes.len() + n as usize > crate::lyrics::MAX_RESPONSE { return None; }
                bytes.extend_from_slice(buf.get(..n as usize)?);
            }
        }
    }
    Some((req.status, bytes, retry))
}
/// Only the project's public Releases API and its own assets may be requested.
/// Redirects are explicitly checked rather than globally enabled in WinHTTP.
pub fn release_get(path: &str, binary: bool, limit: usize) -> Option<Vec<u8>> {
    const ROOT: &str = "/repos/tristanvibritannia/SpotibarX/";
    let route = path.strip_prefix(ROOT)?;
    let allowed = if binary {
        route.strip_prefix("releases/assets/").is_some_and(|id| !id.is_empty() && id.len() <= 20 && id.bytes().all(|b| b.is_ascii_digit()))
    } else {
        route == "releases/latest" || route.strip_prefix("commits/v").is_some_and(|v| crate::install::Version::parse(v).is_some())
    };
    if !allowed { return None; }
    let agent = concat!("SpotibarX/", env!("CARGO_PKG_VERSION"));
    let accept = if binary { "application/octet-stream" } else { "application/vnd.github+json" };
    let headers = format!("Accept: {accept}\r\nX-GitHub-Api-Version: 2022-11-28\r\n");
    let endpoint = ("api.github.com", 443, agent);
    #[cfg(debug_assertions)]
    let (endpoint, headers) = if let Some(port) = fixture() {
        (("127.0.0.1", port, agent), format!("{headers}X-Fixture-Host: api.github.com\r\n"))
    } else { (endpoint, headers) };
    let mut req = open(endpoint, path, "GET", &headers, &[], false)?;
    if binary && matches!(req.status, 301 | 302 | 303 | 307 | 308) {
        let mut header = vec![0u16;8192];
        let mut len = (header.len() * 2) as u32;
        if unsafe { WinHttpQueryHeaders(req.h.0, 65535, wide("Location").as_ptr(), header.as_mut_ptr().cast(), &mut len, null_mut()) } == 0 { return None; }
        let location = String::from_utf16_lossy(header.get(..len as usize / 2)?);
        let (host, tail) = location.trim_matches('\0').strip_prefix("https://")?.split_once('/')?;
        if !matches!(host, "release-assets.githubusercontent.com" | "objects.githubusercontent.com") { return None; }
        #[cfg(debug_assertions)]
        let (endpoint, headers) = if let Some(port) = fixture() {
            (("127.0.0.1", port, agent), format!("X-Fixture-Host: {host}\r\n"))
        } else { ((host, 443, agent), String::new()) };
        #[cfg(not(debug_assertions))]
        let (endpoint, headers) = ((host, 443, agent), String::new());
        req = open(endpoint, &format!("/{tail}"), "GET", &headers, &[], false)?;
    }
    if req.status != 200 { return None; }
    let mut out = Vec::new();
    let mut buf = [0u8;16384];
    let started = std::time::Instant::now();
    loop {
        let mut n = 0;
        if started.elapsed().as_secs() >= 60 || unsafe { WinHttpReadData(req.h.0, buf.as_mut_ptr(), buf.len() as u32, &mut n) } == 0 { return None; }
        if n == 0 { return Some(out); }
        if out.len() + n as usize > limit { return None; }
        out.extend_from_slice(buf.get(..n as usize)?);
    }
}

pub struct Socket { writer:std::sync::Mutex<()>, ws:Owned, _parent:Request }
// WinHTTP permits one sender and one receiver concurrently. Arc owns the handles until both finish.
unsafe impl Send for Socket {}
unsafe impl Sync for Socket {}
impl Socket {
    pub fn connect(port:u16)->Option<Self>{
        let req=open(("127.0.0.1",port,"SpotibarX"),"/","GET","",&[],true)?;
        if req.status!=101{return None}
        // Only the HTTP upgrade has a deadline. The authenticated event stream
        // must be allowed to remain idle indefinitely.
        if unsafe{WinHttpSetTimeouts(req.h.0,5000,5000,10000,0)}==0{return None}
        let ws=Owned::new(unsafe{WinHttpWebSocketCompleteUpgrade(req.h.0,0)})?;
        Some(Self{writer:std::sync::Mutex::new(()),ws,_parent:req})
    }
    pub fn send(&self,data:&str)->bool{
        let Ok(_write)=self.writer.lock() else{return false};
        data.len()<=8192 && unsafe{WinHttpWebSocketSend(self.ws.0,2,data.as_ptr(),data.len() as u32)}==0
    }
    pub fn receive(&self)->Option<crate::Value>{
        let mut bytes=Vec::new();let mut buf=[0u8;8192];
        for _ in 0..256 {
            let (mut n,mut kind)=(0,0);
            if unsafe{WinHttpWebSocketReceive(self.ws.0,buf.as_mut_ptr(),8192,&mut n,&mut kind)}!=0 || !matches!(kind,2|3) || bytes.len()+n as usize>524288{return None}
            bytes.extend_from_slice(buf.get(..n as usize)?);
            if kind==2{return crate::json::parse(std::str::from_utf8(&bytes).ok()?)}
        }
        None
    }
}

#[cfg(debug_assertions)]
pub fn test_browser(url:String){
    if let Some(port)=fixture().filter(|_|url.len()<=8192){
        std::thread::spawn(move||{
            let _=open(("127.0.0.1",port,"SpotibarX"),"/test-browser","POST","",url.as_bytes(),false);
        });
    }
}
#[cfg(debug_assertions)]
pub fn fixture()->Option<u16>{
    if !matches!(crate::store::profile_suffix().as_str(), "-e2e" | "-e2ebrowser" | "-e2ekeys" | "-e2esearch" | "-ciprobe"){return None}
    std::env::var("SPOTIBARX_FIXTURE").ok()?.parse().ok().filter(|port|*port!=0)
}

#[cfg(test)]
mod lyrics_tests {
    use super::lyrics_retry_after;
    #[test]
    fn supports_seconds_and_http_dates() {
        assert_eq!(lyrics_retry_after("120"),120);
        assert_eq!(lyrics_retry_after("0"),1);
        assert_eq!(lyrics_retry_after("Sat, 01 Jan 2000 00:00:00 GMT"),1);
        assert_eq!(lyrics_retry_after("not a retry date"),60);
    }
}
