//! Isolated workload comparisons. Only data integrity is asserted. Timings depend on the
//! runner and are never a pass/fail threshold. None of this module ships in the app.
use crate::{auth, covers, encoding, engine::Event, js, json, library_cache::{CachedRows, RowCache}, panel};
use std::{hint::black_box, io::Write, sync::mpsc, time::Instant};

fn median_ns<T>(mut run: impl FnMut() -> T) -> u128 {
    drop(black_box(run())); // warm up outside the samples
    let mut ns = [0; 9];
    for sample in &mut ns {
        let start = Instant::now();
        let result = black_box(run());
        *sample = start.elapsed().as_nanos();
        drop(result);
    }
    ns.sort_unstable();
    ns[ns.len() / 2]
}

#[test]
fn cover_lengths_are_bounded_before_multiplication() {
    for size in [0, panel::COVER_MAX + 1, 32769, 65536, u32::MAX] {
        assert_eq!(covers::pixel_bytes(size), None);
    }
    assert_eq!(covers::pixel_bytes(1), Some(4));
    assert_eq!(covers::pixel_bytes(640), Some(1_638_400));
}

#[test]
fn cover_handoff_keeps_the_original_pixels() {
    // An uncontended send/receive isolates the handoff from network, WIC and rendering.
    // Both paths start with an already decoded frame. Reuse it between samples.
    const URL: &str = "https://i.scdn.co/image/fixture";
    let (old_tx, old_rx) = mpsc::sync_channel(16);
    let (tx, rx) = mpsc::sync_channel(16);
    for size in [40, 184, 368, panel::COVER_MAX] {
        let len = covers::pixel_bytes(size).unwrap();
        let source: Vec<_> = (0..len).map(|i| i as u8).collect();
        let legacy = || {
            let message = format!(r#"{{"t":"image","key":{},"size":{size},"px":{}}}"#,
                js(URL), js(&auth::base64(black_box(&source))));
            old_tx.send(message).unwrap();
            let event = json::parse(&old_rx.recv().unwrap()).unwrap();
            encoding::base64(event.get("px").unwrap().str().unwrap()).unwrap()
        };
        assert_eq!(legacy(), source);
        let old_ns = median_ns(legacy);
        let mut pixels = source;
        let original = pixels.as_ptr();
        let mut url = URL.to_owned();
        let direct_ns = median_ns(|| {
            tx.send(Event::Cover {
                url: std::mem::take(&mut url), size, pixels: std::mem::take(&mut pixels),
            }).unwrap();
            let Event::Cover { url: key, size: side, pixels: frame } = rx.recv().unwrap() else {
                panic!("expected cover")
            };
            assert_eq!(covers::pixel_bytes(side), Some(frame.len()));
            pixels = frame;
            url = key;
        });
        assert_eq!(pixels.as_ptr(), original);
        assert_eq!(pixels.len(), len);
        assert_eq!(url, URL);
        let _ = writeln!(std::io::stdout().lock(),
            "Cover handoff {size}px (median of 9): JSON {old_ns} ns, direct {direct_ns} ns, pixels {len} bytes");
    }
}

#[test]
fn populated_cache_lookup() {
    let path = std::env::temp_dir().join(format!("spotibarx-perf-{}.json", std::process::id()));
    let song = json::parse(r#"{"name":"Song","artists":"Artist","ms":180000,"uri":"spotify:track:abc","img":"https://i.scdn.co/image/fixture"}"#).unwrap();
    let songs = vec![song; 400];
    let mut cache = RowCache::default();
    for n in 0..16 {
        cache.put(CachedRows::from_items(&format!("p{n}"), &songs, true).unwrap());
    }
    cache.save(&path, "fixture", "listener");
    let full = || RowCache::load(&path, "fixture", "listener");
    let loaded = full();
    assert_eq!(loaded.get("p0").unwrap().count, 400);
    assert_eq!(loaded.get("p15").unwrap().count, 400);
    let full_ns = median_ns(full);
    let single = || RowCache::lookup(&path, "fixture", "listener", "p15").unwrap();
    let row = single();
    let expected = loaded.get("p15").unwrap();
    assert_eq!(row.items, expected.items);
    assert_eq!(row.count, expected.count);
    assert_eq!(row.complete, expected.complete);
    let single_ns = median_ns(single);
    let _ = writeln!(std::io::stdout().lock(),
        "Cache lookup, 16 x 400 songs (median of 9): full load {full_ns} ns, one list {single_ns} ns");
    std::fs::remove_file(path).unwrap();
}
