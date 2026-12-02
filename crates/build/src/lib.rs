//! Helpers for build.rs, shared by the app and the installer: the Windows resources, built by hand so the build
//! doesn't need rc.exe.

mod icon;
mod version;

use std::path::{Path, PathBuf};

const RT_VERSION: u16 = 16;
const VERSION_ID: u16 = 1;
const VERSION_FLAGS: u16 = 0x0030;
const PRODUCT: &str = "notchbase";
const COPYRIGHT: &str = "Copyright (C) notchbase contributors. Licensed under the AGPL-3.0.";

/// What a Windows executable says about itself in its Properties and in Task Manager.
pub struct Details<'a> {
    /// Shown as the process name in Task Manager.
    pub description: &'a str,
    pub file_name: &'a str,
}

/// Links the icon and the version details into the Windows executable. The version is the package's own.
pub fn embed_resources(icon: &Path, details: &Details, res_name: &str) {
    println!("cargo:rerun-if-changed={}", icon.display());
    let os = std::env::var("CARGO_CFG_TARGET_OS").ok();
    let env = std::env::var("CARGO_CFG_TARGET_ENV").ok();
    if !links_resources(os.as_deref(), env.as_deref()) {
        return;
    }
    let ico = std::fs::read(icon).unwrap_or_else(|err| panic!("can't read {}: {err}", icon.display()));
    let mut res = icon::resources(&ico).unwrap_or_else(|| panic!("{} isn't a valid icon", icon.display()));
    let info = version::version_info(package_version(), &strings(details, &env_var("CARGO_PKG_VERSION")));
    icon::resource(&mut res, RT_VERSION, VERSION_ID, VERSION_FLAGS, &info);
    let out = PathBuf::from(std::env::var_os("OUT_DIR").expect("OUT_DIR")).join(res_name);
    std::fs::write(&out, res).expect("write the resources");
    println!("cargo:rustc-link-arg-bins={}", out.display());
}

fn links_resources(os: Option<&str>, env: Option<&str>) -> bool {
    os == Some("windows") && env == Some("msvc")
}

fn env_var(name: &str) -> String {
    std::env::var(name).unwrap_or_default()
}

fn package_version() -> [u16; 4] {
    let part = |name: &str| env_var(name).parse().unwrap_or(0);
    [part("CARGO_PKG_VERSION_MAJOR"), part("CARGO_PKG_VERSION_MINOR"), part("CARGO_PKG_VERSION_PATCH"), 0]
}

fn strings(details: &Details, version: &str) -> Vec<(&'static str, String)> {
    let repository = env_var("CARGO_PKG_REPOSITORY");
    let mut strings = vec![
        ("CompanyName", PRODUCT.to_owned()),
        ("FileDescription", details.description.to_owned()),
        ("FileVersion", version.to_owned()),
        ("InternalName", details.file_name.trim_end_matches(".exe").to_owned()),
        ("LegalCopyright", COPYRIGHT.to_owned()),
        ("OriginalFilename", details.file_name.to_owned()),
        ("ProductName", PRODUCT.to_owned()),
        ("ProductVersion", version.to_owned()),
    ];
    if !repository.is_empty() {
        strings.push(("Comments", repository));
    }
    strings
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_msvc_links_the_resource() {
        assert!(links_resources(Some("windows"), Some("msvc")));
        assert!(!links_resources(Some("windows"), Some("gnu")));
        assert!(!links_resources(Some("macos"), Some("")));
        assert!(!links_resources(Some("linux"), Some("gnu")));
        assert!(!links_resources(None, Some("msvc")));
        assert!(!links_resources(Some("windows"), None));
    }

    #[test]
    fn icon_is_not_read_outside_msvc() {
        let details = Details { description: "notchbase", file_name: "notchbase.exe" };
        embed_resources(Path::new("no/such/icon.ico"), &details, "unused.res");
    }

    #[test]
    fn strings_name_the_file_and_version() {
        let details = Details { description: "notchbase setup", file_name: "notchbase-setup.exe" };
        let strings = strings(&details, "1.2.3");
        let get = |key: &str| strings.iter().find(|(name, _)| *name == key).map(|(_, text)| text.as_str());
        assert_eq!(get("FileDescription"), Some("notchbase setup"));
        assert_eq!(get("OriginalFilename"), Some("notchbase-setup.exe"));
        assert_eq!(get("InternalName"), Some("notchbase-setup"));
        assert_eq!(get("ProductName"), Some("notchbase"));
        assert_eq!([get("FileVersion"), get("ProductVersion")], [Some("1.2.3"); 2]);
    }
}
