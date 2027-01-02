use crate::{Value,js,text,spotify::{get,num,yes},transport::Socket};
pub fn command(name:&str,params:&str)->String{
    format!(r#"{{"type":"command","command":{}{params}}}"#,js(name))
}
pub fn repeat(mode:u64)->[String;2]{
    let context=command("set_repeat_context",&format!(r#","enabled":{}"#,mode==1));
    let track=command("set_repeat_track",&format!(r#","enabled":{}"#,mode==2));
    if mode==2{[context,track]}else{[track,context]}
}
pub fn control(socket:&Socket,m:&Value,paused:bool)->bool{
    let kind=text(m,"t");
    let cmd=match kind.as_str(){
        "toggle"=>command(if paused{"play"}else{"pause"},""),
        "resume"=>command("play",""),"pause"=>command("pause",""),
        "next"=>command("skip_next",""),"prev"=>command("skip_prev",""),
        "seek"=>command("seek",&format!(r#","position_ms":{}"#,num(m,"ms"))),
        "volume"=>command("set_volume",&format!(r#","volume":{}"#,(get(m,"v").f64().unwrap_or(0.0).clamp(0.0,1.0)*100.0).round() as u32)),
        "shuffle"=>command("set_shuffle",&format!(r#","enabled":{}"#,yes(m,"on"))),
        "repeat"=>return repeat(num(m,"mode")).iter().all(|c|socket.send(c)),
        "play"=>command("play",&format!(r#","uri":{}"#,js(&text(m,"context")))),
        _=>return false,
    };
    socket.send(&cmd)
}
pub fn options(v:&Value)->(bool,u8){
    let options=get(v,"options");
    (yes(options,"shuffle"),match text(options,"repeat").as_str(){"track"=>2,"context"=>1,_=>0})
}
pub fn state(v:&Value,desired:(Option<bool>,Option<u8>))->String{
    let item=get(v,"item");let d=get(item,"decorations");
    let uri=text(item,"uri");let status=text(v,"status");
    if !yes(v,"is_active") || !uri.starts_with("spotify:") || uri.len()>512 || status=="idle"{return r#"{"t":"state","active":false}"#.into()}
    let name=|d:&Value|text(get(d,"identity"),"name").chars().take(512).collect::<String>();
    let artists=get(d,"creators").array().iter().take(32).map(|a|name(get(get(a,"entity"),"decorations"))).collect::<Vec<_>>().join(", ");
    fn cover(d: &Value) -> Option<crate::covers::Art<'_>> {
        crate::covers::player_art(get(get(d, "visual_identity"), "cover").array())
    }
    let parent=get(get(get(d,"parent"),"entity"),"decorations");
    let art = match (cover(d), cover(parent)) {
        (Some(item), Some(album)) if album.side > item.side => Some(album),
        (Some(item), _) => Some(item),
        (_, album) => album,
    };
    let (img, side) = art.map_or(("", 0), |a| (a.url, a.side));
    let ctx=text(get(v,"context"),"uri");
    let ctx=if ctx.len()<=512 && ctx.starts_with("spotify:"){ctx}else{String::new()};
    let (shuffle,repeat)=options(v);
    let (shuffle,repeat)=(desired.0.unwrap_or(shuffle),desired.1.unwrap_or(repeat));
    format!(r#"{{"t":"state","active":true,"paused":{},"pos":{},"dur":{},"shuffle":{},"repeat":{repeat},"ctx":{},"uri":{},"name":{},"artists":{},"album_name":{},"img":{},"img_side":{side}}}"#,
        status!="playing",num(get(v,"position"),"position_ms"),num(get(d,"playback"),"duration_ms"),shuffle,js(&ctx),js(&uri),js(&name(d)),js(&artists),js(&name(parent)),js(img))
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn documented_creator_envelope(){
        let snap=crate::json::parse(r#"{"is_active":true,"status":"playing","item":{"uri":"spotify:track:test","decorations":{"identity":{"name":"Track"},"creators":[{"entity":{"decorations":{"identity":{"name":"Artist"}}}}]}}}"#).unwrap();
        let model=crate::json::parse(&state(&snap,(None,None))).unwrap();
        assert_eq!(model.get("artists").and_then(Value::str),Some("Artist"));
    }
    #[test]fn cover_falls_back_to_album(){
        let snap=crate::json::parse(r#"{"is_active":true,"status":"playing","item":{"uri":"spotify:track:test","decorations":{"visual_identity":{"cover":[{"url":"https://untrusted.example/image"}]},"parent":{"entity":{"decorations":{"visual_identity":{"cover":[{"url":"https://i.scdn.co/image/test"}]}}}}}}}"#).unwrap();
        let model=crate::json::parse(&state(&snap,(None,None))).unwrap();
        assert_eq!(model.get("img").and_then(Value::str),Some("https://i.scdn.co/image/test"));
    }
    #[test]fn larger_album_art_wins_over_item_thumbnail(){
        let snap=crate::json::parse(r#"{"is_active":true,"status":"playing","item":{"uri":"spotify:track:test","decorations":{"visual_identity":{"cover":[{"url":"https://i.scdn.co/small","width":64,"height":64}]},"parent":{"entity":{"decorations":{"visual_identity":{"cover":[{"url":"https://i.scdn.co/large","width":640,"height":640}]}}}}}}}"#).unwrap();
        let model=crate::json::parse(&state(&snap,(None,None))).unwrap();
        assert_eq!(model.get("img").and_then(Value::str),Some("https://i.scdn.co/large"));
        assert_eq!(num(&model,"img_side"),640);
    }
    #[test]fn repeat_orders(){
        for mode in 0..=2{
            let [a,b]=repeat(mode);
            assert!(a.contains(r#""enabled":false"#));
            assert_eq!(b.contains("true"),mode!=0);
            assert_eq!(a.contains("context"),mode==2);
        }
    }
}
