#![cfg(not(ripr_lib_test_skip = "analysis::language::rust"))]
use super::*;
use crate::analysis::facts::build_index;
use std::error::Error;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_ROOT: AtomicU64 = AtomicU64::new(0);

const MANIFEST: (&str, &str) = (
    "bindings/python/Cargo.toml",
    "[package]\nname = \"table\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[lib]\ncrate-type = [\"cdylib\"]\n",
);
const LIB: (&str, &str) = (
    "bindings/python/src/lib.rs",
    "mod repr;\nuse pyo3::prelude::*;\n\n#[pyfunction]\nfn show(count: usize) -> String {\n    repr::entries(count)\n}\n",
);
const REPR: (&str, &str) = (
    "bindings/python/src/repr.rs",
    "pub fn entries(count: usize) -> String {\n    if count > 5 { \"..\".to_string() } else { String::new() }\n}\n",
);

/// The answer for `repr.rs`, whose function carries no binding attribute.
fn repr_answer(files: &[(&str, &str)]) -> Result<bool, Box<dyn Error>> {
    let root = std::env::temp_dir().join(format!(
        "ripr-binding-only-library-{}-{}",
        std::process::id(),
        NEXT_ROOT.fetch_add(1, Ordering::Relaxed)
    ));
    let mut paths = Vec::new();
    for (relative, source) in files {
        let path = root.join(relative);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(&path, source)?;
        if relative.ends_with(".rs") {
            paths.push(PathBuf::from(*relative));
        }
    }
    let index = build_index(&root, &paths);
    let answer = index.map(|index| {
        let indexed = index
            .functions()
            .iter()
            .any(|function| function.name == "entries" && !owner_has_ffi_attr(function));
        (indexed, holds(Path::new(REPR.0), &index))
    });
    fs::remove_dir_all(&root)?;
    let (indexed, answer) = answer?;
    assert!(indexed, "premise: `entries` is indexed and not exported");
    Ok(answer)
}

#[test]
fn a_native_library_without_rust_tests_is_checked_from_the_other_language()
-> Result<(), Box<dyn Error>> {
    assert!(repr_answer(&[MANIFEST, LIB, REPR])?);
    // Another package's Rust test does not speak for this one.
    let core = (
        "core/src/lib.rs",
        "fn one() -> u8 { 1 }\n#[test]\nfn is_one() { assert_eq!(one(), 1); }\n",
    );
    assert!(repr_answer(&[MANIFEST, LIB, REPR, core])?);
    Ok(())
}

#[test]
fn a_library_rust_code_can_reach_or_test_keeps_the_ordinary_advice() -> Result<(), Box<dyn Error>> {
    let rlib = MANIFEST.1.replace("[\"cdylib\"]", "[\"cdylib\", \"rlib\"]");
    let plain = MANIFEST
        .1
        .replace("\n[lib]\ncrate-type = [\"cdylib\"]\n", "");
    let tested = format!(
        "{}\n#[test]\nfn none() {{ assert_eq!(entries(0), \"\"); }}\n",
        REPR.1
    );
    let exports_nothing = LIB.1.replace("#[pyfunction]\n", "");
    for (case, files) in [
        ("an rlib beside it", vec![(MANIFEST.0, &*rlib), LIB, REPR]),
        ("a plain library", vec![(MANIFEST.0, &*plain), LIB, REPR]),
        ("no manifest", vec![LIB, REPR]),
        ("a Rust test", vec![MANIFEST, LIB, (REPR.0, &*tested)]),
        (
            "an integration test file",
            vec![
                MANIFEST,
                LIB,
                REPR,
                (
                    "bindings/python/tests/run.rs",
                    "#[test]\nfn runs() { assert_eq!(1, 1); }\n",
                ),
            ],
        ),
        (
            "nothing exported",
            vec![MANIFEST, (LIB.0, &*exports_nothing), REPR],
        ),
        (
            "a binary beside it",
            vec![
                MANIFEST,
                LIB,
                REPR,
                (
                    "bindings/python/src/main.rs",
                    "mod repr;\nfn main() { println!(\"{}\", repr::entries(9)); }\n",
                ),
            ],
        ),
    ] {
        assert!(!repr_answer(&files)?, "{case}");
    }
    Ok(())
}
