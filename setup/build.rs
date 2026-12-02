//! The installer's build script: links the icon and the version details into the Windows executable, the same way
//! the app's does.

use std::path::Path;

use notchbase_build::Details;

const ICON: &str = "../assets/icon/notchbase.ico";
const RESOURCE: &str = "setup.res";

fn main() {
    let details = Details { description: "notchbase setup", file_name: "notchbase-setup.exe" };
    notchbase_build::embed_resources(Path::new(ICON), &details, RESOURCE);
}
