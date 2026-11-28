//! Public-API controls for `macro_rules!` test generators defined in
//! another file of the same crate (#6925).
//!
//! A table invoked in `tests/cases.rs` reads like the hand-written test
//! when its generator reaches the file through textual scope: a
//! `#[macro_use] mod` of the invoking file, or a parent module that defines
//! it before the `mod` declaration. A module the resolver cannot name
//! exactly adds no test.

use ripr::{CheckInput, ExposureClass, Finding, Mode, OutputFormat, ProbeFamily, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const GATE: &str = "pub fn gate(input: u32) -> bool {\n    input >= 10\n}\n";

const DIFF: &str = "diff --git a/src/lib.rs b/src/lib.rs
index 1111111..2222222 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -1,3 +1,3 @@
 pub fn gate(input: u32) -> bool {
-    input > 10
+    input >= 10
 }
";

const USE_GATE: &str = "use macro_imported_tests::gate;\n";

const TABLE: &str = "macro_rules! gate_table {\n    ($($name:ident($input:expr, $want:expr))*) => {\n        $(\n            #[test]\n            fn $name() {\n                assert_eq!(gate($input), $want);\n            }\n        )*\n    };\n}\n";

const BOUNDARY_ROWS: &str =
    "gate_table! {\n    nine_is_closed(9, false)\n    ten_is_open(10, true)\n}\n";
const FAR_ROWS: &str = "gate_table! {\n    zero(0, false)\n    far(50, true)\n}\n";

struct TempRepo {
    root: PathBuf,
}

impl TempRepo {
    fn create(files: &[(&str, String)]) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-macro-imported-tests-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        let write = |relative: &str, text: &str| -> Result<(), String> {
            let path = root.join(relative);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)
                    .map_err(|error| format!("create {} failed: {error}", parent.display()))?;
            }
            std::fs::write(&path, text)
                .map_err(|error| format!("write {} failed: {error}", path.display()))
        };
        write(
            "Cargo.toml",
            "[package]\nname = \"macro-imported-tests\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
        )?;
        write("src/lib.rs", GATE)?;
        write("diff.patch", DIFF)?;
        for (relative, text) in files {
            write(relative, text)?;
        }
        Ok(Self { root })
    }

    /// The finding for the changed `input >= 10` predicate.
    fn predicate(&self) -> Result<Finding, String> {
        let output = check_workspace(CheckInput {
            root: self.root.clone(),
            base: None,
            diff_file: Some(self.root.join("diff.patch")),
            mode: Mode::Ready,
            format: OutputFormat::Json,
            include_unchanged_tests: true,
            ..CheckInput::default()
        })?;
        let mut predicates = output.findings.into_iter().filter(|finding| {
            finding.probe.family == ProbeFamily::Predicate && finding.probe.location.line == 2
        });
        match (predicates.next(), predicates.next()) {
            (Some(finding), None) => Ok(finding),
            other => Err(format!(
                "premise: exactly one predicate finding on line 2, got {other:?}"
            )),
        }
    }
}

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn state(stage: &impl std::fmt::Debug) -> String {
    format!("{stage:?}")
}

/// `tests/cases.rs` invokes `rows`; `tests/macros.rs` defines the table.
fn layout(main: &str, macros: Option<&str>, cases: &str) -> Vec<(&'static str, String)> {
    let mut files = vec![
        ("tests/main.rs", main.to_string()),
        ("tests/cases.rs", format!("{USE_GATE}{cases}")),
    ];
    if let Some(macros) = macros {
        files.push(("tests/macros.rs", macros.to_string()));
    }
    files
}

fn related_names(finding: &Finding) -> Vec<&str> {
    let mut names: Vec<_> = finding
        .related_tests
        .iter()
        .map(|test| test.name.as_str())
        .collect();
    names.sort_unstable();
    names
}

