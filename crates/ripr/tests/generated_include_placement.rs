//! `include!(concat!(env!("OUT_DIR"), ..))` pastes what the package's own
//! build script wrote, so it unplaces the files of that package and no other
//! (#14116). Every case edits a tested boundary in the packages `a` and `b`
//! at once; `a` also takes macros from a crate ripr cannot read.

use ripr::{CheckInput, Mode, OutputFormat, check_workspace, render_check};
use serde_json::Value;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const UNIT: &str = "pub fn size(n: u32) -> u32 {\n    if n >= 5 { 1 } else { 0 }\n}\n\n#[cfg(test)]\nmod tests {\n    use super::*;\n\n    #[test]\n    fn at_and_below() {\n        assert_eq!(size(5), 1);\n        assert_eq!(size(4), 0);\n    }\n}\n";
const FOREIGN_MACROS: &str = "#[macro_use]\nextern crate other;\n";
const OUTPUT: &str = "mod g {\n    include!(concat!(env!(\"OUT_DIR\"), \"/g.rs\"));\n}\n";
const PLAIN_BUILD: &str = "fn main() {\n    let out = std::env::var(\"OUT_DIR\").unwrap_or_default();\n    let _ = std::fs::write(format!(\"{out}/g.rs\"), \"pub const N: u32 = 1;\");\n}\n";
const MOUNTING_BUILD: &str = "fn main() {\n    let out = std::env::var(\"OUT_DIR\").unwrap_or_default();\n    let _ = std::fs::write(format!(\"{out}/g.rs\"), \"#[path = \\\"/b/src/lib.rs\\\"] mod b;\");\n}\n";

struct Scratch(PathBuf);

