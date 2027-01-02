//! Worker-owned Spotify Web API session. Never accept an authority from a paging link.
use crate::{auth,js,json::{self,Value},library_cache::{self,CachedRows,RowCache,Snapshot},text,transport::http};
use std::{sync::{Arc,Mutex},time::{Instant,Duration}};
use windows::Win32::Security::Cryptography::*;

pub fn get<'a>(v:&'a Value,key:&str)->&'a Value{v.get(key).unwrap_or(&Value::Null)}
pub fn num(v:&Value,key:&str)->u64{get(v,key).u64().unwrap_or(0)}
pub fn yes(v:&Value,key:&str)->bool{get(v,key).bool()==Some(true)}
fn enc(s:&str)->String{
    use std::fmt::Write;
    let mut out=String::new();
    for b in s.bytes(){if b.is_ascii_alphanumeric()||b"-._~".contains(&b){out.push(b as char)}else{let _=write!(out,"%{b:02X}");}}
    out
}
fn challenge(proof:&str)->Option<String>{
    let mut hash=[0;32];
    unsafe{
        let mut alg=BCRYPT_ALG_HANDLE::default();
        BCryptOpenAlgorithmProvider(&mut alg,BCRYPT_SHA256_ALGORITHM,None,BCRYPT_OPEN_ALGORITHM_PROVIDER_FLAGS(0)).ok().ok()?;
        let result=BCryptHash(alg,None,proof.as_bytes(),&mut hash);
        let _=BCryptCloseAlgorithmProvider(alg,0);
        result.ok().ok()?;
    }
    Some(auth::base64(&hash).trim_end_matches('=').replace('+',"-").replace('/',"_"))
}
fn parse(bytes:&[u8])->Option<Value>{json::parse(std::str::from_utf8(bytes).ok()?)}
fn page(s:&str)->Option<&str>{
    let p=s.strip_prefix("https://api.spotify.com")?;
    (p.starts_with("/v1/") && !p.contains("..") && !p.contains(['#','\\']) && p.len()<=8192 && p.bytes().all(|b|b.is_ascii_graphic())).then_some(p)
}
fn id_ok(id:&str)->bool{!id.is_empty() && id.len()<=128 && id.bytes().all(|b|b.is_ascii_alphanumeric())}
fn image(v:&Value)->String{get(v,"images").array().iter().rev().map(|i|text(i,"url")).find(|s|crate::covers::valid_url(s)).unwrap_or_default()}
fn track(t:&Value)->String{
    let album=get(t,"album");
    let artists=get(t,"artists").array().iter().take(32).map(|a|text(a,"name")).collect::<Vec<_>>().join(", ");
    let uri=if get(t,"is_playable").bool()==Some(false){String::new()}else{text(t,"uri")};
    let original=text(get(t,"linked_from"),"uri");
    let original=if track_uri(&original){original}else{String::new()};
    format!(r#"{{"name":{},"uri":{},"original":{},"ms":{},"artists":{},"album":{},"img":{}}}"#,js(&text(t,"name")),js(&uri),js(&original),num(t,"duration_ms"),js(&artists),js(&text(album,"uri")),js(&image(album)))
}
// Aux separates searches and song-list cooldowns. Scope other Web API limits to
// the affected endpoint family too, instead of disabling all library/playback reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Route { Profile, Playlists, PlaylistItems, SavedTracks, Search, Catalog, Playback, Recent, Queue, Other, Token }
impl Route {
    fn of(path: &str) -> Self {
        let path = path.split('?').next().unwrap_or(path);
        match path {
            "/v1/me" => Self::Profile,
            "/v1/me/playlists" => Self::Playlists,
            "/v1/me/tracks" => Self::SavedTracks,
            "/v1/search" => Self::Search,
            "/v1/me/player/recently-played" => Self::Recent,
            "/v1/me/player/queue" => Self::Queue,
            p if p.starts_with("/v1/playlists/") => Self::PlaylistItems,
            p if p.starts_with("/v1/tracks/") || p.starts_with("/v1/artists/") || p.starts_with("/v1/albums/") => Self::Catalog,
            p if p == "/v1/me/player" || p.starts_with("/v1/me/player/") => Self::Playback,
            _ => Self::Other,
        }
    }
}
#[derive(Clone, Copy, Debug)]
struct Limit { until: Instant, quota: bool }
impl Limit {
    fn decode(saved: &str, now: u64) -> Option<Self> {
        let (deadline, flag) = saved.split_once(':')?;
        let left = deadline.parse::<u64>().ok()?.checked_sub(now)?;
        if left == 0 { return None; }
        Some(Self { until: Instant::now().checked_add(Duration::from_secs(left))?, quota: flag == "1" })
    }
    fn encode(self, now: u64) -> String {
        // Round upward across the seconds-only wall clock boundary.
        format!("{}:{}", now.saturating_add(self.remaining()).saturating_add(1), u8::from(self.quota))
    }
    fn remaining(self) -> u64 {
        let d = self.until.saturating_duration_since(Instant::now());
        d.as_secs() + u64::from(d.subsec_nanos() != 0)
    }
}
fn quota_exceeded(body: &[u8]) -> bool {
    parse(body).is_some_and(|v| [&v, get(&v, "error")].iter()
        .any(|item| text(item, "reason") == "QUOTA_EXCEEDED"))
}
pub fn wait_text(seconds: u64) -> String {
    if seconds >= 86400 { format!("{}d {}h", seconds/86400, seconds%86400/3600) }
    else if seconds >= 3600 { format!("{}h {}m", seconds/3600, seconds%3600/60) }
    else if seconds >= 60 { format!("{}m {}s", seconds/60, seconds%60) }
    else { format!("{seconds}s") }
}
fn join_rows(lists: &str, liked: &str) -> String {
    let lists = lists.strip_prefix('[').and_then(|s| s.strip_suffix(']')).unwrap_or("");
    let comma = if lists.is_empty() || liked.is_empty() { "" } else { "," };
    format!("[{liked}{comma}{lists}]")
}

type DeviceSnapshot = Arc<Mutex<Option<(Instant,Value)>>>;

#[derive(Default)]
pub struct Api{
    client:String,refresh:String,access:String,until:Option<Instant>,proof:String,state:String,
    limits:Arc<Mutex<[Option<Limit>;11]>>,scope:Option<String>,pending_user:String,pub different_account:bool,liked_uris:Vec<String>,
    user:String, profile_verified:bool, snapshot:Option<Snapshot>,
    pub product:String,pub rotated:Option<String>,pub revoked:bool,pub pending:Option<Value>,
    transient_token_failure:bool,
    token_generation:u64,
    retry_only:bool,
    devices: DeviceSnapshot,
}
impl Api{
    fn cache_key(&self) -> Option<String> {
        if self.client.is_empty() || self.refresh.is_empty() { return None; }
        challenge(&format!("spotibarx-library-v1:{}:{}", self.client, self.refresh))
    }
    fn save_snapshot(&self) {
        if let (Some(cache), Some(key)) = (&self.snapshot, self.cache_key()) {
            cache.save(&crate::store::library_cache_path(), &key);
        }
    }
    // The playlist snapshot binds private rows to the same locally stored credential and account.
    fn row_binding(&self) -> Option<(String, String)> {
        let cache = self.snapshot.as_ref()?;
        if !self.user.is_empty() && self.user != cache.user { return None; }
        Some((self.cache_key()?, cache.user.clone()))
    }
    fn pin_key(&self)->Option<String>{
        // Only a previously accepted sign-in with an account-bound library can expose pins.
        if self.access.is_empty(){return None}
        let (_,user)=self.row_binding()?;
        if user.len()>512{return None}
        challenge(&format!("spotibarx-favourites-v1:{user}"))
    }
    fn pins_json(&self)->String{
        let ids=self.pin_key().map(|key|library_cache::pins(&crate::store::pins_path(),&key)).unwrap_or_default();
        format!("[{}]",ids.iter().map(|id|js(id)).collect::<Vec<_>>().join(","))
    }
    pub fn pin_change(&self,m:&Value)->Option<String>{
        let id=text(m,"id");
        if !id_ok(&id){return None}
        let on=m.get("on")?.bool()?;
        let key=self.pin_key()?;
        let cache=self.snapshot.as_ref()?;
        let listed=id=="liked" && !cache.liked.is_empty() ||
            json::parse(&cache.lists).is_some_and(|v|v.array().iter().any(|row|text(row,"id")==id));
        if on && !listed{return None}
        let ids=library_cache::set_pin(&crate::store::pins_path(),&key,&id,on)?;
        Some(format!(r#"{{"t":"pins","ok":true,"items":[{}]}}"#,ids.iter().map(|id|js(id)).collect::<Vec<_>>().join(",")))
    }
    fn owns_cached_list(&self,id:&str)->bool {
        if id=="liked" { return self.has_scope("user-library-read"); }
        if id==RECENT_ID { return self.has_scope("user-read-recently-played"); }
        self.snapshot.as_ref().and_then(|c|json::parse(&c.lists)).is_some_and(|lists|
            lists.array().iter().any(|p|text(p,"id")==id && yes(p,"own")))
    }
    pub fn remember_tracks(&self,id:&str,response:&str,offset:usize){
        if offset>=1000 || !self.owns_cached_list(id) {return}
        let Some((key,user))=self.row_binding() else{return};
        let Some(v)=json::parse(response) else{return};
        let Some(Value::Array(items))=v.get("items") else{return};
        if !yes(&v,"readable"){return}
        let path=crate::store::library_rows_path();
        let mut cache=RowCache::load(&path,&key,&user);
        let complete=!yes(&v,"more");
        let entry=if offset==0 {
            CachedRows::from_items(id,items,complete)
        } else {
            let Some(old)=cache.get(id).filter(|r| !r.complete && r.count==offset && offset<1000) else{return};
            let Some(Value::Array(mut rows))=json::parse(&old.items) else{return};
            rows.extend(items.iter().cloned());
            CachedRows::from_items(id,&rows,complete)
        };
        if let Some(entry)=entry {
            // Do not replace a useful prefix with a shorter one just because the size cap was reached.
            if offset>0 && entry.count<=offset {return}
            cache.put(entry);
            cache.save(&path,&key,&user);
        }
    }
    pub fn fresh_tracks(&mut self, id: &str) -> Option<String> {
        if !self.owns_cached_list(id) || self.snapshot.as_ref()?.dirty {return None}
        let (key,user)=self.row_binding()?;
        let row=RowCache::lookup(&crate::store::library_rows_path(),&key,&user,id)?;
        if (!row.complete && id!="liked") || library_cache::now().checked_sub(row.fetched)? >= library_cache::FRESH_FOR {return None}
        if id=="liked" {
            self.liked_uris=json::parse(&row.items)?.array().iter().map(|r|text(r,"uri")).collect();
        }
        Some(format!(r#"{{"t":"tracks","id":{},"offset":0,"readable":true,"more":{},"items":{}}}"#,js(id),!row.complete,row.items))
    }
    pub fn cached_tracks(&self,id:&str,status:u32)->Option<String>{
        if !(status==0 || status==429 || (500..600).contains(&status)) || !self.owns_cached_list(id){return None}
        let (key,user)=self.row_binding()?;
        let row=RowCache::lookup(&crate::store::library_rows_path(),&key,&user,id)?;
        let kind=if id==RECENT_ID {"recent"}else{"tracks"};
        Some(format!(r#"{{"t":{},"id":{},"offset":0,"readable":true,"more":false,"items":{},"msg":{}}}"#,
            js(kind),js(id),row.items,js(&if status==429 {format!("{} · {}",self.tracks_error(id,status),row.label())} else {row.label()})))
    }
    pub fn invalidate_cached_tracks(&self,id:&str){
        if let Some((key,user))=self.row_binding(){
            let path=crate::store::library_rows_path();
            let mut cache=RowCache::load(&path,&key,&user);
            cache.remove(id);
            cache.save(&path,&key,&user);
        }
    }
    pub fn cached_library(&self)->Option<String>{
        let c=self.snapshot.as_ref()?;
        if c.fresh() || c.product=="free" {return None}
        Some(format!(r#"{{"t":"playlists","items":{},"plan":{},"msg":"Saved copy · refreshing…","refreshing":true,"lists_failed":true,"profile_failed":true,"liked_failed":true,"pins":{}}}"#,
            join_rows(&c.lists,&c.liked),js(&c.product),self.pins_json()))
    }
    pub fn init(&mut self,client:String,refresh:String)->bool{
        *self = Self { client, refresh, ..Default::default() };
        if self.refresh.is_empty() || auth::valid_client_id(&self.client).is_none() {return false}
        self.snapshot = self.cache_key().and_then(|key| Snapshot::load(&crate::store::library_cache_path(), &key));
        true
    }
    pub fn authorize(&mut self,client:&str)->Option<String>{
        self.client=auth::valid_client_id(client)?;
        self.proof=auth::random_key()?+&auth::random_key()?;
        self.state=auth::random_key()?;
        let scopes="user-read-private user-read-playback-state user-modify-playback-state playlist-read-private playlist-read-collaborative playlist-modify-public playlist-modify-private user-library-read user-read-recently-played";
        Some(format!("https://accounts.spotify.com/authorize?client_id={}&response_type=code&redirect_uri={}&scope={}&code_challenge_method=S256&code_challenge={}&state={}",self.client,enc(auth::REDIRECT_URI),enc(scopes),challenge(&self.proof)?,self.state))
    }
    pub fn more(&mut self,m:Value)->Option<String>{
        self.profile().ok()?;
        let user=self.user.clone();
        if user.is_empty(){return None}
        self.pending_user=user;
        let url=self.authorize(&self.client.clone())?;
        self.pending=Some(m);Some(format!("{url}&show_dialog=true"))
    }
    pub fn finish(&mut self,m:&Value)->bool{
        self.different_account=false;
        let code=text(m,"code");
        if code.is_empty() || code.len()>4096 || self.state.is_empty() || text(m,"state")!=self.state{return false}
        self.state.clear();
        let proof=std::mem::take(&mut self.proof);
        let more = self.pending.is_some();
        let ok = self.exchange(&format!("grant_type=authorization_code&code={}&redirect_uri={}&code_verifier={proof}",enc(&code),enc(auth::REDIRECT_URI)));
        if ok && !more {
            // A fresh OAuth sign-in may belong to another account; never show its predecessor's rows.
            self.snapshot = None;
            if let Ok(mut cache)=self.devices.lock(){*cache=None;}
            self.user.clear();
            self.product.clear();
            self.profile_verified = false;
            self.liked_uris.clear();
            crate::store::forget_library_cache();
        } else if ok {
            // Same account was verified in exchange(); changed permissions need a fresh library read.
            if let Some(cache) = &mut self.snapshot { cache.dirty = true; }
        }
        ok
    }
    fn exchange(&mut self,params:&str)->bool{
        let body=format!("client_id={}&{params}",enc(&self.client));
        self.transient_token_failure=false;
        if self.limit(Route::Token).is_some() {return false}
        let Some((status,b,retry))=http("accounts.spotify.com","/api/token","POST","",&body) else{self.transient_token_failure=true;return false};
        if status==429 { self.throttle(Route::Token, &b, retry); return false; }
        self.transient_token_failure=(500..600).contains(&status);
        let Some(v)=parse(&b) else{return false};
        if status!=200{
            self.revoked=params.starts_with("grant_type=refresh_token") && matches!(text(&v,"error").as_str(),"invalid_grant"|"invalid_client");
            return false
        }
        let token=text(&v,"access_token");
        if token.is_empty() || token.len()>8192{return false}
        if self.pending.is_some() && params.starts_with("grant_type=authorization_code"){
            if self.limit(Route::Profile).is_some() {return false}
            let Some((status,profile,wait))=http("api.spotify.com","/v1/me","GET",&token,"") else{return false};
            if status==429 {self.throttle(Route::Profile,&profile,wait);}
            if status!=200 {return false}
            let new=parse(&profile).map(|v|text(&v,"id")).unwrap_or_default();
            if new.is_empty() || self.pending_user!=new{
                self.different_account = !new.is_empty();
                return false
            }
        }
        let refresh=text(&v,"refresh_token");
        if !refresh.is_empty() && refresh.len()<=1200{
            let old_binding=if refresh!=self.refresh && (params.starts_with("grant_type=refresh_token") || self.pending.is_some()){self.row_binding()}else{None};
            self.refresh=refresh.clone();
            self.rotated=Some(refresh);
            if let Some((old_key,user))=old_binding{
                let path=crate::store::library_rows_path();
                let mut rows=RowCache::load(&path,&old_key,&user);
                if let Some(key)=self.cache_key(){rows.save(&path,&key,&user);}
                self.save_snapshot();
            }
        }
        if let Some(scope)=v.get("scope").and_then(Value::str){self.scope=Some(scope.to_owned());}
        else if params.starts_with("grant_type=authorization_code"){self.scope=None;}
        self.access=token;self.until=Some(Instant::now()+Duration::from_secs(num(&v,"expires_in").clamp(61,86400)-60));
        self.token_generation=self.token_generation.wrapping_add(1);
        true
    }
    pub fn token(&mut self)->bool{
        if self.until.is_some_and(|t|t>Instant::now()){return true}
        if self.refresh.is_empty(){return false}
        let params=format!("grant_type=refresh_token&refresh_token={}",enc(&self.refresh));
        for attempt in 0..3 {
            if self.exchange(&params){return true}
            if !self.transient_token_failure || self.revoked || attempt==2 {break}
            std::thread::sleep(Duration::from_millis(500 * (attempt + 1)));
        }
        false
    }
    /// Only short, non-quota limits qualify for a deferred playback intent.
    pub fn playback_retry_at(&self)->Option<Instant>{
        let l=self.limit(Route::Playback)?;
        (!l.quota && l.remaining()<=30).then_some(l.until)
    }
    fn limit(&self, route: Route) -> Option<Limit> {
        let mut limits = self.limits.lock().ok()?;
        let slot = &mut limits[route as usize];
        if slot.is_none() && !cfg!(test) {
            *slot = Limit::decode(&crate::store::get_str(&format!("Wait{route:?}")), library_cache::now());
        }
        slot.filter(|l| l.remaining() > 0)
    }
    fn throttle(&self, route: Route, body: &[u8], retry: u64) {
        let quota = quota_exceeded(body);
        let delay = Duration::from_secs(retry.max(1));
        let Some(until) = Instant::now().checked_add(delay) else { return };
        if let Ok(mut limits) = self.limits.lock() {
            let slot = &mut limits[route as usize];
            let mut limit = Limit { until, quota };
            if let Some(old) = slot.filter(|l| l.remaining() > 0) {
                limit.until = limit.until.max(old.until);
                limit.quota |= old.quota;
            }
            *slot = Some(limit);
            if !cfg!(test) {
                crate::store::set_str(&format!("Wait{route:?}"), &limit.encode(library_cache::now()));
            }
        }
    }
    fn call(&mut self,path:&str,method:&str,body:&str)->Result<Value,u32>{
        self.call_with(path, |access| http("api.spotify.com",path,method,access,body))
    }
    fn call_with(&mut self,path:&str,mut send:impl FnMut(&str)->Option<(u32,Vec<u8>,u64)>)->Result<Value,u32>{
        let route = Route::of(path);
        if self.limit(route).is_some() { return Err(429) }
        let mut refreshed = self.retry_only;
        let mut backed_off = false;
        loop {
            if !self.token(){return Err(401)}
            if self.limit(route).is_some() { return Err(429); }
            let (s,b,retry)=send(&self.access).ok_or(0u32)?;
            if s==401 && !refreshed { self.until=None; refreshed=true; continue }
            if s==429 {
                self.throttle(route, &b, retry);
                // Keep the single short index retry for ordinary burst throttling only.
                if route==Route::Playlists && !backed_off && retry<=30 &&
                    !quota_exceeded(&b) && self.limit(route).is_some_and(|l|!l.quota) {
                    backed_off=true;
                    std::thread::sleep(Duration::from_secs(retry.max(1)));
                    continue;
                }
                return Err(429)
            }
            if !(200..300).contains(&s){return Err(s)}
            // Another in-flight request may have reported a cooldown while this one succeeded.
            if let Ok(mut limits)=self.limits.lock() {
                if limits[route as usize].is_some_and(|l|l.remaining()==0){limits[route as usize]=None;}
            }
            return if b.is_empty(){Ok(Value::Null)}else{parse(&b).ok_or(0)}
        }
    }
    // Cache the profile in the worker's authenticated session, as Aux does. Re-use it
    // for ownership and permission prompts instead of spending another /me request.
    fn profile(&mut self) -> Result<(),u32> {
        if self.profile_verified { return Ok(()) }
        let data = self.read("/v1/me")?;
        let user = text(&data,"id");
        if user.is_empty() { return Err(0) }
        if !self.user.is_empty() && self.user != user {
            self.snapshot = None;
            self.liked_uris.clear();
            crate::store::forget_library_cache();
        }
        self.user = user;
        self.product = text(&data,"product");
        self.profile_verified = true;
        Ok(())
    }
    pub fn wait_message(&self,path:&str)->String{
        self.limited_message(Route::of(path)).unwrap_or_else(||library_error(429).into())
    }
    fn limited_message(&self, route: Route) -> Option<String> {
        let l = self.limit(route)?;
        Some(format!("Spotify {}. Retry in {}.", if l.quota {"quota reached"} else {"rate limit"}, wait_text(l.remaining())))
    }
    pub fn tracks_error(&self, id: &str, status: u32) -> String {
        if status==429 {
            self.limited_message(if id=="liked" {Route::SavedTracks} else if id==RECENT_ID {Route::Recent} else {Route::PlaylistItems})
                .unwrap_or_else(|| library_error(status).into())
        } else { "Couldn’t load the songs.".into() }
    }
    fn has_scope(&self,scope:&str)->bool{self.scope.as_ref().is_none_or(|s|s.split_whitespace().any(|v|v==scope))}
    fn read(&mut self,path:&str)->Result<Value,u32>{self.call(path,"GET","")}
    fn pages(&mut self,path:&str,render:impl Fn(&Value)->String)->Result<String,u32>{
        let mut path=path.to_owned();let mut rows=Vec::new();let mut bytes=0;
        for _ in 0..200 {
            let data=self.read(&path)?;
            let Some(Value::Array(items))=data.get("items") else{return Err(0)};
            for item in items{
                if *item==Value::Null && path.starts_with("/v1/me/playlists?"){continue}
                let row=render(item);
                bytes+=row.len()+1;
                if bytes>3900000{return Err(0)}
                rows.push(row);
                if rows.len()==10000{break}
            }
            let next=text(&data,"next");
            if next.is_empty() || rows.len()==10000{return Ok(rows.join(","))}
            let next=page(&next).ok_or(0u32)?;
            if next.split('?').next()!=path.split('?').next() || next==path{return Err(0)}
            path=next.to_owned();
        }
        Err(0)
    }
    /// A short-lived request worker borrows only the current access token and shared cooldowns.
    /// The engine thread alone owns OAuth, refresh credentials, the disk cache and account state.
    /// If the access token expires, the engine retries the request with its authoritative session.
    pub fn request_session(&mut self)->Option<Self>{
        if !self.token(){return None}
        Some(Self{access:self.access.clone(),until:self.until,scope:self.scope.clone(),limits:Arc::clone(&self.limits),devices:Arc::clone(&self.devices),token_generation:self.token_generation,..Default::default()})
    }
    pub fn token_generation(&self)->u64{self.token_generation}
    // A worker has already spent the first attempt. Refresh only if the rejected token is
    // still current; another worker may have caused a refresh while this one was in flight.
    pub fn retry_rejected<T>(&mut self,generation:u64,run:impl FnOnce(&mut Self)->T)->T{
        if self.token_generation==generation{self.until=None;}
        self.retry_only=true;
        let result=run(self);
        self.retry_only=false;
        result
    }
    pub fn dirty_library(&mut self){
        if let Some(cache)=&mut self.snapshot{cache.dirty=true;}
        self.save_snapshot();
    }
    // Store only projected metadata, never credentials, playback state, or raw query text.
    // Direct-mapped slots bound both file count and disk use. Always compare the full key.
    fn metadata_slot(&self, request: &str) -> Option<(String,std::path::PathBuf)> {
        let (_,user)=self.row_binding()?;
        let key=challenge(&format!("{}:{user}:{request}",self.client))?;
        let slot=key.as_bytes().iter().fold(0usize,|n,b|(n*33+*b as usize)%64);
        Some((key,crate::store::metadata_dir().join(format!("{slot}.json"))))
    }
    pub fn cached_metadata(&self, request:&str, fresh:u64)->Option<String>{
        use std::io::Read;
        let (key,path)=self.metadata_slot(request)?;
        let mut raw=String::new();
        std::fs::File::open(path).ok()?.take(65537).read_to_string(&mut raw).ok()?;
        if raw.len()>65536 {return None}
        let v=json::parse(&raw)?;
        if text(&v,"key")!=key || library_cache::now().checked_sub(num(&v,"at"))? >= fresh {return None}
        let data=text(&v,"data");
        json::parse(&data)?;
        Some(data)
    }
    pub fn save_metadata(&self, request:&str, data:&str){
        let Some((key,path))=self.metadata_slot(request) else{return};
        let raw=format!(r#"{{"key":{},"at":{},"data":{}}}"#,js(&key),library_cache::now(),js(data));
        if raw.len()>65536 || std::fs::create_dir_all(crate::store::metadata_dir()).is_err(){return}
        let temp=path.with_extension("tmp");
        if std::fs::write(&temp,raw).is_ok(){let _=std::fs::rename(&temp,path);}
        let _=std::fs::remove_file(temp);
    }
    pub fn track_details(&mut self,uri:&str)->Result<String,u32>{
        let id=uri.strip_prefix("spotify:track:").ok_or(0u32)?;
        if !id_ok(id){return Err(0)}
        let track=self.read(&format!("/v1/tracks/{id}"))?;
        let original=text(get(&track,"linked_from"),"uri");
        let art = crate::covers::player_art(get(get(&track, "album"), "images").array());
        let (url, side) = art.map_or(("", 0), |a| (a.url, a.side));
        let album=get(&track,"album");
        let artist=get(&track,"artists").array().first().unwrap_or(&Value::Null);
        let title=get(album,"name").str().filter(|s|crate::lyrics::metadata_ok(s)).unwrap_or("");
        Ok(format!(r#"{{"t":"trackCover","uri":{},"img":{},"img_side":{side},"from":{},"album_name":{},"album":{},"artist":{},"artist_name":{}}}"#,
            js(uri),js(url),js(if track_uri(&original){&original}else{""}),
            js(title),js(&text(album,"id")),js(&text(artist,"id")),js(&text(artist,"name"))))
    }
    pub fn browse(&mut self,m:&Value)->Result<String,u32>{
        let kind=text(m,"kind");
        let id=text(m,"id");
        let offset=num(m,"offset");
        if offset>10000 {return Err(400)}
        match kind.as_str() {
            "connect" => {
                if !self.has_scope("user-modify-playback-state") {return Err(403)}
                if !crate::browse::device_id(&id) {return Err(400)}
                self.call("/v1/me/player","PUT",&format!(r#"{{"device_ids":[{}]}}"#,js(&id)))?;
                if let Ok(mut cache)=self.devices.lock(){*cache=None;}
                return Ok(r#"{"items":[]}"#.into())
            }
            "devices"=>return Ok(crate::browse::device_rows(&self.devices()?)),
            _=>{}
        }
        if !id_ok(&id) {return Err(400)}
        let path=match kind.as_str(){
            "artist"=>format!("/v1/artists/{id}/albums?limit=10&offset={offset}"),
            "album"=>format!("/v1/albums/{id}/tracks?limit=50&offset={offset}"),
            _=>return Err(400),
        };
        let data=self.read(&path)?;
        crate::browse::catalog_rows(&data,&kind,offset)
    }
    pub fn browse_error(&self,m:&Value,status:u32)->String{
        let player=matches!(text(m,"kind").as_str(),"devices"|"connect");
        if status==429 {
            return self.limited_message(if player{Route::Playback}else{Route::Catalog}).unwrap_or_else(||library_error(status).into())
        }
        match status {
            403 if player=>"Spotify denied access. Check Premium and playback permissions.",
            403=>"Spotify denied catalog access for this account.",
            404 if player=>"Device unavailable. Reopen Spotify Connect.",
            _=>"Could not load this request. Go back and try again.",
        }.into()
    }
    pub fn playlists(&mut self, force: bool)->String{
        // Never reveal disk-cached private playlists until Spotify has accepted the saved sign-in.
        if !self.token() {
            return format!(r#"{{"t":"playlists","items":null,"plan":"","msg":{},"lists_failed":true,"profile_failed":true,"liked_failed":true}}"#,js(library_error(401)));
        }
        if let Some(cache) = &self.snapshot {
            if self.user.is_empty() {
                self.user=cache.user.clone();
                self.product=cache.product.clone();
            }
            if !force && cache.fresh() && cache.product!="free" {
                self.save_snapshot();
                return format!(r#"{{"t":"playlists","items":{},"plan":{},"msg":null,"pins":{}}}"#,join_rows(&cache.lists,&cache.liked),js(&cache.product),self.pins_json());
            }
        }
        // Profile, saved tracks and playlists can each succeed independently. A throttled
        // cover, search, playback or profile request must not suppress the playlists call.
        let me=self.profile();
        let user=self.user.clone();
        let lists=if !self.has_scope("playlist-read-private"){Err(403)}else{self.pages("/v1/me/playlists?limit=50",|p|{
            let count=p.get("items").and_then(|v|v.get("total")).and_then(Value::u64).or_else(||p.get("tracks").and_then(|v|v.get("total")).and_then(Value::u64)).and_then(|n|i64::try_from(n).ok()).unwrap_or(-1);
            let name = text(p,"name");
            format!(r#"{{"id":{},"uri":{},"name":{},"own":{},"count":{},"snapshot":{},"img":{}}}"#,js(&text(p,"id")),js(&text(p,"uri")),js(if name.is_empty(){"Untitled"}else{&name}),!user.is_empty() && text(get(p,"owner"),"id")==user,count,js(&text(p,"snapshot_id")),js(&image(p)))
        }).map(|rows|format!("[{rows}]"))};
        let liked=if user.is_empty() {Err(0)} else if self.has_scope("user-library-read") {
            self.read("/v1/me/tracks?limit=1").and_then(|v| {
                let count=get(&v,"total").u64().ok_or(0u32)?;
                if count==0 {return Ok(String::new())}
                let first=get(&v,"items").array().first();
                let at=first.map(|l|text(l,"added_at")).unwrap_or_default();
                let uri=first.map(saved_uri).unwrap_or_default();
                Ok(liked_row(&user,i64::try_from(count).unwrap_or(-1),&format!("{count}-{at}-{uri}")))
            }).or_else(|e|if e==403 {Ok(liked_row(&user,-1,""))}else{Err(e)})
        } else { Ok(liked_row(&user,-1,"")) };
        let lists_failed=lists.is_err();
        let profile_failed=me.is_err();
        let liked_failed=liked.is_err();
        let errors=[(lists.as_ref().err().copied(),Route::Playlists),
                    (me.as_ref().err().copied(),Route::Profile),
                    (liked.as_ref().err().copied().filter(|e| *e==429),Route::SavedTracks)];
        // Prefer actionable cooldown information, especially when a cached library is usable.
        let limited=errors.iter().filter(|(e,_)| *e==Some(429)).filter_map(|(_,r)| self.limit(*r))
            .max_by_key(|l| l.remaining());
        let msg=limited.map(|l|format!("Spotify {}. Retry in {}.",if l.quota{"quota reached"}else{"rate limit"},wait_text(l.remaining())))
            .or_else(||errors.iter().find_map(|(e,_)| e.map(library_error).map(str::to_owned)));
        let retry_after=limited.map_or(0,Limit::remaining);
        let cached=self.snapshot.as_ref();
        let has_saved_copy=cached.is_some();
        let rows=lists.as_ref().ok().cloned().or_else(||cached.map(|c|c.lists.clone()));
        let liked_row=liked.as_ref().ok().cloned().or_else(||cached.map(|c|c.liked.clone()))
            .unwrap_or_else(||if user.is_empty(){String::new()}else{liked_row(&user,-1,"")});
        // Persist a successfully listed ordinary library even when Liked Songs is temporarily
        // unavailable; mark it dirty so the next startup can attempt to complete the snapshot.
        // Never replace known-good playlist rows with an unsuccessful listing.
        if let Ok(lists)=&lists {
            if !user.is_empty() {
                // Invalidate only changed rows, including a changed Liked Songs head.
                if let (Some(old),Some((key,owner)))=(&self.snapshot,self.row_binding()) {
                    if old.lists!=*lists || old.liked!=liked_row {
                        let path=crate::store::library_rows_path();
                        let mut cache=RowCache::load(&path,&key,&owner);
                        if old.liked!=liked_row {cache.remove("liked");}
                        if let (Some(Value::Array(before)),Some(Value::Array(after)))=(json::parse(&old.lists),json::parse(lists)){
                            let versions:std::collections::HashMap<_,_>=after.iter().map(|p|(text(p,"id"),text(p,"snapshot"))).collect();
                            for p in &before {
                                let id=text(p,"id");
                                if versions.get(&id)!=Some(&text(p,"snapshot")) {cache.remove(&id);}
                            }
                        }
                        cache.save(&path,&key,&owner);
                    }
                }
                self.snapshot=Some(Snapshot{user,product:self.product.clone(),lists:lists.clone(),liked:liked_row.clone(),fetched:library_cache::now(),dirty:profile_failed||liked_failed});
                self.save_snapshot();
            }
        } else if self.snapshot.is_some() {
            // Re-bind a previously authenticated snapshot after a refresh-token rotation,
            // without treating the old contents as a new successful fetch.
            self.save_snapshot();
        }
        let items=if rows.is_none() && liked_row.is_empty() && msg.is_some() {"null".into()}
            else{join_rows(rows.as_deref().unwrap_or("[]"),&liked_row)};
        let msg=msg.map(|m|if has_saved_copy && (lists_failed || liked_failed){format!("{m} · Saved copy")}else{m});
        let msg=msg.as_deref().map(js).unwrap_or_else(||"null".into());
        format!(r#"{{"t":"playlists","items":{items},"plan":{},"msg":{msg},"retry_after":{retry_after},"lists_failed":{lists_failed},"profile_failed":{profile_failed},"liked_failed":{liked_failed},"pins":{}}}"#,js(&self.product),self.pins_json())
    }
    pub fn liked_page(&mut self,offset:u64)->Result<String,u32>{
        if !self.has_scope("user-library-read"){return Err(403)}
        if offset>=10000{return Err(0)}
        let path=if offset==0{"/v1/me/tracks?limit=50".to_owned()}else{format!("/v1/me/tracks?limit=50&offset={offset}")};
        let data=self.read(&path)?;
        let Some(Value::Array(items))=data.get("items") else{return Err(0)};
        if items.len()>50{return Err(0)}
        let rows=items.iter().take((10000-offset) as usize).map(|v|saved_track(v).map(track).unwrap_or_else(||r#"{"name":"Unavailable"}"#.into())).collect::<Vec<_>>().join(",");
        if rows.len()>3900000{return Err(0)}
        let next=text(&data,"next");
        let more=!next.is_empty() && offset+(items.len() as u64)<10000;
        if more && (items.is_empty() || page(&next).is_none_or(|p|p.split('?').next()!=Some("/v1/me/tracks"))){return Err(0)}
        if offset==0{self.liked_uris.clear();}
        if self.liked_uris.len()==offset as usize{
            self.liked_uris.extend(items.iter().take((10000-offset) as usize).map(saved_uri));
        }
        Ok(format!(r#"{{"t":"tracks","id":"liked","offset":{offset},"readable":true,"more":{more},"items":[{rows}]}}"#))
    }
    pub fn tracks(&mut self,id:&str)->Result<String,u32>{
        if !id_ok(id){return Err(0)}
        let path=if id=="liked"{"/v1/me/tracks?limit=50".to_owned()}else{format!("/v1/playlists/{id}/items?limit=100")};
        let render=|v:&Value|saved_track(v).map(track).unwrap_or_else(||r#"{"name":"Unavailable"}"#.into());
        let rows=match self.pages(&path,render){
            Err(404) if id!="liked"=>self.pages(&format!("/v1/playlists/{id}/tracks?limit=100"),render)?,
            r=>r?,
        };
        Ok(format!(r#"{{"t":"tracks","id":{},"readable":true,"items":[{rows}]}}"#,js(id)))
    }
    /// One bounded, requested history page. Do not follow cursors or poll playback history.
    pub fn queue(&mut self,m:&Value)->Result<String,u32>{
        if !self.has_scope("user-read-playback-state"){return Err(403)}
        let data=self.read("/v1/me/player/queue")?;
        queue_response(&data,num(m,"n"))
    }
    pub fn queue_error(&self,status:u32)->String{
        match status{
            403=>"Spotify did not allow access to the queue.".into(),
            429=>self.limited_message(Route::Queue).unwrap_or_else(||"Spotify is limiting queue requests. Try again later.".into()),
            _=>"Couldn’t load the queue. Try again.".into(),
        }
    }
    pub fn recently_played(&mut self)->Result<String,u32>{
        if !self.has_scope("user-read-recently-played"){return Err(403)}
        let data=self.read("/v1/me/player/recently-played?limit=50")?;
        recent_response(&data)
    }
    pub fn recent_error(&self,status:u32)->String{
        if status==429 {self.limited_message(Route::Recent).unwrap_or_else(||"Spotify is limiting listening history. Try again later.".into())}
        else {"Couldn’t load Recently Played. Try again.".into()}
    }
    pub fn search(&mut self,m:&Value)->Result<String,u32>{
        let data=self.read(&format!("/v1/search?type=track&limit=10&q={}",enc(&text(m,"q"))))?;
        let rows=get(get(&data,"tracks"),"items").array().iter().take(10).map(track).collect::<Vec<_>>().join(",");
        Ok(format!(r#"{{"t":"found","n":{},"items":[{rows}]}}"#,num(m,"n")))
    }
    pub fn add(&mut self,m:&Value)->Result<String,u32>{
        let id=text(m,"id");let uri=text(m,"uri");
        if id=="liked" || !id_ok(&id) || !track_uri(&uri){return Err(0)}
        // A known older grant must be upgraded before any mutation is sent.
        if !self.has_scope("playlist-modify-private") && !self.has_scope("playlist-modify-public"){return Err(403)}
        let remove=yes(m,"remove");
        let path=format!("/v1/playlists/{id}/items");
        let data=if remove {
            let snapshot=text(m,"snapshot");
            if snapshot.is_empty() || snapshot.len()>512 || !snapshot.bytes().all(|b|b.is_ascii_graphic()){return Err(0)}
            self.call(&path,"DELETE",&format!(r#"{{"items":[{{"uri":{}}}],"snapshot_id":{}}}"#,js(&uri),js(&snapshot)))?
        }else{
            self.call(&path,"POST",&format!(r#"{{"uris":[{}]}}"#,js(&uri)))?
        };
        self.dirty_library();
        self.invalidate_cached_tracks(&id);
        let img=text(m,"img");
        let img=if crate::covers::valid_url(&img){img}else{String::new()};
        Ok(format!(r#"{{"t":"added","ok":true,"removed":{remove},"id":{},"uri":{},"name":{},"artists":{},"ms":{},"img":{},"snapshot":{}}}"#,js(&id),js(&uri),js(&text(m,"name")),js(&text(m,"artists")),num(m,"ms"),js(&img),js(&text(&data,"snapshot_id"))))
    }
    pub fn shuffle_start(&mut self,context:&str)->Option<usize>{
        use std::{collections::hash_map::RandomState,hash::BuildHasher};
        let id=context.strip_prefix("spotify:playlist:")?;
        let rows=json::parse(&self.fresh_tracks(id).or_else(||self.tracks(id).ok())?)?;
        let playable:Vec<_>=get(&rows,"items").array().iter().enumerate()
            .filter(|(_,r)|track_uri(&text(r,"uri"))).map(|(i,_)|i).collect();
        let choices=if playable.len()>1 && playable[0]==0{&playable[1..]}else{&playable[..]};
        (!choices.is_empty()).then(||choices[RandomState::new().hash_one(context) as usize % choices.len()])
    }
    pub fn devices(&mut self) -> Result<Value,u32> {
        if !self.has_scope("user-read-playback-state") {return Err(403)}
        if let Ok(cache)=self.devices.lock() {
            if let Some((_,v))=cache.as_ref().filter(|(at,_)|at.elapsed()<Duration::from_secs(15)) {
                return Ok(v.clone());
            }
        }
        let devices=self.read("/v1/me/player/devices")?;
        if let Ok(mut cache)=self.devices.lock(){*cache=Some((Instant::now(),devices.clone()));}
        Ok(devices)
    }
    pub fn play(&mut self,m:&Value,name:&str)->Result<(),u32>{
        let devices=self.devices()?;
        let id=device(&devices,name).ok_or(404u32)?;
        let path=format!("/v1/me/player/play?device_id={}",enc(&id));
        let body=play_body(m);
        let context=text(m,"context");
        let result=self.call(&path,"PUT",&body);
        if matches!(result,Err(404)) {if let Ok(mut cache)=self.devices.lock(){*cache=None;}}
        match result{
            // Collection is not a documented Web API context. Some servers accept it, but
            // if rejected, play the saved tracks explicitly on the same verified device.
            Err(400) if crate::panel::is_liked(&context)=>{
                let body=self.liked_play_body(m)?;
                self.call(&path,"PUT",&body).map(|_|())
            }
            Err(400|404) if yes(m,"last") || yes(m,"unknown_count")=>self.call(&path,"PUT",&format!(r#"{{"context_uri":{},"offset":{{"position":0}}}}"#,js(&context))).map(|_|()),
            x=>x.map(|_|()),
        }
    }
    fn liked_play_body(&mut self,m:&Value)->Result<String,u32>{
        let uri=text(m,"uri");
        let offset=if uri.is_empty(){usize::try_from(num(m,"offset")).map_err(|_|400u32)?}else{
            self.liked_uris.iter().position(|u|u==&uri).unwrap_or(0)
        };
        let mut uris=Vec::new();
        if !uri.is_empty() && self.liked_uris.get(offset)!=Some(&uri){
            // The selected track may have moved since the list was read. Do not replace it
            // with a different track just because the cached position is stale.
            if !track_uri(&uri){return Err(400)}
            uris.push(uri);
        }else{
            // Read up to 100 playable URIs, starting with the selected track. Keep the cache
            // where possible; on an unopened list read only the next two pages.
            if offset>=10000{return Err(400)}
            if self.liked_uris.len()>offset{
                uris.extend(self.liked_uris[offset..].iter().filter(|u|!u.is_empty()).take(100).cloned());
            }else{
                for i in 0..2{
                    let at=offset+i*50;
                    if at>=10000{break}
                    let page=self.read(&format!("/v1/me/tracks?limit=50&offset={at}"))?;
                    let Some(Value::Array(items))=page.get("items") else{return Err(0)};
                    uris.extend(items.iter().map(saved_uri).filter(|u|!u.is_empty()));
                    if text(&page,"next").is_empty(){break}
                }
            }
        }
        if uris.is_empty(){return Err(400)}
        Ok(format!(r#"{{"uris":[{}]}}"#,uris.iter().take(100).map(|u|js(u)).collect::<Vec<_>>().join(",")))
    }

}
pub const QUEUE_LIMIT:usize=6;
fn queue_label(value:&Value,key:&str)->Option<String>{
    let s=value.get(key)?.str()?;
    if s.len()>512 || s.chars().any(char::is_control){return None}
    Some(s.to_owned())
}
fn queue_response(data:&Value,n:u64)->Result<String,u32>{
    if *data==Value::Null{return Ok(format!(r#"{{"t":"queue","n":{n},"items":[]}}"#))}
    let Some(Value::Array(items))=data.get("queue") else{return Err(0)};
    if items.len()>256{return Err(0)}
    let mut rows=Vec::new();
    for item in items{
        let Some(name)=queue_label(item,"name").filter(|s|!s.is_empty())else{continue};
        let artists=if item.get("type").and_then(Value::str)==Some("episode"){
            queue_label(get(item,"show"),"name").unwrap_or_default()
        }else{
            get(item,"artists").array().iter().take(8).filter_map(|a|queue_label(a,"name")).collect::<Vec<_>>().join(", ")
        };
        let artists=if artists.len()<=1024{artists}else{String::new()};
        let ms=num(item,"duration_ms").min(86_400_000);
        // Read-only view: project display text and duration only, no image URLs, IDs or links.
        rows.push(format!(r#"{{"name":{},"artists":{},"ms":{ms}}}"#,js(&name),js(&artists)));
        if rows.len()==QUEUE_LIMIT{break}
    }
    Ok(format!(r#"{{"t":"queue","n":{n},"items":[{}]}}"#,rows.join(",")))
}
pub const RECENT_ID: &str = "recently-played";

fn recent_response(data:&Value)->Result<String,u32>{
    let Some(Value::Array(items))=data.get("items") else{return Err(0)};
    if items.len()>50 {return Err(0)}
    let mut rows=Vec::new();
    for item in items {
        let Some(tr)=item.get("track") else{continue};
        let uri=text(tr,"uri");
        if !track_uri(&uri) || get(tr,"is_playable").bool()==Some(false) {continue}
        let played=text(item,"played_at");
        if played.is_empty() || played.len()>40 || !played.bytes().all(|b|b.is_ascii_digit() || b"-:T.Z+".contains(&b)){continue}
        let raw=track(tr);
        if raw.len()>12_000 {continue}
        let Some(row)=raw.strip_suffix('}') else{continue};
        let Some(v)=json::parse(&format!(r#"{row},"played_at":{}}}"#,js(&played))) else{continue};
        // Validate and project each row before it can reach the UI or disk.
        if CachedRows::from_items(RECENT_ID,std::slice::from_ref(&v),true).is_some(){rows.push(v);}
    }
    let Some(entries)=CachedRows::from_items(RECENT_ID,&rows,true) else{return Err(0)};
    Ok(format!(r#"{{"t":"recent","id":{},"readable":true,"items":{}}}"#,js(RECENT_ID),entries.items))
}

fn liked_row(user:&str,count:i64,snapshot:&str)->String {
    format!(r#"{{"id":"liked","name":"Liked Songs","uri":"spotify:user:{}:collection","count":{count},"snapshot":{}}}"#,enc(user),js(snapshot))
}
fn saved_track(v:&Value)->Option<&Value>{
    v.get("item").filter(|t|**t!=Value::Null).or_else(||v.get("track").filter(|t|**t!=Value::Null))
}
pub fn track_uri(uri:&str)->bool{uri.strip_prefix("spotify:track:").is_some_and(id_ok)}
fn saved_uri(v:&Value)->String{
    let Some(t)=saved_track(v) else{return String::new()};
    let uri=text(t,"uri");
    if get(t,"is_playable").bool()!=Some(false) && track_uri(&uri){uri}else{String::new()}
}
pub fn library_error(status:u32)->&'static str{
    match status{
        401=>"Spotify sign-in expired. Sign out and reconnect in Settings.",
        403=>"Spotify denied library access. Open Settings → Spotify setup, then reconnect library.",
        429=>"Spotify is limiting library requests. Try again later.",
        0=>"Couldn’t reach Spotify’s library. Check your connection and retry.",
        _=>"Couldn’t load your playlists.",
    }
}
fn device(devices:&Value,name:&str)->Option<String>{
    let mut matches=get(devices,"devices").array().iter().filter(|d|text(d,"name")==name);
    let d=matches.next()?;
    let id=text(d,"id");
    (matches.next().is_none() && get(d,"is_restricted").bool()==Some(false) && !id.is_empty() && id.len()<=256).then_some(id)
}
fn play_body(m:&Value)->String{
    let offset=if let Some(uri)=get(m,"uri").str(){format!(r#""uri":{}"#,js(uri))}else{format!(r#""position":{}"#,num(m,"offset"))};
    format!(r#"{{"context_uri":{},"offset":{{{offset}}}}}"#,js(&text(m,"context")))
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test] fn queue_is_read_only_bounded_and_has_independent_cooldown(){
        let v=json::parse(r#"{"queue":[{"name":"Next","type":"track","artists":[{"name":"Artist"}],"duration_ms":1000,"uri":"spotify:track:test","access_token":"never-store"}]}"#).unwrap();
        let response=json::parse(&queue_response(&v,7).unwrap()).unwrap();
        assert_eq!(num(&response,"n"),7);
        let row=&get(&response,"items").array()[0];
        assert_eq!(text(row,"name"),"Next");
        assert_eq!(text(row,"artists"),"Artist");
        assert!(row.get("uri").is_none() && row.get("access_token").is_none());
        let many=Value::Object(vec![("queue".into(),Value::Array(vec![get(&v,"queue").array()[0].clone();20]))]);
        let response=json::parse(&queue_response(&many,0).unwrap()).unwrap();
        assert_eq!(get(&response,"items").array().len(),QUEUE_LIMIT);
        assert_eq!(Route::of("/v1/me/player/queue"),Route::Queue);
        assert_ne!(Route::Queue,Route::of("/v1/me/player/play"));
        assert!(queue_response(&Value::Object(vec![("queue".into(),Value::Array(vec![Value::Null;257]))]),0).is_err());
    }
    #[test] fn recent_rows_are_bounded_and_separate_from_playback_limits(){
        let v=json::parse(r#"{"items":[{"played_at":"2026-12-30T18:00:00Z","track":{"uri":"spotify:track:abc","name":"Song","duration_ms":1000}},{"played_at":"2026-12-30T18:00:00Z","track":{"uri":"https://example.org"}}]}"#).unwrap();
        let response=json::parse(&recent_response(&v).unwrap()).unwrap();
        assert_eq!(get(&response,"items").array().len(),1);
        assert_eq!(text(&get(&response,"items").array()[0],"played_at"),"2026-12-30T18:00:00Z");
        assert_eq!(Route::of("/v1/me/player/recently-played?limit=50"),Route::Recent);
        assert_ne!(Route::Recent,Route::of("/v1/me/player/play"));
        assert!(recent_response(&Value::Object(vec![("items".into(),Value::Array(vec![Value::Null;51]))])).is_err());
    }
    #[test] fn pkce_vector(){assert_eq!(challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk").unwrap(),"E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM");}
    #[test]
    fn mocked_quota_blocks_calls_and_survives_restart() {
        let mut api=Api{until:Some(Instant::now()+Duration::from_secs(3600)),..Default::default()};
        assert_eq!(api.call_with("/v1/me/playlists",|_|Some((429,br#"{"reason":"QUOTA_EXCEEDED"}"#.to_vec(),1))),Err(429));
        let mut attempts=0;
        let mut wire=|_:&str|{
            attempts+=1;
            Some((429,br#"{"error":{"status":429,"reason":"QUOTA_EXCEEDED"}}"#.to_vec(),14100))
        };
        assert_eq!(api.call_with("/v1/me/player/devices",&mut wire),Err(429));
        assert_eq!(api.call_with("/v1/me/player",&mut wire),Err(429));
        assert_eq!(attempts,1);
        assert_eq!(api.call_with("/v1/me/tracks",|_|Some((200,b"{}".to_vec(),0))),Ok(Value::Object(vec![])));
        api.throttle(Route::Playback, b"{}", 2);
        let saved=api.limit(Route::Playback).unwrap().encode(100);
        assert!(api.playback_retry_at().is_none());
        assert_eq!(api.read("/v1/me/player/devices"),Err(429));
        let mut reopened=Api::default();
        reopened.limits.lock().unwrap()[Route::Playback as usize]=Limit::decode(&saved,101);
        assert_eq!(reopened.call_with("/v1/me/player",|_|panic!("blocked request reached transport")),Err(429));
        assert!(reopened.playback_retry_at().is_none());
        assert!(Limit::decode(&saved,14202).is_none());
        assert!(quota_exceeded(br#"{"reason":"QUOTA_EXCEEDED"}"#));
        api.throttle(Route::Search,b"{}",30);
        assert!(!api.limit(Route::Search).unwrap().quota);
        assert_eq!(api.read("/v1/search?q=a"),Err(429));
    }
    #[test] fn independent_route_limits_and_quota_detection() {
        let api=Api::default();
        let limit=Limit{until:Instant::now()+Duration::from_secs(7200),quota:true};
        api.limits.lock().unwrap()[Route::of("/v1/me") as usize]=Some(limit);
        assert!(api.limit(Route::Profile).is_some());
        assert!(api.limit(Route::Playlists).is_none());
        assert!(api.limit(Route::SavedTracks).is_none());
        assert!(api.limit(Route::Playback).is_none());
        assert_eq!(Route::of("/v1/playlists/abc/items?limit=100"),Route::PlaylistItems);
        assert_eq!(Route::of("/v1/playlists/abc/tracks?offset=100"),Route::PlaylistItems);
        assert!(quota_exceeded(br#"{"error":{"reason":"QUOTA_EXCEEDED"}}"#));
        assert!(!quota_exceeded(br#"{"error":{"message":"QUOTA_EXCEEDED"}}"#));
        assert_eq!(wait_text(7200),"2h 0m");
    }
    #[test] fn stale_worker_rejection_does_not_invalidate_newer_token(){
        let until=Instant::now()+Duration::from_secs(60);
        let mut api=Api{token_generation:2,until:Some(until),..Default::default()};
        api.retry_rejected(1,|a|{assert_eq!(a.until,Some(until));assert!(a.retry_only);});
        api.retry_rejected(2,|a|{assert!(a.until.is_none());assert!(a.retry_only);});
        assert!(!api.retry_only);
    }
    #[test] fn library_rows_are_combined_without_duplicate_commas() {
        assert_eq!(join_rows("[]",""),"[]");
        assert_eq!(join_rows(r#"[{"id":"p"}]"#,""),r#"[{"id":"p"}]"#);
        assert_eq!(join_rows("[]",r#"{"id":"liked"}"#),r#"[{"id":"liked"}]"#);
        assert_eq!(join_rows(r#"[{"id":"p"}]"#,r#"{"id":"liked"}"#),r#"[{"id":"liked"},{"id":"p"}]"#);
    }
    #[test] fn only_spotify_pages(){assert!(page("https://api.spotify.com.evil/v1/me").is_none());assert!(page("https://api.spotify.com/v1/me?offset=2").is_some());}
    #[test] fn saved_tracks_accept_both_envelopes_and_keep_unavailable_slots(){
        let v=json::parse(r#"{"item":null,"track":{"uri":"spotify:track:one"}}"#).unwrap();
        assert_eq!(saved_uri(&v),"spotify:track:one");
        let v=json::parse(r#"{"item":{"uri":"spotify:track:two","is_playable":false}}"#).unwrap();
        assert_eq!(saved_uri(&v),"");
    }
    #[test] fn explicit_liked_playback_starts_at_the_selected_uri(){
        let mut api=Api{liked_uris:vec!["spotify:track:one".into(),"spotify:track:two".into(),String::new(),"spotify:track:three".into()],..Default::default()};
        let m=json::parse(r#"{"uri":"spotify:track:two"}"#).unwrap();
        assert_eq!(api.liked_play_body(&m).unwrap(),r#"{"uris":["spotify:track:two","spotify:track:three"]}"#);
    }
    #[test] fn add_requires_known_modify_scope_before_http(){
        let mut api=Api{scope:Some("user-library-read".into()),..Default::default()};
        let m=json::parse(r#"{"id":"playlist","uri":"spotify:track:track"}"#).unwrap();
        assert_eq!(api.add(&m),Err(403));
    }
    #[test] fn target_and_offset(){
        let d=json::parse(r#"{"devices":[{"id":"one","name":"M","is_restricted":false}]}"#).unwrap();
        assert_eq!(device(&d,"M").as_deref(),Some("one"));
        assert_eq!(device(&d,"other"),None);
        let m=json::parse(r#"{"context":"spotify:playlist:x","offset":7}"#).unwrap();
        assert_eq!(play_body(&m),r#"{"context_uri":"spotify:playlist:x","offset":{"position":7}}"#);
    }
}
