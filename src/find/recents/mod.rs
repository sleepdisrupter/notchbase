//! Files used lately, from the system, for the empty field. A Mac asks Spotlight; Windows reads the shortcuts its
//! Recent folder keeps for every file you open.

#[cfg(any(windows, test))]
mod links;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
use macos as imp;

#[cfg(target_os = "windows")]
mod windows;
#[cfg(target_os = "windows")]
use windows as imp;

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
mod other;
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
use other as imp;

use super::context::Stamp;
use super::usage::Used;

pub fn recently_used(since: Stamp, most: usize) -> Vec<Used> {
    imp::recently_used(since, most)
}

/// What both systems end up with: nothing older than `since`, absolute paths only, the newest first and each file
/// once, at most `most` of them.
#[cfg(any(target_os = "macos", windows, test))]
fn newest_first(mut used: Vec<Used>, since: Stamp, most: usize) -> Vec<Used> {
    used.retain(|used| used.last >= since && used.path.is_absolute());
    used.sort_by(|a, b| b.last.cmp(&a.last).then_with(|| a.path.cmp(&b.path)));
    let mut listed = std::collections::HashSet::new();
    used.retain(|used| listed.insert(used.path.clone()));
    used.truncate(most);
    used
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    const MONDAY_NOON: Stamp = 1_704_110_400;

    #[test]
    fn used_newest_first_once() {
        let home = std::env::temp_dir();
        let at = |name: &str, last: Stamp| Used { path: home.join(name), last };
        let gathered = vec![
            at("old.txt", MONDAY_NOON - 50),
            at("b.txt", MONDAY_NOON + 10),
            Used { path: PathBuf::from("relative.txt"), last: MONDAY_NOON + 99 },
            at("a.txt", MONDAY_NOON + 10),
            at("c.txt", MONDAY_NOON + 5),
            at("c.txt", MONDAY_NOON + 30),
        ];
        let kept = newest_first(gathered.clone(), MONDAY_NOON, 10);
        let names: Vec<_> = kept.iter().map(|used| used.path.file_name().and_then(|name| name.to_str())).collect();
        assert_eq!(names, [Some("c.txt"), Some("a.txt"), Some("b.txt")]);
        assert_eq!(newest_first(gathered, MONDAY_NOON, 1), [at("c.txt", MONDAY_NOON + 30)]);
    }
}
