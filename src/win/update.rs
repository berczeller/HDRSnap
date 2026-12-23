//! Resolve stable GitHub releases and stage only the portable package's files.

mod http;
#[cfg(test)]
mod tests;

use semver::Version;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::io::{self, Cursor, Read};
use std::path::Path;
use tempfile::TempDir;
use zip::ZipArchive;

const REPO: &str = "berczeller/HDRSnap";
const SUMS: &str = "SHA256SUMS.txt";
const MAX_ZIP: usize = 128 * 1024 * 1024;
const MAX_EXPANDED: u64 = 256 * 1024 * 1024;
pub const FILES: &[&str] = &["HDRSnap.exe", "ffmpeg.exe", "README.md", "LICENSE", "FFMPEG-LICENSE.txt", "THIRD_PARTY_NOTICES.md"];

#[derive(Clone, Debug)]
pub struct Release {
    pub version: String,
    tag: String,
    digest: Option<String>,
}

impl Release {
    pub fn page(&self) -> String {
        format!("https://github.com/{REPO}/releases/tag/{}", self.tag)
    }

    fn archive(&self) -> String {
        format!("HDRSnap-{}-portable.zip", self.version)
    }

    fn path(&self, name: &str) -> String {
        format!("/{REPO}/releases/download/{}/{name}", self.tag)
    }
}

#[derive(Deserialize)]
struct ApiRelease {
    tag_name: String,
    draft: bool,
    prerelease: bool,
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    browser_download_url: String,
    digest: Option<String>,
}

fn newer(json: &[u8], current: &str) -> Result<Option<Release>, String> {
    let api: ApiRelease = serde_json::from_slice(json).map_err(|e| format!("Invalid release data: {e}"))?;
    if api.draft || api.prerelease {
        return Ok(None);
    }
    let tag = api.tag_name;
    let version = Version::parse(tag.strip_prefix('v').unwrap_or(&tag)).map_err(|_| "Invalid release version")?;
    let installed = Version::parse(current).map_err(|_| "Invalid installed version")?;
    if !version.pre.is_empty() || !version.cmp_precedence(&installed).is_gt() {
        return Ok(None);
    }
    let mut release = Release { version: version.to_string(), tag, digest: None };
    for name in [release.archive(), SUMS.to_owned()] {
        let expected = format!("https://github.com{}", release.path(&name));
        let mut matching = api.assets.iter().filter(|a| a.name == name);
        let asset = matching.next().ok_or_else(|| format!("Release is missing {name}"))?;
        if asset.browser_download_url != expected || matching.next().is_some() {
            return Err(format!("Unexpected release asset: {name}"));
        }
        if name != SUMS {
            release.digest.clone_from(&asset.digest);
        }
    }
    Ok(Some(release))
}

fn check_from(current: &str) -> Result<Option<Release>, String> {
    let json = http::get("api.github.com", &format!("/repos/{REPO}/releases/latest"), 1024 * 1024)?;
    newer(&json, current)
}

pub fn check() -> Result<Option<Release>, String> {
    check_from(env!("CARGO_PKG_VERSION"))
}

fn expected_hash(text: &[u8], name: &str) -> Result<String, String> {
    let text = std::str::from_utf8(text).map_err(|_| "Invalid checksum file")?;
    let mut hashes = text.lines().filter_map(|line| {
        let mut parts = line.split_ascii_whitespace();
        let hash = parts.next()?;
        let file = parts.next()?;
        (file.strip_prefix('*').unwrap_or(file) == name && parts.next().is_none()).then_some(hash)
    });
    let hash = hashes.next().ok_or("No checksum for the portable ZIP")?;
    if hashes.next().is_some() || hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("Invalid checksum for the portable ZIP".into());
    }
    Ok(hash.to_ascii_lowercase())
}

pub fn prepare(release: &Release, dir: &Path) -> Result<TempDir, String> {
    let name = release.archive();
    let sums = http::get("github.com", &release.path(SUMS), 64 * 1024)?;
    let hash = expected_hash(&sums, &name)?;
    if release.digest.as_ref().is_some_and(|d| d != &format!("sha256:{hash}")) {
        return Err("GitHub and SHA256SUMS.txt disagree about the portable ZIP".into());
    }
    let data = http::get("github.com", &release.path(&name), MAX_ZIP)?;
    stage(&data, &hash, &release.version, dir)
}

fn stage(data: &[u8], hash: &str, version: &str, dir: &Path) -> Result<TempDir, String> {
    if format!("{:x}", Sha256::digest(data)) != hash {
        return Err("Download failed the checksum check".into());
    }
    let stage = tempfile::Builder::new()
        .prefix(".hdrsnap-update-")
        .tempdir_in(dir)
        .map_err(|e| format!("Cannot create an update folder in {}: {e}", dir.display()))?;
    unpack(data, version, stage.path()).map_err(|e| format!("Cannot unpack update: {e}"))?;
    Ok(stage)
}

fn unpack(data: &[u8], version: &str, dir: &Path) -> io::Result<()> {
    // The release script produces a single ZIP32 archive without comments.
    // Check its original entry count too, since ZipArchive merges duplicate names.
    let end = &data[data.len().saturating_sub(22)..];
    if end.len() != 22 || !end.starts_with(b"PK\x05\x06") || !end.ends_with(&[0, 0]) {
        return Err(io::Error::other("Invalid portable ZIP"));
    }
    let count = u16::from_le_bytes([end[10], end[11]]) as usize;
    if count > FILES.len() + 1 {
        return Err(io::Error::other("Too many archive entries"));
    }
    let mut zip = ZipArchive::new(Cursor::new(data))?;
    if count != zip.len() {
        return Err(io::Error::other("Duplicate ZIP entries"));
    }
    let prefix = format!("HDRSnap-{version}/");
    let mut remaining = MAX_EXPANDED;
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i)?;
        let path = entry.name().replace('\\', "/");
        if path == prefix && entry.is_dir() {
            continue;
        }
        // Always write a constant file name, never the path supplied by the archive.
        let name =
            FILES.iter().find(|&&n| path.strip_prefix(&prefix) == Some(n)).ok_or_else(|| io::Error::other("Unexpected ZIP entry"))?;
        let size = entry.size();
        if !entry.is_file() || size == 0 || size > remaining {
            return Err(io::Error::other("Invalid or oversized ZIP entry"));
        }
        let mut out = std::fs::File::create_new(dir.join(name))?;
        if io::copy(&mut entry.by_ref().take(size + 1), &mut out)? != size {
            return Err(io::Error::other("Incorrect file size"));
        }
        out.sync_all()?;
        remaining -= size;
    }
    for &name in FILES {
        if version == "0.4.0" && name == "THIRD_PARTY_NOTICES.md" {
            continue;
        }
        if !dir.join(name).is_file() {
            return Err(io::Error::other(format!("Missing {name}")));
        }
    }
    Ok(())
}
