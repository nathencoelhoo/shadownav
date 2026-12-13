//! Mechanical enforcement of the "zero floating-point drift" rule: the engine
//! source may not mention a float type, and the crate may not depend on
//! anything (so no third-party code can introduce float arithmetic either).

use std::fs;
use std::path::Path;

fn rust_files(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
    for entry in fs::read_dir(dir).unwrap() {
        let p = entry.unwrap().path();
        if p.is_dir() {
            rust_files(&p, out);
        } else if p.extension().map(|e| e == "rs").unwrap_or(false) {
            out.push(p);
        }
    }
}

#[test]
fn engine_source_contains_no_float_types() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    rust_files(&src, &mut files);
    assert!(files.len() >= 10, "expected the full engine source tree, found {}", files.len());
    for f in files {
        let text = fs::read_to_string(&f).unwrap();
        for (n, line) in text.lines().enumerate() {
            for banned in ["f32", "f64"] {
                assert!(!line.contains(banned), "{}:{}: float type '{banned}' is forbidden", f.display(), n + 1);
            }
        }
    }
}

#[test]
fn crate_has_zero_dependencies() {
    let manifest = fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml")).unwrap();
    let section = manifest.split("[dependencies]").nth(1).expect("[dependencies] section present");
    let body = section.split("\n[").next().unwrap();
    let live: Vec<&str> = body.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')).collect();
    assert!(live.is_empty(), "unexpected dependencies: {live:?}");
}
