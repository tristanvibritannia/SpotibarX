//! Small, private, credential-bound snapshot of the last complete Spotify library.
//! Only playlist metadata: no access/refresh tokens, search history or audio.
use crate::{js, json::{self, Value}, text};
use std::{fs, io::Read, path::Path, time::{SystemTime, UNIX_EPOCH}};

pub const FRESH_FOR: u64 = 900;
const MAX_AGE: u64 = 7 * 24 * 60 * 60;
const MAX_BYTES: u64 = 4 * 1024 * 1024;

#[derive(Clone, Debug)]
pub struct Snapshot {
    pub user: String,
    pub product: String,
    // JSON list of playlist rows, without Liked Songs, and a separate liked row (or empty).
    pub lists: String,
    pub liked: String,
    pub fetched: u64,
    pub dirty: bool,
}

pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs()
}

impl Snapshot {
    pub fn fresh(&self) -> bool {
        !self.dirty && now().checked_sub(self.fetched).is_some_and(|age| age < FRESH_FOR)
    }

    pub fn load(path: &Path, key: &str) -> Option<Self> {
        if key.is_empty() { return None; }
        let mut raw = String::new();
        fs::File::open(path).ok()?.take(MAX_BYTES + 1).read_to_string(&mut raw).ok()?;
        if raw.len() as u64 > MAX_BYTES { return None; }
        let v = json::parse(&raw)?;
        if text(&v, "key") != key || v.get("version")?.u64()? != 1 { return None; }
        let fetched = v.get("fetched")?.u64()?;
        if now().checked_sub(fetched)? > MAX_AGE { return None; }
        let user = text(&v, "user");
        let lists = text(&v, "lists");
        let liked = text(&v, "liked");
        if user.is_empty() || !matches!(json::parse(&lists)?, Value::Array(_)) ||
            (!liked.is_empty() && !matches!(json::parse(&liked)?, Value::Object(_))) { return None; }
        Some(Self {user, product: text(&v, "product"), lists, liked, fetched,
            dirty: v.get("dirty").and_then(Value::bool).unwrap_or(true)})
    }

    pub fn save(&self, path: &Path, key: &str) {
        if key.is_empty() { return; }
        let raw = format!(r#"{{"version":1,"key":{},"fetched":{},"dirty":{},"user":{},"product":{},"lists":{},"liked":{}}}"#,
            js(key), self.fetched, self.dirty, js(&self.user), js(&self.product), js(&self.lists), js(&self.liked));
        if raw.len() as u64 > MAX_BYTES { return; }
        let Some(parent) = path.parent() else { return; };
        if fs::create_dir_all(parent).is_err() { return; }
        let tmp = path.with_extension(format!("{}.{:?}.tmp", std::process::id(), std::thread::current().id()));
        if fs::write(&tmp, raw).is_ok() { let _ = fs::rename(&tmp, path); }
        let _ = fs::remove_file(tmp);
    }
}


/* Track metadata is kept separately so a large library cannot evict its playlist index.
   One account-bound file, at most 2 MiB/16 lists, oldest entries evicted first. */
const ROW_BYTES: u64 = 2 * 1024 * 1024;
const ENTRY_BYTES: usize = 512 * 1024;
const ROW_LIMIT: usize = 1000;
const ENTRY_LIMIT: usize = 16;

#[derive(Clone, Debug)]
pub struct CachedRows {
    pub id: String,
    pub fetched: u64,
    pub items: String,
    pub count: usize,
    pub complete: bool,
}

fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 128 && id.bytes().all(|b| b.is_ascii_alphanumeric())
}

