//! A single modal list. Catalog pages are requested only by explicit navigation.
use crate::{engine, js, spotify::{get,num,yes,track_uri}, text, Value};

pub fn device_id(id:&str)->bool {
    !id.is_empty() && id.len()<=256 && id.bytes().all(|b|b.is_ascii_alphanumeric() || b"-_".contains(&b))
}

fn label(s:&str)->String {
    s.chars().filter(|c|!c.is_control()).take(180).collect()
}

pub fn device_rows(data:&Value)->String {
    let rows=get(data,"devices").array().iter().take(100).filter_map(|d|{
        let id=text(d,"id");
        if !device_id(&id) || get(d,"is_restricted").bool()!=Some(false){return None}
        let name=label(&text(d,"name"));
        let active=yes(d,"is_active");
        Some(format!(r#"{{"id":{},"name":{},"active":{active}}}"#,js(&id),js(&name)))
    }).collect::<Vec<_>>();
    format!(r#"{{"items":[{}]}}"#,rows.join(","))
}

fn catalog_id(id:&str)->bool {
    !id.is_empty() && id.len()<=128 && id.bytes().all(|b|b.is_ascii_alphanumeric())
}

pub fn catalog_rows(data:&Value,kind:&str,offset:u64)->Result<String,u32>{
    let Value::Array(items)=get(data,"items") else{return Err(0)};
    let limit=if kind=="album"{50}else{10};
    if items.len()>limit {return Err(0)}
    let next=if text(data,"next").is_empty() || items.is_empty(){0}else{offset+items.len() as u64};
    let rows=items.iter().filter_map(|v|{
        let id=text(v,"id");
        if !catalog_id(&id){return None}
        let name=label(&text(v,"name"));
        let unavailable=get(v,"is_playable").bool()==Some(false);
        let image=get(v,"images").array().iter().rev().filter_map(|i|get(i,"url").str())
            .find(|url|crate::covers::valid_url(url)).unwrap_or("");
        Some(format!(r#"{{"id":{},"name":{},"img":{},"unavailable":{unavailable}}}"#,js(&id),js(&name),js(image)))
    }).collect::<Vec<_>>();
    Ok(format!(r#"{{"items":[{}],"next":{next}}}"#,rows.join(",")))
}

pub fn song_link(uri:&str)->Option<String>{
    if !track_uri(uri){return None}
    Some(format!("https://open.spotify.com/track/{}",uri.strip_prefix("spotify:track:")?))
}

#[derive(Clone)]
pub enum Action {
    Copy, Lookup(&'static str), Devices, Sleep, Transfer(String), Album(String,String),
    Play(String,String), Back, More, Close, Disabled,
}

#[derive(Default)]
struct Page {
    kind:String,
    id:String,
    title:String,
    rows:Vec<(String,Action)>,
    start:usize,
    next:u64,
    message:String,
}

#[derive(Default)]
pub struct Picker {
    pub open:bool,
    pub serial:u64,
    page:Page,
    history:Vec<Page>,
    lookup:Option<(&'static str,String)>,
    waiting:bool,
}

impl Picker {
    pub fn close(&mut self) {
        *self=Self{serial:self.serial.wrapping_add(1),..Default::default()};
    }
    pub fn show(&mut self,track:bool,signed_in:bool){
        self.close();
        self.open=true;
        self.page.title="Player options".into();
        if track {
            self.page.rows.extend([
                ("Copy song link".into(),Action::Copy),
                ("Browse artist".into(),Action::Lookup("artist")),
                ("Browse album".into(),Action::Lookup("album")),
            ]);
        }
        if signed_in {self.page.rows.push(("Spotify Connect".into(),Action::Devices));}
        self.page.rows.push(("Sleep timer".into(),Action::Sleep));
    }
    pub fn title(&self)->&str{&self.page.title}
    pub fn message(&self)->&str{&self.page.message}
    pub fn rows(&self)->Vec<(String,Action)>{
        let p=&self.page;
        let mut rows:Vec<_>=p.rows.iter().skip(p.start).take(5).cloned().collect();
        if p.start+5<p.rows.len() || p.next>0 {rows.push(("Next page".into(),Action::More));}
        let root=self.history.is_empty();
        rows.push(if root {("Close".into(),Action::Close)} else {("Back".into(),Action::Back)});
        rows
    }
    fn push(&mut self,page:Page){
        self.history.push(std::mem::replace(&mut self.page,page));
        if self.history.len()>16 {self.history.remove(1);}
        self.serial=self.serial.wrapping_add(1);
    }
    pub fn back(&mut self){
        self.lookup=None;
        self.waiting=false;
        self.serial=self.serial.wrapping_add(1);
        if self.page.start>0 {self.page.start-=5;}
        else if let Some(p)=self.history.pop(){self.page=p;}
        else{self.close();}
    }
    pub fn more(&mut self){
        let p=&mut self.page;
        if p.start+5<p.rows.len(){p.start+=5;self.serial=self.serial.wrapping_add(1);return}
        if p.next==0{return}
        let (kind,id,title,next)=(p.kind.clone(),p.id.clone(),p.title.clone(),p.next);
        self.load(&kind,&id,&title,next);
    }
    pub fn resolve(&mut self,kind:&'static str,uri:&str,pending:bool){
        if !track_uri(uri){return}
        self.push(Page{title:"Song details".into(),message:"Loading…".into(),..Default::default()});
        self.lookup=Some((kind,uri.into()));
        if !pending && !engine::try_send(format!(r#"{{"t":"trackCover","uri":{}}}"#,js(uri))){
            self.lookup=None;
            self.page.message="Player unavailable.".into();
        }
    }
    pub fn details(&mut self,v:&Value){
        let Some((kind,uri))=&self.lookup else{return};
        if text(v,"uri")!=*uri{return}
        let kind=*kind;
        self.lookup=None;
        let id=text(v,kind);
        if !catalog_id(&id){
            self.page.message=get(v,"error").str().unwrap_or("No catalog details available.").into();
            return;
        }
        self.back();
        self.load(kind,&id,&text(v,&format!("{kind}_name")),0);
    }
    pub fn load(&mut self,kind:&str,id:&str,title:&str,offset:u64){
        self.push(Page{kind:kind.into(),id:id.into(),title:label(title),message:"Loading…".into(),..Default::default()});
        self.waiting=engine::try_send(format!(r#"{{"t":"browse","kind":{},"id":{},"offset":{offset},"n":{}}}"#,js(kind),js(id),self.serial));
        if !self.waiting {self.page.message="Player unavailable.".into();}
    }
    pub fn receive(&mut self,v:&Value){
        if !self.open || !self.waiting || num(v,"n")!=self.serial{return}
        self.waiting=false;
        let data=get(v,"data");
        let p=&mut self.page;
        if let Some(msg)=get(data,"error").str(){p.message=label(msg);return}
        p.next=num(data,"next");
        for row in get(data,"items").array().iter().take(100){
            let id=text(row,"id");
            let mut name=label(&text(row,"name"));
            let action=match p.kind.as_str() {
                "artist" if catalog_id(&id)=>Action::Album(id,name.clone()),
                "album" if catalog_id(&id) && !yes(row,"unavailable")=>Action::Play(p.id.clone(),id),
                "devices" if device_id(&id) && yes(row,"active")=>{
                    name=format!("Playing here · {name}");
                    Action::Disabled
                }
                "devices" if device_id(&id)=>Action::Transfer(id),
                _=>Action::Disabled,
            };
            p.rows.push((name,action));
        }
        p.message=match p.kind.as_str(){
            "connect"=>"Transfer requested. Player controls operate on SpotibarX.",
            "devices" if p.rows.is_empty()=>"No available devices. Open Spotify on the other device.",
            _ if p.rows.is_empty()=>"No items available.",
            _=>"",
        }.into();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn links_and_device_filtering(){
        assert_eq!(song_link("spotify:track:a12").unwrap(),"https://open.spotify.com/track/a12");
        assert!(song_link("spotify:episode:a12").is_none());
        assert!(song_link("spotify:track:a?token").is_none());
        let devices=crate::json::parse(r#"{"devices":[{"id":"a","is_restricted":false},{"id":"b","is_restricted":true},{"id":null}]}"#).unwrap();
        let rows=crate::json::parse(&device_rows(&devices)).unwrap();
        assert_eq!(get(&rows,"items").array().len(),1);
    }
    #[test]
    fn catalog_paging_uses_only_local_offsets(){
        let v=crate::json::parse(r#"{"items":[{"id":"ab","name":"One"}],"next":"https://example.org/unsafe"}"#).unwrap();
        let rows=catalog_rows(&v,"artist",10).unwrap();
        assert!(!rows.contains("example.org"));
        assert_eq!(num(&crate::json::parse(&rows).unwrap(),"next"),11);
    }
}