#[test]
fn a_table_from_a_macro_use_module_reads_like_the_hand_written_test() -> Result<(), String> {
    // The generator lives in `tests/macros.rs`; the invoking file imports
    // it with `#[macro_use] mod macros;`.
    let invoked_here = TempRepo::create(&[
        (
            "tests/main.rs",
            format!("#[macro_use]\nmod macros;\n{USE_GATE}{BOUNDARY_ROWS}"),
        ),
        ("tests/macros.rs", TABLE.to_string()),
    ])?
    .predicate()?;
    assert_eq!(
        state(&invoked_here.ripr.reach.state),
        "Yes",
        "{invoked_here:?}"
    );
    assert_eq!(
        invoked_here.class,
        ExposureClass::Exposed,
        "{invoked_here:?}"
    );
    assert_eq!(
        related_names(&invoked_here),
        vec!["nine_is_closed", "ten_is_open"],
        "{invoked_here:?}"
    );

    // Rows that never reach the edge read like the same hand-written tests.
    let far = TempRepo::create(&[
        (
            "tests/main.rs",
            format!("#[macro_use]\nmod macros;\n{USE_GATE}{FAR_ROWS}"),
        ),
        ("tests/macros.rs", TABLE.to_string()),
    ])?
    .predicate()?;
    assert_eq!(state(&far.ripr.reach.state), "Yes", "{far:?}");
    assert_ne!(far.class, ExposureClass::Exposed, "{far:?}");
    Ok(())
}

#[test]
fn a_table_in_a_child_module_sees_the_macros_its_parent_defines_first() -> Result<(), String> {
    let defined_in_parent = TempRepo::create(&layout(
        &format!("{TABLE}mod cases;\n"),
        None,
        BOUNDARY_ROWS,
    ))?
    .predicate()?;
    assert_eq!(
        defined_in_parent.class,
        ExposureClass::Exposed,
        "{defined_in_parent:?}"
    );
    assert_eq!(
        related_names(&defined_in_parent),
        vec!["nine_is_closed", "ten_is_open"],
        "{defined_in_parent:?}"
    );

    // The usual layout: the parent imports the generator with
    // `#[macro_use]`, then declares the module that invokes it.
    let through_macro_use = TempRepo::create(&layout(
        "#[macro_use]\nmod macros;\nmod cases;\n",
        Some(TABLE),
        BOUNDARY_ROWS,
    ))?
    .predicate()?;
    assert_eq!(
        through_macro_use.class,
        ExposureClass::Exposed,
        "{through_macro_use:?}"
    );
    Ok(())
}

#[test]
fn a_module_the_resolver_cannot_name_exactly_adds_no_test() -> Result<(), String> {
    for (label, main, macros) in [
        // The module is declared before the macro exists: rustc rejects
        // the invocation, and no definition is in scope to credit.
        (
            "declared before the definition",
            format!("mod cases;\n{TABLE}"),
            None,
        ),
        // `mod macros;` has no `#[macro_use]`: its macros stay inside it.
        (
            "no macro_use",
            "mod macros;\nmod cases;\n".to_string(),
            Some(TABLE),
        ),
        // A `#[path]` module may be any file.
        (
            "path attribute",
            "#[macro_use]\n#[path = \"macros.rs\"]\nmod macros;\nmod cases;\n".to_string(),
            Some(TABLE),
        ),
        // `macros.rs` and `macros/mod.rs` both exist: no single file.
        (
            "two candidate files",
            "#[macro_use]\nmod macros;\nmod cases;\n".to_string(),
            Some(TABLE),
        ),
    ] {
        let mut files = layout(&main, macros, BOUNDARY_ROWS);
        if label == "two candidate files" {
            files.push(("tests/macros/mod.rs", TABLE.to_string()));
        }
        let refused = TempRepo::create(&files)?.predicate()?;
        assert!(refused.related_tests.is_empty(), "{label}: {refused:?}");
        assert_ne!(
            state(&refused.ripr.reach.state),
            "Yes",
            "{label}: {refused:?}"
        );
    }

    // Two test crates declare the same `mod cases;`: which macros the file
    // sees depends on the crate, so it inherits none.
    let mut shared = layout(&format!("{TABLE}mod cases;\n"), None, BOUNDARY_ROWS);
    shared.push(("tests/other.rs", format!("{TABLE}mod cases;\n")));
    let ambiguous = TempRepo::create(&shared)?.predicate()?;
    assert!(ambiguous.related_tests.is_empty(), "{ambiguous:?}");

    // The invoking file defines a generator of the same name as the
    // imported one: rustc picks the later definition, so neither is chosen.
    let shadowed = TempRepo::create(&layout(
        "#[macro_use]\nmod macros;\nmod cases;\n",
        Some(TABLE),
        &format!("{TABLE}{BOUNDARY_ROWS}"),
    ))?
    .predicate()?;
    assert!(shadowed.related_tests.is_empty(), "{shadowed:?}");
    Ok(())
}