// Reconstruct only the fields SpotibarX actually uses, even when reading an edited disk file.
// Do not store raw Spotify responses, authorization headers or unrelated account data.
pub(crate) fn normalized_rows(rows: &[Value]) -> Option<String> {
    if rows.len() > ROW_LIMIT { return None; }
    let mut out = String::from("[");
    for (i, row) in rows.iter().enumerate() {
        if !matches!(row, Value::Object(_)) { return None; }
        let name = text(row, "name");
        let artists = text(row, "artists");
        let uri = text(row, "uri");
        let original = text(row, "original");
        let album = text(row, "album");
        let img = text(row, "img");
        if name.len() > 1024 || artists.len() > 2048 || album.len() > 160 ||
            (!uri.is_empty() && !crate::spotify::track_uri(&uri)) ||
            (!original.is_empty() && !crate::spotify::track_uri(&original)) ||
            (!album.is_empty() && !album.strip_prefix("spotify:album:").is_some_and(valid_id)) ||
            (!img.is_empty() && !crate::covers::valid_url(&img)) { return None; }
        let ms = row.get("ms").and_then(Value::u64).unwrap_or(0);
        // Optional per-row playback timestamp for the forthcoming Recently Played view.
        let played_at = text(row, "played_at");
        if played_at.len() > 40 || !played_at.bytes().all(|b| b.is_ascii_digit() || b"-:T.Z+".contains(&b)) {return None;}
        if i != 0 { out.push(','); }
        out.push_str(&format!(r#"{{"name":{},"artists":{},"uri":{},"original":{},"album":{},"ms":{ms},"img":{},"played_at":{}}}"#,
            js(&name), js(&artists), js(&uri), js(&original), js(&album), js(&img),js(&played_at)));
        if out.len() >= ENTRY_BYTES { return None; }
    }
    out.push(']');
    Some(out)
}

impl CachedRows {
    pub fn from_items(id: &str, items: &[Value], complete: bool) -> Option<Self> {
        if id == crate::spotify::RECENT_ID { if items.len() > 50 { return None; } }
        else if !valid_id(id) { return None; }
        // Retain a bounded prefix for oversized lists; never call it a complete list.
        let count = items.len().min(ROW_LIMIT);
        let mut prefix = count;
        loop {
            if let Some(rows) = normalized_rows(&items[..prefix]) {
                return Some(Self { id: id.into(), fetched: now(), items: rows, count: prefix,
                    complete: complete && prefix == items.len() });
            }
            if prefix <= 1 { return None; }
            prefix /= 2;
        }
    }
    fn from_disk(v: &Value) -> Option<Self> {
        let id = text(v, "id");
        let fetched = v.get("fetched")?.u64()?;
        if (id != crate::spotify::RECENT_ID && !valid_id(&id)) || now().checked_sub(fetched)? > MAX_AGE { return None; }
        let raw = v.get("items")?.str()?;
        if raw.len() > ENTRY_BYTES { return None; }
        let Value::Array(rows) = json::parse(raw)? else { return None };
        let count = rows.len();
        if id == crate::spotify::RECENT_ID && count > 50 { return None; }
        let items = normalized_rows(&rows)?;
        Some(Self {id, fetched, items, count, complete: v.get("complete").and_then(Value::bool)==Some(true)})
    }
    pub fn label(&self) -> String {
        let age = now().saturating_sub(self.fetched);
        format!("Saved copy{} · updated {} ago", if self.complete { "" } else { " (partial)" },
            crate::spotify::wait_text(age))
    }
}

