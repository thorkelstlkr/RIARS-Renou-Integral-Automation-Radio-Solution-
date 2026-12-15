//! Puts the web console (`npm run console:build`, in `web-console/dist`) inside the
//! binary. Without that build, the server has only the simple panel; a release sets
//! `RIARS_REQUIRE_CONSOLE=1` so it cannot go out that way.

use std::path::{Path, PathBuf};

fn main() {
    let dist = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../web-console/dist");
    println!("cargo:rerun-if-changed={}", dist.display());
    println!("cargo:rerun-if-env-changed=RIARS_REQUIRE_CONSOLE");
    let mut files = Vec::new();
    if dist.join("index.html").is_file() {
        collect(&dist, &mut files);
        files.sort();
    } else if std::env::var_os("RIARS_REQUIRE_CONSOLE").is_some_and(|v| v == "1") {
        panic!("web-console/dist is missing: run `npm run console:build` first");
    }
    let mut code = String::from("/// Path from the console's root, and contents.\npub const FILES: &[(&str, &[u8])] = &[\n");
    for file in &files {
        println!("cargo:rerun-if-changed={}", file.display());
        let name = file.strip_prefix(&dist).unwrap().to_string_lossy().replace('\\', "/");
        code += &format!("    ({name:?}, include_bytes!({:?})),\n", file.display().to_string());
    }
    code += "];\n";
    let out = PathBuf::from(std::env::var_os("OUT_DIR").unwrap()).join("console_files.rs");
    std::fs::write(out, code).unwrap();
}

fn collect(dir: &Path, files: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            collect(&path, files);
        } else {
            files.push(path);
        }
    }
}
