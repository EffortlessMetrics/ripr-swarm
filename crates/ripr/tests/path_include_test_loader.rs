//! #19210: a test file a built `tests/<name>.rs` target loads through a
//! literal `#[path = ".."] mod` reads the way the same source declared with
//! `mod` reads, and every unbuilt, conditional, doubled or unmodeled loader
//! stays at the class main gives it.
//!
//! The changed owner is `gate` (`input > 10` to `input >= 10`). The test
//! source is the issue's: its assertion sits in a check helper
//! (`fn check(i, w) { assert_eq!(gate(i), w) }`) the test calls with the
//! boundary inputs. A `#[path]` anywhere in a `tests/` file used to leave
//! that helper without a placed identity, so the loaded file read
//! `infection_unknown` while a `mod` file read `propagation_unknown`.
//!
//! The control rows pin the class main gives them (measured on the unfixed
//! tree, which is `infection_unknown` for every unbuilt `#[path]` loader):
//! no row may become more credited than main. One row reads lower since
//! #19984: loader text in a comment or a string loads nothing, so that file
//! reads `no_static_path`.

use ripr::{CheckInput, ExposureClass, Mode, OutputFormat, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const OWNER: &str = "pub fn gate(input: u32) -> bool {\n    input >= 10\n}\n";
const CHECK: &str = "use pkg::gate;\nfn check(i: u32, w: bool) {\n    assert_eq!(gate(i), w);\n}\n#[test]\nfn boundary() {\n    check(10, true);\n    check(9, false);\n}\n";
const DIRECT: &str = "use pkg::gate;\n#[test]\nfn boundary() {\n    assert_eq!(gate(10), true);\n    assert_eq!(gate(9), false);\n}\n";
const DIFF: &str = "diff --git a/src/lib.rs b/src/lib.rs\nindex 0000000..1111111 100644\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,3 +1,3 @@\n pub fn gate(input: u32) -> bool {\n-    input > 10\n+    input >= 10\n }\n";
const PATH_LOADER: &str = "#[path = \"sub/gate.rs\"]\nmod g;\n";

fn manifest(extra: &str) -> String {
    format!(
        "[package]\nname = \"pkg\"\nversion = \"0.1.0\"\nedition = \"2021\"\n{extra}\n[features]\nf = []\n\n[workspace]\n"
    )
}

struct TempRepo {
    root: PathBuf,
}

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// The classes of the changed predicate and its returned value, with
/// `files` written over the manifest and owner.
fn classes(
    manifest: &str,
    files: &[(&str, &str)],
) -> Result<(ExposureClass, ExposureClass), String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let repo = TempRepo {
        root: std::env::temp_dir().join(format!(
            "ripr-path-loader-19210-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        )),
    };
    let root = &repo.root;
    let write = |path: &str, text: &str| {
        let path = root.join(path);
        let parent = path
            .parent()
            .ok_or_else(|| format!("no parent: {}", path.display()))?;
        std::fs::create_dir_all(parent).map_err(|error| format!("dir {path:?}: {error}"))?;
        std::fs::write(&path, text).map_err(|error| format!("write {path:?}: {error}"))
    };
    write("Cargo.toml", manifest)?;
    write("src/lib.rs", OWNER)?;
    for (path, text) in files {
        write(path, text)?;
    }
    write("diff.patch", DIFF)?;
    let output = check_workspace(CheckInput {
        root: root.clone(),
        base: None,
        diff_file: Some(root.join("diff.patch")),
        mode: Mode::Ready,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })
    .map_err(|error| format!("check: {error}"))?;
    let mut predicate = None;
    let mut returned = None;
    for finding in output
        .findings
        .iter()
        .filter(|finding| finding.probe.expression.contains("input >= 10"))
    {
        match format!("{:?}", finding.probe.family).as_str() {
            "Predicate" => predicate = Some(finding.class.clone()),
            "ReturnValue" => returned = Some(finding.class.clone()),
            _ => {}
        }
    }
    match (predicate, returned) {
        (Some(predicate), Some(returned)) => Ok((predicate, returned)),
        _ => Err("no predicate and return-value findings for `input >= 10`".to_string()),
    }
}

/// The reading of `files` under the default manifest.
fn read(files: &[(&str, &str)]) -> Result<(ExposureClass, ExposureClass), String> {
    classes(&manifest(""), files)
}

fn both(class: ExposureClass) -> (ExposureClass, ExposureClass) {
    (class.clone(), class)
}

/// The reading of the same source declared with `mod` from `tests/other.rs`.
fn mod_reading() -> Result<(ExposureClass, ExposureClass), String> {
    read(&[("tests/other.rs", "mod g;\n"), ("tests/g/mod.rs", CHECK)])
}

#[test]
fn a_path_loaded_test_file_reads_as_the_same_source_declared_with_mod() -> Result<(), String> {
    let declared = mod_reading()?;
    let loaded = read(&[
        ("tests/other.rs", PATH_LOADER),
        ("tests/sub/gate.rs", CHECK),
    ])?;
    assert_eq!(loaded, declared, "path-loaded vs mod-declared");
    // The old reading: the helper had no placed identity.
    assert_ne!(loaded.0, ExposureClass::InfectionUnknown);
    assert_ne!(loaded.1, ExposureClass::InfectionUnknown);
    Ok(())
}

#[test]
fn a_path_loaded_file_two_edges_below_the_root_reads_as_mod() -> Result<(), String> {
    // `tests/other.rs` loads `sub/a.rs` through `#[path]`; that file owns its
    // directory, so its `mod b;` is `tests/sub/b.rs`.
    let declared = mod_reading()?;
    let loaded = read(&[
        ("tests/other.rs", "#[path = \"sub/a.rs\"]\nmod a;\n"),
        ("tests/sub/a.rs", "mod b;\n"),
        ("tests/sub/b.rs", CHECK),
    ])?;
    assert_eq!(loaded, declared);
    Ok(())
}

#[test]
fn a_path_loaded_file_declared_in_a_manifest_discovered_root_reads_as_mod() -> Result<(), String> {
    // A `[[test]]` table naming another target leaves `other` discovered.
    let declared = classes(
        &manifest("\n[[test]]\nname = \"unrelated\"\npath = \"other_tests/unrelated.rs\"\n"),
        &[
            ("tests/other.rs", "mod g;\n"),
            ("tests/g/mod.rs", CHECK),
            ("other_tests/unrelated.rs", "#[test]\nfn t() {}\n"),
        ],
    )?;
    let loaded = classes(
        &manifest("\n[[test]]\nname = \"unrelated\"\npath = \"other_tests/unrelated.rs\"\n"),
        &[
            ("tests/other.rs", PATH_LOADER),
            ("tests/sub/gate.rs", CHECK),
            ("other_tests/unrelated.rs", "#[test]\nfn t() {}\n"),
        ],
    )?;
    assert_eq!(loaded, declared);
    Ok(())
}

#[test]
fn a_mod_declared_file_beside_an_unrelated_path_loader_reads_as_without_it() -> Result<(), String> {
    // Another `tests/` target's `#[path]` used to cost every `tests/` helper
    // its placed identity; the plain `mod` file now reads as it does in a
    // package with no `#[path]` at all, and never above it.
    let declared = mod_reading()?;
    let beside = read(&[
        ("tests/other.rs", "mod g;\n"),
        ("tests/g/mod.rs", CHECK),
        ("tests/third.rs", "#[path = \"far/x.rs\"]\nmod x;\n"),
        ("tests/far/x.rs", "#[test]\nfn t() {}\n"),
    ])?;
    assert_eq!(
        beside, declared,
        "mod file beside a path loader vs no path loader"
    );
    assert_ne!(beside.0, ExposureClass::InfectionUnknown);
    Ok(())
}

#[test]
fn a_plain_root_and_a_direct_assertion_keep_their_credit() -> Result<(), String> {
    assert_eq!(
        read(&[("tests/gate.rs", CHECK)])?,
        both(ExposureClass::Exposed)
    );
    // The helper-free form was already credited through `#[path]`.
    let loaded = read(&[
        ("tests/other.rs", PATH_LOADER),
        ("tests/sub/gate.rs", DIRECT),
    ])?;
    assert_eq!(loaded, both(ExposureClass::Exposed));
    Ok(())
}

/// Every control: the class main gives the unbuilt or doubtful loader.
fn control(
    name: &str,
    manifest_text: &str,
    files: &[(&str, &str)],
    main_class: ExposureClass,
) -> Result<(), String> {
    let measured = classes(manifest_text, files)?;
    if std::env::var("RIPR_MEASURE_19210").is_ok() {
        eprintln!("MEASURE {name}: {measured:?}");
        return Ok(());
    }
    assert_eq!(
        measured,
        both(main_class),
        "{name}: a control must stay at the class main gives it"
    );
    Ok(())
}

#[test]
fn a_loader_nothing_builds_stays_uncredited() -> Result<(), String> {
    // The loader sits in a subdirectory of `tests/` that nothing loads.
    control(
        "unloaded loader",
        &manifest(""),
        &[
            ("tests/sub/loader.rs", "#[path = \"gate.rs\"]\nmod g;\n"),
            ("tests/sub/gate.rs", CHECK),
            ("tests/other.rs", "#[test]\nfn t() {}\n"),
        ],
        ExposureClass::InfectionUnknown,
    )?;
    // `autotests = false` leaves `tests/other.rs` unbuilt.
    control(
        "autotests = false",
        &manifest("autotests = false\n"),
        &[
            ("tests/other.rs", PATH_LOADER),
            ("tests/sub/gate.rs", CHECK),
        ],
        ExposureClass::NoStaticPath,
    )?;
    // An explicit `[[test]]` list that excludes the loader.
    control(
        "explicit list without the loader",
        &manifest("autotests = false\n\n[[test]]\nname = \"gate\"\npath = \"tests/gate.rs\"\n"),
        &[
            ("tests/other.rs", PATH_LOADER),
            ("tests/sub/gate.rs", CHECK),
            ("tests/gate.rs", "#[test]\nfn t() {}\n"),
        ],
        ExposureClass::NoStaticPath,
    )?;
    // An explicit table of the loader's name replaces the discovered target.
    // Cargo builds neither the shadowed `tests/other.rs` nor the file only
    // it loads, so both leave the index and nothing reaches the owner
    // (#19642); before that the unbuilt root kept the file related.
    control(
        "shadowed by an explicit target",
        &manifest("\n[[test]]\nname = \"other\"\npath = \"elsewhere/main.rs\"\n"),
        &[
            ("tests/other.rs", PATH_LOADER),
            ("tests/sub/gate.rs", CHECK),
            ("elsewhere/main.rs", "#[test]\nfn t() {}\n"),
        ],
        ExposureClass::NoStaticPath,
    )?;
    // `harness = false` runs no libtest tests.
    control(
        "harness = false",
        &manifest("\n[[test]]\nname = \"other\"\nharness = false\n"),
        &[
            ("tests/other.rs", PATH_LOADER),
            ("tests/sub/gate.rs", CHECK),
        ],
        ExposureClass::InfectionUnknown,
    )
}

#[test]
fn a_conditional_loader_or_file_stays_uncredited() -> Result<(), String> {
    control(
        "cfg-gated loader item",
        &manifest(""),
        &[
            (
                "tests/other.rs",
                "#[cfg(feature = \"f\")]\n#[path = \"sub/gate.rs\"]\nmod g;\n",
            ),
            ("tests/sub/gate.rs", CHECK),
        ],
        ExposureClass::InfectionUnknown,
    )?;
    control(
        "cfg_attr path",
        &manifest(""),
        &[
            (
                "tests/other.rs",
                "#[cfg_attr(unix, path = \"sub/gate.rs\")]\nmod g;\n",
            ),
            ("tests/sub/gate.rs", CHECK),
        ],
        ExposureClass::InfectionUnknown,
    )?;
    control(
        "cfg-gated file",
        &manifest(""),
        &[
            ("tests/other.rs", PATH_LOADER),
            (
                "tests/sub/gate.rs",
                &format!("#![cfg(feature = \"f\")]\n{CHECK}"),
            ),
        ],
        ExposureClass::InfectionUnknown,
    )
}

/// A manifest with no `edition` key (Cargo reads it as 2015) and `extra`.
fn manifest_2015(extra: &str) -> String {
    format!(
        "[package]\nname = \"pkg\"\nversion = \"0.1.0\"\n{extra}\n[features]\nf = []\n\n[workspace]\n"
    )
}

const UNRELATED_TEST_TABLE: &str =
    "\n[[test]]\nname = \"unrelated\"\npath = \"other_tests/unrelated.rs\"\n";

#[test]
fn a_same_stem_mod_does_not_vouch_for_a_gated_path_load() -> Result<(), String> {
    // `mod gate;` loads `tests/gate.rs`; the only load of `tests/sub/gate.rs`
    // is the `cfg`-gated `#[path]`, so the same module name is no proof.
    control(
        "same-stem mod beside a gated path load",
        &manifest(""),
        &[
            (
                "tests/other.rs",
                "mod gate;\n#[cfg(feature = \"f\")]\n#[path = \"sub/gate.rs\"]\nmod g;\n",
            ),
            ("tests/gate.rs", "#[test]\nfn t() {}\n"),
            ("tests/sub/gate.rs", CHECK),
        ],
        ExposureClass::InfectionUnknown,
    )?;
    // The gated path still lands on the child however it is spelled.
    for spelling in ["./sub/gate.rs", "sub/../sub/gate.rs", "sub//gate.rs"] {
        control(
            spelling,
            &manifest(""),
            &[
                (
                    "tests/other.rs",
                    &format!(
                        "mod gate;\n#[cfg(feature = \"f\")]\n#[path = \"{spelling}\"]\nmod g;\n"
                    ),
                ),
                ("tests/gate.rs", "#[test]\nfn t() {}\n"),
                ("tests/sub/gate.rs", CHECK),
            ],
            ExposureClass::InfectionUnknown,
        )?;
    }
    // A gated inline module's `mod gate;` loads `tests/a/gate.rs`; the
    // top-level `mod gate;` loads `tests/gate.rs` and vouches for nothing else.
    // (Without any `#[path]` in the package the file keeps its placed
    // identity and reads as main reads it.)
    control(
        "same-stem mod beside a gated inline module",
        &manifest(""),
        &[
            (
                "tests/other.rs",
                "mod gate;\n#[cfg(feature = \"f\")]\nmod a {\n    mod gate;\n}\n",
            ),
            ("tests/gate.rs", "#[test]\nfn t() {}\n"),
            ("tests/a/gate.rs", CHECK),
            // Any `#[path]` in a `tests/` file is what costs the placement.
            ("tests/third.rs", "#[path = \"far/x.rs\"]\nmod x;\n"),
            ("tests/far/x.rs", "#[test]\nfn t() {}\n"),
        ],
        ExposureClass::InfectionUnknown,
    )
}

#[test]
fn an_edition_2015_explicit_test_table_stops_discovery() -> Result<(), String> {
    // In edition 2015 any `[[test]]` table turns test discovery off unless
    // `autotests = true`, so `tests/other.rs` is not built.
    for (name, edition) in [
        ("edition omitted", ""),
        ("edition 2015", "edition = \"2015\"\n"),
    ] {
        control(
            name,
            &manifest_2015(&format!("{edition}{UNRELATED_TEST_TABLE}")),
            &[
                ("tests/other.rs", PATH_LOADER),
                ("tests/sub/gate.rs", CHECK),
                ("other_tests/unrelated.rs", "#[test]\nfn t() {}\n"),
            ],
            ExposureClass::NoStaticPath,
        )?;
    }
    Ok(())
}

#[test]
fn a_commented_cfg_attribute_still_gates() -> Result<(), String> {
    control(
        "commented cfg on the loader",
        &manifest(""),
        &[
            (
                "tests/other.rs",
                "#[/* gate */ cfg(feature = \"f\")]\n#[path = \"sub/gate.rs\"]\nmod g;\n",
            ),
            ("tests/sub/gate.rs", CHECK),
        ],
        ExposureClass::InfectionUnknown,
    )?;
    control(
        "commented inner cfg on the file",
        &manifest(""),
        &[
            ("tests/other.rs", PATH_LOADER),
            (
                "tests/sub/gate.rs",
                &format!("#![/* gate */ cfg(feature = \"f\")]\n{CHECK}"),
            ),
        ],
        ExposureClass::InfectionUnknown,
    )
}

#[test]
fn a_super_path_out_of_the_loaded_file_is_not_the_local_helper() -> Result<(), String> {
    // `super::gate::check` names the root's inline `mod gate`, not the
    // loaded file's own `check`, whatever the file's physical location.
    control(
        "super path escaping the loaded file",
        &manifest(""),
        &[
            (
                "tests/other.rs",
                "#[path = \"sub/gate.rs\"]\nmod g;\nmod gate {\n    pub fn check(_i: u32, _w: bool) {}\n}\n",
            ),
            (
                "tests/sub/gate.rs",
                "use pkg::gate;\nfn check(i: u32, w: bool) {\n    assert_eq!(gate(i), w);\n}\n#[test]\nfn boundary() {\n    super::gate::check(10, true);\n    super::gate::check(9, false);\n}\n",
            ),
        ],
        ExposureClass::NoStaticPath,
    )
}

#[test]
fn an_unmodeled_or_doubled_loader_stays_uncredited() -> Result<(), String> {
    control(
        "computed path",
        &manifest(""),
        &[
            (
                "tests/other.rs",
                "#[path = concat!(\"sub/\", \"gate.rs\")]\nmod g;\n",
            ),
            ("tests/sub/gate.rs", CHECK),
        ],
        ExposureClass::InfectionUnknown,
    )?;
    control(
        "loader inside an inline module",
        &manifest(""),
        &[
            (
                "tests/other.rs",
                "mod inner {\n    #[path = \"gate.rs\"]\n    mod g;\n}\n",
            ),
            ("tests/inner/gate.rs", CHECK),
        ],
        ExposureClass::InfectionUnknown,
    )?;
    control(
        "loader inside a function body",
        &manifest(""),
        &[
            (
                "tests/other.rs",
                "fn load() {\n    #[path = \"sub/gate.rs\"]\n    mod g;\n}\n",
            ),
            ("tests/sub/gate.rs", CHECK),
        ],
        ExposureClass::InfectionUnknown,
    )?;
    control(
        "loader written by a macro",
        &manifest(""),
        &[
            (
                "tests/other.rs",
                "macro_rules! load {\n    () => {\n        #[path = \"sub/gate.rs\"]\n        mod g;\n    };\n}\nload!();\n",
            ),
            ("tests/sub/gate.rs", CHECK),
        ],
        ExposureClass::InfectionUnknown,
    )?;
    control(
        "file loaded twice",
        &manifest(""),
        &[
            ("tests/other.rs", PATH_LOADER),
            ("tests/another.rs", PATH_LOADER),
            ("tests/sub/gate.rs", CHECK),
        ],
        ExposureClass::InfectionUnknown,
    )?;
    control(
        "path with a parent segment",
        &manifest(""),
        &[
            (
                "tests/other.rs",
                "#[path = \"sub/../sub/gate.rs\"]\nmod g;\n",
            ),
            ("tests/sub/gate.rs", CHECK),
        ],
        ExposureClass::InfectionUnknown,
    )?;
    control(
        "loaded from a bench target only",
        &manifest(""),
        &[
            (
                "benches/load.rs",
                "#[path = \"../tests/sub/gate.rs\"]\nmod g;\n",
            ),
            ("tests/sub/gate.rs", CHECK),
            ("tests/other.rs", "#[test]\nfn t() {}\n"),
        ],
        ExposureClass::InfectionUnknown,
    )?;
    control(
        "path to a file that does not exist",
        &manifest(""),
        &[
            ("tests/other.rs", "#[path = \"sub/missing.rs\"]\nmod g;\n"),
            ("tests/sub/gate.rs", CHECK),
        ],
        ExposureClass::NoStaticPath,
    )?;
    control(
        "loader text only in comments and strings",
        &manifest(""),
        &[
            (
                "tests/other.rs",
                "// #[path = \"sub/gate.rs\"] mod g;\n//! mod g;\nconst TEXT: &str = \"#[path = \\\"sub/gate.rs\\\"] mod g;\";\n#[test]\nfn t() {}\n",
            ),
            ("tests/sub/gate.rs", CHECK),
        ],
        // Text in a comment or a string loads nothing, so no built target
        // reaches the file (#19984).
        ExposureClass::NoStaticPath,
    )?;
    control(
        "multi-file target root",
        &manifest(""),
        &[
            ("tests/multi/main.rs", "#[path = \"gate.rs\"]\nmod g;\n"),
            ("tests/multi/gate.rs", CHECK),
        ],
        ExposureClass::InfectionUnknown,
    )
}

#[cfg(unix)]
#[test]
fn a_symbolic_link_stays_uncredited() -> Result<(), String> {
    // The link's bytes live outside the loaded path; refuse to place by it.
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let repo = TempRepo {
        root: std::env::temp_dir().join(format!(
            "ripr-path-loader-link-19210-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        )),
    };
    let root = &repo.root;
    let make = |path: &str, text: &str| {
        let path = root.join(path);
        let parent = path.parent().ok_or_else(|| "no parent".to_string())?;
        std::fs::create_dir_all(parent).map_err(|error| format!("dir: {error}"))?;
        std::fs::write(&path, text).map_err(|error| format!("write: {error}"))
    };
    make("Cargo.toml", &manifest(""))?;
    make("src/lib.rs", OWNER)?;
    make("tests/other.rs", PATH_LOADER)?;
    make("shared/gate.rs", CHECK)?;
    make("diff.patch", DIFF)?;
    std::fs::create_dir_all(root.join("tests/sub")).map_err(|error| format!("dir: {error}"))?;
    std::os::unix::fs::symlink("../../shared/gate.rs", root.join("tests/sub/gate.rs"))
        .map_err(|error| format!("symlink: {error}"))?;
    let output = check_workspace(CheckInput {
        root: root.clone(),
        base: None,
        diff_file: Some(root.join("diff.patch")),
        mode: Mode::Ready,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })
    .map_err(|error| format!("check: {error}"))?;
    let classes: Vec<ExposureClass> = output
        .findings
        .iter()
        .filter(|finding| finding.probe.expression.contains("input >= 10"))
        .map(|finding| finding.class.clone())
        .collect();
    assert!(!classes.is_empty());
    if std::env::var("RIPR_MEASURE_19210").is_ok() {
        eprintln!("MEASURE symlink: {classes:?}");
        return Ok(());
    }
    assert!(
        classes
            .iter()
            .all(|class| *class == ExposureClass::InfectionUnknown),
        "symlink: {classes:?}"
    );
    Ok(())
}

#[test]
fn an_include_loaded_file_keeps_the_class_main_gives_it() -> Result<(), String> {
    // An `include!`d fragment's scopes are its includer's, and its assertions
    // are refused on their own account (`rust_assertion_context_unestablished`),
    // so neither reading is granted here.
    let helper = read(&[
        ("tests/other.rs", "include!(\"sub/gate.rs\");\n"),
        ("tests/sub/gate.rs", CHECK),
    ])?;
    let direct = read(&[
        ("tests/other.rs", "include!(\"sub/gate.rs\");\n"),
        ("tests/sub/gate.rs", DIRECT),
    ])?;
    if std::env::var("RIPR_MEASURE_19210").is_ok() {
        eprintln!("MEASURE include: {helper:?} {direct:?}");
        return Ok(());
    }
    assert_eq!(helper, both(ExposureClass::InfectionUnknown));
    assert_eq!(direct, both(ExposureClass::StaticUnknown));
    Ok(())
}

/// Helper bodies whose class vector must not differ between the `#[path]`
/// layout and the `mod` layout of the same source. Each row is a whole test
/// file; the changed owner is `gate`.
const PARITY_ROWS: &[(&str, &str)] = &[
    ("plain", CHECK),
    (
        "generic",
        "use pkg::gate;\nfn check<T: Into<u32>>(i: T, w: bool) {\n    assert_eq!(gate(i.into()), w);\n}\n#[test]\nfn boundary() {\n    check(10u32, true);\n    check(9u32, false);\n}\n",
    ),
    (
        "impl_trait_arg",
        "use pkg::gate;\nfn check(i: impl Into<u32>, w: bool) {\n    assert_eq!(gate(i.into()), w);\n}\n#[test]\nfn boundary() {\n    check(10u32, true);\n    check(9u32, false);\n}\n",
    ),
    (
        "closure_arg",
        "use pkg::gate;\nfn check(f: impl Fn(u32) -> bool, i: u32, w: bool) {\n    assert_eq!(f(i), w);\n}\n#[test]\nfn boundary() {\n    check(gate, 10, true);\n    check(|x| gate(x), 9, false);\n}\n",
    ),
    (
        "closure_calls_owner",
        "use pkg::gate;\nfn check(i: u32, w: bool) {\n    let f = |x: u32| gate(x);\n    assert_eq!(f(i), w);\n}\n#[test]\nfn boundary() {\n    check(10, true);\n    check(9, false);\n}\n",
    ),
    (
        "ref_args",
        "use pkg::gate;\nfn check(i: &u32, w: &bool) {\n    assert_eq!(gate(*i), *w);\n}\n#[test]\nfn boundary() {\n    check(&10, &true);\n    check(&9, &false);\n}\n",
    ),
    (
        "mut_ref_args",
        "use pkg::gate;\nfn check(i: &mut u32, w: bool) {\n    *i += 0;\n    assert_eq!(gate(*i), w);\n}\n#[test]\nfn boundary() {\n    check(&mut 10, true);\n    check(&mut 9, false);\n}\n",
    ),
    (
        "returns_value",
        "use pkg::gate;\nfn check(i: u32) -> bool {\n    gate(i)\n}\n#[test]\nfn boundary() {\n    assert_eq!(check(10), true);\n    assert_eq!(check(9), false);\n}\n",
    ),
    (
        "early_return",
        "use pkg::gate;\nfn check(i: u32, w: bool) {\n    if i == 0 {\n        return;\n    }\n    assert_eq!(gate(i), w);\n}\n#[test]\nfn boundary() {\n    check(10, true);\n    check(9, false);\n}\n",
    ),
    (
        "owner_twice",
        "use pkg::gate;\nfn check(i: u32, w: bool) {\n    assert_eq!(gate(i), w);\n    assert_eq!(gate(i), w);\n}\n#[test]\nfn boundary() {\n    check(10, true);\n    check(9, false);\n}\n",
    ),
    (
        "into_conversion",
        "use pkg::gate;\nfn check(i: u16, w: bool) {\n    assert_eq!(gate(i.into()), w);\n}\n#[test]\nfn boundary() {\n    check(10, true);\n    check(9, false);\n}\n",
    ),
    (
        "as_conversion",
        "use pkg::gate;\nfn check(i: u64, w: bool) {\n    assert_eq!(gate(i as u32), w);\n}\n#[test]\nfn boundary() {\n    check(10, true);\n    check(9, false);\n}\n",
    ),
    (
        "from_conversion",
        "use pkg::gate;\nfn check(i: u16, w: bool) {\n    assert_eq!(gate(u32::from(i)), w);\n}\n#[test]\nfn boundary() {\n    check(10, true);\n    check(9, false);\n}\n",
    ),
    (
        "nested_helper",
        "use pkg::gate;\nfn inner(i: u32, w: bool) {\n    assert_eq!(gate(i), w);\n}\nfn check(i: u32, w: bool) {\n    inner(i, w);\n}\n#[test]\nfn boundary() {\n    check(10, true);\n    check(9, false);\n}\n",
    ),
    (
        "async_helper",
        "use pkg::gate;\nasync fn check(i: u32, w: bool) {\n    assert_eq!(gate(i), w);\n}\n#[test]\nfn boundary() {\n    let _ = check(10, true);\n    let _ = check(9, false);\n}\n",
    ),
    (
        "where_clause",
        "use pkg::gate;\nfn check<T>(i: T, w: bool)\nwhere\n    T: Into<u32>,\n{\n    assert_eq!(gate(i.into()), w);\n}\n#[test]\nfn boundary() {\n    check(10u32, true);\n    check(9u32, false);\n}\n",
    ),
    (
        "const_generic",
        "use pkg::gate;\nfn check<const N: usize>(i: u32, w: bool) {\n    assert_eq!(gate(i + N as u32), w);\n}\n#[test]\nfn boundary() {\n    check::<0>(10, true);\n    check::<0>(9, false);\n}\n",
    ),
    (
        "owner_in_loop",
        "use pkg::gate;\nfn check(i: u32, w: bool) {\n    for _ in 0..1 {\n        assert_eq!(gate(i), w);\n    }\n}\n#[test]\nfn boundary() {\n    check(10, true);\n    check(9, false);\n}\n",
    ),
    (
        "owner_in_closure_assert",
        "use pkg::gate;\nfn check(i: u32, w: bool) {\n    (|| assert_eq!(gate(i), w))();\n}\n#[test]\nfn boundary() {\n    check(10, true);\n    check(9, false);\n}\n",
    ),
];

#[test]
fn a_path_loaded_helper_is_never_more_credited_than_the_mod_twin() -> Result<(), String> {
    let mut excess = Vec::new();
    for (name, source) in PARITY_ROWS {
        let declared = read(&[("tests/other.rs", "mod g;\n"), ("tests/g/mod.rs", source)])?;
        let loaded = read(&[
            ("tests/other.rs", PATH_LOADER),
            ("tests/sub/gate.rs", source),
        ])?;
        eprintln!("PARITY {name}: path {loaded:?} mod {declared:?}");
        if loaded != declared {
            excess.push(format!("{name}: path {loaded:?} vs mod {declared:?}"));
        }
    }
    assert!(excess.is_empty(), "parity breaks: {excess:#?}");
    Ok(())
}
