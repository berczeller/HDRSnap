//! The Settings process handles the swap, so the tray can finish any pending capture and exit first.
use super::{app, update::FILES};
use std::{fs, io, path::Path, process::Command, time::Duration};
use windows::core::PWSTR;
use windows::Win32::{Foundation::*, System::Threading::*, UI::WindowsAndMessaging::*};

const BACKUP_PREFIX: &str = ".hdrsnap-backup-";
const EXE: &str = "HDRSnap.exe";

/// False means a capture is still active. Never stop a tray from a different portable folder.
fn stop_if_idle(dir: &Path) -> Result<bool, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    if exe != dir.join(EXE) || dir.join("HDRSnap.installed").exists() {
        return Err("Run HDRSnap.exe from the extracted portable folder to update.".into());
    }
    unsafe {
        let Ok(hwnd) = FindWindowW(app::MAIN_CLASS, None) else { return Ok(true) };
        let mut pid = 0;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        let proc = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE, false, pid).map_err(|e| e.to_string())?;
        let result = (|| {
            let mut buf = vec![0u16; 32768];
            let mut size = buf.len() as u32;
            QueryFullProcessImageNameW(proc, PROCESS_NAME_FORMAT(0), PWSTR(buf.as_mut_ptr()), &mut size).map_err(|e| e.to_string())?;
            use std::os::windows::ffi::OsStringExt;
            let tray = std::ffi::OsString::from_wide(&buf[..size as usize]);
            if exe.as_os_str() != tray {
                return Err("Exit HDRSnap in the other folder before updating.".into());
            }
            let mut reply = 0;
            if SendMessageTimeoutW(hwnd, app::STOP_FOR_UPDATE, WPARAM(0), LPARAM(0), SMTO_ABORTIFHUNG | SMTO_BLOCK, 2000, Some(&mut reply))
                .0
                == 0
            {
                return Err("The tray did not respond. Try again later.".into());
            }
            match reply {
                1 => Ok(false),
                2 if WaitForSingleObject(proc, 5000) == WAIT_OBJECT_0 => Ok(true),
                _ => Err("Could not confirm tray shutdown. No files were replaced.".into()),
            }
        })();
        let _ = CloseHandle(proc);
        result
    }
}

#[derive(Debug)]
enum Failure {
    Restored(String),
    Recovery(String),
}

/// Commit the entry point last. Keep all originals until the new process has launched.
fn replace(dir: &Path, stage: &Path, launch: impl FnOnce(&str) -> io::Result<()>) -> Result<(), Failure> {
    let backup =
        tempfile::Builder::new().prefix(BACKUP_PREFIX).rand_bytes(16).tempdir_in(dir).map_err(|e| Failure::Restored(e.to_string()))?;
    let mut moves = Vec::new();
    let install = (|| {
        for name in FILES.iter().copied().filter(|&name| name != EXE).chain([EXE]) {
            let src = stage.join(name);
            if name == "THIRD_PARTY_NOTICES.md" && !src.try_exists()? {
                continue;
            }
            if !src.symlink_metadata()?.is_file() {
                return Err(io::Error::other(format!("Invalid {name}")));
            }
            let dest = dir.join(name);
            let previous = backup.path().join(name);
            if dest.try_exists()? {
                if !dest.symlink_metadata()?.is_file() {
                    return Err(io::Error::other(format!("Refusing to replace {name}")));
                }
                fs::rename(&dest, &previous)?;
                moves.push((previous, dest.clone()));
            }
            fs::rename(&src, &dest)?;
            moves.push((dest, src));
        }
        let id = backup.path().file_name().unwrap().to_string_lossy();
        launch(&id[BACKUP_PREFIX.len()..])
    })();
    if let Err(error) = install {
        let mut failed = false;
        for (from, to) in moves.into_iter().rev() {
            if fs::rename(&from, &to).is_err() {
                failed = true;
            }
        }
        if failed {
            return Err(Failure::Recovery(format!("{error}. Automatic recovery was incomplete. Check {}", backup.keep().display())));
        }
        return Err(Failure::Restored(format!("{error}. Original files restored.")));
    }
    // Recursive deletion can stop at the still-mapped executable on Windows.
    // Remove its siblings first. The restarted app retries the executable.
    for &name in FILES {
        if name != EXE {
            let _ = fs::remove_file(backup.path().join(name));
        }
    }
    Ok(())
}

// Command-line captures can run without a tray window to report their activity.
pub fn capture_lock(exe: &Path) -> io::Result<fs::File> {
    let f = fs::File::open(exe)?;
    f.try_lock_shared()?;
    Ok(f)
}

fn update_lock(exe: &Path) -> io::Result<Option<fs::File>> {
    let f = fs::File::open(exe)?;
    match f.try_lock() {
        Ok(()) => Ok(Some(f)),
        Err(fs::TryLockError::WouldBlock) => Ok(None),
        Err(fs::TryLockError::Error(e)) => Err(e),
    }
}

pub fn try_apply(dir: &Path, stage: &Path) -> Result<bool, String> {
    let exe = dir.join(EXE);
    let Some(lock) = update_lock(&exe).map_err(|e| e.to_string())? else { return Ok(false) };
    if !stop_if_idle(dir)? {
        return Ok(false);
    }
    let result = replace(dir, stage, |id| Command::new(&exe).arg(format!("--updated-from={id}")).spawn().map(|_| ()));
    drop(lock);
    match result {
        Ok(()) => Ok(true),
        Err(Failure::Recovery(e)) => Err(e),
        Err(Failure::Restored(e)) => match Command::new(&exe).spawn() {
            Ok(_) => Err(e),
            Err(reason) => Err(format!("{e} Restart failed: {reason}")),
        },
    }
}

