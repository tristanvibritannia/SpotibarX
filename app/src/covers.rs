use crate::{panel,transport};
use windows::Win32::{Graphics::Imaging::*,System::Com::*,UI::Shell::SHCreateMemStream};
fn source(url:&str)->Option<(&str,&str)>{
    if url.len()>2048 || !url.bytes().all(|b|b.is_ascii_graphic() && !matches!(b,b'\\'|b'#'|b'"')){return None}
    let (host,path)=url.strip_prefix("https://")?.split_once('/')?;
    if !matches!(host,"i.scdn.co"|"mosaic.scdn.co"|"image-cdn-ak.spotifycdn.com"|"image-cdn-fa.spotifycdn.com"){return None}
    if path.is_empty(){return None}
    Some((host,path))
}
pub fn valid_url(url:&str)->bool{source(url).is_some()}

/// Keep the first trusted source on ties or if the provider omits dimensions.
pub fn player_art(images: &[crate::Value]) -> Option<&str> {
    use crate::spotify::{get, num};
    images.iter().rev().filter_map(|v| {
        let url = get(v, "url").str().filter(|s| valid_url(s))?;
        let width = num(v, "width");
        let height = num(v, "height");
        let side = if width == 0 || height == 0 { width.max(height) } else { width.min(height) };
        Some((side, url))
    }).max_by_key(|&(side, _)| side).map(|(_, url)| url)
}

/// Validate the side before computing the byte count of a square 32-bit bitmap.
pub fn pixel_bytes(size: u32) -> Option<usize> {
    (1..=panel::COVER_MAX).contains(&size).then(|| size as usize * size as usize * 4)
}

pub fn load(url:&str,size:u32)->Option<Vec<u8>>{
    let len = pixel_bytes(size)?;
    let (host,path)=source(url)?;
    let (200,bytes,_)=transport::http(host,&format!("/{path}"),"GET","","") ? else{return None};
    if bytes.is_empty() || bytes.len()>4*1024*1024{return None}
    unsafe{
        let stream=SHCreateMemStream(Some(&bytes))?;
        let f:IWICImagingFactory=CoCreateInstance(&CLSID_WICImagingFactory,None,CLSCTX_INPROC_SERVER).ok()?;
        let decoder=f.CreateDecoderFromStream(&stream,std::ptr::null(),WICDecodeMetadataCacheOnDemand).ok()?;
        let frame=decoder.GetFrame(0).ok()?;
        let (mut w,mut h)=(0,0);
        frame.GetSize(&mut w,&mut h).ok()?;
        if w==0 || h==0 || w>4096 || h>4096 || w.checked_mul(h)?>8_388_608{return None}
        let side=w.min(h);
        let clip=f.CreateBitmapClipper().ok()?;
        clip.Initialize(&frame,&WICRect{X:((w-side)/2) as i32,Y:((h-side)/2) as i32,Width:side as i32,Height:side as i32}).ok()?;
        let scale=f.CreateBitmapScaler().ok()?;
        scale.Initialize(&clip,size,size,WICBitmapInterpolationModeFant).ok()?;
        let pixels=f.CreateFormatConverter().ok()?;
        pixels.Initialize(&scale,&GUID_WICPixelFormat32bppPBGRA,WICBitmapDitherTypeNone,None,0.0,WICBitmapPaletteTypeCustom).ok()?;
        let mut out=vec![0;len];
        pixels.CopyPixels(std::ptr::null(),size*4,&mut out).ok()?;
        Some(out)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn player_uses_largest_trusted_square() {
        let images = crate::json::parse(r#"[
            {"width":64,"url":"https://i.scdn.co/small"},
            {"width":640,"height":640,"url":"https://i.scdn.co/large"},
            {"width":900,"height":900,"url":"https://example.org/bad"},
            {"width":300,"url":"https://i.scdn.co/medium"}
        ]"#).unwrap();
        assert_eq!(super::player_art(images.array()), Some("https://i.scdn.co/large"));
    }

    #[test]
    fn only_official_https_cover_urls() {
        assert!(super::valid_url("https://i.scdn.co/image/test"));
        assert!(super::valid_url("https://mosaic.scdn.co/300/test"));
        assert!(!super::valid_url("https://mosaic.scdn.co.evil.example/300/test"));
        assert!(super::valid_url("https://image-cdn-ak.spotifycdn.com/image/test"));
        for url in ["http://i.scdn.co/image/test", "https://i.scdn.co.evil.example/image/test", "https://i.scdn.co@evil.example/image", "https://i.scdn.co/image#test", "https://i.scdn.co/"] {
            assert!(!super::valid_url(url));
        }
    }
}
