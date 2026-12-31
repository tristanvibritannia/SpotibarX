//! Soloist setup and process ownership. Never put a key in arguments or browser URLs.
use std::{cell::RefCell,ffi::OsStr,io::{Read,Write},path::{Path,PathBuf},time::{Duration,Instant}};
use crate::soloist_process::{Child,Job};
use windows::{core::{w,PCWSTR,PWSTR,HSTRING},Win32::{Foundation::*,System::LibraryLoader::GetModuleHandleW,UI::{Controls::Dialogs::*,WindowsAndMessaging::*}}};
const DOWNLOAD:&str="https://developer.spotify.com/personal/documentation/soloist/reference/downloads-and-updates";
const DASHBOARD:&str="https://developer.spotify.com/dashboard";
const COPY_TIMER:usize=211;
const KEY_PAGE:&str="https://developer.spotify.com/dashboard/soloist";
struct Secret(Vec<u8>);
impl Drop for Secret {fn drop(&mut self){for b in &mut self.0{unsafe{std::ptr::write_volatile(b,0)}}}}
struct Setup { exe: PathBuf, key: Secret, client: String, reconnect: bool }
thread_local! {static CHOICE:RefCell<Option<Setup>>=const{RefCell::new(None)};}
fn open_first_dashboard()->bool{
    // Set this before launching so retries, cancellations and subsequent launches cannot reopen it.
    if !crate::store::client_id().is_empty() || crate::store::get_u32("DashboardOpened",0)!=0{return false}
    crate::store::set_u32("DashboardOpened",1);
    #[cfg(debug_assertions)]
    if !crate::store::profile_suffix().is_empty() && std::env::var_os("SPOTIBARX_NO_BROWSER").is_some(){
        return true
    }
    crate::auth::open_browser(DASHBOARD);
    true
}
unsafe extern "system" fn dialog(h:HWND,msg:u32,w:WPARAM,_:LPARAM)->isize{
    if msg==WM_INITDIALOG {
        let _=SetDlgItemTextW(h,202,&HSTRING::from(crate::store::soloist_path()));
        let _=SetDlgItemTextW(h,208,&HSTRING::from(crate::store::client_id()));
        // The flyout itself is topmost. Keep this independent setup window visible,
        // including when sign-in finishes in an external browser.
        let _=SetWindowPos(h,Some(HWND_TOPMOST),0,0,0,0,SWP_NOMOVE|SWP_NOSIZE|SWP_SHOWWINDOW);
        let _=SetDlgItemTextW(h,211,&HSTRING::from(crate::auth::REDIRECT_URI));
        let _=SetForegroundWindow(h);
        let _opened=open_first_dashboard();
        #[cfg(debug_assertions)]
        if !crate::store::profile_suffix().is_empty() && std::env::var_os("SPOTIBARX_NO_BROWSER").is_some(){
            eprintln!("setup-test: dialog ready, dashboard={_opened}");
        }
        return 1
    }
    if msg==WM_TIMER && w.0==COPY_TIMER{
        let _=KillTimer(Some(h),COPY_TIMER);
        let _=SetDlgItemTextW(h,212,w!("Copy"));
        return 1
    }
    if msg!=WM_COMMAND{return 0}
    match w.0 as u16{
        204=>crate::auth::open_browser(DOWNLOAD),
        205=>crate::auth::open_browser(KEY_PAGE),
        209=>crate::auth::open_browser(DASHBOARD),
        212=>{
            let text:Vec<u16>=crate::auth::REDIRECT_URI.encode_utf16().collect();
            if crate::field::copy_checked(h,&text){
                let _=SetDlgItemTextW(h,212,w!("Copied"));
                let _=SetTimer(Some(h),COPY_TIMER,1500,None);
            }
        }
        206=>{
            let mut path=[0u16;1024];
            let mut of=OPENFILENAMEW{lStructSize:std::mem::size_of::<OPENFILENAMEW>() as u32,hwndOwner:h,
                lpstrFilter:w!("Spotify Soloist\0soloist.exe\0\0"),lpstrFile:PWSTR(path.as_mut_ptr()),nMaxFile:1024,
                Flags:OFN_FILEMUSTEXIST|OFN_NOCHANGEDIR|OFN_PATHMUSTEXIST,..Default::default()};
            if GetOpenFileNameW(&mut of).as_bool(){let _=SetDlgItemTextW(h,202,PCWSTR(path.as_ptr()));}
        }
        1=>{
            let mut path=[0u16;1024];let mut key=[0u16;4098];
            let n=GetDlgItemTextW(h,202,&mut path) as usize;
            let p=PathBuf::from(String::from_utf16_lossy(&path[..n]));
            if !p.is_absolute() || !p.is_file() || p.file_name().is_none_or(|x|!x.eq_ignore_ascii_case("soloist.exe")) || p.to_string_lossy().starts_with(r"\\"){
                MessageBoxW(Some(h),w!("Choose the local soloist.exe from Spotify."),w!("SpotibarX"),MB_OK);return 1
            }
            let n=GetDlgItemTextW(h,203,&mut key) as usize;
            let valid=n<=4096 && key[..n].iter().all(|c|(33..=126).contains(c));
            let mut input=Secret(Vec::with_capacity(n+1));
            input.0.extend(key[..n].iter().map(|v|*v as u8));
            for v in &mut key{std::ptr::write_volatile(v,0)}
            if !valid {MessageBoxW(Some(h),w!("Check the key and try again."),w!("SpotibarX"),MB_OK);return 1}
            let mut buf=[0u16;128];let n=GetDlgItemTextW(h,208,&mut buf) as usize;
            let Some(client)=crate::auth::valid_client_id(&String::from_utf16_lossy(&buf[..n])) else{
                MessageBoxW(Some(h),w!("Enter your 32-character Spotify Web API Client ID."),w!("SpotibarX"),MB_OK);return 1
            };
            if input.0.is_empty() && crate::store::soloist_path().is_empty(){
                MessageBoxW(Some(h),w!("Enter your Soloist API key."),w!("SpotibarX"),MB_OK);return 1
            }
            let reconnect=SendDlgItemMessageW(h,210,BM_GETCHECK,WPARAM(0),LPARAM(0)).0==1;
            CHOICE.set(Some(Setup{exe:p,key:input,client,reconnect}));
            let _=EndDialog(h,1);
        }
        2=>{let _=EndDialog(h,0);}
        _=>return 0,
    }
    1
}
fn launch(job:&Job,exe:&Path,dir:&Path,args:&[&str],cache:Option<&Path>)->Result<Child,String>{
    let mut args:Vec<&OsStr>=args.iter().map(OsStr::new).collect();
    args.extend([OsStr::new("--data-dir"),dir.as_os_str()]);
    if let Some(cache)=cache{args.extend([OsStr::new("--cache-dir"),cache.as_os_str()]);}
    job.launch(exe,exe.parent().unwrap_or(dir),&args)
}
fn runtime(dir:&Path,name:&str)->Option<String>{
    let mut s=String::new();
    std::fs::File::open(dir.join(name)).ok()?.take(65).read_to_string(&mut s).ok()?;
    (s.len()<=64).then(||s.trim().to_owned())
}
#[link(name="iphlpapi")]
extern "system"{fn GetExtendedTcpTable(buf:*mut u32,len:*mut u32,sort:i32,family:u32,class:i32,reserved:u32)->u32;}
fn owns(pid:u32,port:u16)->bool{
    // IPv4 TCP_TABLE_OWNER_PID_LISTENER. Each row consists of six DWORDs.
    let mut rows=vec![0u32;65536];let mut bytes=262144;
    if unsafe{GetExtendedTcpTable(rows.as_mut_ptr(),&mut bytes,0,2,3,0)}!=0{return false}
    rows[1..].as_chunks::<6>().0.iter().take(rows[0] as usize).any(|r|r[5]==pid && r[1].to_ne_bytes()==[127,0,0,1] && u16::from_be(r[2] as u16)==port)
}
pub struct Player{_job:Option<Job>,_child:Option<Child>,pub socket:std::sync::Arc<crate::transport::Socket>}
fn exit(child:&Child,phase:&str,code:u32)->String{
    if code==10{crate::auth::open_browser(DOWNLOAD);"Soloist expired. Download the new build from Spotify and choose Retry.".into()}
    else{child.failure(phase,code)}
}
pub fn initial_needed()->bool{configuration_needed(false)}
pub fn configuration_needed(force:bool)->bool{
    #[cfg(debug_assertions)]
    if matches!(crate::store::profile_suffix().as_str(), "-e2e" | "-e2ebrowser" | "-e2ekeys" | "-e2esearch" | "-ciprobe"){return false}
    force || crate::auth::valid_client_id(&crate::store::client_id()).is_none() || !Path::new(&crate::store::soloist_path()).is_file()
}
pub fn configure_initial(stage:impl Fn(&str))->Result<(),String>{
    let dir=crate::store::data_dir().join("Soloist");
    std::fs::create_dir_all(&dir).map_err(|_|"Cannot create SpotibarX Soloist data folder.")?;
    configure(&Job::new()?,&dir,&stage)
}
fn configure(job:&Job,dir:&Path,stage:&impl Fn(&str))->Result<(),String>{
        CHOICE.set(None);
        unsafe{let inst=GetModuleHandleW(None).map_err(|_|"Could not find the Soloist setup dialog.")?;
            DialogBoxParamW(Some(inst.into()),PCWSTR(207usize as *const u16),None,Some(dialog),LPARAM(0));}
        let Setup{exe,mut key,client,reconnect}=CHOICE.take().ok_or("Soloist setup cancelled. Choose Retry to resume.")?;
        if !key.0.is_empty(){
            stage("Saving your Soloist API key…");
            let mut setup=launch(job,&exe,dir,&["setup-api-key"],None).map_err(|e|format!("Key setup: {e}"))?;
            key.0.push(b'\n');
            let sent=setup.input.take().is_some_and(|mut pipe|pipe.write_all(&key.0).is_ok());
            drop(key);
            let deadline=Instant::now()+Duration::from_secs(15);
            loop{
                if let Some(code)=setup.try_exit()?{if code!=0{return Err(exit(&setup,"key setup",code))}break}
                if Instant::now()>deadline{return Err("Soloist key setup timed out. Use the latest official Windows build and Retry.".into())}
                std::thread::sleep(Duration::from_millis(80));
            }
            if !sent{return Err("Soloist did not accept the API key on standard input. Update Soloist and Retry.".into())}
        }
        crate::store::save_soloist(&exe.to_string_lossy());
        // Refresh tokens belong to the Web API app that issued them. Reauthorize only
        // when changing that app or explicitly reconnecting the library.
        if reconnect || crate::auth::valid_client_id(&crate::store::client_id()).as_deref()!=Some(client.as_str()){
            crate::store::set_refresh_token(None);
            crate::store::LastPlayed::forget();
        }
        crate::store::set_client_id(&client);
        Ok(())
}
pub fn start(name:&str,stage:impl Fn(&str))->Result<Player,String>{
    #[cfg(debug_assertions)]
    if matches!(crate::store::profile_suffix().as_str(), "-e2e" | "-e2ebrowser" | "-e2ekeys" | "-e2esearch" | "-ciprobe"){
        let port=crate::transport::fixture().ok_or("Missing test Soloist endpoint.")?;
        let port=if std::env::var_os("SPOTIBARX_TEST_SOCKET_FAILURE").is_some(){0}else{port};
        let socket=crate::transport::Socket::connect(port).ok_or("Could not start Soloist. Check the executable and API key, then retry.")?;
        return Ok(Player{_job:None,_child:None,socket:std::sync::Arc::new(socket)})
    }
    let dir=crate::store::data_dir().join("Soloist");
    std::fs::create_dir_all(&dir).map_err(|e|format!("Cannot create SpotibarX Soloist data folder (Windows error {}).",e.raw_os_error().unwrap_or(0)))?;
    let exe=PathBuf::from(crate::store::soloist_path());
    let job=Job::new()?;
    if !exe.is_file(){return Err("Soloist executable not found. Open Spotify setup in Settings.".into())}
    if !exe.is_absolute() || exe.to_string_lossy().starts_with(r"\\") || exe.file_name().is_none_or(|x|!x.eq_ignore_ascii_case("soloist.exe")){return Err("Choose the extracted local official soloist.exe.".into())}
    stage("Opening the local Soloist control socket…");
    let cache=dir.join("Cache");
    std::fs::create_dir_all(&cache).map_err(|e|format!("Cannot create Soloist cache folder (Windows error {}).",e.raw_os_error().unwrap_or(0)))?;
    let mut child=launch(&job,&exe,&dir,&["--device-name",name,"--ws","127.0.0.1:0"],Some(&cache))?;
    drop(child.input.take());
    let deadline=Instant::now()+Duration::from_secs(20);
    while Instant::now()<deadline{
        if let Some(code)=child.try_exit()?{return Err(exit(&child,"startup",code))}
        if runtime(&dir,"ws.addr").as_deref()==Some("127.0.0.1"){
            if let Some(port)=runtime(&dir,"ws.port").and_then(|s|s.parse::<u16>().ok()).filter(|p|*p!=0 && owns(child.id(),*p)){
                if let Some(socket)=crate::transport::Socket::connect(port).filter(|_|owns(child.id(),port)){
                    return Ok(Player{_job:Some(job),_child:Some(child),socket:std::sync::Arc::new(socket)})
                }
            }
        }
        std::thread::sleep(Duration::from_millis(125));
    }
    Err("Soloist did not open its local control socket. Choose Retry.".into())
}