#[test]
fn a_table_from_a_binary_roots_macro_use_module_reads_like_the_hand_written_test()
-> Result<(), String> {
    // #10298: `src/bin/tool.rs` is a crate root, so its `mod common;` is
    // `src/bin/common/mod.rs`, as it is for `src/bin/tool/main.rs` and
    // `src/bin/tool/common.rs`.
    let tool = format!("#[macro_use]\nmod common;\n{USE_GATE}fn main() {{}}\n{BOUNDARY_ROWS}");
    for (label, files) in [
        (
            "flat binary root",
            vec![
                ("src/bin/tool.rs", tool.clone()),
                ("src/bin/common/mod.rs", TABLE.to_string()),
            ],
        ),
        (
            "binary directory root",
            vec![
                ("src/bin/tool/main.rs", tool.clone()),
                ("src/bin/tool/common.rs", TABLE.to_string()),
            ],
        ),
    ] {
        let credited = TempRepo::create(&files)?.predicate()?;
        assert_eq!(
            credited.class,
            ExposureClass::Exposed,
            "{label}: {credited:?}"
        );
        assert_eq!(
            related_names(&credited),
            vec!["nine_is_closed", "ten_is_open"],
            "{label}: {credited:?}"
        );
    }

    // The path route: the root declares the exporting module and a child
    // that imports the generator. A `use crate::gate_table;` in the root
    // itself would clash with the export there (E0255).
    let path_tool = "mod common;\nmod cases;\nfn main() {}\n".to_string();
    let path_cases = format!("{USE_GATE}use crate::gate_table;\n{BOUNDARY_ROWS}");
    for (label, files) in [
        // No `#[macro_use]`: the generator stays inside `common`.
        (
            "no macro_use",
            vec![
                (
                    "src/bin/tool.rs",
                    format!("mod common;\n{USE_GATE}fn main() {{}}\n{BOUNDARY_ROWS}"),
                ),
                ("src/bin/common/mod.rs", TABLE.to_string()),
            ],
        ),
        // A `bin/` outside `src/` holds no crate roots of its own.
        (
            "bin outside src",
            vec![
                ("bin/tool.rs", tool.clone()),
                ("bin/common/mod.rs", TABLE.to_string()),
            ],
        ),
        // Two flat binaries that declare each other form a module cycle
        // with no crate root: the answer is unknown, not a crate root.
        (
            "cyclic flat binaries",
            vec![
                ("src/bin/tool.rs", tool.replace("mod common;", "mod common;\nmod other;")),
                ("src/bin/other.rs", "mod tool;\n".to_string()),
                ("src/bin/common/mod.rs", TABLE.to_string()),
            ],
        ),
        // The path route needs a confirmed crate root. Two other binaries
        // declare `mod tool;`, so which crate `crate::` names is ambiguous.
        (
            "ambiguous declarers",
            vec![
                ("src/bin/tool.rs", path_tool.clone()),
                ("src/bin/first.rs", "mod tool;\nfn main() {}\n".to_string()),
                ("src/bin/second.rs", "mod tool;\nfn main() {}\n".to_string()),
                ("src/bin/common/mod.rs", exported_table()),
                ("src/bin/cases/mod.rs", path_cases.clone()),
            ],
        ),
        // A `#[path]` declaration can include the file in another crate.
        (
            "attributed declarer",
            vec![
                ("src/bin/tool.rs", path_tool.clone()),
                (
                    "src/bin/other.rs",
                    "#[path = \"tool.rs\"]\nmod tool;\nfn main() {}\n".to_string(),
                ),
                ("src/bin/common/mod.rs", exported_table()),
                ("src/bin/cases/mod.rs", path_cases.clone()),
            ],
        ),
        // A `#[path]` mount under another module name also includes it.
        (
            "renamed path mount",
            vec![
                ("src/bin/tool.rs", path_tool.clone()),
                (
                    "src/bin/other.rs",
                    "#[path = \"tool.rs\"]\nmod mounted;\nfn main() {}\n".to_string(),
                ),
                ("src/bin/common/mod.rs", exported_table()),
                ("src/bin/cases/mod.rs", path_cases.clone()),
            ],
        ),
        // An escaped `#[path]` value (`\x74` is `t`) can name it too.
        (
            "escaped path mount",
            vec![
                ("src/bin/tool.rs", path_tool.clone()),
                (
                    "src/bin/other.rs",
                    "#[path = \"\\x74ool.rs\"]\nmod mounted;\nfn main() {}\n".to_string(),
                ),
                ("src/bin/common/mod.rs", exported_table()),
                ("src/bin/cases/mod.rs", path_cases.clone()),
            ],
        ),
        // A comment between `path` and `=` does not hide an escaped value.
        (
            "commented escaped path mount",
            vec![
                ("src/bin/tool.rs", path_tool.clone()),
                (
                    "src/bin/other.rs",
                    "#[path /* c */ = \"\\x74ool.rs\"]\nmod mounted;\nfn main() {}\n"
                        .to_string(),
                ),
                ("src/bin/common/mod.rs", exported_table()),
                ("src/bin/cases/mod.rs", path_cases.clone()),
            ],
        ),
        // Windows reads `\` as a separator, so this names the root too.
        (
            "backslash path mount",
            vec![
                ("src/bin/tool.rs", path_tool.clone()),
                (
                    "src/bin/other.rs",
                    "#[path = \"..\\\\bin\\\\tool.rs\"]\nmod mounted;\nfn main() {}\n"
                        .to_string(),
                ),
                ("src/bin/common/mod.rs", exported_table()),
                ("src/bin/cases/mod.rs", path_cases.clone()),
            ],
        ),
        // `autobins = false` with no `[[bin]]`: Cargo builds no binary
        // from `src/bin/tool.rs`, so its rows are no test of the gate.
        (
            "autobins disabled",
            vec![
                (
                    "Cargo.toml",
                    "[package]\nname = \"macro-imported-tests\"\nversion = \"0.0.0\"\nedition = \"2024\"\nautobins = false\n\n[workspace]\n".to_string(),
                ),
                ("src/bin/tool.rs", tool.clone()),
                ("src/bin/common/mod.rs", TABLE.to_string()),
            ],
        ),
    ] {
        let refused = TempRepo::create(&files)?.predicate()?;
        assert!(refused.related_tests.is_empty(), "{label}: {refused:?}");
        assert_ne!(
            refused.class,
            ExposureClass::Exposed,
            "{label}: {refused:?}"
        );
    }

    // A crate root's child lives beside it, not under `src/bin/tool/`
    // (rustc rejects this layout), so the module resolves to no file.
    let misplaced = TempRepo::create(&[
        ("src/bin/tool.rs", tool),
        ("src/bin/tool/common/mod.rs", TABLE.to_string()),
    ])?
    .predicate()?;
    assert!(misplaced.related_tests.is_empty(), "{misplaced:?}");
    assert_ne!(misplaced.class, ExposureClass::Exposed, "{misplaced:?}");

    // The path route needs the binary to be its own crate root, also for
    // `src/bin/build.rs`. Cargo forbids a binary named `build`, so that file
    // is a binary only through an explicit `[[bin]]` with another name.
    let builder_manifest = "[package]\nname = \"macro-imported-tests\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[[bin]]\nname = \"builder\"\npath = \"src/bin/build.rs\"\n\n[workspace]\n";
    for (root, manifest) in [
        ("src/bin/tool.rs", None),
        ("src/bin/build.rs", Some(builder_manifest)),
    ] {
        let mut files = vec![
            (root, path_tool.clone()),
            ("src/bin/common/mod.rs", exported_table()),
            ("src/bin/cases/mod.rs", path_cases.clone()),
        ];
        if let Some(manifest) = manifest {
            files.push(("Cargo.toml", manifest.to_string()));
        }
        let by_path = TempRepo::create(&files)?.predicate()?;
        assert_eq!(by_path.class, ExposureClass::Exposed, "{root}: {by_path:?}");
    }

    // A root-named file is not confirmed as a crate root when a sibling
    // declares it, plainly twice or once with `#[path]`.
    for (label, declarers) in [
        (
            "two plain declarers",
            vec![
                ("src/bin/first.rs", "mod build;\nfn main() {}\n"),
                ("src/bin/second.rs", "mod build;\nfn main() {}\n"),
            ],
        ),
        (
            "attributed declarer",
            vec![(
                "src/bin/other.rs",
                "#[path = \"build.rs\"]\nmod build;\nfn main() {}\n",
            )],
        ),
    ] {
        let mut files = vec![
            ("src/bin/build.rs", path_tool.clone()),
            ("src/bin/common/mod.rs", exported_table()),
            ("src/bin/cases/mod.rs", path_cases.clone()),
            ("Cargo.toml", builder_manifest.to_string()),
        ];
        files.extend(
            declarers
                .into_iter()
                .map(|(path, text)| (path, text.to_string())),
        );
        let refused = TempRepo::create(&files)?.predicate()?;
        assert!(refused.related_tests.is_empty(), "{label}: {refused:?}");
        assert_ne!(
            refused.class,
            ExposureClass::Exposed,
            "{label}: {refused:?}"
        );
    }
    Ok(())
}

