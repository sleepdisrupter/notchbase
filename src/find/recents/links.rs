//! The shortcuts in a Recent folder, turned into the files they point to. Windows writes one whenever a file is
//! opened from Explorer or a file dialog and touches it again on every later open, so its modified time is the last use.

use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use super::newest_first;
use crate::find::context::Stamp;
use crate::find::usage::Used;

const SHORTCUT: &str = "lnk";

/// The files behind the folder's shortcuts that were used since `since`, newest first and each once, at most `most`.
/// `target` reads where a shortcut points. A target that is gone, is a folder or has no path of its own (a printer, a
/// Store app) is left out, and shortcuts older than `since` are never opened.
pub(super) fn used(folder: &Path, since: Stamp, most: usize, target: &dyn Fn(&Path) -> Option<PathBuf>) -> Vec<Used> {
    if most == 0 {
        return Vec::new();
    }
    let Ok(listed) = std::fs::read_dir(folder) else { return Vec::new() };
    let mut links: Vec<(Stamp, PathBuf)> = listed
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ending| ending.eq_ignore_ascii_case(SHORTCUT)))
        .filter_map(|path| Some((touched(&path)?, path)))
        .filter(|(last, _)| *last >= since)
        .collect();
    links.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    let mut files = Vec::new();
    for (last, link) in links {
        let Some(path) = target(&link).filter(|path| path.is_absolute() && path.is_file()) else { continue };
        if files.iter().all(|used: &Used| used.path != path) {
            files.push(Used { path, last });
        }
        if files.len() >= most {
            break;
        }
    }
    newest_first(files, since, most)
}

fn touched(path: &Path) -> Option<Stamp> {
    let modified = path.metadata().ok()?.modified().ok()?;
    let seconds = modified.duration_since(UNIX_EPOCH).ok()?.as_secs();
    Stamp::try_from(seconds).ok().filter(|seconds| *seconds >= 1)
}

#[cfg(test)]
mod tests {
    use std::fs::{self, File, FileTimes};
    use std::time::Duration;

    use super::*;

    const NOON: Stamp = 1_704_110_400;

    fn scratch(name: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!("notchbase-recents-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        folder
    }

    fn touch(path: &Path, at: Stamp) {
        let file = File::options().write(true).create(true).truncate(false).open(path).unwrap();
        file.set_times(FileTimes::new().set_modified(UNIX_EPOCH + Duration::from_secs(at.into()))).unwrap();
    }

    /// Writes a shortcut at `at` whose "target" is the file named by its own contents.
    fn link(folder: &Path, name: &str, to: &Path, at: Stamp) {
        fs::write(folder.join(name), to.to_string_lossy().as_bytes()).unwrap();
        touch(&folder.join(name), at);
    }

    fn read(link: &Path) -> Option<PathBuf> {
        fs::read_to_string(link).ok().map(PathBuf::from)
    }

    #[test]
    fn files_behind_the_shortcuts_newest_first() {
        let (recent, docs) = (scratch("recent"), scratch("docs"));
        let [plan, notes, photo] = ["plan.md", "notes.txt", "photo.png"].map(|name| docs.join(name));
        for file in [&plan, &notes, &photo] {
            fs::write(file, "x").unwrap();
        }
        link(&recent, "plan.md.lnk", &plan, NOON + 20);
        link(&recent, "notes.txt.LNK", &notes, NOON + 50);
        link(&recent, "photo.png.lnk", &photo, NOON + 5);
        link(&recent, "again.lnk", &plan, NOON + 90);
        let used = used(&recent, NOON, 10, &read);
        let names: Vec<_> = used.iter().map(|used| used.path.file_name().unwrap().to_str().unwrap()).collect();
        assert_eq!(names, ["plan.md", "notes.txt", "photo.png"], "newest first, the repeat counted once");
        assert_eq!(used[0].last, NOON + 90, "with its latest use");
        let _ = (fs::remove_dir_all(recent), fs::remove_dir_all(docs));
    }

    #[test]
    fn missing_folders_old_and_unreadable_are_left_out() {
        let (recent, docs) = (scratch("skips"), scratch("skips-docs"));
        let (kept, folder) = (docs.join("kept.txt"), docs.join("folder"));
        fs::write(&kept, "x").unwrap();
        fs::create_dir(&folder).unwrap();
        link(&recent, "kept.lnk", &kept, NOON + 10);
        link(&recent, "gone.lnk", &docs.join("deleted.txt"), NOON + 80);
        link(&recent, "folder.lnk", &folder, NOON + 70);
        link(&recent, "old.lnk", &kept, NOON - 1);
        link(&recent, "relative.lnk", Path::new("kept.txt"), NOON + 60);
        fs::write(recent.join("readme.txt"), "not a shortcut").unwrap();
        touch(&recent.join("readme.txt"), NOON + 99);
        let opened = std::cell::RefCell::new(Vec::new());
        let spy = |path: &Path| {
            opened.borrow_mut().push(path.file_name().unwrap().to_string_lossy().into_owned());
            read(path)
        };
        let used = used(&recent, NOON, 10, &spy);
        assert_eq!(used.iter().map(|used| used.path.clone()).collect::<Vec<_>>(), [kept]);
        assert!(!opened.borrow().iter().any(|name| name == "old.lnk" || name == "readme.txt"));
        assert!(super::used(&recent.join("nowhere"), NOON, 10, &read).is_empty());
        let _ = (fs::remove_dir_all(recent), fs::remove_dir_all(docs));
    }

    #[test]
    fn stops_at_the_most_asked_for() {
        let (recent, docs) = (scratch("most"), scratch("most-docs"));
        for index in 0..5u32 {
            let file = docs.join(format!("{index}.txt"));
            fs::write(&file, "x").unwrap();
            link(&recent, &format!("{index}.lnk"), &file, NOON + index);
        }
        let opened = std::cell::Cell::new(0);
        let spy = |path: &Path| {
            opened.set(opened.get() + 1);
            read(path)
        };
        let used = used(&recent, NOON, 2, &spy);
        let last: Vec<Stamp> = used.iter().map(|used| used.last).collect();
        assert_eq!(last, [NOON + 4, NOON + 3]);
        assert_eq!(opened.get(), 2, "older shortcuts are not read once the list is full");
        assert!(super::used(&recent, NOON, 0, &read).is_empty());
        let _ = (fs::remove_dir_all(recent), fs::remove_dir_all(docs));
    }
}
