//! Stage the MP4 next to its destination and publish with an atomic no-clobber operation.

use std::fs::{self, File, OpenOptions};
use std::io::{self, BufWriter};
use std::path::{Path, PathBuf};
use std::sync::Once;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use super::ring::Clip;
use super::{Shared, mp4};
use crate::{platform, record};

static NEXT: AtomicU64 = AtomicU64::new(0);
static SWEEP: Once = Once::new();
const PREFIX: &str = "Instant Replay";
const STAGE_SUFFIX: &str = ".notchbase-replay.tmp";
const ORPHAN_AGE: Duration = Duration::from_secs(24 * 60 * 60);

pub struct Saved {
    pub path: PathBuf,
    pub copied: bool,
}

pub(super) fn save(shared: &Shared, clip: Clip, time: platform::LocalTime) -> Result<Saved, String> {
    let folder = platform::videos_dir()
        .map(|path| path.join(PREFIX))
        .or_else(|| platform::data_dir().map(|path| path.join(PREFIX)))
        .ok_or("There is no folder to save Instant Replay clips")?;
    fs::create_dir_all(&folder).map_err(message)?;
    SWEEP.call_once(|| sweep_orphans(&folder));
    let (stage, file) = loop {
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let path = folder.join(format!(".{}-{id}{STAGE_SUFFIX}", std::process::id()));
        match OpenOptions::new().create_new(true).write(true).open(&path) {
            Ok(file) => break (Stage(path), file),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(message(error)),
        }
    };
    let mut file = BufWriter::new(file);
    mp4::write(clip, &mut file, || shared.live() && !shared.cancel_export.load(Ordering::Acquire)).map_err(
        |error| {
            if shared.cancel_export.load(Ordering::Acquire) {
                "Replay save cancelled because storage couldn't keep up".into()
            } else {
                message(error)
            }
        },
    )?;
    let file: File = file.into_inner().map_err(|error| message(error.into_error()))?;
    file.sync_all().map_err(message)?;
    drop(file);

    let path = loop {
        let path = record::unique_file(&folder, PREFIX, time, "mp4");
        let result = shared.publish(|| publish(&stage.0, &path))?;
        match result {
            Ok(()) => break path,
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(message(error)),
        }
    };
    drop(stage);
    let copied = (0..3).any(|attempt| {
        if attempt != 0 {
            std::thread::sleep(Duration::from_millis(35));
        }
        let Ok(mut clipboard) = arboard::Clipboard::new() else { return false };
        shared.publish(|| clipboard.set().file_list(&[&path])).is_ok_and(|outcome| outcome.is_ok())
    });
    Ok(Saved { path, copied })
}

fn sweep_orphans(folder: &Path) {
    let Ok(entries) = fs::read_dir(folder) else { return };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_str().and_then(|name| name.strip_prefix('.')?.strip_suffix(STAGE_SUFFIX));
        if name
            .and_then(|name| name.split_once('-'))
            .is_none_or(|(pid, index)| pid.parse::<u32>().is_err() || index.parse::<u64>().is_err())
        {
            continue;
        }
        if entry.file_type().is_ok_and(|kind| kind.is_file())
            && entry
                .metadata()
                .and_then(|info| info.modified())
                .is_ok_and(|modified| modified.elapsed().is_ok_and(|age| age >= ORPHAN_AGE))
        {
            let _ = fs::remove_file(entry.path());
        }
    }
}

struct Stage(PathBuf);

impl Drop for Stage {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

fn message(error: io::Error) -> String {
    format!("Couldn't save replay: {error}")
}

#[cfg(target_os = "macos")]
fn publish(from: &Path, to: &Path) -> io::Result<()> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;

    let from = CString::new(from.as_os_str().as_bytes())?;
    let to = CString::new(to.as_os_str().as_bytes())?;
    let status = unsafe { libc::renamex_np(from.as_ptr(), to.as_ptr(), libc::RENAME_EXCL) };
    if status == 0 { Ok(()) } else { Err(io::Error::last_os_error()) }
}

#[cfg(windows)]
fn publish(from: &Path, to: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows::Win32::Storage::FileSystem::{MOVE_FILE_FLAGS, MoveFileExW};
    use windows::core::PCWSTR;

    // Canonicalizing the existing parent supplies a verbatim prefix for redirected or long paths.
    let parent = from.parent().ok_or(io::ErrorKind::InvalidInput)?.canonicalize()?;
    let encode = |path: &Path| -> io::Result<Vec<u16>> {
        let name = path.file_name().ok_or(io::ErrorKind::InvalidInput)?;
        Ok(parent.join(name).as_os_str().encode_wide().chain([0]).collect())
    };
    let (from, to) = (encode(from)?, encode(to)?);
    unsafe { MoveFileExW(PCWSTR(from.as_ptr()), PCWSTR(to.as_ptr()), MOVE_FILE_FLAGS(0)) }.map_err(|error| {
        let code = error.code().0 as u32;
        if code >> 16 == 0x8007 {
            io::Error::from_raw_os_error((code & 0xffff) as i32)
        } else {
            io::Error::other(error.message())
        }
    })
}

#[cfg(not(any(target_os = "macos", windows)))]
fn publish(from: &Path, to: &Path) -> io::Result<()> {
    fs::hard_link(from, to)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn publication_never_overwrites_and_cleans_the_failed_stage() {
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let folder = std::env::temp_dir().join(format!("notchbase-replay-test-{}-{id}", std::process::id()));
        fs::create_dir(&folder).unwrap();
        let target = folder.join("Instant Replay.mp4");
        let stage = Stage(folder.join(".notchbase-replay.tmp"));
        fs::write(&target, b"original").unwrap();
        fs::write(&stage.0, b"new clip").unwrap();
        assert_eq!(publish(&stage.0, &target).unwrap_err().kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(fs::read(&target).unwrap(), b"original");
        assert!(stage.0.is_file());
        let staged = stage.0.clone();
        drop(stage);
        assert!(!staged.exists());
        let renamed = folder.join("Instant Replay 2.mp4");
        fs::write(&staged, b"new clip").unwrap();
        publish(&staged, &renamed).unwrap();
        assert_eq!(fs::read(renamed).unwrap(), b"new clip");
        fs::remove_dir_all(folder).unwrap();
    }
}
