# notchbase-build

A helper for build scripts. The app's `build.rs` and the installer's `setup/build.rs` both call it, so the two binaries get their Windows resources the same way.

- `embed_resources(icon, details, res_name)` turns an `.ico` into a Windows resource, adds a version resource (product name, description, version, copyright, original file name), and links both in. Explorer and the taskbar show the icon; a file's Properties and Task Manager show the details. Antivirus programs also trust a program with version details a little more than one without. The version is the building package's own `version`. It only does anything when building for Windows with MSVC.

```rust
use std::path::Path;

use notchbase_build::Details;

fn main() {
    let details = Details { description: "notchbase", file_name: "notchbase.exe" };
    notchbase_build::embed_resources(Path::new("assets/icon/notchbase.ico"), &details, "notchbase.res");
}
```

Run the tests with `cargo test -p notchbase-build`.