// The old Settings process can keep its image mapped until after the backup directory is dropped.
pub fn cleanup(dir: &Path, id: &str) {
    if id.len() != 16 || !id.bytes().all(|c| c.is_ascii_alphanumeric()) {
        return;
    }
    let folder = dir.join(format!("{BACKUP_PREFIX}{id}"));
    std::thread::spawn(move || {
        use std::os::windows::fs::MetadataExt;
        for _ in 0..30 {
            std::thread::sleep(Duration::from_millis(500));
            let Ok(meta) = folder.symlink_metadata() else { return };
            if !meta.is_dir() || meta.file_attributes() & 0x400 != 0 {
                return;
            }
            let _ = fs::remove_file(folder.join(EXE));
            if fs::remove_dir(&folder).is_ok() {
                return;
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> (tempfile::TempDir, tempfile::TempDir) {
        let root = tempfile::tempdir().unwrap();
        let stage = tempfile::tempdir_in(root.path()).unwrap();
        for &name in FILES {
            fs::write(root.path().join(name), "old").unwrap();
            fs::write(stage.path().join(name), "new").unwrap();
        }
        for name in ["settings.json", "Recordings/clip.mp4", "Screenshots/photo.png", "hdrsnap.log"] {
            let path = root.path().join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, "mine").unwrap();
        }
        (root, stage)
    }
    #[test]
    fn restart_from_a_running_portable_copy() {
        const TEST: &str = "win::install::tests::restart_from_a_running_portable_copy";
        let image = std::env::current_exe().unwrap();
        if image.file_name().unwrap() == EXE {
            // The child runs from a disposable folder containing only the test fixture.
            let dir = image.parent().unwrap();
            let staged = dir.join("staged-test");
            assert!(dir.starts_with(std::env::temp_dir()));
            assert_eq!(fs::read(dir.join("settings.json")).unwrap(), b"mine");
            let _lock = update_lock(&image).unwrap().unwrap();
            replace(dir, &staged, |id| {
                fs::write(dir.join("backup-id"), id)?;
                let status = Command::new(&image).args(["--exact", "win::install::tests::cli_capture_delays_installation"]).status()?;
                if status.success() {
                    Ok(())
                } else {
                    Err(io::Error::other("new image did not start"))
                }
            })
            .unwrap();
            return;
        }
        let (root, stage) = fixture();
        let staged = root.path().join("staged-test");
        fs::rename(stage.keep(), &staged).unwrap();
        let exe = root.path().join(EXE);
        fs::copy(&image, &exe).unwrap();
        fs::copy(&image, staged.join(EXE)).unwrap();
        let child = Command::new(&exe).args(["--exact", TEST]).output().unwrap();
        assert!(child.status.success(), "{}", String::from_utf8_lossy(&child.stdout));
        assert_eq!(fs::read(root.path().join("settings.json")).unwrap(), b"mine");
        assert_eq!(fs::read(root.path().join("ffmpeg.exe")).unwrap(), b"new");
        let id = fs::read_to_string(root.path().join("backup-id")).unwrap();
        cleanup(root.path(), &id);
        let backup = root.path().join(format!("{BACKUP_PREFIX}{id}"));
        for _ in 0..40 {
            if !backup.exists() {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        panic!("Backup cleanup failed {id:?} {:?}", fs::read_dir(backup).unwrap().collect::<Vec<_>>());
    }
    #[test]
    fn cli_capture_delays_installation() {
        let (root, _stage) = fixture();
        let exe = root.path().join(EXE);
        let cli = capture_lock(&exe).unwrap();
        assert!(update_lock(&exe).unwrap().is_none());
        drop(cli);
        let _updater = update_lock(&exe).unwrap().unwrap();
        assert!(capture_lock(&exe).is_err());
    }

    #[test]
    fn incomplete_rollback_retains_backup() {
        let (root, stage) = fixture();
        let result = replace(root.path(), stage.path(), |_| {
            fs::create_dir(stage.path().join(EXE))?;
            Err(io::Error::other("failed launch"))
        });
        let Err(Failure::Recovery(error)) = result else { panic!("missing recovery message") };
        assert!(error.contains("failed launch"));
        assert!(error.contains(BACKUP_PREFIX));
        assert!(fs::read_dir(root.path()).unwrap().flatten().any(|entry| entry.file_name().to_string_lossy().starts_with(BACKUP_PREFIX)));
    }

    #[test]
    fn replace_only_package_files() {
        let (root, stage) = fixture();
        replace(root.path(), stage.path(), |_| Ok(())).unwrap();
        for &name in FILES {
            assert_eq!(fs::read(root.path().join(name)).unwrap(), b"new");
        }
        for name in ["settings.json", "Recordings/clip.mp4", "Screenshots/photo.png", "hdrsnap.log"] {
            assert_eq!(fs::read(root.path().join(name)).unwrap(), b"mine");
        }
    }
    #[test]
    fn rollback_on_interrupted_swap_and_launch_failure() {
        for incomplete in [true, false] {
            let (root, stage) = fixture();
            if incomplete {
                fs::remove_file(stage.path().join("LICENSE")).unwrap();
            }
            let result = replace(root.path(), stage.path(), |_| {
                assert!(!incomplete);
                Err(io::Error::other("test launch failure"))
            });
            assert!(result.is_err());
            for &name in FILES {
                assert_eq!(fs::read(root.path().join(name)).unwrap(), b"old");
            }
        }
    }
}
