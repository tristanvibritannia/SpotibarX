//! Optional, public GitHub release checks. No Spotify credentials, polling service or auto-install.
use crate::{install::Version, json, spotify::{get, num}, text, transport};
use windows::Win32::Security::Cryptography::*;

const ROOT: &str = "/repos/tristanvibritannia/SpotibarX/";
const MAX_JSON: usize = 256 * 1024;
const MAX_EXE: usize = 8 * 1024 * 1024;
pub const CHECK_EVERY: u64 = 24 * 60 * 60;
pub const RELEASES: &str = "https://github.com/tristanvibritannia/SpotibarX/releases/latest";

#[derive(Clone, Debug)]
pub struct Release {
    pub version: Version,
    asset: u64,
    size: usize,
    hash: [u8;32],
    target: String,
}

#[derive(Default)]
pub enum State {
    #[default]
    Idle,
    Checking,
    Current,
    Available(Release),
    Downloading,
    Error(String),
}

impl State {
    pub fn label(&self, installed: bool) -> String {
        match self {
            Self::Idle => "Check for updates".into(),
            Self::Checking => "Checking for updates…".into(),
            Self::Current => "Check again".into(),
            Self::Available(r) if installed => format!("Install v{}", r.version),
            Self::Available(r) => format!("Open release v{}", r.version),
            Self::Downloading => "Downloading update…".into(),
            Self::Error(_) => "Retry update check".into(),
        }
    }
    pub fn status(&self) -> &str {
        match self {
            Self::Current => "You're up to date.",
            Self::Available(_) => "Update available. Install downloads it and restarts SpotibarX.",
            Self::Error(error) => error,
            Self::Downloading => "Verifying download before installation.",
            _ => "",
        }
    }
    pub fn busy(&self) -> bool { matches!(self, Self::Checking | Self::Downloading) }
}

pub enum Outcome {
    Checked(Result<Option<Release>, String>),
    Downloaded(Result<(Release, Vec<u8>), String>),
}

fn digest(text: &str) -> Option<[u8;32]> {
    let hex = text.strip_prefix("sha256:")?;
    if hex.len() != 64 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) { return None; }
    let mut out = [0;32];
    for (i, b) in out.iter_mut().enumerate() {
        *b = u8::from_str_radix(hex.get(i*2..i*2+2)?,16).ok()?;
    }
    Some(out)
}

fn parse_release(v: &crate::Value, current: Version) -> Result<Option<Release>, String> {
    let invalid = || "GitHub did not return a valid stable SpotibarX release.".to_string();
    if get(v,"draft").bool()!=Some(false) || get(v,"prerelease").bool()!=Some(false) { return Err(invalid()); }
    let tag = text(v,"tag_name");
    let version = Version::parse(tag.strip_prefix('v').ok_or_else(invalid)?).ok_or_else(invalid)?;
    if version <= current { return Ok(None); }
    let target = text(v,"target_commitish");
    if target.len()!=40 || !target.bytes().all(|b| b.is_ascii_hexdigit()) { return Err(invalid()); }
    let mut assets = get(v,"assets").array().iter().filter(|a| get(a,"name").str()==Some("SpotibarX.exe"));
    let asset = assets.next().ok_or_else(invalid)?;
    if assets.next().is_some() || get(asset,"state").str()!=Some("uploaded") { return Err(invalid()); }
    let id = num(asset,"id");
    let size = usize::try_from(num(asset,"size")).ok().filter(|&size| (1..=MAX_EXE).contains(&size)).ok_or_else(invalid)?;
    let hash = digest(&text(asset,"digest")).ok_or_else(invalid)?;
    if id == 0 { return Err(invalid()); }
    Ok(Some(Release { version, asset: id, size, hash, target }))
}

