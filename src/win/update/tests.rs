use super::*;
use std::io::Write;
use zip::{write::SimpleFileOptions, ZipWriter};

#[test]
fn only_accept_newer_stable_releases_with_official_assets() {
    let assets = ["HDRSnap-0.10.0-portable.zip", SUMS].map(|name| {
        serde_json::json!({
            "name": name,
            "browser_download_url": format!("https://github.com/{REPO}/releases/download/0.10.0/{name}")
        })
    });
    let mut data = serde_json::json!({"tag_name":"0.10.0","draft":false,"prerelease":false,"assets":assets});
    let parse = |data: &serde_json::Value, v: &str| newer(data.to_string().as_bytes(), v);
    assert_eq!(parse(&data, "0.9.0").unwrap().unwrap().version, "0.10.0");
    for installed in ["0.10.0", "0.11.0", "1.0.0"] {
        assert!(parse(&data, installed).unwrap().is_none());
    }
    for flag in ["prerelease", "draft"] {
        data[flag] = true.into();
        assert!(parse(&data, "0.9.0").unwrap().is_none());
        data[flag] = false.into();
    }
    data["assets"][0]["browser_download_url"] = "https://github.com/someone/else".into();
    assert!(parse(&data, "0.9.0").is_err());
    data["assets"] = serde_json::json!([]);
    assert!(parse(&data, "0.9.0").is_err());
    data["tag_name"] = "0.10.0-rc.1".into();
    assert!(parse(&data, "0.9.0").unwrap().is_none());
}

#[test]
fn checksum_is_unique_and_for_the_exact_file() {
    let hash = "AB".repeat(32);
    let line = format!("{hash}  file.zip\r\n");
    assert_eq!(expected_hash(line.as_bytes(), "file.zip").unwrap(), hash.to_lowercase());
    assert!(expected_hash(line.as_bytes(), "other.zip").is_err());
    assert!(expected_hash(line.repeat(2).as_bytes(), "file.zip").is_err());
    assert!(expected_hash(b"junk file.zip\n", "file.zip").is_err());
}

fn archive(extra: Option<&str>, files: &[&str]) -> Vec<u8> {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    for name in files.iter().map(|name| format!("HDRSnap-0.5.0\\{name}")).chain(extra.map(String::from)) {
        zip.start_file(name, SimpleFileOptions::default()).unwrap();
        zip.write_all(b"payload").unwrap();
    }
    zip.finish().unwrap().into_inner()
}

#[test]
fn stage_preserves_local_data_and_rejects_bad_archives() {
    let root = tempfile::tempdir().unwrap();
    let settings = root.path().join("settings.json");
    std::fs::write(&settings, b"local").unwrap();
    let prepare = |data: &[u8]| stage(data, &format!("{:x}", Sha256::digest(data)), "0.5.0", root.path());
    let data = archive(None, FILES);
    assert!(stage(&data, "bad", "0.5.0", root.path()).is_err());
    let good = prepare(&data).unwrap();
    for name in FILES {
        assert_eq!(std::fs::read(good.path().join(name)).unwrap(), b"payload");
    }
    drop(good);
    for extra in ["HDRSnap-0.5.0/HDRSnap.exe", "HDRSnap-0.5.0/../settings.json", "HDRSnap-0.5.0/settings.json", "other/app.exe"] {
        assert!(prepare(&archive(Some(extra), FILES)).is_err());
    }
    assert!(prepare(&archive(None, &FILES[1..])).is_err());
    assert_eq!(std::fs::read(&settings).unwrap(), b"local");
    assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), 1);
}

#[test]
#[ignore = "downloads the latest public release from GitHub without installing it"]
fn live_stage() {
    let release = check_from("0.0.0").unwrap().unwrap();
    let root = tempfile::tempdir().unwrap();
    let stage = prepare(&release, root.path()).unwrap();
    println!("Verified and staged {}", release.archive());
    for exe in ["HDRSnap.exe", "ffmpeg.exe"] {
        let mut magic = [0; 2];
        std::fs::File::open(stage.path().join(exe)).unwrap().read_exact(&mut magic).unwrap();
        assert_eq!(&magic, b"MZ");
    }
}
