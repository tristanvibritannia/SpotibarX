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
#[derive(Clone, Copy, PartialEq, Eq)]
enum Step { Welcome, Executable, Key, WebApi }
struct Draft {
    step: Step,
    exe: PathBuf,
    client: String,
    reconnect: bool,
    key_saved: bool,
    key_failed: bool,
    key: Option<Secret>,
    note: String,
    first_open: bool,
}
thread_local! {static DRAFT:RefCell<Option<Draft>>=const{RefCell::new(None)};}
const VERIFY_KEY:isize=3;

fn valid_path(path:&Path)->bool {
    path.is_absolute() && path.is_file() &&
        path.file_name().is_some_and(|x|x.eq_ignore_ascii_case("soloist.exe")) &&
        !path.to_string_lossy().starts_with(r"\\")
}
unsafe fn field(h:HWND,id:i32)->String {
    let mut buf=[0u16;1024];
    let n=GetDlgItemTextW(h,id,&mut buf) as usize;
    String::from_utf16_lossy(&buf[..n])
}
unsafe fn notice(h:HWND,msg:&str) {
    let _=SetDlgItemTextW(h,222,&HSTRING::from(msg));
}
unsafe fn show_step(h:HWND) {
    let (step,note)=DRAFT.with_borrow(|d|{
        let d=d.as_ref().expect("setup draft");
        (d.step,d.note.clone())
    });
    let groups:&[(Step,&[i32])]=&[
        (Step::Welcome,&[230,231]),
        (Step::Executable,&[232,233,202,204,206]),
        (Step::Key,&[234,235,203,205,240]),
        (Step::WebApi,&[236,237,211,212,238,239,208,209,210]),
    ];
    for (page,ids) in groups {
        for id in *ids {
            if let Ok(control)=GetDlgItem(Some(h),*id) {
                let _=ShowWindow(control,if *page==step{SW_SHOW}else{SW_HIDE});
            }
        }
    }
    let title=match step{
        Step::Welcome=>"Step 1 of 6 — Welcome",
        Step::Executable=>"Step 2 of 6 — Find Spotify Soloist",
        Step::Key=>"Step 3 of 6 — Soloist API key",
        Step::WebApi=>"Step 4 of 6 — Spotify Web API",
    };
    let _=SetDlgItemTextW(h,220,&HSTRING::from(title));
    let _=SetDlgItemTextW(h,1,if step==Step::WebApi{w!("Connect Spotify")}else{w!("Continue")});
    if let Ok(back)=GetDlgItem(Some(h),213){let _=ShowWindow(back,if step==Step::Welcome{SW_HIDE}else{SW_SHOW});}
    notice(h,&note);
}
unsafe fn change_step(h:HWND,step:Step,note:&str) {
    DRAFT.with_borrow_mut(|d|{
        if let Some(d)=d.as_mut(){d.step=step;d.note=note.to_owned();}
    });
    show_step(h);
}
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
        let (exe,client,reconnect,first)=DRAFT.with_borrow_mut(|d|{
            let d=d.as_mut().expect("setup draft");
            let first=d.first_open;
            d.first_open=false;
            (d.exe.to_string_lossy().into_owned(),d.client.clone(),d.reconnect,first)
        });
        let _=SetDlgItemTextW(h,202,&HSTRING::from(exe));
        let _=SetDlgItemTextW(h,208,&HSTRING::from(client));
        let _=SendDlgItemMessageW(h,210,BM_SETCHECK,WPARAM(usize::from(reconnect)),LPARAM(0));
        let _=SetWindowPos(h,Some(HWND_TOPMOST),0,0,0,0,SWP_NOMOVE|SWP_NOSIZE|SWP_SHOWWINDOW);
        let _=SetDlgItemTextW(h,211,&HSTRING::from(crate::auth::REDIRECT_URI));
        let _=SetForegroundWindow(h);
        show_step(h);
        if first {
            let _opened=open_first_dashboard();
            #[cfg(debug_assertions)]
            if !crate::store::profile_suffix().is_empty() && std::env::var_os("SPOTIBARX_NO_BROWSER").is_some(){
                eprintln!("setup-test: dialog ready, dashboard={_opened}");
            }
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
        213=>{
            let step=DRAFT.with_borrow(|d|d.as_ref().expect("setup draft").step);
            match step{
                Step::Welcome=>{},
                Step::Executable=>change_step(h,Step::Welcome,""),
                Step::Key=>{
                    let _=SetDlgItemTextW(h,203,w!(""));
                    change_step(h,Step::Executable,"");
                }
                Step::WebApi=>{
                    let client=field(h,208);
                    let reconnect=SendDlgItemMessageW(h,210,BM_GETCHECK,WPARAM(0),LPARAM(0)).0==1;
                    DRAFT.with_borrow_mut(|d|{let d=d.as_mut().expect("setup draft");d.client=client;d.reconnect=reconnect;});
                    change_step(h,Step::Key,"A previously saved key can be reused.");
                }
            }
        }
        1=>{
            let step=DRAFT.with_borrow(|d|d.as_ref().expect("setup draft").step);
            match step{
                Step::Welcome=>change_step(h,Step::Executable,""),
                Step::Executable=>{
                    let p=PathBuf::from(field(h,202));
                    if !valid_path(&p){
                        notice(h,"Choose the extracted local soloist.exe from Spotify, then continue.");
                        return 1
                    }
                    DRAFT.with_borrow_mut(|d|d.as_mut().expect("setup draft").exe=p);
                    change_step(h,Step::Key,"Executable found. The key is saved securely in the next step.");
                }
                Step::Key=>{
                    let mut buf=[0u16;4098];
                    let n=GetDlgItemTextW(h,203,&mut buf) as usize;
                    let valid=n<=4096 && buf[..n].iter().all(|c|(33..=126).contains(c));
                    let mut key=Secret(Vec::with_capacity(n+1));
                    key.0.extend(buf[..n].iter().map(|v|*v as u8));
                    for v in &mut buf{std::ptr::write_volatile(v,0)}
                    if !valid {
                        notice(h,"The key contains invalid characters or is too long. Paste your personal Soloist API key.");
                        return 1
                    }
                    if key.0.is_empty(){
                        let (saved,failed)=DRAFT.with_borrow(|d|{let d=d.as_ref().expect("setup draft");(d.key_saved,d.key_failed)});
                        if failed || (!saved && crate::store::soloist_path().is_empty()){
                            notice(h,"Enter your Soloist API key. Use Get API key to generate one.");
                            return 1
                        }
                        change_step(h,Step::WebApi,"Using the previously saved key. Playback connection will be checked later.");
                    }else{
                        let _=SetDlgItemTextW(h,203,w!(""));
                        DRAFT.with_borrow_mut(|d|d.as_mut().expect("setup draft").key=Some(key));
                        let _=EndDialog(h,VERIFY_KEY);
                    }
                }
                Step::WebApi=>{
                    let Some(client)=crate::auth::valid_client_id(&field(h,208)) else{
                        notice(h,"Enter the 32-character Client ID from your Web API application's dashboard. Do not enter its Client Secret.");
                        return 1
                    };
                    let reconnect=SendDlgItemMessageW(h,210,BM_GETCHECK,WPARAM(0),LPARAM(0)).0==1;
                    DRAFT.with_borrow_mut(|d|{let d=d.as_mut().expect("setup draft");d.client=client;d.reconnect=reconnect;});
                    let _=EndDialog(h,1);
                }
            }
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
    if matches!(crate::store::profile_suffix().as_str(), "-e2e" | "-e2ebrowser" | "-e2ekeys" | "-e2esearch" | "-ciprobe"){
        // Only the isolated browser fixture may explicitly exercise the real native
        // wizard; its playback remains on the fake Soloist socket.
        return crate::store::profile_suffix()=="-e2ebrowser" &&
            crate::transport::fixture().is_some() &&
            std::env::var_os("SPOTIBARX_TEST_NATIVE_SETUP").is_some() &&
            crate::store::refresh_token().is_none()
    }
    force || crate::auth::valid_client_id(&crate::store::client_id()).is_none() || !Path::new(&crate::store::soloist_path()).is_file()
}
pub fn configure_initial(stage:impl Fn(&str))->Result<(),String>{
    let dir=crate::store::data_dir().join("Soloist");
    std::fs::create_dir_all(&dir).map_err(|_|"Cannot create SpotibarX Soloist data folder.")?;
    configure(&dir,&stage)
}
fn save_key(dir:&Path,exe:&Path,mut key:Secret)->Result<(),String>{
    let job=Job::new()?;
    let mut setup=launch(&job,exe,dir,&["setup-api-key"],None).map_err(|e|format!("Key setup: {e}"))?;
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
    Ok(())
}
fn configure(dir:&Path,stage:&impl Fn(&str))->Result<(),String>{
    let mut draft=Draft{
        step:Step::Welcome,exe:PathBuf::from(crate::store::soloist_path()),client:crate::store::client_id(),
        reconnect:false,key_saved:false,key_failed:false,key:None,note:String::new(),first_open:true,
    };
    let inst=unsafe{GetModuleHandleW(None)}.map_err(|_|"Could not find the Soloist setup dialog.")?;
    loop {
        DRAFT.set(Some(draft));
        let answer=unsafe{DialogBoxParamW(Some(inst.into()),PCWSTR(207usize as *const u16),None,Some(dialog),LPARAM(0))};
        draft=DRAFT.take().ok_or("Spotify setup could not resume. Choose Retry.")?;
        if answer==VERIFY_KEY {
            let key=draft.key.take().ok_or("Missing Soloist API key. Choose Retry.")?;
            stage("Step 3 of 6: Saving your Soloist API key…");
            match save_key(dir,&draft.exe,key) {
                Ok(())=>{
                    draft.key_saved=true;
                    draft.key_failed=false;
                    draft.step=Step::WebApi;
                    draft.note="Soloist accepted the key setup command. Playback connection will be checked later.".into();
                }
                Err(msg)=>{
                    draft.key_saved=false;
                    draft.key_failed=true;
                    draft.step=Step::Key;
                    draft.note=msg;
                }
            }
            continue
        }
        if answer!=1{return Err("Soloist setup cancelled. Choose Retry to resume.".into())}
        if !valid_path(&draft.exe){return Err("The Soloist executable is no longer available. Choose Retry.".into())}
        crate::store::save_soloist(&draft.exe.to_string_lossy());
        // Only change the saved client after the user completes the native setup.
        // Refresh tokens belong to the Web API app that issued them.
        if draft.reconnect || crate::auth::valid_client_id(&crate::store::client_id()).as_deref()!=Some(draft.client.as_str()){
            crate::store::set_refresh_token(None);
            crate::store::LastPlayed::forget();
        }
        crate::store::set_client_id(&draft.client);
        return Ok(())
    }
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
