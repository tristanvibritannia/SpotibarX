//! On-demand LRCLIB requests. No Spotify credentials or durable cache.
use std::time::{Duration, Instant};
use crate::{json, transport};

const MAX_LINES: usize = 512;
const MAX_LINE_BYTES: usize = 1024;
pub const MAX_RESPONSE: usize = 128 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Key {
    pub uri: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub duration: u64,
}

pub fn metadata_ok(s: &str) -> bool { !s.is_empty() && s.len() <= 512 && !s.chars().any(char::is_control) }

impl Key {
    pub fn valid(&self) -> bool {
        self.uri.starts_with("spotify:track:") && self.uri.len() <= 512 &&
            self.duration > 0 && self.duration <= 86400 &&
            [&self.title, &self.artist, &self.album].iter().all(|s| metadata_ok(s))
    }
    pub fn path(&self) -> Option<String> {
        if !self.valid() { return None; }
        fn encode(s: &str) -> String {
            let mut out = String::new();
            for b in s.bytes() {
                if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
                    out.push(b as char);
                } else {
                    use std::fmt::Write;
                    let _ = write!(out, "%{b:02X}");
                }
            }
            out
        }
        Some(format!("/api/get?track_name={}&artist_name={}&album_name={}&duration={}",
            encode(&self.title), encode(&self.artist), encode(&self.album), self.duration))
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct Line {
    pub ms: Option<u64>,
    pub text: String,
}

#[derive(Default)]
pub enum Result {
    #[default]
    Empty,
    Loading,
    Lines(Vec<Line>),
    Limited(Instant),
    Unavailable,
}

impl Result {
    pub fn lines(&self) -> &[Line] {
        if let Self::Lines(lines) = self { lines } else { &[] }
    }
    pub fn active(&self, ms: f64) -> Option<usize> {
        let lines = self.lines();
        lines.first()?.ms?;
        let n = lines.partition_point(|l| l.ms.is_some_and(|t| t as f64 <= ms));
        n.checked_sub(1)
    }
    pub fn next(&self, ms: f64) -> Option<u64> {
        self.lines().iter().filter_map(|l| l.ms).find(|&t| t as f64 > ms)
    }
    pub fn note(&self) -> &'static str {
        match self {
            Self::Loading => "Loading lyrics…",
            Self::Limited(_) => "Lyrics rate limited. Try again later.",
            Self::Unavailable => "Lyrics unavailable. Reopen to retry.",
            _ => "No lyrics for this song",
        }
    }
}

fn timestamp(s: &str, duration: u64) -> Option<u64> {
    let (m, rest) = s.split_once(':')?;
    let (sec, fraction) = rest.split_once('.').unwrap_or((rest, ""));
    if m.is_empty() || m.len() > 4 || sec.len() != 2 || fraction.len() > 3 || (rest.contains('.') && fraction.is_empty()) ||
        !m.bytes().chain(sec.bytes()).chain(fraction.bytes()).all(|b| b.is_ascii_digit()) {
        return None;
    }
    let (m, sec): (u64, u64) = (m.parse().ok()?, sec.parse().ok()?);
    if sec >= 60 { return None; }
    let sub = if fraction.is_empty() { 0 } else { fraction.parse::<u64>().ok()? * 10u64.pow(3 - fraction.len() as u32) };
    let ms = (m * 60 + sec) * 1000 + sub;
    (ms <= duration).then_some(ms)
}

fn clean(s: &str) -> Option<String> {
    if s.len() > MAX_LINE_BYTES || s.chars().any(|c| c.is_control() && c != '\t') { return None; }
    Some(s.trim().to_owned())
}

fn parse(bytes: &[u8], duration: u64) -> Result {
    if bytes.len() > MAX_RESPONSE { return Result::Unavailable; }
    let Some(v) = std::str::from_utf8(bytes).ok().and_then(json::parse) else { return Result::Unavailable; };
    if let Some(s) = v.get("syncedLyrics").and_then(json::Value::str) {
        let mut lines = Vec::new();
        for raw in s.lines().take(MAX_LINES + 1) {
            let Some((tag, text)) = raw.strip_prefix('[').and_then(|s| s.split_once(']')) else { continue; };
            if let (Some(ms), Some(text)) = (timestamp(tag, duration), clean(text)) {
                lines.push(Line { ms: Some(ms), text });
                if lines.len() > MAX_LINES { return Result::Unavailable; }
            }
        }
        if !lines.is_empty() && lines.iter().any(|l| !l.text.is_empty()) {
            lines.sort_by_key(|l| l.ms);
            return Result::Lines(lines);
        }
    }
    if let Some(s) = v.get("plainLyrics").and_then(json::Value::str) {
        let lines: Vec<_> = s.lines().take(MAX_LINES + 1).filter_map(clean)
            .map(|text| Line { ms: None, text }).collect();
        if lines.len() <= MAX_LINES && lines.iter().any(|l| !l.text.is_empty()) { return Result::Lines(lines); }
    }
    Result::Empty
}

pub fn fetch(key: &Key) -> Result {
    let Some(path) = key.path() else { return Result::Empty; };
    match transport::lyrics(&path) {
        Some((200, bytes, _)) => parse(&bytes, key.duration * 1000),
        Some((404, _, _)) => Result::Empty,
        Some((429 | 503, _, retry)) => Result::Limited(Instant::now() + Duration::from_secs(retry)),
        _ => Result::Unavailable,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn encode_and_bound_metadata() {
        let mut k = Key { uri: "spotify:track:test".into(), title: "A & B?".into(), artist: "É".into(), album: "Test".into(), duration: 120 };
        assert_eq!(k.path().unwrap(), "/api/get?track_name=A%20%26%20B%3F&artist_name=%C3%89&album_name=Test&duration=120");
        k.album = "x".repeat(513);
        assert!(k.path().is_none());
    }
    #[test]
    fn times_and_plain_fallback() {
        let l = parse(br#"{"syncedLyrics":"[00:03.25]Second sample\n[00:01.000]First sample\n[00:99.00]Invalid\n[99:00.00]Outside"}"#, 10000);
        assert_eq!(l.lines().len(), 2);
        assert_eq!(l.active(999.0), None);
        assert_eq!(l.active(1000.0), Some(0));
        assert_eq!(l.next(1000.0), Some(3250));
        assert_eq!(l.active(3250.0), Some(1));
        let l = parse(br#"{"syncedLyrics":"bad","plainLyrics":"Sample text"}"#, 10000);
        assert_eq!(l.lines()[0].ms, None);
        assert_eq!(l.next(0.0), None);
        assert!(matches!(parse(b"{}", 1000), Result::Empty));
        assert!(matches!(parse(&vec![0; MAX_RESPONSE + 1], 1000), Result::Unavailable));
        assert!(clean(&"x".repeat(MAX_LINE_BYTES+1)).is_none());
        assert_eq!(timestamp("00:01.", 10000), None);
        assert_eq!(timestamp("00:00.001", 10000), Some(1));
        assert_eq!(timestamp("00:10.001", 10000), None);
        let raw = format!(r#"{{"plainLyrics":{}}}"#, crate::js(&"line\n".repeat(MAX_LINES+1)));
        assert!(matches!(parse(raw.as_bytes(), 10000), Result::Empty));
    }
}
