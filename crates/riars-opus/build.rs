//! Builds libopus from `libopus/` with cc, as mp3lame-sys builds LAME: no CMake on any
//! platform. Floating point, no run-time CPU detection and no neural networks (no DRED or
//! deep PLC): the plain C code everywhere. The file lists are libopus's own (`*.mk`).

use std::path::Path;

fn sources(dir: &Path, mk: &str, lists: &[&str]) -> Vec<String> {
    let text = std::fs::read_to_string(dir.join(mk)).unwrap_or_else(|e| panic!("{mk}: {e}"));
    let mut files = Vec::new();
    let mut reading = false;
    for line in text.lines() {
        let line = line.trim();
        if !reading {
            reading = line.split_once('=').is_some_and(|(name, _)| lists.contains(&name.trim()));
            continue;
        }
        let file = line.trim_end_matches('\\').trim();
        if !file.is_empty() {
            files.push(file.to_string());
        }
        reading = line.ends_with('\\');
    }
    assert!(!files.is_empty(), "no sources in {mk}");
    files
}

fn main() {
    let dir = Path::new("libopus");
    println!("cargo:rerun-if-changed=libopus");
    let mut files = sources(dir, "opus_sources.mk", &["OPUS_SOURCES", "OPUS_SOURCES_FLOAT"]);
    files.extend(sources(dir, "celt_sources.mk", &["CELT_SOURCES"]));
    files.extend(sources(dir, "silk_sources.mk", &["SILK_SOURCES", "SILK_SOURCES_FLOAT"]));

    let msvc = std::env::var("CARGO_CFG_TARGET_ENV").is_ok_and(|env| env == "msvc");
    let mut build = cc::Build::new();
    build
        .files(files.iter().map(|f| dir.join(f)))
        .include(dir.join("include"))
        .include(dir.join("celt"))
        .include(dir.join("silk"))
        .include(dir.join("silk/float"))
        .include(dir.join("src"))
        .define("OPUS_BUILD", None)
        .define("PACKAGE_VERSION", "\"1.5.2\"")
        .warnings(false);
    if msvc {
        // MSVC has no variable-length arrays.
        build.define("USE_ALLOCA", None);
    } else {
        build.define("VAR_ARRAYS", None).define("HAVE_LRINT", None).define("HAVE_LRINTF", None);
    }
    build.compile("opus");
}