fn exported_table() -> String {
    format!("#[macro_export]\n{TABLE}")
}

#[test]
fn an_exported_generator_named_by_path_reads_like_the_hand_written_test() -> Result<(), String> {
    // `tests/macros.rs` exports the table; `tests/cases.rs` names it with
    // `use crate::gate_table;` and no `#[macro_use]` anywhere.
    let by_path = TempRepo::create(&layout(
        "mod macros;\nmod cases;\n",
        Some(&exported_table()),
        &format!("use crate::gate_table;\n{BOUNDARY_ROWS}"),
    ))?
    .predicate()?;
    assert_eq!(by_path.class, ExposureClass::Exposed, "{by_path:?}");
    assert_eq!(
        related_names(&by_path),
        vec!["nine_is_closed", "ten_is_open"],
        "{by_path:?}"
    );

    // Without the import the name is not in scope for rustc either.
    let unimported = TempRepo::create(&layout(
        "mod macros;\nmod cases;\n",
        Some(&exported_table()),
        BOUNDARY_ROWS,
    ))?
    .predicate()?;
    assert!(unimported.related_tests.is_empty(), "{unimported:?}");
    Ok(())
}

#[test]
fn an_exported_generator_called_by_crate_path_needs_no_import() -> Result<(), String> {
    let prefixed = BOUNDARY_ROWS.replace("gate_table!", "crate::gate_table!");
    assert_ne!(prefixed, BOUNDARY_ROWS, "premise: the rows call the table");
    let by_path = TempRepo::create(&layout(
        "mod macros;\nmod cases;\n",
        Some(&exported_table()),
        &prefixed,
    ))?
    .predicate()?;
    assert_eq!(by_path.class, ExposureClass::Exposed, "{by_path:?}");
    assert_eq!(
        related_names(&by_path),
        vec!["nine_is_closed", "ten_is_open"],
        "{by_path:?}"
    );

    // A bare call with no import could be a glob or extern-crate macro.
    let bare_and_prefixed = format!("{prefixed}{BOUNDARY_ROWS}");
    let mixed = TempRepo::create(&layout(
        "mod macros;\nmod cases;\n",
        Some(&exported_table()),
        &bare_and_prefixed,
    ))?
    .predicate()?;
    assert!(mixed.related_tests.is_empty(), "{mixed:?}");
    Ok(())
}