fn verified_tag(v: &crate::Value, target: &str) -> bool {
    let commit = get(v,"commit");
    let verification = get(commit,"verification");
    get(v,"sha").str()==Some(target)
        && get(verification,"verified").bool()==Some(true)
        && get(verification,"reason").str()==Some("valid")
        && get(get(commit,"committer"),"name").str()==Some("GitHub")
}

fn parse(bytes: &[u8]) -> Option<crate::Value> { json::parse(std::str::from_utf8(bytes).ok()?) }

pub fn check() -> Result<Option<Release>, String> {
    let failed = || "Couldn't check GitHub Releases. Try again later.".to_string();
    let data = transport::release_get(&format!("{ROOT}releases/latest"), false, MAX_JSON).ok_or_else(failed)?;
    let value = parse(&data).ok_or_else(failed)?;
    let Some(release) = parse_release(&value, Version::current())? else { return Ok(None); };
    let tag = transport::release_get(&format!("{ROOT}commits/v{}",release.version), false, MAX_JSON).and_then(|b|parse(&b)).ok_or_else(failed)?;
    if !verified_tag(&tag, &release.target) { return Err("The release commit isn't verified by GitHub. Update blocked.".into()); }
    Ok(Some(release))
}

fn sha256(bytes: &[u8]) -> Option<[u8;32]> {
    let mut hash = [0;32];
    unsafe {
        let mut alg = BCRYPT_ALG_HANDLE::default();
        BCryptOpenAlgorithmProvider(&mut alg,BCRYPT_SHA256_ALGORITHM,None,BCRYPT_OPEN_ALGORITHM_PROVIDER_FLAGS(0)).ok().ok()?;
        let result = BCryptHash(alg,None,bytes,&mut hash);
        let _ = BCryptCloseAlgorithmProvider(alg,0);
        result.ok().ok()?;
    }
    Some(hash)
}

pub fn download(release: Release) -> Result<(Release, Vec<u8>), String> {
    let bytes = transport::release_get(&format!("{ROOT}releases/assets/{}",release.asset), true, release.size)
        .ok_or("Couldn't download the update. Your installed version is unchanged.")?;
    if bytes.len()!=release.size || sha256(&bytes)!=Some(release.hash) || !bytes.starts_with(b"MZ") {
        return Err("Update integrity check failed. Your installed version is unchanged.".into());
    }
    Ok((release, bytes))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sample() -> String {
        format!(r#"{{"draft":false,"prerelease":false,"tag_name":"v9.2.1","target_commitish":"{}","assets":[{{"name":"SpotibarX.exe","state":"uploaded","id":3,"size":100,"digest":"sha256:{}"}}]}}"#, "a".repeat(40), "b".repeat(64))
    }
    #[test]
    fn strictly_newer_stable_verified_asset() {
        let value = json::parse(&sample()).unwrap();
        let release = parse_release(&value,Version::parse("3.5.0").unwrap()).unwrap().unwrap();
        assert_eq!(release.version.to_string(),"9.2.1");
        assert!(parse_release(&value,Version::parse("10.0.0").unwrap()).unwrap().is_none());
        for bad in [sample().replace("false","true"), sample().replace("sha256:","md5:"), sample().replace("100","999999999"),sample().replace("v9.2.1","v9.2.1-beta")] {
            assert!(parse_release(&json::parse(&bad).unwrap(),Version::current()).is_err());
        }
    }
    #[test]
    fn requires_github_verified_commit_and_valid_hash() {
        let target = "a".repeat(40);
        let value = format!(r#"{{"sha":"{target}","commit":{{"committer":{{"name":"GitHub"}},"verification":{{"verified":true,"reason":"valid"}}}}}}"#);
        assert!(verified_tag(&json::parse(&value).unwrap(),&target));
        assert!(!verified_tag(&json::parse(&value.replace("true","false")).unwrap(),&target));
        assert!(!verified_tag(&json::parse(&value).unwrap(),&"b".repeat(40)));
        assert_eq!(sha256(b"abc"),digest("sha256:ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"));
    }
}
