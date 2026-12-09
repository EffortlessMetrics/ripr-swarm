//! Public-API controls for an undeclared `.rs` file under a crate's `src/`
//! (#18314). A file no `mod` or `#[path]` mounts is compiled into no crate,
//! so it cannot define or rebind the owner type a cross-crate test pins and
//! must not withhold the pin's credit. Any spelling of a mount ripr cannot
//! read keeps the file a possible owner.

use ripr::{CheckInput, ExposureClass, Mode, OutputFormat, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const METER_LIB: &str =
    "pub struct Gauge;\n\nimpl Gauge {\n    pub fn reading() -> u32 {\n        40 + 2\n    }\n}\n";
const DIFF: &str = "diff --git a/meter/src/lib.rs b/meter/src/lib.rs
index 1111111..2222222 100644
--- a/meter/src/lib.rs
+++ b/meter/src/lib.rs
@@ -3,5 +3,5 @@
 impl Gauge {
     pub fn reading() -> u32 {
-        42
+        40 + 2
     }
 }
";
const PANEL_TEST: &str = "use meter::Gauge;\n\n#[test]\nfn gauge_reads_forty_two() {\n    assert_eq!(Gauge::reading(), 42);\n}\n";
const BENIGN: &str = "pub fn unrelated() {}\n";
const CLAIMS_OWNER: &str =
    "pub struct Gauge;\nimpl Gauge {\n    pub fn reading() -> u32 {\n        7\n    }\n}\n";

/// The class of the one finding on the changed `40 + 2` return.
fn class_of(extra_lib: &str, extra: &[(&str, &str)]) -> Result<ExposureClass, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let root: PathBuf = std::env::temp_dir().join(format!(
        "ripr-orphan-src-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    ));
    let lib = format!("{METER_LIB}{extra_lib}");
    let mut files: Vec<(&str, &str)> = vec![
        (
            "Cargo.toml",
            "[workspace]\nmembers = [\"meter\", \"panel\"]\nresolver = \"2\"\n",
        ),
        (
            "meter/Cargo.toml",
            "[package]\nname = \"meter\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
        ),
        ("meter/src/lib.rs", &lib),
        (
            "panel/Cargo.toml",
            "[package]\nname = \"panel\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[dependencies]\nmeter = { path = \"../meter\" }\n",
        ),
        ("panel/src/lib.rs", ""),
        ("panel/tests/direct.rs", PANEL_TEST),
        ("diff.patch", DIFF),
    ];
    files.extend_from_slice(extra);
    let result = (|| {
        for (relative, text) in &files {
            let path = root.join(relative);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
            }
            std::fs::write(&path, text).map_err(|error| error.to_string())?;
        }
        let output = check_workspace(CheckInput {
            root: root.clone(),
            base: None,
            diff_file: Some(root.join("diff.patch")),
            mode: Mode::Ready,
            format: OutputFormat::Json,
            include_unchanged_tests: true,
            ..CheckInput::default()
        })?;
        let mut findings = output.findings.into_iter();
        match (findings.next(), findings.next()) {
            (Some(finding), None) => Ok(finding.class),
            other => Err(format!("premise: exactly one finding, got {other:?}")),
        }
    })();
    let _ = std::fs::remove_dir_all(&root);
    result
}

#[test]
fn an_empty_undeclared_src_file_does_not_withhold_the_pin() -> Result<(), String> {
    assert_eq!(class_of("", &[])?, ExposureClass::Exposed);
    assert_eq!(
        class_of("", &[("meter/src/zz.rs", "")])?,
        ExposureClass::Exposed
    );
    assert_eq!(
        class_of("", &[("meter/src/zz.rs", BENIGN)])?,
        ExposureClass::Exposed
    );
    Ok(())
}

#[test]
fn a_mounted_or_unreadably_mounted_file_stays_conservative() -> Result<(), String> {
    let zz = [("meter/src/zz.rs", BENIGN)];
    // Premise: the same file mounted by a readable `#[path]` is benign.
    assert_eq!(
        class_of("#[path = \"zz.rs\"]\nmod q;\n", &zz)?,
        ExposureClass::Exposed
    );
    // Mount spellings ripr cannot read keep the file a possible owner.
    for (label, lib) in [
        (
            "cfg_attr path",
            "#[cfg_attr(all(), path = \"zz.rs\")]\nmod q;\n",
        ),
        (
            "macro-emitted mod",
            "macro_rules! m { () => { mod zz; } }\nm!();\n",
        ),
        (
            "metavariable mod",
            "macro_rules! m { ($module:ident) => { mod $module; } }\nm!(zz);\n",
        ),
        (
            "spaced metavariable mod",
            "macro_rules! m { ($module:ident) => { mod $ module; } }\nm!(zz);\n",
        ),
        (
            "cfg_if mod",
            "cfg_if::cfg_if! { if #[cfg(unix)] { mod zz; } else { } }\n",
        ),
        ("external macro mod", "other_crate::items! { mod zz; }\n"),
        (
            "generated include",
            "include!(concat!(env!(\"OUT_DIR\"), \"/gen.rs\"));\n",
        ),
    ] {
        assert_ne!(class_of(lib, &zz)?, ExposureClass::Exposed, "{label}");
    }
    Ok(())
}

#[test]
fn a_file_that_claims_the_owner_type_never_gains_credit() -> Result<(), String> {
    let claims = [("meter/src/zz.rs", CLAIMS_OWNER)];
    for (label, lib) in [
        ("unmounted", ""),
        ("path mounted", "#[path = \"zz.rs\"]\nmod q;\n"),
        ("mod mounted", "mod zz;\n"),
    ] {
        assert_ne!(class_of(lib, &claims)?, ExposureClass::Exposed, "{label}");
    }
    Ok(())
}

#[test]
fn a_nested_inline_mount_reaches_its_file() -> Result<(), String> {
    // `mod a { mod b; }` mounts `src/a/b.rs`, which claims the owner type.
    assert_ne!(
        class_of(
            "mod a {\n    mod b;\n}\n",
            &[("meter/src/a/b.rs", CLAIMS_OWNER)]
        )?,
        ExposureClass::Exposed
    );
    Ok(())
}

#[test]
fn a_macro_mounted_file_that_reexports_the_owner_never_gains_credit() -> Result<(), String> {
    let reexport = [("meter/src/zz.rs", "pub use other::Thing as Gauge;\n")];
    for (label, lib) in [
        ("plain mod", "mod zz;\n"),
        (
            "cfg_if",
            "cfg_if::cfg_if! { if #[cfg(unix)] { mod zz; } else { } }\n",
        ),
        ("external items", "other_crate::items! { mod zz; }\n"),
    ] {
        assert_ne!(class_of(lib, &reexport)?, ExposureClass::Exposed, "{label}");
    }
    Ok(())
}

#[test]
fn an_include_or_unindexed_parent_keeps_the_file_a_possible_owner() -> Result<(), String> {
    // A macro call that may bind the owner's name, which only a file some
    // crate compiles can do.
    let binds = ("meter/src/zz.rs", "make_owner!(Gauge);\n");
    // Premise: the same call in a file nothing mounts gains credit. The
    // unindexed-parent case withholds it only through the unresolved module
    // declaration; the include and `#![path]` cases are regression controls
    // that earlier include and mount scans already keep conservative.
    assert_eq!(class_of("", &[binds])?, ExposureClass::Exposed);
    for (label, lib, extra) in [
        ("file-level include", "include!(\"zz.rs\");\n", None),
        (
            "include nested in an inline module",
            "mod inner {\n    include!(\"zz.rs\");\n}\n",
            None,
        ),
        (
            "include in a fn body",
            "fn hidden() {\n    include!(\"zz.rs\");\n}\n",
            None,
        ),
        (
            // Discovery skips `node_modules`, so `foo.rs` and the mount it
            // spells are unseen, and `zz.rs` has no module edge.
            "unindexed module parent",
            "#[path = \"node_modules/foo.rs\"]\nmod foo;\n",
            Some((
                "meter/src/node_modules/foo.rs",
                "#[path = \"../zz.rs\"]\nmod zz;\n",
            )),
        ),
        ("inner path attribute", "#![path = \"x\"]\n", None),
        // A default `mod foo;` whose file the index does not hold.
        ("missing default child", "mod foo;\n", None),
    ] {
        let mut files = vec![binds];
        files.extend(extra);
        assert_ne!(class_of(lib, &files)?, ExposureClass::Exposed, "{label}");
    }
    Ok(())
}

#[test]
fn a_crate_without_a_readable_manifest_keeps_its_files_possible_owners() -> Result<(), String> {
    // Premise: the same tree with a readable `meter/Cargo.toml` credits.
    let binds = ("meter/src/zz.rs", "make_owner!(Gauge);\n");
    assert_eq!(class_of("", &[binds])?, ExposureClass::Exposed);
    // An unparsable package manifest hides any `[lib] path` or `[[bin]]`
    // entry that could make `zz.rs` a crate root. A regression control: the
    // manifest read failure already keeps the crate conservative elsewhere,
    // and the orphan check's own manifest guard is hardening behind it.
    assert_ne!(
        class_of(
            "",
            &[binds, ("meter/Cargo.toml", "[package\nname = \"meter\"\n")]
        )?,
        ExposureClass::Exposed
    );
    Ok(())
}