#[test]
fn an_exported_generator_named_in_a_use_group_reads_like_the_hand_written_test()
-> Result<(), String> {
    for import in [
        "use crate::{gate_table};\n",
        "use crate::{gate_table, UNRELATED};\n",
        "use crate::{UNRELATED, gate_table,};\n",
    ] {
        let grouped = TempRepo::create(&layout(
            "mod macros;\nmod cases;\npub const UNRELATED: u8 = 0;\n",
            Some(&exported_table()),
            &format!("{import}{BOUNDARY_ROWS}"),
        ))?
        .predicate()?;
        assert_eq!(
            grouped.class,
            ExposureClass::Exposed,
            "{import}: {grouped:?}"
        );
        assert_eq!(
            related_names(&grouped),
            vec!["nine_is_closed", "ten_is_open"],
            "{import}: {grouped:?}"
        );
    }

    // A renamed, glob or nested member is not a plain import of the generator.
    for import in [
        "use crate::{gate_table as table};\n",
        "use crate::{gate_table, *};\n",
        "use crate::{unrelated_helper, nested::gate_table};\n",
    ] {
        let unresolved = TempRepo::create(&layout(
            "mod macros;\nmod cases;\n",
            Some(&exported_table()),
            &format!("{import}{BOUNDARY_ROWS}"),
        ))?
        .predicate()?;
        assert!(
            unresolved.related_tests.is_empty(),
            "{import}: {unresolved:?}"
        );
    }
    Ok(())
}

