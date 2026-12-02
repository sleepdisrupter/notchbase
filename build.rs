//! Links the icon and the version details into the Windows executable.

use std::path::Path;

use notchbase_build::Details;

const ICON: &str = "assets/icon/notchbase.ico";
const RESOURCE: &str = "notchbase.res";

fn main() {
    let details = Details { description: "notchbase", file_name: "notchbase.exe" };
    notchbase_build::embed_resources(Path::new(ICON), &details, RESOURCE);
}