#[derive(Default)]
pub struct RowCache { entries: Vec<CachedRows> }
impl RowCache {
    pub fn load(path: &Path, key: &str, user: &str) -> Self {
        Self::read(path, key, user, None).unwrap_or_default()
    }
    // A filtered cache must never be written back. Return just the requested entry.
    pub fn lookup(path: &Path, key: &str, user: &str, id: &str) -> Option<CachedRows> {
        Self::read(path, key, user, Some(id))?.entries.into_iter().find(|r| r.id == id)
    }
    fn read(path: &Path, key: &str, user: &str, only: Option<&str>) -> Option<Self> {
        if key.is_empty() || user.is_empty() { return None; }
        let mut raw = String::new();
        fs::File::open(path).ok()?.take(ROW_BYTES + 1).read_to_string(&mut raw).ok()?;
        if raw.len() as u64 > ROW_BYTES { return None; }
        let v = json::parse(&raw)?;
        drop(raw);
        if v.get("version")?.u64()? != 1 || v.get("key")?.str()? != key || v.get("user")?.str()? != user { return None; }
        let Value::Array(rows) = v.get("entries")? else { return None };
        if rows.len() > ENTRY_LIMIT { return None; }
        // Repeated IDs need full validation: two valid entries invalidate the file,
        // while an expired or invalid occurrence must still be ignored.
        let only = only.filter(|_| {
            let mut ids = [""; ENTRY_LIMIT];
            for (i, id) in rows.iter().filter_map(|row| row.get("id")?.str()).enumerate() {
                if ids[..i].contains(&id) { return false; }
                ids[i] = id;
            }
            true
        });
        let mut entries = Vec::new();
        for row in rows {
            if only.is_some_and(|id| row.get("id").and_then(Value::str) != Some(id)) { continue; }
            if let Some(entry) = CachedRows::from_disk(row) {
                if entries.iter().any(|r: &CachedRows| r.id == entry.id) { return None; }
                entries.push(entry);
            }
        }
        Some(Self { entries })
    }
    pub fn get(&self, id: &str) -> Option<&CachedRows> { self.entries.iter().find(|r| r.id == id) }
    pub fn remove(&mut self, id: &str) { self.entries.retain(|r| r.id != id); }
    pub fn put(&mut self, entry: CachedRows) {
        self.remove(&entry.id);
        self.entries.push(entry);
        if self.entries.len() > ENTRY_LIMIT { self.entries.remove(0); }
    }
    pub fn save(&mut self, path: &Path, key: &str, user: &str) {
        if key.is_empty() || user.is_empty() { return; }
        loop {
            let rows = self.entries.iter().map(|r|format!(r#"{{"id":{},"fetched":{},"complete":{},"items":{}}}"#,
                js(&r.id),r.fetched,r.complete,js(&r.items))).collect::<Vec<_>>().join(",");
            let raw = format!(r#"{{"version":1,"key":{},"user":{},"entries":[{rows}]}}"#,js(key),js(user));
            if raw.len() as u64 <= ROW_BYTES {
                let Some(parent) = path.parent() else { return };
                if fs::create_dir_all(parent).is_err() { return; }
                let tmp = path.with_extension(format!("{}.{:?}.tmp",std::process::id(),std::thread::current().id()));
                if fs::write(&tmp, raw).is_ok() { let _ = fs::rename(&tmp, path); }
                let _ = fs::remove_file(tmp);
                return;
            }
            if self.entries.is_empty() { return; }
            self.entries.remove(0);
        }
    }
}

// Favourites are preferences, not a cache of Spotify data. Keep only hashed account
// bindings and playlist IDs, independent of token rotation and cache expiration.
const PIN_BYTES:u64=256*1024;
const PIN_ACCOUNTS:usize=8;
pub const PIN_LIMIT:usize=128;
type PinAccounts=Vec<(String,Vec<String>)>;

fn valid_pin_key(key:&str)->bool{
    key.len()==43 && key.bytes().all(|b|b.is_ascii_alphanumeric() || b"-_".contains(&b))
}
fn read_pins(path:&Path)->Option<PinAccounts>{
    let mut raw=String::new();
    match fs::File::open(path){
        Ok(file)=>{file.take(PIN_BYTES+1).read_to_string(&mut raw).ok()?;}
        Err(e) if e.kind()==std::io::ErrorKind::NotFound=>return Some(Vec::new()),
        Err(_)=>return None,
    }
    if raw.len() as u64>PIN_BYTES{return None}
    let v=json::parse(&raw)?;
    if v.get("version")?.u64()?!=1{return None}
    let Value::Array(accounts)=v.get("accounts")? else{return None};
    if accounts.len()>PIN_ACCOUNTS{return None}
    let mut result:PinAccounts=Vec::new();
    for account in accounts{
        let key=text(account,"key");
        if !valid_pin_key(&key) || result.iter().any(|(k,_)|*k==key){return None}
        let Value::Array(ids)=account.get("ids")? else{return None};
        if ids.len()>PIN_LIMIT{return None}
        let mut pins=Vec::new();
        for id in ids{
            let id=id.str()?;
            if !valid_id(id) || pins.iter().any(|p|p==id){return None}
            pins.push(id.to_owned());
        }
        result.push((key,pins));
    }
    Some(result)
}
pub fn pins(path:&Path,key:&str)->Vec<String>{
    if !valid_pin_key(key){return Vec::new()}
    read_pins(path).unwrap_or_default().into_iter().find(|(k,_)|k==key).map(|(_,ids)|ids).unwrap_or_default()
}
pub fn set_pin(path:&Path,key:&str,id:&str,on:bool)->Option<Vec<String>>{
    if !valid_pin_key(key) || !valid_id(id){return None}
    let mut accounts=read_pins(path)?;
    let at=accounts.iter().position(|(k,_)|k==key);
    let mut ids=at.map(|i|accounts[i].1.clone()).unwrap_or_default();
    if on {
        if !ids.iter().any(|p|p==id){
            if ids.len()>=PIN_LIMIT{return None}
            ids.push(id.to_owned());
        }
    }else{ids.retain(|p|p!=id);}
    if let Some(i)=at{
        if ids.is_empty(){accounts.remove(i);}else{accounts[i].1.clone_from(&ids);}
    }else if !ids.is_empty(){
        if accounts.len()>=PIN_ACCOUNTS{return None}
        accounts.push((key.to_owned(),ids.clone()));
    }
    let rows=accounts.iter().map(|(k,ids)|format!(r#"{{"key":{},"ids":[{}]}}"#,js(k),ids.iter().map(|id|js(id)).collect::<Vec<_>>().join(","))).collect::<Vec<_>>().join(",");
    let raw=format!(r#"{{"version":1,"accounts":[{rows}]}}"#);
    if raw.len() as u64>PIN_BYTES{return None}
    fs::create_dir_all(path.parent()?).ok()?;
    let tmp=path.with_extension(format!("{}.{:?}.tmp",std::process::id(),std::thread::current().id()));
    let saved=fs::write(&tmp,raw).and_then(|_|fs::rename(&tmp,path)).is_ok();
    let _=fs::remove_file(tmp);
    saved.then_some(ids)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn favourite_playlists_are_local_bounded_and_account_specific(){
        let path=std::env::temp_dir().join(format!("spotibarx-pins-test-{}.json",std::process::id()));
        let _=fs::remove_file(&path);
        let a="a".repeat(43);
        let b="b".repeat(43);
        assert_eq!(set_pin(&path,&a,"p1",true).unwrap(),vec!["p1"]);
        assert_eq!(set_pin(&path,&a,"p1",true).unwrap(),vec!["p1"]);
        assert!(pins(&path,&b).is_empty());
        assert!(set_pin(&path,&b,"invalid/uri",true).is_none());
        assert_eq!(set_pin(&path,&b,"p2",true).unwrap(),vec!["p2"]);
        assert_eq!(pins(&path,&a),vec!["p1"]);
        assert!(set_pin(&path,&a,"p1",false).unwrap().is_empty());
        assert_eq!(pins(&path,&b),vec!["p2"]);
        assert!(fs::metadata(&path).unwrap().len()<=PIN_BYTES);
        let ids=(0..PIN_LIMIT).map(|i|js(&format!("p{i}"))).collect::<Vec<_>>().join(",");
        fs::write(&path,format!(r#"{{"version":1,"accounts":[{{"key":{},"ids":[{ids}]}}]}}"#,js(&a))).unwrap();
        assert!(set_pin(&path,&a,"overflow",true).is_none());
        assert_eq!(pins(&path,&a).len(),PIN_LIMIT);
        let _=fs::remove_file(path);
    }
    #[test]
    fn row_cache_is_account_bound_bounded_and_expires() {
        let path=std::env::temp_dir().join(format!("spotibarx-rows-test-{}.json",std::process::id()));
        let Value::Array(items)=json::parse(r#"[{"name":"Song","uri":"spotify:track:abc","artists":"Artist","ms":1000}]"#).unwrap() else{panic!("test rows")};
        let mut c=RowCache::default();
        for n in 0..=ENTRY_LIMIT {
            c.put(CachedRows::from_items(&format!("p{n}"),&items,true).unwrap());
        }
        assert_eq!(c.entries.len(),ENTRY_LIMIT);
        assert!(c.get("p0").is_none());
        c.save(&path,"binding-a","alice");
        assert!(RowCache::load(&path,"binding-b","alice").entries.is_empty());
        assert!(RowCache::load(&path,"binding-a","bob").entries.is_empty());
        let cached=RowCache::load(&path,"binding-a","alice");
        assert_eq!(cached.entries.len(),ENTRY_LIMIT);
        assert_eq!(cached.get("p1").unwrap().count,1);
        assert!(fs::metadata(&path).unwrap().len()<=ROW_BYTES);
        for r in &mut c.entries {r.fetched=now().saturating_sub(MAX_AGE+1);}
        c.save(&path,"binding-a","alice");
        assert!(RowCache::load(&path,"binding-a","alice").entries.is_empty());
        let many=vec![items[0].clone();ROW_LIMIT+1];
        let prefix=CachedRows::from_items("liked",&many,true).unwrap();
        assert!(prefix.count<=ROW_LIMIT && !prefix.complete);
        let _=fs::remove_file(path);
    }
    #[test]
    fn single_lookup_preserves_validation_and_partial_rows() {
        let path = std::env::temp_dir().join(format!("spotibarx-lookup-{}.json", std::process::id()));
        let song = json::parse(r#"{"name":"Track","uri":"spotify:track:abc"}"#).unwrap();
        let liked = CachedRows::from_items("liked", &[song], false).unwrap();
        let other = CachedRows::from_items("p1", &[], true).unwrap();
        let mut cache = RowCache { entries: vec![other.clone(), liked.clone()] };
        cache.save(&path, "key", "alice");
        let lookup = |id| RowCache::lookup(&path, "key", "alice", id);
        let row = lookup("liked").unwrap();
        assert_eq!(row.items, liked.items);
        assert_eq!(row.fetched, liked.fetched);
        assert_eq!(row.count, 1);
        assert!(!row.complete);
        assert!(lookup("missing").is_none());
        assert!(RowCache::lookup(&path, "wrong", "alice", "liked").is_none());
        assert!(RowCache::lookup(&path, "key", "bob", "liked").is_none());
        cache.entries[0].items = r#"[{"uri":"https://example.org/track"}]"#.into();
        cache.save(&path, "key", "alice");
        assert!(lookup("p1").is_none());
        assert_eq!(lookup("liked").unwrap().items, liked.items);
        cache.entries.push(other.clone());
        cache.save(&path, "key", "alice");
        assert!(lookup("p1").is_some());
        assert!(lookup("liked").is_some());
        cache.entries[0] = other;
        cache.save(&path, "key", "alice");
        assert!(lookup("p1").is_none());
        assert!(lookup("liked").is_none());
        assert!(RowCache::load(&path, "key", "alice").entries.is_empty());
        cache.entries[0].fetched = now().saturating_sub(MAX_AGE + 1);
        cache.entries[1].fetched = now().saturating_sub(MAX_AGE + 1);
        cache.save(&path, "key", "alice");
        assert!(lookup("p1").is_some());
        assert!(lookup("liked").is_none());
        fs::remove_file(path).unwrap();
    }
    #[test]
    fn row_cache_rejects_untrusted_uris_and_projects_known_fields() {
        let Value::Array(rows)=json::parse(r#"[{"name":"Song","uri":"https://example.org/track","img":"https://example.org/a"}]"#).unwrap() else{panic!("test rows")};
        assert!(CachedRows::from_items("liked",&rows,true).is_none());
        let Value::Array(rows)=json::parse(r#"[{"name":"Song","uri":"spotify:track:abc","access_token":"NEVER_STORE"}]"#).unwrap() else{panic!("test rows")};
        let entry=CachedRows::from_items("liked",&rows,true).unwrap();
        assert!(!entry.items.contains("NEVER_STORE"));
    }
    #[test]
    fn snapshot_age_and_credentials() {
        let path = std::env::temp_dir().join(format!("spotibarx-library-test-{}.json", std::process::id()));
        let mut s = Snapshot { user: "alice".into(), product: "premium".into(), lists: "[{\"id\":\"p1\"}]".into(),
            liked: String::new(), fetched: now(), dirty: false };
        s.save(&path, "credential-a");
        assert!(Snapshot::load(&path, "credential-a").unwrap().fresh());
        assert!(Snapshot::load(&path, "credential-b").is_none());
        s.dirty = true;
        s.save(&path, "credential-a");
        assert!(!Snapshot::load(&path, "credential-a").unwrap().fresh());
        s.fetched = now().saturating_sub(MAX_AGE + 1);
        s.save(&path, "credential-a");
        assert!(Snapshot::load(&path, "credential-a").is_none());
        let _ = fs::remove_file(path);
    }
}