#[test]
fn an_exported_generator_that_is_not_the_only_one_adds_no_test() -> Result<(), String> {
    let invoking = format!("use crate::gate_table;\n{BOUNDARY_ROWS}");
    for (label, extra) in [
        ("second export", exported_table()),
        ("local definition of the name", TABLE.to_string()),
        (
            "export the scope cannot list",
            format!("mod inner {{\n{}}}\n", exported_table()),
        ),
    ] {
        let mut files = layout("mod macros;\nmod other;\nmod cases;\n", None, &invoking);
        files.push(("tests/macros.rs", exported_table()));
        files.push(("tests/other.rs", extra));
        let refused = TempRepo::create(&files)?.predicate()?;
        assert!(refused.related_tests.is_empty(), "{label}: {refused:?}");
    }

    // A macro that is not exported cannot be named by `crate::`.
    let private = TempRepo::create(&layout("mod macros;\nmod cases;\n", Some(TABLE), &invoking))?
        .predicate()?;
    assert!(private.related_tests.is_empty(), "{private:?}");
    Ok(())
}

#[test]
fn a_table_in_a_manifest_named_root_reads_like_the_hand_written_test() -> Result<(), String> {
    // #10298: `[[test]] path = "integration/suite.rs"` makes that file a
    // crate root, so its `mod common;` is `integration/common.rs` or
    // `integration/common/mod.rs`; a `[[bin]] path` reads the same way.
    let manifest = |section: &str, name: &str, path: &str| {
        format!(
            "[package]\nname = \"macro-imported-tests\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[[{section}]]\nname = \"{name}\"\npath = \"{path}\"\n\n[workspace]\n"
        )
    };
    let suite = manifest("test", "suite", "integration/suite.rs");
    let rows = format!("#[macro_use]\nmod common;\n{USE_GATE}{BOUNDARY_ROWS}");
    let tool_rows = format!("#[macro_use]\nmod common;\n{USE_GATE}fn main() {{}}\n{BOUNDARY_ROWS}");
    for (label, files) in [
        (
            "test target",
            vec![
                ("integration/suite.rs", rows.clone()),
                ("integration/common.rs", TABLE.to_string()),
                ("Cargo.toml", suite.clone()),
            ],
        ),
        (
            "test target, mod.rs child",
            vec![
                ("integration/suite.rs", rows.clone()),
                ("integration/common/mod.rs", TABLE.to_string()),
                ("Cargo.toml", suite.clone()),
            ],
        ),
        (
            // `engine/src/` has no manifest of its own: the root one names it.
            "test target under a nested src",
            vec![
                ("engine/src/suite.rs", rows.clone()),
                ("engine/src/common.rs", TABLE.to_string()),
                (
                    "Cargo.toml",
                    manifest("test", "suite", "engine/src/suite.rs"),
                ),
            ],
        ),
        (
            "binary target",
            vec![
                ("tools/gen.rs", tool_rows.clone()),
                ("tools/common.rs", TABLE.to_string()),
                ("Cargo.toml", manifest("bin", "gen", "tools/gen.rs")),
            ],
        ),
    ] {
        let credited = TempRepo::create(&files)?.predicate()?;
        assert_eq!(
            credited.class,
            ExposureClass::Exposed,
            "{label}: {credited:?}"
        );
        assert_eq!(
            related_names(&credited),
            vec!["nine_is_closed", "ten_is_open"],
            "{label}: {credited:?}"
        );
    }

    // The path route needs the named root to be its own crate: the export
    // in `integration/common.rs` is `crate::gate_table` there.
    let path_files = |root: &'static str, manifest: String, extra: Vec<(&'static str, String)>| {
        let mut files = vec![
            (root, "mod common;\nmod cases;\n".to_string()),
            ("integration/common.rs", exported_table()),
            (
                "integration/cases.rs",
                format!("{USE_GATE}use crate::gate_table;\n{BOUNDARY_ROWS}"),
            ),
            ("Cargo.toml", manifest),
        ];
        files.extend(extra);
        files
    };
    let main_suite = manifest("test", "suite", "integration/main.rs");
    for (root, manifest) in [
        ("integration/suite.rs", suite.clone()),
        ("integration/main.rs", main_suite.clone()),
    ] {
        let by_path = TempRepo::create(&path_files(root, manifest, Vec::new()))?.predicate()?;
        assert_eq!(by_path.class, ExposureClass::Exposed, "{root}: {by_path:?}");
    }
    // Another file declaring it as a module, also another named root, or
    // mounting it with `#[path]`, leaves its crate unknown. A named
    // `main.rs` has no module name, yet a `#[path]` can still mount it.
    let two_targets =
        format!("{suite}\n[[bin]]\nname = \"driver\"\npath = \"integration/driver.rs\"\n");
    for (label, root, manifest, extra) in [
        (
            "declared as a module",
            "integration/suite.rs",
            suite.clone(),
            ("integration/mod.rs", "mod suite;\n"),
        ),
        (
            "declared by another named root",
            "integration/suite.rs",
            two_targets.clone(),
            ("integration/driver.rs", "mod suite;\nfn main() {}\n"),
        ),
        (
            "mounted by path",
            "integration/suite.rs",
            suite.clone(),
            (
                "tests/other.rs",
                "#[path = \"../integration/suite.rs\"]\nmod mounted;\n",
            ),
        ),
        (
            "mounted by a raw path",
            "integration/suite.rs",
            suite.clone(),
            (
                "tests/other.rs",
                "#[r#path = \"../integration/suite.rs\"]\nmod mounted;\n",
            ),
        ),
        (
            "named main.rs mounted by path",
            "integration/main.rs",
            main_suite.clone(),
            (
                "tests/other.rs",
                "#[path = \"../integration/main.rs\"]\nmod mounted;\n",
            ),
        ),
    ] {
        let refused = TempRepo::create(&path_files(
            root,
            manifest,
            vec![(extra.0, extra.1.to_string())],
        ))?
        .predicate()?;
        assert!(refused.related_tests.is_empty(), "{label}: {refused:?}");
        assert_ne!(
            refused.class,
            ExposureClass::Exposed,
            "{label}: {refused:?}"
        );
    }

    // A named root beside the package's build script reads its children
    // there, unless `build.rs` declares it as a module of its own.
    let beside_build = |build: Option<&str>| {
        let mut files = vec![
            ("suite.rs", "mod common;\nmod cases;\n".to_string()),
            ("common.rs", exported_table()),
            (
                "cases.rs",
                format!("{USE_GATE}use crate::gate_table;\n{BOUNDARY_ROWS}"),
            ),
            ("Cargo.toml", manifest("test", "suite", "suite.rs")),
        ];
        files.extend(build.map(|source| ("build.rs", source.to_string())));
        files
    };
    let credited = TempRepo::create(&beside_build(Some("fn main() {}\n")))?.predicate()?;
    assert_eq!(credited.class, ExposureClass::Exposed, "{credited:?}");
    let refused =
        TempRepo::create(&beside_build(Some("mod suite;\nfn main() {}\n")))?.predicate()?;
    assert!(refused.related_tests.is_empty(), "{refused:?}");
    assert_ne!(refused.class, ExposureClass::Exposed, "{refused:?}");

    // Refused: no manifest entry names the file, or the manifest names
    // another file.
    for (label, files) in [
        (
            "no manifest entry",
            vec![
                ("integration/suite.rs", rows.clone()),
                ("integration/common.rs", TABLE.to_string()),
            ],
        ),
        (
            "manifest names another file",
            vec![
                ("integration/suite.rs", rows.clone()),
                ("integration/common.rs", TABLE.to_string()),
                (
                    "Cargo.toml",
                    manifest("test", "other", "integration/other.rs"),
                ),
                ("integration/other.rs", String::new()),
            ],
        ),
    ] {
        let refused = TempRepo::create(&files)?.predicate()?;
        assert!(refused.related_tests.is_empty(), "{label}: {refused:?}");
        assert_ne!(
            refused.class,
            ExposureClass::Exposed,
            "{label}: {refused:?}"
        );
    }
    Ok(())
}
