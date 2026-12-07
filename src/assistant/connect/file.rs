//! Reading and writing a client's config file with care: odd files are refused, the first edit keeps a backup beside the
//! file, and each save goes through a temporary file that's renamed into place.

use std::fs::{self, File};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::thread;
use std::time::Duration;

const MAX_BYTES: u64 = 16 * 1024 * 1024;
const BACKUP_SUFFIX: &str = ".notchbase-backup";
const TEMP_SUFFIX: &str = ".notchbase-tmp";
const OWNED_SUFFIX: &str = ".notchbase-approvals";
const RENAME_ATTEMPTS: u32 = 5;
const RENAME_PAUSE: Duration = Duration::from_millis(40);

/// The whole file as text, or `None` when there is no such file.
pub(super) fn read(file: &Path) -> Result<Option<String>, String> {
    let size = match fs::metadata(file) {
        Ok(meta) => meta.len(),
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("Couldn't read {}: {error}", file.display())),
    };
    if size > MAX_BYTES {
        return Err(format!("{} is too large to edit safely.", file.display()));
    }
    match fs::read(file) {
        Ok(bytes) => String::from_utf8(bytes)
            .map(Some)
            .map_err(|_| format!("{} isn't text, so it was left untouched.", file.display())),
        Err(error) => Err(format!("Couldn't read {}: {error}", file.display())),
    }
}

/// Saves `text` as the file. A file that was there is backed up first, once; a folder that wasn't is made.
pub(super) fn write(file: &Path, text: &str) -> Result<(), String> {
    let target = resolve(file);
    if target.exists() {
        back_up(&target)?;
    } else if let Some(folder) = target.parent() {
        fs::create_dir_all(folder).map_err(|error| format!("Couldn't create {}: {error}", folder.display()))?;
    }
    write_atomically(&target, text.as_bytes()).map_err(|error| format!("Couldn't write {}: {error}", target.display()))
}

/// Deletes a file we made, and its backup with it, so nothing of ours is left behind.
pub(super) fn delete(file: &Path) -> Result<(), String> {
    let target = resolve(file);
    fs::remove_file(&target).map_err(|error| format!("Couldn't remove {}: {error}", target.display()))?;
    let _ = fs::remove_file(sibling(&target, BACKUP_SUFFIX));
    Ok(())
}

/// What the backup holds, if there is one.
pub(super) fn backup_text(file: &Path) -> Option<String> {
    fs::read_to_string(sibling(&resolve(file), BACKUP_SUFFIX)).ok()
}

/// After a removal: the backup is only clutter once the file is back to what it saved.
pub(super) fn drop_backup_if_restored(file: &Path) {
    let target = resolve(file);
    let backup = sibling(&target, BACKUP_SUFFIX);
    if let (Ok(now), Ok(saved)) = (fs::read(&target), fs::read(&backup))
        && now == saved
    {
        let _ = fs::remove_file(&backup);
    }
}

/// Follows a symlink, so the real file is replaced rather than the link.
fn resolve(file: &Path) -> PathBuf {
    let linked = fs::symlink_metadata(file).is_ok_and(|meta| meta.file_type().is_symlink());
    if linked { fs::canonicalize(file).unwrap_or_else(|_| file.to_path_buf()) } else { file.to_path_buf() }
}

fn sibling(file: &Path, suffix: &str) -> PathBuf {
    let mut name = file.file_name().unwrap_or_default().to_os_string();
    name.push(suffix);
    file.with_file_name(name)
}

fn back_up(file: &Path) -> Result<(), String> {
    let backup = sibling(file, BACKUP_SUFFIX);
    if backup.exists() {
        return Ok(());
    }
    fs::copy(file, &backup).map(|_| ()).map_err(|error| format!("Couldn't back up {}: {error}", file.display()))
}

fn write_atomically(file: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let temp = sibling(file, TEMP_SUFFIX);
    let written = write_temp(file, &temp, bytes).and_then(|()| replace(&temp, file));
    if written.is_err() {
        let _ = fs::remove_file(&temp);
    }
    written
}

fn write_temp(file: &Path, temp: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut out = File::create(temp)?;
    out.write_all(bytes)?;
    out.sync_all()?;
    drop(out);
    keep_permissions(file, temp)
}

#[cfg(unix)]
fn keep_permissions(file: &Path, temp: &Path) -> std::io::Result<()> {
    match fs::metadata(file) {
        Ok(meta) => fs::set_permissions(temp, meta.permissions()),
        Err(_) => Ok(()),
    }
}

#[cfg(not(unix))]
fn keep_permissions(_file: &Path, _temp: &Path) -> std::io::Result<()> {
    Ok(())
}

/// Retries the rename briefly, in case the file is locked for a moment.
fn replace(temp: &Path, file: &Path) -> std::io::Result<()> {
    let mut attempt = 1;
    loop {
        match fs::rename(temp, file) {
            Err(_) if attempt < RENAME_ATTEMPTS => {
                attempt += 1;
                thread::sleep(RENAME_PAUSE);
            }
            outcome => return outcome,
        }
    }
}

/// What we wrote into a file on the person's behalf, recorded beside it so a remove takes out exactly that.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Record {
    /// The items we added, as `approve.rs` names them.
    pub(super) added: Vec<String>,
    /// The file wasn't there before we wrote it, so a remove that leaves nothing in it deletes it.
    pub(super) made: bool,
}

/// The record beside a file. A missing one is an empty one; one that can't be read is an error, so nothing is guessed.
pub(super) fn owned_read(file: &Path) -> Result<Record, String> {
    let record = sibling(&resolve(file), OWNED_SUFFIX);
    let text = match fs::read_to_string(&record) {
        Ok(text) => text,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Record::default()),
        Err(error) => return Err(format!("Couldn't read {}: {error}", record.display())),
    };
    let unreadable = || format!("Couldn't read {}, so the approvals it lists were left as they are.", record.display());
    let value: serde_json::Value = serde_json::from_str(&text).map_err(|_| unreadable())?;
    let list = value.get("added").and_then(serde_json::Value::as_array).ok_or_else(unreadable)?;
    let added =
        list.iter().map(|item| item.as_str().map(str::to_string).ok_or_else(unreadable)).collect::<Result<_, _>>()?;
    let made = value.get("made").and_then(serde_json::Value::as_bool).unwrap_or(false);
    Ok(Record { added, made })
}

/// Saves the record, or deletes it when there is nothing left in it. It has no backup of its own.
pub(super) fn owned_write(file: &Path, owned: &Record) -> Result<(), String> {
    let record = sibling(&resolve(file), OWNED_SUFFIX);
    if owned.added.is_empty() {
        return match fs::remove_file(&record) {
            Err(error) if error.kind() != ErrorKind::NotFound => {
                Err(format!("Couldn't remove {}: {error}", record.display()))
            }
            _ => Ok(()),
        };
    }
    if let Some(folder) = record.parent() {
        fs::create_dir_all(folder).map_err(|error| format!("Couldn't create {}: {error}", folder.display()))?;
    }
    let text = serde_json::json!({ "added": owned.added, "made": owned.made }).to_string();
    write_atomically(&record, text.as_bytes()).map_err(|error| format!("Couldn't write {}: {error}", record.display()))
}
