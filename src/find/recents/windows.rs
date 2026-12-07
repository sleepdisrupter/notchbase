//! Reads the shortcuts in the user's Recent folder (`%APPDATA%\Microsoft\Windows\Recent`) for the files used lately.
//! It runs on demand, on the recents thread, and keeps nothing between runs.

use std::os::windows::ffi::OsStringExt;
use std::path::{Path, PathBuf};

use windows::Win32::Foundation::MAX_PATH;
use windows::Win32::Storage::FileSystem::WIN32_FIND_DATAW;
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize,
    IPersistFile, STGM_READ,
};
use windows::Win32::UI::Shell::{FOLDERID_Recent, IShellLinkW, KF_FLAG_DEFAULT, SHGetKnownFolderPath, ShellLink};
use windows::core::{HSTRING, Interface};

use super::links;
use crate::find::context::Stamp;
use crate::find::usage::Used;

pub fn recently_used(since: Stamp, most: usize) -> Vec<Used> {
    let Some(folder) = recent_folder() else { return Vec::new() };
    // The thread is COM's to join; it may already have, in which case it is left as it was.
    let joined = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok();
    let used = links::used(&folder, since, most, &|link| unsafe { target(link) });
    if joined {
        unsafe { CoUninitialize() };
    }
    used
}

fn recent_folder() -> Option<PathBuf> {
    let known = unsafe { SHGetKnownFolderPath(&FOLDERID_Recent, KF_FLAG_DEFAULT, None) }.ok().map(|path| {
        let folder = PathBuf::from(std::ffi::OsString::from_wide(unsafe { path.as_wide() }));
        unsafe { CoTaskMemFree(Some(path.as_ptr().cast())) };
        folder
    });
    known.or_else(|| std::env::var_os("APPDATA").map(|roaming| Path::new(&roaming).join(r"Microsoft\Windows\Recent")))
}

/// Where a shortcut points, read from the file as it is: it is not searched for or fixed up, so a target on a share
/// that is gone costs nothing here.
unsafe fn target(link: &Path) -> Option<PathBuf> {
    let shell: IShellLinkW = unsafe { CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER) }.ok()?;
    unsafe { shell.cast::<IPersistFile>().ok()?.Load(&HSTRING::from(link.as_os_str()), STGM_READ) }.ok()?;
    let mut path = [0u16; MAX_PATH as usize];
    let mut found = WIN32_FIND_DATAW::default();
    unsafe { shell.GetPath(&mut path, &mut found, 0) }.ok()?;
    let length = path.iter().position(|unit| *unit == 0).unwrap_or(path.len());
    (length > 0).then(|| PathBuf::from(std::ffi::OsString::from_wide(&path[..length])))
}