impl Scratch {
    fn create() -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "ripr-build-output-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&path).map_err(|error| error.to_string())?;
        Ok(Self(path))
    }

    fn write(&self, relative: &str, content: &str) -> Result<(), String> {
        let full = self.0.join(relative);
        if let Some(parent) = full.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        std::fs::write(&full, content).map_err(|error| format!("write {relative}: {error}"))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The classes of the edits in `a` and `b` with `files` added to the two
/// packages and to a third one, `c`, that no edit touches.
fn classes(files: &[(&str, String)]) -> Result<(String, String), String> {
    classes_with("a", files)
}

/// [`classes`], with the first package in the directory `first`.
fn classes_with(first: &str, files: &[(&str, String)]) -> Result<(String, String), String> {
    let scratch = Scratch::create()?;
    scratch.write(
        "Cargo.toml",
        &format!("[workspace]\nresolver = \"2\"\nmembers = [\"{first}\", \"b\", \"c\"]\n"),
    )?;
    let mut diff = String::new();
    for name in [first, "b", "c"] {
        scratch.write(
            &format!("{name}/Cargo.toml"),
            &format!(
                "[package]\nname = \"{}\"\nversion = \"0.0.0\"\nedition = \"2021\"\n",
                name.replace('/', "-")
            ),
        )?;
        let path = format!("{name}/src/lib.rs");
        let text = files
            .iter()
            .find(|(file, _)| *file == path)
            .map_or_else(String::new, |(_, text)| text.clone());
        let text = if name == "c" { text } else { text + UNIT };
        scratch.write(&path, &text)?;
        if let Some(at) = text.lines().position(|line| line.contains("n >= 5")) {
            let line = at + 1;
            diff += &format!(
                "diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n@@ -{line},1 +{line},1 @@\n-    if n > 5 {{ 1 }} else {{ 0 }}\n+    if n >= 5 {{ 1 }} else {{ 0 }}\n"
            );
        }
    }
    for (path, text) in files
        .iter()
        .filter(|(path, _)| !path.ends_with("src/lib.rs"))
    {
        scratch.write(path, text)?;
    }
    scratch.write("change.diff", &diff)?;
    let output = check_workspace(CheckInput {
        root: scratch.0.clone(),
        diff_file: Some(scratch.0.join("change.diff")),
        mode: Mode::Draft,
        format: OutputFormat::Json,
        ..CheckInput::default()
    })?;
    let text = render_check(&output, &OutputFormat::Json)?;
    let report: Value = serde_json::from_str(&text).map_err(|error| error.to_string())?;
    let class = |package: &str| {
        report["findings"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|finding| {
                finding["probe"]["file"]
                    .as_str()
                    .is_some_and(|file| file.ends_with(&format!("{package}/src/lib.rs")))
            })
            .and_then(|finding| finding["classification"].as_str())
            .map(str::to_string)
            .ok_or_else(|| format!("no finding for {package} in {text}"))
    };
    Ok((class(first)?, class("b")?))
}

fn check_both(files: &[(&str, String)], b: &str) -> Result<(), String> {
    let (in_a, in_b) = classes(files)?;
    assert_eq!(in_a, "static_unknown", "a: {files:?}");
    assert_eq!(in_b, b, "b: {files:?}");
    Ok(())
}

#[test]
fn build_output_unplaces_its_own_package_only() -> Result<(), String> {
    let foreign = FOREIGN_MACROS.to_string();
    let build = PLAIN_BUILD.to_string();
    // Premise: without an include, the foreign macros stay in `a`.
    check_both(&[("a/src/lib.rs", foreign.clone())], "exposed")?;
    // The include in the package that takes the macros, in its second file.
    check_both(
        &[
            ("a/src/lib.rs", format!("{foreign}mod h;\n")),
            ("a/src/h.rs", OUTPUT.to_string()),
            ("a/build.rs", build.clone()),
        ],
        "exposed",
    )?;
    // The include in a helper module of an integration test.
    check_both(
        &[
            ("a/src/lib.rs", foreign.clone()),
            ("a/tests/it.rs", "mod helper;\n".to_string()),
            ("a/tests/helper/mod.rs", OUTPUT.to_string()),
            ("a/build.rs", build.clone()),
        ],
        "exposed",
    )?;
    // The include in a package no edit touches.
    check_both(
        &[
            ("a/src/lib.rs", foreign),
            ("c/src/lib.rs", OUTPUT.to_string()),
            ("c/build.rs", build),
        ],
        "exposed",
    )
}

#[test]
fn output_that_may_mount_a_file_unplaces_every_package() -> Result<(), String> {
    let foreign = FOREIGN_MACROS.to_string();
    let climbing = OUTPUT.replace("/g.rs", "/../g.rs");
    for (holder, build) in [("a", MOUNTING_BUILD), ("c", MOUNTING_BUILD)] {
        let (library, script) = (format!("{holder}/src/h.rs"), format!("{holder}/build.rs"));
        let holds = |name: &str| if name == holder { "mod h;\n" } else { "" };
        check_both(
            &[
                ("a/src/lib.rs", format!("{foreign}{}", holds("a"))),
                ("c/src/lib.rs", holds("c").to_string()),
                (&library, OUTPUT.to_string()),
                (&script, build.to_string()),
            ],
            "static_unknown",
        )?;
    }
    // The generator may be a crate of its own.
    check_both(
        &[
            ("a/src/lib.rs", format!("{foreign}mod h;\n")),
            ("a/src/h.rs", OUTPUT.to_string()),
            ("a/build.rs", PLAIN_BUILD.to_string()),
            ("c/src/lib.rs", MOUNTING_BUILD.to_string()),
        ],
        "static_unknown",
    )?;
    check_both(
        &[
            ("a/src/lib.rs", format!("{foreign}mod h;\n")),
            ("a/src/h.rs", climbing),
            ("a/build.rs", PLAIN_BUILD.to_string()),
        ],
        "static_unknown",
    )
}

#[test]
fn build_output_leaves_its_own_tests_credited() -> Result<(), String> {
    // Generated code cannot rebind `assert_eq!` silently, so the package that
    // includes it keeps the credit it has without the include.
    let at_the_root = "include!(concat!(env!(\"OUT_DIR\"), \"/g.rs\"));\n";
    for library in [OUTPUT.to_string(), at_the_root.to_string()] {
        let files = [
            ("a/src/lib.rs", library),
            ("a/build.rs", PLAIN_BUILD.to_string()),
        ];
        assert_eq!(
            classes(&files)?,
            ("exposed".to_string(), "exposed".to_string()),
            "{files:?}"
        );
    }
    Ok(())
}

#[test]
fn a_package_with_build_output_takes_no_doubt_from_another_crate() -> Result<(), String> {
    let output = [
        ("b/src/h.rs", OUTPUT.to_string()),
        ("b/build.rs", PLAIN_BUILD.to_string()),
        ("b/src/lib.rs", "mod h;\n".to_string()),
    ];
    // `a` takes macros from a crate ripr cannot read, `b` includes its output.
    let mut files = vec![("a/src/lib.rs", FOREIGN_MACROS.to_string())];
    files.extend(output.clone());
    check_both(&files, "exposed")?;
    // The same import in `b` itself reaches its tests.
    let mut files = output.to_vec();
    files[2].1 = format!("{FOREIGN_MACROS}mod h;\n");
    assert_eq!(classes(&files)?.1, "static_unknown", "{files:?}");
    Ok(())
}

/// Embassy's `examples/mimxrt6` and wasm-bindgen's `webidl-tests/main.rs`
/// (#23306).
#[test]
fn the_nearest_manifest_names_the_package_of_build_output() -> Result<(), String> {
    let foreign = FOREIGN_MACROS.to_string();
    // A text of no workspace member that may load a file.
    let elsewhere = ("tools/generate/build.rs", MOUNTING_BUILD.to_string());
    let below_examples = |script: &str| {
        [
            ("examples/nrf/src/lib.rs", format!("{foreign}{OUTPUT}")),
            ("examples/nrf/build.rs", script.to_string()),
            elsewhere.clone(),
        ]
    };
    let credit = |a: &str, b: &str| (a.to_string(), b.to_string());
    assert_eq!(
        classes_with("examples/nrf", &below_examples(PLAIN_BUILD))?,
        credit("static_unknown", "exposed")
    );
    // Its own build script still counts.
    assert_eq!(
        classes_with("examples/nrf", &below_examples(MOUNTING_BUILD))?,
        credit("static_unknown", "static_unknown")
    );
    let test_at_the_root = |script: &str| {
        [
            ("a/src/lib.rs", foreign.clone()),
            ("a/main.rs", OUTPUT.to_string()),
            ("a/build.rs", script.to_string()),
            (
                "a/Cargo.toml",
                "[package]\nname = \"a\"\nversion = \"0.0.0\"\nedition = \"2021\"\n[[test]]\nname = \"all\"\npath = \"main.rs\"\n".to_string(),
            ),
        ]
    };
    check_both(&test_at_the_root(PLAIN_BUILD), "exposed")?;
    check_both(&test_at_the_root(MOUNTING_BUILD), "static_unknown")
}
