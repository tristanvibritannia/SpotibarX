//! Native engine. Only bounded messages cross the window-thread boundary.
use crate::{auth,covers,js,json,soloist,socket,spotify::{Api,num,yes},store,text,Value};
use std::{cell::RefCell,collections::VecDeque,sync::{Arc,Mutex,atomic::{AtomicBool,Ordering},mpsc::{self,SyncSender,Receiver,RecvTimeoutError}},thread,time::{Duration,Instant}};
use windows::Win32::{Foundation::{HWND,LPARAM,WPARAM},UI::WindowsAndMessaging::PostMessageW};

// One bounded event queue preserves the order of player updates and decoded artwork.
// The worker hands its pixel allocation directly to the UI.
pub enum Event {
    Message(String),
    Cover { url: String, size: u32, pixels: Vec<u8> },
}

struct ImageRequest {
    url: String,
    size: u32,
}

struct Engine {
    tx: SyncSender<Input>,
    rx: Receiver<Event>,
    alive: Arc<AtomicBool>,
    art: SyncSender<ImageRequest>,
    urgent: SyncSender<ImageRequest>,
}
thread_local!{static ENGINE:RefCell<Option<Engine>>=const{RefCell::new(None)};}
#[derive(Clone)]
struct Out{tx:SyncSender<Event>,hwnd:usize,msg:u32,alive:Arc<AtomicBool>}
impl Out {
    fn post(&self, s: String) {
        if s.len() <= 4 * 1024 * 1024 {
            self.emit(Event::Message(s));
        }
    }
    fn emit(&self, event: Event) {
        if self.alive.load(Ordering::Acquire) && self.tx.send(event).is_ok() {
            unsafe{let _=PostMessageW(Some(HWND(self.hwnd as *mut _)),self.msg,WPARAM(0),LPARAM(0));}
        }
    }
    fn status(&self,s:&str,msg:&str){self.post(format!(r#"{{"t":"status","s":{},"msg":{}}}"#,js(s),js(msg)))}
    fn error(&self,msg:&str){self.post(format!(r#"{{"t":"error","msg":{}}}"#,js(msg)))}
}
pub fn next_message()->Option<Event>{ENGINE.with(|e|e.borrow().as_ref()?.rx.try_recv().ok())}
pub fn ready()->bool{ENGINE.with(|e|e.borrow().is_some())}
pub fn send(s:String){let _=try_send(s);}
pub fn try_send(s:String)->bool{
    ENGINE.with(|e|e.borrow().as_ref().is_some_and(|e|e.tx.try_send(Input::User(s)).is_ok()))
}
pub fn set_ready(s:String){send(s)}
/// On backpressure return the original key for the existing retry policy.
pub fn request_image(url: String, size: u32, urgent: bool) -> Result<(), String> {
    ENGINE.with(|engine| {
        let slot = engine.borrow();
        let Some(e) = slot.as_ref() else { return Err(url) };
        let queue = if urgent { &e.urgent } else { &e.art };
        queue.try_send(ImageRequest { url, size }).map_err(|err| match err {
            mpsc::TrySendError::Full(req) | mpsc::TrySendError::Disconnected(req) => req.url,
        })
    })
}
pub fn stop(){
    if let Some(e)=ENGINE.take(){e.alive.store(false,Ordering::Release);let _=e.tx.try_send(Input::Stop);}
}
pub fn start(hwnd:HWND,msg:u32,force:bool){
    stop();
    let (tx,commands)=mpsc::sync_channel(128);
    let (events,rx)=mpsc::sync_channel(16);
    let alive=Arc::new(AtomicBool::new(true));
    let out=Out{tx:events,hwnd:hwnd.0 as usize,msg,alive:alive.clone()};
    let (art,art_rx)=mpsc::sync_channel(16);
    let (urgent,urgent_rx)=mpsc::sync_channel(4);
    for input in [art_rx,urgent_rx]{let o=out.clone();thread::spawn(move||images(o,input));}
    ENGINE.set(Some(Engine{tx:tx.clone(),rx,alive,art,urgent}));
    thread::spawn(move||run(out,commands,tx,force));
}
fn images(out:Out,rx:Receiver<ImageRequest>){
    use windows::Win32::System::Com::*;
    unsafe{let _=CoInitializeEx(None,COINIT_MULTITHREADED);}
    for ImageRequest { url, size } in rx {
        if !out.alive.load(Ordering::Acquire){break}
        let pixels = covers::load(&url, size).unwrap_or_default();
        out.emit(Event::Cover { url, size, pixels });
    }
    unsafe{CoUninitialize();}
}
// Soloist commands are ordered on the socket, but the authoritative state may arrive later.
// Keep one option transition in flight and only the most recent next choice. Transport commands
// are independent; a slow shuffle/repeat acknowledgement must never delay pause or skip.
#[derive(Clone,Copy)]
struct OptionFlight{sent:u8,wanted:u8,at:Instant}
#[derive(Default)]
struct Options{shuffle:Option<OptionFlight>,repeat:Option<OptionFlight>}
impl Options{
    fn send(ws:&crate::transport::Socket,repeat:bool,value:u8)->bool{
        if repeat{socket::repeat(u64::from(value)).iter().all(|c|ws.send(c))}
        else{ws.send(&socket::command("set_shuffle",&format!(r#","enabled":{}"#,value!=0)))}
    }
    fn request(&mut self,ws:&crate::transport::Socket,repeat:bool,value:u8)->bool{
        let slot=if repeat{&mut self.repeat}else{&mut self.shuffle};
        if let Some(f)=slot.as_mut().filter(|f|f.at.elapsed()<Duration::from_secs(3)){
            f.wanted=value;
            return true
        }
        if !Self::send(ws,repeat,value){*slot=None;return false}
        *slot=Some(OptionFlight{sent:value,wanted:value,at:Instant::now()});
        true
    }
    fn observed(&mut self,ws:&crate::transport::Socket,repeat:bool,actual:u8)->Option<u8>{
        let slot=if repeat{&mut self.repeat}else{&mut self.shuffle};
        let f=(*slot)?;
        if actual==f.sent {
            if actual==f.wanted{*slot=None;return None}
            if Self::send(ws,repeat,f.wanted){
                *slot=Some(OptionFlight{sent:f.wanted,wanted:f.wanted,at:Instant::now()});
                return Some(f.wanted)
            }
            *slot=None;
            return None
        }
        if f.at.elapsed()>=Duration::from_secs(3){*slot=None;return None}
        Some(f.wanted)
    }
}
/// Wait only for the initial authentication snapshot, not for the user to pair.
/// Once it has arrived the receiver stays event-driven, even when playback is idle.
#[allow(clippy::too_many_arguments)]
fn listen(player:&soloist::Player,out:Out,paused:Arc<AtomicBool>,paired:Arc<AtomicBool>,disconnected:Arc<AtomicBool>,name:String,volume:u32,options:Arc<Mutex<Options>>)->bool{
    let ws=player.socket.clone();
    disconnected.store(false,Ordering::Release);
    let (initial,received)=mpsc::sync_channel(1);
    thread::spawn(move||{
        let mut initial=Some(initial);
        let mut recovering=false;
        while let Some(v)=ws.receive(){
            if !out.alive.load(Ordering::Acquire){return}
            match text(&v,"type").as_str(){
                "auth_state"=>{
                    let Some(active)=v.get("logged_in").and_then(Value::bool) else{continue};
                    if !paired.swap(active,Ordering::AcqRel) && active {
                        ws.send(&socket::command("set_volume",&format!(r#","volume":{volume}"#)));
                    }
                    if active{out.status("ready","");}else{
                        out.post(r#"{"t":"state","active":false}"#.into());
                        out.status("pairing",&format!("In Spotify on the same network, select {name} in the device picker."));
                    }
                    if let Some(initial)=initial.take(){let _=initial.send(());}
                }
                "playback_state"=>{
                    recovering=false;
                    paused.store(text(&v,"status")!="playing",Ordering::Release);
                    let (shuffle,repeat)=socket::options(&v);
                    let desired=options.lock().map(|mut o|(
                        o.observed(&ws,false,u8::from(shuffle)).map(|v|v!=0),
                        o.observed(&ws,true,repeat),
                    )).unwrap_or_default();
                    out.post(socket::state(&v,desired));
                }
                "error"=>{
                    if let Ok(mut o)=options.lock(){*o=Options::default();}
                    out.post(r#"{"t":"playFailing"}"#.into());
                    out.post(r#"{"t":"playFailed","msg":"Soloist could not complete playback."}"#.into());
                    // An unsuccessful command may not emit a playback update. Ask for the
                    // authoritative state once, rather than leaving optimistic controls wrong.
                    if !recovering && paired.load(Ordering::Acquire) {
                        recovering=true;
                        if !ws.send(&socket::command("get_state","")) {break}
                    }
                }
                // Full snapshots follow track/status changes; position anchors need no extra network request.
                "position_sync" if paired.load(Ordering::Acquire)=>{
                    let pos=num(crate::spotify::get(&v,"position"),"position_ms");
                    out.post(format!(r#"{{"t":"position","pos":{pos}}}"#));
                }
                "device_changed"|"options_changed"|"context_changed"
                    if paired.load(Ordering::Acquire) && !ws.send(&socket::command("get_state","")) => break,
                #[cfg(debug_assertions)]
                "fixture" if crate::transport::fixture().is_some()=>{
                    let payload=text(&v,"payload");
                    if json::parse(&payload).is_some_and(|event| matches!(text(&event,"t").as_str(),"image"|"authUrl")){
                        out.post(payload);
                    }
                }
                _=>{}
            }
        }
        disconnected.store(true,Ordering::Release);
        paired.store(false,Ordering::Release);
        paused.store(true,Ordering::Release);
        if initial.is_none(){out.post(r#"{"t":"engineCrashed"}"#.into());}
    });
    // The server sends auth_state on connect; explicitly request it as well.
    player.socket.send(&socket::command("get_auth_state","")) && received.recv_timeout(Duration::from_secs(8)).is_ok()
}
fn configure(out:&Out)->bool{
    out.status("setup","Complete Spotify setup.");
    match soloist::configure_initial(|msg|out.status("setup",msg)){
        Ok(())=>true,
        Err(msg)=>{out.status("signedOut",&msg);false}
    }
}
// Small, on-demand request lanes. A slow search or playlist read must not block playback
// or confirming an authorized add. Only the engine owns refresh credentials and disk state.
#[derive(Clone,Copy,PartialEq,Eq)]
enum Work { Search, Tracks, AuthorizedAdd, TrackDetails, Recent, Queue, Browse }
impl Work {
    fn limit(self)->usize{if self==Self::Search{2}else{1}}

    fn key(self,m:&Value)->Option<(String,u64)> {
        match self {
            Self::Browse if matches!(text(m,"kind").as_str(),"artist"|"album") =>
                Some((format!("{}:{}:{}",text(m,"kind"),text(m,"id"),num(m,"offset")),86400)),
            Self::Search=>Some((format!("search:{}",text(m,"q").trim().to_lowercase()),900)),
            Self::TrackDetails=>Some((format!("art:{}",text(m,"uri")),86400)),
            _=>None,
        }
    }
    fn cached(self,api:&Api,m:&Value,stale:bool)->Option<String>{
        let (key,ttl)=self.key(m)?;
        let raw=api.cached_metadata(&key,if stale {604800} else {ttl})?;
        let v=json::parse(&raw)?;
        match self {
            Self::Search=>{
                let Value::Array(rows)=v.get("items")? else{return None};
                if rows.len()>10{return None}
                let items=crate::library_cache::normalized_rows(rows)?;
                Some(format!(r#"{{"t":"found","n":{},"items":{items}}}"#,num(m,"n")))
            }
            Self::Browse=>Some(self.response(api,m,Ok(raw))),
            Self::TrackDetails if text(&v,"uri")==text(m,"uri") && text(&v,"t")=="trackCover" => Some(raw),
            _=>None,
        }
    }
    fn run(self,api:&mut Api,m:&Value)->Result<String,u32>{
        match self{Self::Queue=>api.queue(m),Self::Recent=>api.recently_played(),Self::Search=>api.search(m),Self::Tracks=>api.tracks(&text(m,"id")),Self::AuthorizedAdd=>api.add(m),Self::TrackDetails=>api.track_details(&text(m,"uri")),Self::Browse=>api.browse(m)}
    }
    fn response(self,api:&Api,m:&Value,r:Result<String,u32>)->String{
        if self==Self::Browse {
            // Nested payload keeps cache data separate from engine event names and request IDs.
            let payload=r.unwrap_or_else(|e|format!(r#"{{"error":{}}}"#,js(&api.browse_error(m,e))));
            return format!(r#"{{"t":"browse","n":{},"data":{payload}}}"#,num(m,"n"))
        }
        r.unwrap_or_else(|e|match self{
            Self::Browse=>unreachable!(),
            Self::Search=>format!(r#"{{"t":"found","n":{},"msg":{}}}"#,num(m,"n"),js(&if e==429 {format!("Spotify is limiting searches. {}",api.wait_message("/v1/search"))}else{"Couldn’t search. Press Enter to try again.".into()})),
            Self::Tracks=>api.cached_tracks(&text(m,"id"),e).unwrap_or_else(||format!(r#"{{"t":"tracks","id":{},"items":[],"readable":false,"ask":false{} }}"#,js(&text(m,"id")),if e==403{String::new()}else{format!(r#","msg":{}"#,js(&api.tracks_error(&text(m,"id"),e)))})),
            Self::Queue=>format!(r#"{{"t":"queue","n":{},"status":{e},"msg":{}}}"#,num(m,"n"),js(&api.queue_error(e))),
            Self::Recent=>api.cached_tracks(crate::spotify::RECENT_ID,e).unwrap_or_else(||{
                let msg=if e==403{"Allow SpotibarX to read your listening history.".into()}else{api.recent_error(e)};
                format!(r#"{{"t":"recent","readable":false,"ask":{},"msg":{}}}"#,e==403,js(&msg))
            }),
            Self::AuthorizedAdd=>format!(r#"{{"t":"added","ok":false,"msg":{}}}"#,js(if yes(m,"remove"){"Could not remove song."}else{"Could not add song."})),
            Self::TrackDetails=>format!(r#"{{"t":"trackCover","uri":{},"img":"","from":"","error":{}}}"#,js(&text(m,"uri")),js(&api.browse_error(m,e))),
        })
    }
}
enum Input { User(String), Done(Work,Value,u64,u64,Result<String,u32>), Stop }
struct Background{
    tx:SyncSender<Input>,out:Out,epoch:Arc<std::sync::Mutex<u64>>,active:[usize;7], searches:Vec<String>,pending:VecDeque<(Work,Value)>,
}
impl Background{
    fn new(tx:SyncSender<Input>,out:Out)->Self{Self{tx,out,epoch:Arc::new(std::sync::Mutex::new(0)),active:[0;7],searches:Vec::new(),pending:VecDeque::new()}}
    fn reset(&mut self){
        if let Ok(mut n)=self.epoch.lock(){*n=n.wrapping_add(1);}
        self.pending.clear();
        self.searches.clear();
    }
    fn queue(&mut self,api:&mut Api,kind:Work,m:Value){
        if matches!(kind,Work::Search|Work::TrackDetails|Work::Queue){self.pending.retain(|(k,_)|*k!=kind);}
        if self.pending.len()>=128{self.out.post(kind.response(api,&m,Err(0)));return}
        self.pending.push_back((kind,m));
        self.pump(api);
    }
    fn pump(&mut self,api:&mut Api){
        while let Some(i)=self.pending.iter().position(|(k,m)|self.active[*k as usize]<k.limit() &&
            (*k!=Work::Search || !self.searches.contains(&text(m,"q").trim().to_lowercase()))){
            let Some((kind,m))=self.pending.remove(i) else{break};
            if let Some(hit)=kind.cached(api,&m,false) {self.out.post(hit);continue}
            if kind==Work::Tracks {
                if let Some(hit)=api.fresh_tracks(&text(&m,"id")) {self.out.post(hit);continue}
            }
            let Some(mut session)=api.request_session() else{self.out.post(kind.response(api,&m,Err(401)));continue};
            let Ok(epoch)=self.epoch.lock().map(|g|*g) else{break};
            let (tx,out,guard)=(self.tx.clone(),self.out.clone(),Arc::clone(&self.epoch));
            if kind==Work::Search {self.searches.push(text(&m,"q").trim().to_lowercase());}
            self.active[kind as usize]+=1;
            let _=thread::spawn(move||{
                let generation=session.token_generation();
                let result=kind.run(&mut session,&m);
                // The add acknowledgement must reach the UI even if a simultaneous library
                // refresh is still waiting for its response. Account changes invalidate it.
                if kind==Work::AuthorizedAdd && !matches!(result,Err(401)){
                    if let Ok(g)=guard.lock(){if *g==epoch{out.post(kind.response(&session,&m,result.clone()));}}
                }
                let _=tx.send(Input::Done(kind,m,epoch,generation,result));
            });
        }
    }
    fn done(&mut self,api:&mut Api,kind:Work,m:Value,epoch:u64,generation:u64,result:Result<String,u32>){
        self.active[kind as usize]=self.active[kind as usize].saturating_sub(1);
        if self.epoch.lock().is_ok_and(|g|*g==epoch){
            if kind==Work::Search {self.searches.retain(|q|*q!=text(&m,"q").trim().to_lowercase());}
            let retry=matches!(result,Err(401));
            let result=if retry{api.retry_rejected(generation,|a|kind.run(a,&m))}else{result};
            if let (Some((key,_)),Ok(data))=(kind.key(&m),&result){api.save_metadata(&key,data);}
            let result=match result {
                Err(e @ (0|429|500..=599)) => {
                    if let Some(hit)=kind.cached(api,&m,true){
                        self.out.post(hit);
                        self.pump(api);
                        return;
                    }
                    Err(e)
                }
                other=>other,
            };
            if kind==Work::AuthorizedAdd && result.is_ok(){api.dirty_library();api.invalidate_cached_tracks(&text(&m,"id"));}
            if kind==Work::Recent {
                if let Ok(response)=&result {api.remember_tracks(crate::spotify::RECENT_ID,response,0);}
            }
            if kind==Work::Tracks {
                if let Ok(response)=&result {api.remember_tracks(&text(&m,"id"),response,0);}
            }
            if kind!=Work::AuthorizedAdd || retry{self.out.post(kind.response(api,&m,result));}
        }
        self.pump(api);
    }
}
fn run(out:Out,rx:Receiver<Input>,tx:SyncSender<Input>,mut force:bool){
    let mut background=Background::new(tx,out.clone());
    let mut api=Api::default();let mut player=None;
    let paused=Arc::new(AtomicBool::new(true));let paired=Arc::new(AtomicBool::new(false));
    let disconnected=Arc::new(AtomicBool::new(true));
    let options=Arc::new(Mutex::new(Options::default()));
    let name=store::device_name();
    out.post(r#"{"t":"loaded"}"#.into());
    let mut volume=60;
    let mut deferred:Option<(Instant,Value)>=None;
    loop{
        let input=if let Some((at,_))=&deferred{
            match rx.recv_timeout(at.saturating_duration_since(Instant::now())){
                Ok(cmd)=>Some(cmd),
                Err(RecvTimeoutError::Timeout)=>None,
                Err(RecvTimeoutError::Disconnected)=>break,
            }
        }else{match rx.recv(){Ok(cmd)=>Some(cmd),Err(_)=>break}};
        if !out.alive.load(Ordering::Acquire){break}
        let (mut m,retrying)=match input{
            Some(Input::User(cmd))=>{let Some(m)=json::parse(&cmd) else{continue};(m,false)},
            Some(Input::Done(kind,m,epoch,generation,result))=>{
                background.done(&mut api,kind,m,epoch,generation,result);
                if api.revoked{background.reset();out.post(r#"{"t":"refresh","token":null}"#.into());out.status("signedOut","Your Spotify sign-in expired. Sign in again.");api=Api::default();drop(player.take());}
                if let Some(refresh)=api.rotated.take(){out.post(format!(r#"{{"t":"refresh","token":{}}}"#,js(&refresh)));}
                continue
            }
            Some(Input::Stop)=>break,
            None=>(deferred.take().unwrap().1,true),
        };
        if !retrying && matches!(text(&m,"t").as_str(),"play"|"toggle"|"resume"|"pause"|"next"|"prev"|"signOut"|"init"|"setup"|"reconnect"){
            deferred=None;
        }
        let mut connect=false;
        match text(&m,"t").as_str(){
            "reconnect"=>{
                if disconnected.load(Ordering::Acquire){
                    drop(player.take());
                    connect=true;
                }
            }
            "init"=>{
                background.reset();
                volume=(crate::spotify::get(&m,"volume").f64().unwrap_or(0.6)*100.0).round() as u32;
                let setup=soloist::configuration_needed(force);
                force=false;
                if setup{
                    if configure(&out){
                        connect=api.init(store::client_id(),store::refresh_token().unwrap_or_default());
                        if !connect{out.status("signedOut","");out.post(r#"{"t":"setupComplete"}"#.into());}
                    }
                }else if api.init(text(&m,"client"),text(&m,"refresh")){connect=true}
                else{out.status("signedOut","")}
            }
            "setup"=>{
                background.reset();
                if configure(&out){
                    connect=api.init(store::client_id(),store::refresh_token().unwrap_or_default());
                    if !connect{out.status("signedOut","");out.post(r#"{"t":"setupComplete"}"#.into());}
                }
            },
            "browse"=>background.queue(&mut api,Work::Browse,m),
            "trackCover"=>background.queue(&mut api,Work::TrackDetails,m),
            "authUrl"=>if let Some(url)=api.authorize(&text(&m,"client")){out.post(format!(r#"{{"t":"authUrl","url":{}}}"#,js(&url)))}else{auth::cancel();out.status("signedOut","Could not prepare Spotify sign-in. Check the Client ID and try again.")},
            "code"=>{
                if api.pending.is_none(){out.status("connecting","Checking your Spotify sign-in…");}
                let fresh=api.pending.is_none();
                if api.finish(&m){
                    if fresh{background.reset();}
                    let mut recent=false;
                    if let Some(pending)=api.pending.take(){
                        match text(&pending,"t").as_str(){
                            "add"=>{api.dirty_library();background.queue(&mut api,Work::AuthorizedAdd,pending);}
                            "allowRecent"=>{recent=true;background.queue(&mut api,Work::Recent,pending);}
                            _=>{}
                        }
                    }
                    connect=!recent || player.is_none()
                }else if let Some(pending)=api.pending.take(){
                    let msg=if api.different_account{
                        if text(&pending,"t")=="add" && !yes(&pending,"remove"){"That was a different Spotify account. The song wasn’t added."}else{"That was a different Spotify account. Nothing was changed."}
                    }else if text(&m,"error")=="access_denied"{"Sign-in was cancelled."}else{"Permission was not granted."};
                    out.error(msg);
                    if text(&pending,"t")=="allowRecent"{
                        out.post(Work::Recent.response(&api,&pending,Err(403)));
                    }else{out.post(r#"{"t":"added","ok":false}"#.into())}
                }
                else{out.status("signedOut",if text(&m,"error")=="access_denied"{"Sign-in was cancelled."}else{"Sign-in failed. Check the Client ID and redirect URI, then try again."})}
            }
            "signOut"=>{out.status("signedOut","");break}
            "playlists"=>out.post(api.playlists(yes(&m,"force"))),
            "pin"=>out.post(api.pin_change(&m).unwrap_or_else(||r#"{"t":"pins","ok":false,"msg":"Couldn’t save favourites. Try again."}"#.into())),
            "tracks" if text(&m,"id")!="liked"=>background.queue(&mut api,Work::Tracks,m),
            "tracks"=>{let id=text(&m,"id");let offset=num(&m,"offset");
                if offset==0 {
                    if let Some(hit)=api.fresh_tracks(&id){out.post(hit);continue}
                }
                let result=api.liked_page(offset);
                if let Ok(response)=&result {api.remember_tracks(&id,response,offset as usize);}
                out.post(result.unwrap_or_else(|e|{
                    if offset==0 {
                        if let Some(cached)=api.cached_tracks(&id,e){return cached}
                    }
                    format!(r#"{{"t":"tracks","id":{},"offset":{offset},"items":[],"readable":false,"ask":{}{} }}"#,js(&id),id=="liked"&&e==403,if e==403{String::new()}else{format!(r#","msg":{}"#,js(&api.tracks_error(&id,e)))})
                })) }
            "recent"=>background.queue(&mut api,Work::Recent,m),
            "queue"=>background.queue(&mut api,Work::Queue,m),
            "allowRecent"=>if api.pending.is_none(){
                if let Some(url)=api.more(m){out.post(format!(r#"{{"t":"authUrl","url":{},"more":"recent"}}"#,js(&url)))}
                else{out.error("Could not start Spotify authorization. Try again.");}
            },
            "search"=>background.queue(&mut api,Work::Search,m),
            "add"|"liked"=>{
                let kind=text(&m,"t");
                let remove=yes(&m,"remove");
                let result=if kind=="liked"{Err(403)}else{api.add(&m)};
                match result{
                    Ok(s)=>out.post(s),
                    Err(403)=>if let Some(url)=api.more(m){out.post(format!(r#"{{"t":"authUrl","url":{},"more":{}}}"#,js(&url),js(&kind)))}
                        else{out.error("Could not start Spotify authorization. Try again.");out.post(r#"{"t":"added","ok":false}"#.into());},
                    Err(429)=>out.post(format!(r#"{{"t":"added","ok":false,"msg":{}}}"#,js(&api.wait_message("/v1/playlists/items")))),
                    _=>out.post(format!(r#"{{"t":"added","ok":false,"msg":{}}}"#,js(if remove{"Couldn’t remove that song. Try again."}else{"Couldn’t add that song. Try again."}))),
                }
            }
            _=>{
                let Some(p):Option<&soloist::Player>=player.as_ref() else{continue};
                if !paired.load(Ordering::Acquire){out.error(&format!("Select {name} in Spotify Connect"));continue}
                let kind=text(&m,"t");
                if matches!(kind.as_str(),"shuffle"|"repeat"){
                    let repeat=kind=="repeat";
                    let value=if repeat{num(&m,"mode").min(2) as u8}else{u8::from(yes(&m,"on"))};
                    if !options.lock().is_ok_and(|mut o|o.request(&p.socket,repeat,value)){
                        out.error("Could not target Soloist. Check Spotify Connect.");
                    }
                    continue
                }
                let shuffle=yes(&m,"shuffle");
                let shuffle_command=r#"{"type":"command","command":"set_shuffle","enabled":true}"#;
                if shuffle && text(&m,"t")=="play" && m.get("offset").is_none() && m.get("uri").is_none() {
                    let context=text(&m,"context");
                    let index=api.shuffle_start(&context);
                    if let Value::Object(fields)=&mut m {
                        if let Some(index)=index{
                            fields.push(("offset".into(),Value::Number(index.to_string())));
                        }else if context.starts_with("spotify:playlist:"){
                            // Spotify can withhold both the count and track list of a shared
                            // playlist. Request the second track rather than replaying the first;
                            // the API falls back to the start if that position does not exist.
                            fields.push(("offset".into(),Value::Number("1".into())));
                            fields.push(("unknown_count".into(),Value::Bool(true)));
                        }
                    }
                }
                if shuffle{p.socket.send(shuffle_command);}
                let ok=if text(&m,"t")=="play" && (m.get("offset").is_some() || m.get("uri").is_some() || crate::panel::is_liked(&text(&m,"context"))){
                    match api.play(&m,&name){
                        Ok(())=>true,
                        Err(429) if !retrying=>{
                            if let Some(at)=api.playback_retry_at(){deferred=Some((at,m));}
                            else{out.error(&api.wait_message("/v1/me/player/play"));}
                            false
                        }
                        Err(status)=>{
                            if status==0 || status==404{out.error("Could not target Soloist. Check Spotify Connect.")}
                            else{out.error(&format!("Couldn’t start playback (HTTP {status})."))}
                            false
                        }
                    }
                }else{
                    let ok=socket::control(&p.socket,&m,paused.load(Ordering::Acquire));
                    if !ok{out.error("Could not target Soloist. Check Spotify Connect.")}
                    ok
                };
                // Starting a context can reset shuffle even after accepting the first command.
                if ok && shuffle{p.socket.send(shuffle_command);}
            }
        }
        if connect && player.is_none(){out.status("connecting","Connecting to Spotify…");}
        if connect && api.token(){
            if let Some(refresh)=api.rotated.take(){out.post(format!(r#"{{"t":"refresh","token":{}}}"#,js(&refresh)))}
            out.status("connecting","Loading your Spotify playlists…");
            if let Some(cached)=api.cached_library(){out.post(cached);}
            let playlists=api.playlists(false);
            if api.product=="free" {
                out.post(playlists);
                out.status("failed","Spotify Premium is needed to play.");
                continue
            }
            if !out.alive.load(Ordering::Acquire){break}
            if player.is_none(){
                out.status("connecting","Starting Soloist…");
                match soloist::start(&name,|msg|out.status("connecting",msg)){
                    Ok(p)=>{
                        if let Ok(mut o)=options.lock(){*o=Options::default();}
                        if !listen(&p,out.clone(),paused.clone(),paired.clone(),disconnected.clone(),name.clone(),volume,Arc::clone(&options)){
                            out.post(playlists);
                            out.post(r#"{"t":"engineFailed","msg":"Soloist opened its control socket but did not answer. Choose Retry."}"#.into());
                            break
                        }
                        player=Some(p);
                    }
                    Err(msg)=>{
                        out.post(playlists);
                        out.post(format!(r#"{{"t":"engineFailed","msg":{}}}"#,js(&msg)));
                        break
                    }
                }
            }else if disconnected.load(Ordering::Acquire){out.status("reconnecting","Connecting")}
            else if paired.load(Ordering::Acquire){out.status("ready","")}
            else{out.status("pairing",&format!("In Spotify on the same network, select {name} in the device picker."));}
            out.post(playlists);
        }else if connect && !api.revoked{out.status("failed","Could not renew your Spotify sign-in. Try again.")}
        if api.revoked{background.reset();out.post(r#"{"t":"refresh","token":null}"#.into());out.status("signedOut","Your Spotify sign-in expired. Sign in again.");api=Api::default();drop(player.take());}
        if let Some(refresh)=api.rotated.take(){out.post(format!(r#"{{"t":"refresh","token":{}}}"#,js(&refresh)))}
    }
}
