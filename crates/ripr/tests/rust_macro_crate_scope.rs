//! #10191: opaque macro arguments must respect established Cargo crate boundaries.
use ripr::{CheckInput, Mode, OutputFormat, check_workspace, render_check};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const LIB: &str = "pub fn answer() -> u8 {\n    7\n}\n";
const TEST: &str = "use demo::answer;\n#[test]\nfn pins() { assert_eq!(answer(), 7); }\n";
const FUZZ: &str = "#![no_main]\nuse libfuzzer_sys::fuzz_target;\nfuzz_target!(|bytes: &[u8]| { assert_eq!(bytes, bytes); });\n";
const BIN: &str = "[package]\nname = 'demo-fuzz'\nversion = '0.0.0'\n[workspace]\n[[bin]]\nname = 'parse_version'\npath = 'parse_version.rs'\ntest = false\n";

struct Subject(PathBuf);

impl Subject {
    fn new(files: &[(&str, &str)]) -> Result<Self, String> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "ripr-macro-crate-scope-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&path).map_err(|e| e.to_string())?;
        let subject = Self(path);
        for (name, source) in [
            ("Cargo.toml", "[package]\nname = 'demo'\nversion = '0.0.0'\nedition = '2024'\n"),
            ("src/lib.rs", LIB),
            ("tests/pin.rs", TEST),
            ("diff.patch", "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,3 +1,3 @@\n pub fn answer() -> u8 {\n-    6\n+    7\n }\n"),
        ].into_iter().chain(files.iter().copied()) {
            let target = subject.0.join(name);
            if let Some(parent) = target.parent() {
                std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
            std::fs::write(target, source).map_err(|e| e.to_string())?;
        }
        Ok(subject)
    }

    fn finding_for(&self, family: &str, expression: &str) -> Result<serde_json::Value, String> {
        let report = check_workspace(CheckInput {
            root: self.0.clone(),
            diff_file: Some(self.0.join("diff.patch")),
            mode: Mode::Ready,
            format: OutputFormat::Json,
            include_unchanged_tests: true,
            ..CheckInput::default()
        })?;
        let json: serde_json::Value =
            serde_json::from_str(&render_check(&report, &OutputFormat::Json)?)
                .map_err(|e| e.to_string())?;
        let subjects = json["findings"]
            .as_array()
            .ok_or("missing findings")?
            .iter()
            .filter(|finding| {
                finding["probe"]["family"] == family && finding["probe"]["expression"] == expression
            })
            .cloned()
            .collect::<Vec<_>>();
        assert_eq!(subjects.len(), 1, "exactly one {family} subject: {json}");
        Ok(subjects[0].clone())
    }

    fn finding(&self) -> Result<serde_json::Value, String> {
        self.finding_for("return_value", "7")
    }
}

fn field_subject(prefix: &str, assertion: &str, extra: &[(&str, &str)]) -> Result<Subject, String> {
    let tests =
        format!("{prefix}\nuse demo::{{value, Value}};\n#[test]\nfn pins() {{ {assertion} }}\n");
    let mut files = vec![
        (
            "src/lib.rs",
            "#[derive(Debug, PartialEq, Eq)]\npub struct Value { pub minor: u32 }\npub fn value() -> Value {\n    Value {\n        minor: 8,\n    }\n}\n",
        ),
        ("tests/pin.rs", tests.as_str()),
        (
            "diff.patch",
            "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -3,5 +3,5 @@\n pub fn value() -> Value {\n     Value {\n-        minor: 7,\n+        minor: 8,\n     }\n }\n",
        ),
        ("fuzz/Cargo.toml", BIN),
        ("fuzz/parse_version.rs", FUZZ),
    ];
    files.extend_from_slice(extra);
    Subject::new(&files)
}

#[test]
fn unrelated_fuzz_binary_keeps_whole_value_and_field_assertion_credit() -> Result<(), String> {
    for operands in ["value(), Value { minor: 8 }", "value().minor, 8"] {
        for (prefix, name) in [
            ("", "assert_eq"),
            ("", "std::assert_eq"),
            (
                "macro_rules! assert_eq { ($($t:tt)*) => {} }",
                "std::assert_eq",
            ),
        ] {
            let assertion = format!("{name}!({operands});");
            let finding = field_subject(prefix, &assertion, &[])?
                .finding_for("field_construction", "minor: 8")?;
            assert_eq!(finding["classification"], "exposed", "{finding}");
            assert_eq!(finding["ripr"]["observe"]["state"], "yes");
            assert_eq!(finding["ripr"]["discriminate"]["state"], "yes");
        }
    }
    Ok(())
}

#[test]
fn field_glob_without_macro_use_keeps_credit() -> Result<(), String> {
    let extra = [
        (
            "Cargo.toml",
            "[package]\nname='demo'\nversion='0.0.0'\nedition='2024'\n[dev-dependencies]\nother={path='target/other'}\n",
        ),
        (
            "target/other/Cargo.toml",
            "[package]\nname='other'\nversion='0.0.0'\n",
        ),
        (
            "target/other/src/lib.rs",
            "pub mod empty {}\n#[macro_export]\nmacro_rules! assert_eq { ($($t:tt)*) => {} }\n",
        ),
    ];
    for (prefix, name) in [("use other::empty::*;", "assert_eq")] {
        for operands in ["value(), Value { minor: 8 }", "value().minor, 8"] {
            let assertion = format!("{name}!({operands});");
            let finding = field_subject(prefix, &assertion, &extra)?
                .finding_for("field_construction", "minor: 8")?;
            assert_eq!(finding["classification"], "exposed", "{finding}");
            assert_eq!(finding["ripr"]["observe"]["state"], "yes", "{finding}");
            assert_eq!(finding["ripr"]["discriminate"]["state"], "yes", "{finding}");
        }
    }
    Ok(())
}

const FIELD_EXPORT_FILES: &[(&str, &str)] = &[
    (
        "Cargo.toml",
        "[package]\nname='demo'\nversion='0.0.0'\nedition='2024'\n[dev-dependencies]\nother={path='target/other'}\n",
    ),
    (
        "target/other/Cargo.toml",
        "[package]\nname='other'\nversion='0.0.0'\n",
    ),
    (
        "target/other/src/lib.rs",
        "pub mod empty {}\n#[macro_export]\nmacro_rules! assert_eq { ($($t:tt)*) => {} }\n#[macro_export]\nmacro_rules! unrelated { () => {} }\n",
    ),
];

fn assert_assertion_refusal_miss(test: &serde_json::Value) -> Result<(), String> {
    let miss = test["miss"].as_str().ok_or("missing miss")?;
    assert!(
        matches!(
            miss,
            "assertion_not_credited" | "assertion_inert" | "assertion_admission_unproven"
        ),
        "{test}"
    );
    Ok(())
}

fn assert_field_macro_refused(finding: &serde_json::Value, site: &str) -> Result<(), String> {
    assert_ne!(finding["classification"], "exposed", "{finding}");
    assert_ne!(finding["ripr"]["observe"]["state"], "yes", "{finding}");
    assert_ne!(finding["ripr"]["discriminate"]["state"], "yes", "{finding}");
    let tests = finding["related_tests"].as_array().ok_or("missing tests")?;
    assert_eq!(tests.len(), 1, "{finding}");
    assert_eq!(tests[0]["oracle_strength"], "none", "{finding}");
    assert_eq!(tests[0]["oracle_kind"], "unknown", "{finding}");
    assert_assertion_refusal_miss(&tests[0])?;
    assert!(
        finding["evidence"]
            .as_array()
            .ok_or("missing evidence")?
            .iter()
            .any(|note| note.as_str().is_some_and(|text| {
                text.contains("assertion not credited")
                    && text.contains("assert_eq!")
                    && text.contains(site)
            })),
        "{finding}"
    );
    Ok(())
}

#[test]
fn field_macro_use_of_a_literal_export_refuses_credit_in_either_order() -> Result<(), String> {
    for prefix in [
        "#[macro_use] extern crate other;",
        "use other::empty::*; #[macro_use] extern crate other;",
        "#[macro_use] extern crate other; use other::empty::*;",
    ] {
        for operands in ["value(), Value { minor: 8 }", "value().minor, 8"] {
            let assertion = format!("assert_eq!({operands});");
            let finding = field_subject(prefix, &assertion, FIELD_EXPORT_FILES)?
                .finding_for("field_construction", "minor: 8")?;
            assert_field_macro_refused(&finding, "extern crate other;")?;
        }
    }
    Ok(())
}

#[test]
fn field_macro_use_export_respects_raw_renamed_and_library_identities() -> Result<(), String> {
    for (dependency, library, prefix) in [
        (
            "other={path='target/other'}",
            "",
            "#[macro_use(r#assert_eq)] extern crate r#other as renamed;",
        ),
        (
            "renamed={package='other',path='target/other'}",
            "",
            "#[macro_use] extern crate renamed as local_alias;",
        ),
        (
            "other={path='target/other'}",
            "[lib]\nname='exported_macros'\npath='lib/macros.rs'\n",
            "#[macro_use(assert_eq, unrelated)] extern crate exported_macros;",
        ),
    ] {
        let manifest = format!(
            "[package]\nname='demo'\nversion='0.0.0'\nedition='2024'\n[dev-dependencies]\n{dependency}\n"
        );
        let exporter = format!("[package]\nname='other'\nversion='0.0.0'\n{library}");
        let mut extra = FIELD_EXPORT_FILES.to_vec();
        extra.extend([
            ("Cargo.toml", manifest.as_str()),
            ("target/other/Cargo.toml", exporter.as_str()),
            ("target/other/lib/macros.rs", FIELD_EXPORT_FILES[2].1),
        ]);
        for operands in ["value(), Value { minor: 8 }", "value().minor, 8"] {
            let assertion = format!("assert_eq!({operands});");
            let finding = field_subject(prefix, &assertion, &extra)?
                .finding_for("field_construction", "minor: 8")?;
            assert_field_macro_refused(&finding, "#[macro_use]")?;
        }
    }
    Ok(())
}

#[test]
fn field_macro_use_selected_other_name_keeps_the_standard_assertion() -> Result<(), String> {
    for prefix in [
        "#[macro_use(unrelated)] extern crate other;",
        "#[macro_use(unrelated,)] extern crate other as renamed;",
    ] {
        for operands in ["value(), Value { minor: 8 }", "value().minor, 8"] {
            let assertion = format!("assert_eq!({operands});");
            let finding = field_subject(prefix, &assertion, FIELD_EXPORT_FILES)?
                .finding_for("field_construction", "minor: 8")?;
            assert_eq!(finding["classification"], "exposed", "{finding}");
            assert_eq!(finding["ripr"]["observe"]["state"], "yes", "{finding}");
            assert_eq!(finding["ripr"]["discriminate"]["state"], "yes", "{finding}");
        }
    }
    Ok(())
}

#[test]
fn field_macro_use_witness_refreshes_after_only_auxiliary_inputs_change() -> Result<(), String> {
    let mut extra = FIELD_EXPORT_FILES.to_vec();
    extra.extend([
        ("target/other/src/lib.rs", "pub mod empty {}\n"),
        ("target/harmless/Cargo.toml", FIELD_EXPORT_FILES[1].1),
        ("target/harmless/src/lib.rs", "pub mod empty {}\n"),
    ]);
    let subject = field_subject(
        "#[macro_use] extern crate other;",
        "assert_eq!(value().minor, 8);",
        &extra,
    )?;
    let owner = std::fs::read(subject.0.join("src/lib.rs")).map_err(|error| error.to_string())?;
    let tests = std::fs::read(subject.0.join("tests/pin.rs")).map_err(|error| error.to_string())?;
    let initial = subject.finding_for("field_construction", "minor: 8")?;
    assert_eq!(initial["classification"], "exposed", "{initial}");
    let renamed = FIELD_EXPORT_FILES[0]
        .1
        .replace("target/other", "target/harmless");
    for (source, manifest, refused) in [
        (FIELD_EXPORT_FILES[2].1, FIELD_EXPORT_FILES[0].1, true),
        (FIELD_EXPORT_FILES[2].1, renamed.as_str(), false),
        (FIELD_EXPORT_FILES[2].1, FIELD_EXPORT_FILES[0].1, true),
        ("pub mod empty {}\n", FIELD_EXPORT_FILES[0].1, false),
    ] {
        std::fs::write(subject.0.join("target/other/src/lib.rs"), source)
            .map_err(|error| error.to_string())?;
        std::fs::write(subject.0.join("Cargo.toml"), manifest)
            .map_err(|error| error.to_string())?;
        let finding = subject.finding_for("field_construction", "minor: 8")?;
        if refused {
            assert_field_macro_refused(&finding, "extern crate other;")?;
        } else {
            assert_eq!(finding["classification"], "exposed", "{finding}");
            assert_eq!(finding["ripr"]["observe"]["state"], "yes", "{finding}");
            assert_eq!(finding["ripr"]["discriminate"]["state"], "yes", "{finding}");
        }
        assert_eq!(
            std::fs::read(subject.0.join("src/lib.rs")).map_err(|e| e.to_string())?,
            owner
        );
        assert_eq!(
            std::fs::read(subject.0.join("tests/pin.rs")).map_err(|e| e.to_string())?,
            tests
        );
    }
    Ok(())
}

#[test]
fn field_retained_opaque_blocker_is_not_masked_by_an_earlier_glob() -> Result<(), String> {
    // The conditional export is outside #11810's plain-export witness. Rust
    // still imports this no-op assertion, so the independently retained opaque
    // argument site must refuse it. This cannot pass solely on the new witness.
    let exporter = "pub mod empty {}\n#[cfg(all())]\n#[macro_export]\nmacro_rules! assert_eq { ($($t:tt)*) => {} }\n#[macro_export]\nmacro_rules! emit { ($name:ident) => { const _: () = (); }; }\n";
    let mut extra = FIELD_EXPORT_FILES.to_vec();
    extra.push(("target/other/src/lib.rs", exporter));
    for operands in ["value(), Value { minor: 8 }", "value().minor, 8"] {
        let assertion = format!("assert_eq!({operands});");
        let finding = field_subject(
            "use other::empty::*; #[macro_use] extern crate other; other::emit!(assert_eq);",
            &assertion,
            &extra,
        )?
        .finding_for("field_construction", "minor: 8")?;
        assert_field_macro_refused(&finding, "other::emit!")?;
    }
    Ok(())
}

#[test]
fn field_assertion_rebindings_refuse_credit_and_disclose_the_site() -> Result<(), String> {
    for (prefix, extra) in [
        ("macro_rules! assert_eq { ($($t:tt)*) => {} }", vec![]),
        (
            "use other::assert_eq;",
            vec![
                (
                    "Cargo.toml",
                    "[package]\nname='demo'\nversion='0.0.0'\n[dev-dependencies]\nother={path='other'}\n",
                ),
                (
                    "other/Cargo.toml",
                    "[package]\nname='other'\nversion='0.0.0'\n",
                ),
                (
                    "other/src/lib.rs",
                    "#[macro_export]\nmacro_rules! assert_eq { ($($t:tt)*) => {} }\n",
                ),
            ],
        ),
    ] {
        for operands in ["value(), Value { minor: 8 }", "value().minor, 8"] {
            let assertion = format!("assert_eq!({operands});");
            let finding = field_subject(prefix, &assertion, &extra)?
                .finding_for("field_construction", "minor: 8")?;
            assert_ne!(finding["classification"], "exposed", "{finding}");
            assert_ne!(finding["ripr"]["observe"]["state"], "yes", "{finding}");
            assert_ne!(finding["ripr"]["discriminate"]["state"], "yes", "{finding}");
            let tests = finding["related_tests"].as_array().ok_or("missing tests")?;
            assert_eq!(tests.len(), 1, "{finding}");
            assert_eq!(tests[0]["oracle_strength"], "none", "{finding}");
            assert_eq!(tests[0]["oracle_kind"], "unknown", "{finding}");
            assert_assertion_refusal_miss(&tests[0])?;
            assert!(
                finding["evidence"]
                    .as_array()
                    .ok_or("missing evidence")?
                    .iter()
                    .any(|note| note.as_str().is_some_and(
                        |text| text.contains("assertion not credited")
                            && text.contains("assert_eq!")
                            // The disclosure renders the site path with the
                            // host separator; the pinned file is the same.
                            && (text.contains("tests/pin.rs")
                                || text.contains("tests\\pin.rs"))
                    )),
                "{finding}"
            );
        }
    }
    Ok(())
}

impl Drop for Subject {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn unrelated_fuzz_binary_keeps_bare_and_standard_assertion_credit() -> Result<(), String> {
    for (manifest_file, source_file, manifest) in [
        ("fuzz/Cargo.toml", "fuzz/parse_version.rs", BIN),
        ("fuzz/Cargo.toml", "fuzz/src/main.rs", BIN),
        (
            "Cargo.toml",
            "tools/smoke.rs",
            "[package]\nname='demo'\nversion='0.0.0'\n[[bin]]\nname='smoke'\npath='tools/smoke.rs'\n",
        ),
    ] {
        for assertion in ["assert_eq!", "std::assert_eq!"] {
            let tests = TEST.replace("assert_eq!", assertion);
            let subject = Subject::new(&[
                ("tests/pin.rs", &tests),
                (manifest_file, manifest),
                (source_file, FUZZ),
            ])?;
            let finding = subject.finding()?;
            assert_eq!(
                finding["classification"], "exposed",
                "{assertion}: {finding}"
            );
            assert_eq!(finding["ripr"]["observe"]["state"], "yes");
            assert_eq!(finding["ripr"]["discriminate"]["state"], "yes");
            assert!(!finding.to_string().contains("may define it"));
        }
    }
    Ok(())
}

#[test]
fn visible_macro_rebindings_and_unknown_placement_still_refuse_credit() -> Result<(), String> {
    let shadow = format!("macro_rules! assert_eq {{ ($($t:tt)*) => {{}} }}\n{TEST}");
    let opaque = format!("emit!(assert_eq);\n{TEST}");
    let imported = format!("use other::assert_eq;\n{TEST}");
    let shared = format!("#[path = \"../fuzz/parse_version.rs\"] mod fuzz;\n{TEST}");
    for (label, files) in [
        ("real local shadow", vec![("tests/pin.rs", shadow.as_str())]),
        (
            "imported assertion",
            vec![
                ("tests/pin.rs", imported.as_str()),
                (
                    "Cargo.toml",
                    "[package]\nname='demo'\nversion='0.0.0'\n[dev-dependencies]\nother={path='other'}\n",
                ),
                (
                    "other/Cargo.toml",
                    "[package]\nname='other'\nversion='0.0.0'\n",
                ),
                (
                    "other/src/lib.rs",
                    "#[macro_export]\nmacro_rules! assert_eq { ($($t:tt)*) => {} }\n",
                ),
            ],
        ),
        (
            "shared fuzz source",
            vec![
                ("tests/pin.rs", shared.as_str()),
                ("fuzz/Cargo.toml", BIN),
                ("fuzz/parse_version.rs", FUZZ),
            ],
        ),
    ] {
        let finding = Subject::new(&files)?.finding()?;
        assert_ne!(finding["classification"], "exposed", "{label}: {finding}");
        if label == "real local shadow" {
            assert_eq!(finding["classification"], "reachable_unrevealed");
        }
    }
    // rustc refuses the bare call beside such an expansion (E0659, #23459).
    let finding = Subject::new(&[("tests/pin.rs", opaque.as_str())])?.finding()?;
    assert_eq!(finding["classification"], "exposed", "{finding}");
    Ok(())
}

/// #22563: an expansion can only rebind `assert_eq!` for tests compiled inside
/// it (E0659), so an integration test Cargo discovers keeps its credit beside
/// a macro in any other file, whatever crate that file belongs to.
#[test]
fn discovered_integration_test_keeps_credit_beside_another_files_expansion() -> Result<(), String> {
    const PACKAGE: &str = "[package]\nname = 'demo'\nversion = '0.0.0'\nedition = '2024'\n";
    const WRAPPER: &str = "macro_rules! if_wasm {\n    ($($item:item)*) => {$(\n        #[cfg(target_arch = \"wasm32\")]\n        $item\n    )*}\n}\nmod into_url;\n";
    const CALL: &str = "#[cfg(test)]\nmod tests {\n    if_wasm! {\n        #[test]\n        fn w() { assert_eq!(1, 1); }\n    }\n}\n";
    let sibling = [
        (
            "sibling/Cargo.toml",
            "[package]\nname = 'sibling'\nversion = '0.0.0'\nedition = '2024'\n",
        ),
        ("sibling/src/lib.rs", WRAPPER),
        ("sibling/src/into_url.rs", CALL),
    ];
    let workspace = format!("{PACKAGE}[workspace]\nmembers = ['sibling']\n");
    let library = "[package]\nname='demo-fuzz'\nversion='0.0.0'\n[workspace]\n[lib]\npath='parse_version.rs'\n";
    let both = format!("{BIN}[lib]\npath='parse_version.rs'\n");
    let switched_off = format!("{workspace}[[test]]\nname = 'pin'\ntest = false\n");
    let undiscovered = workspace.replace(
        "edition = '2024'\n",
        "edition = '2024'\nautotests = false\n",
    );
    let include = format!("include!(concat!(env!(\"OUT_DIR\"), \"/macros.rs\"));\n{TEST}");
    let own_file =
        format!("macro_rules! wrap {{ ($($t:tt)*) => {{ $($t)* }} }}\nwrap! {{\n{TEST}}}\n");
    let mut nested = vec![
        ("Cargo.toml", workspace.as_str()),
        ("tests/pin.rs", ""),
        ("tests/config/main.rs", "mod file;\n"),
        ("tests/config/file.rs", TEST),
    ];
    nested.extend(sibling);
    let sibling_with = |manifest| {
        let mut files = vec![("Cargo.toml", manifest)];
        files.extend(sibling);
        files
    };
    for (label, files, credited) in [
        ("sibling crate", sibling_with(workspace.as_str()), true),
        ("multi-file test target", nested, true),
        (
            "unplaced source",
            vec![("fuzz/parse_version.rs", FUZZ)],
            true,
        ),
        // An unread `include!` beside the test cannot replace the prelude
        // macro either: the bare call would be ambiguous (#16197).
        (
            "unread include in the test's file",
            vec![
                ("tests/pin.rs", include.as_str()),
                ("fuzz/Cargo.toml", BIN),
                ("fuzz/parse_version.rs", FUZZ),
            ],
            true,
        ),
        (
            "library nothing depends on",
            vec![
                ("fuzz/Cargo.toml", library),
                ("fuzz/parse_version.rs", FUZZ),
            ],
            true,
        ),
        (
            "one file is both library and binary",
            vec![
                ("fuzz/Cargo.toml", both.as_str()),
                ("fuzz/parse_version.rs", FUZZ),
            ],
            true,
        ),
        (
            "test target switched off",
            sibling_with(switched_off.as_str()),
            false,
        ),
        (
            "test target not discovered",
            sibling_with(undiscovered.as_str()),
            false,
        ),
        (
            "the macro call holds the test",
            vec![("tests/pin.rs", own_file.as_str())],
            false,
        ),
    ] {
        let finding = Subject::new(&files)?.finding()?;
        assert_eq!(
            finding["classification"] == "exposed",
            credited,
            "{label}: {finding}"
        );
    }
    Ok(())
}

/// Control for the rule above: a macro another crate exports from an
/// expansion does replace the prelude's when the test crate takes all of that
/// crate's macros, and rustc reports no ambiguity.
#[test]
fn integration_test_that_takes_the_holding_crates_macros_loses_credit() -> Result<(), String> {
    let manifest = "[package]\nname = 'demo'\nversion = '0.0.0'\nedition = '2024'\n[dev-dependencies]\nshadow = { path = 'shadow' }\n";
    let pin = format!("#[macro_use]\nextern crate shadow;\n{TEST}");
    let finding = Subject::new(&[
        ("Cargo.toml", manifest),
        (
            "shadow/Cargo.toml",
            "[package]\nname = 'shadow'\nversion = '0.0.0'\nedition = '2024'\n[workspace]\n",
        ),
        ("shadow/src/lib.rs", "mod define;\n"),
        ("shadow/src/define.rs", "emit!(assert_eq);\n"),
        ("tests/pin.rs", &pin),
    ])?
    .finding()?;
    assert_ne!(finding["classification"], "exposed", "{finding}");
    Ok(())
}

const SHADOW_FUZZ: &str = "macro_rules! assert_eq { ($($t:tt)*) => {} }\nfuzz_target!(|bytes: &[u8]| { let _ = bytes; });\n";

#[test]
fn dotted_binary_path_still_contains_an_unrelated_fuzz_binary() -> Result<(), String> {
    let manifest = BIN.replace("path = 'parse_version.rs'", "path = './parse_version.rs'");
    let finding = Subject::new(&[
        ("fuzz/Cargo.toml", manifest.as_str()),
        ("fuzz/parse_version.rs", SHADOW_FUZZ),
    ])?
    .finding()?;
    assert_eq!(finding["classification"], "exposed", "{finding}");
    Ok(())
}

#[test]
fn test_that_composes_the_shadowing_binary_loses_credit() -> Result<(), String> {
    let composing = "#[macro_use]\n#[path = \"../fuzz/parse_version.rs\"]\nmod fuzz;\nuse demo::answer;\n#[test]\nfn pins() { assert_eq!(answer(), 7); }\n";
    let finding = Subject::new(&[
        ("tests/pin.rs", composing),
        ("fuzz/Cargo.toml", BIN),
        ("fuzz/parse_version.rs", SHADOW_FUZZ),
    ])?
    .finding()?;
    assert_ne!(finding["classification"], "exposed", "{finding}");
    Ok(())
}

#[test]
fn nested_package_test_that_composes_the_shadowing_binary_loses_credit() -> Result<(), String> {
    let nested_manifest = "[package]\nname = 'nested'\nversion = '0.0.0'\nedition = '2024'\n[dependencies]\ndemo = { path = '..' }\n[workspace]\n";
    let composing = "#[macro_use]\n#[path = \"../../fuzz/parse_version.rs\"]\nmod shadow;\nuse demo::answer;\n#[test]\nfn pins() { assert_eq!(answer(), 7); }\n";
    let nested = |root_test: &'static str| {
        Subject::new(&[
            ("tests/pin.rs", root_test),
            ("nested/Cargo.toml", nested_manifest),
            ("nested/src/lib.rs", "pub fn unrelated() {}\n"),
            ("nested/tests/pin.rs", composing),
            ("fuzz/Cargo.toml", BIN),
            ("fuzz/parse_version.rs", SHADOW_FUZZ),
        ])?
        .finding()
    };
    // The nested test that mounts the shadowing source is the only witness:
    // its own assertion loses credit.
    let finding = nested("")?;
    assert_ne!(finding["classification"], "exposed", "{finding}");
    // #17106: the mount stays in the nested test crate, which nothing can
    // depend on, so `demo`'s own integration test keeps its credit.
    let finding = nested(TEST)?;
    assert_eq!(finding["classification"], "exposed", "{finding}");
    Ok(())
}

#[test]
fn test_file_a_sibling_library_mounts_keeps_its_exported_shadow() -> Result<(), String> {
    // #17106 review: Cargo lets `bridge` name demo's `tests/shadow.rs` as its
    // `[lib] path`, so the file is both an autodiscovered integration test and
    // a library that can export macros. `bridge` is a path dependency outside
    // any shared workspace (with and without its own `[workspace]` table).
    let manifest = "[package]\nname = 'demo'\nversion = '0.0.0'\nedition = '2024'\n[dev-dependencies]\nbridge = { path = 'bridge' }\n";
    let bridge = "[package]\nname = 'bridge'\nversion = '0.0.0'\nedition = '2024'\n[lib]\npath = '../tests/shadow.rs'\n";
    let shadow =
        |name: &str| format!("#[macro_export]\nmacro_rules! {name} {{ ($($t:tt)*) => {{}} }}\n");
    let pin = |import: &str, assertion: &str| {
        format!(
            "{import}\nuse demo::answer;\n#[test]\nfn pins() {{ {assertion}!(answer(), 7); }}\n"
        )
    };
    let check = |bridge: &str, shadow: &str, pin: &str| {
        Subject::new(&[
            ("Cargo.toml", manifest),
            ("bridge/Cargo.toml", bridge),
            ("tests/shadow.rs", shadow),
            ("tests/pin.rs", pin),
        ])?
        .finding()
    };
    // `use bridge::*;` against an exported `assert_eq!` is a spelling rustc
    // rejects (E0659: ambiguous with the prelude macro), so it shadows
    // nothing. This row pins ripr's reading of that spelling: a test that
    // cannot build cannot discriminate, so it stays `reachable_unrevealed`.
    // It is the row the library-root veto alone decides; without the veto it
    // reads `exposed`.
    let glob = pin("use bridge::*;", "assert_eq");
    for bridge in [bridge.to_owned(), format!("{bridge}[workspace]\n")] {
        let finding = check(&bridge, &shadow("assert_eq"), &glob)?;
        assert_eq!(
            finding["classification"], "reachable_unrevealed",
            "{finding}"
        );
    }
    // Spellings that compile and do mask the assertion must stay uncredited.
    // Other routes refuse them too, so these rows guard the outcome, not the
    // veto.
    for (export, pin) in [
        ("assert_eq", pin("use bridge::assert_eq;", "assert_eq")),
        (
            "assert_eq",
            pin("#[macro_use]\nextern crate bridge;", "assert_eq"),
        ),
        ("assert_matches", pin("use bridge::*;", "assert_matches")),
    ] {
        let finding = check(bridge, &shadow(export), &pin)?;
        assert_ne!(finding["classification"], "exposed", "{pin}: {finding}");
    }
    // Without `bridge`, `tests/shadow.rs` is a separate test crate that
    // nothing can depend on, so demo's own test keeps its credit.
    let finding = Subject::new(&[("tests/shadow.rs", shadow("assert_eq").as_str())])?.finding()?;
    assert_eq!(finding["classification"], "exposed", "{finding}");
    Ok(())
}

/// #17451: ripgrep's `HomebrewFormula -> pkg/brew` link holds no manifest
/// and no Rust file, so the manifest inventory stays closed and the fuzz
/// binary's macro sites stay confined to the binary. #20685: so does a
/// `LICENSE` file link. A link that reaches a Rust file, leaves the root, or
/// is a file link named like a manifest or Rust source at either end keeps
/// the inventory open, and the conservative workspace-wide refusal with it.
/// The test target is declared with `autotests` off: a test Cargo discovers is
/// credited whichever crate holds the opaque argument (#22563).
#[cfg(unix)]
#[test]
fn only_an_inert_in_root_symlink_keeps_the_fuzz_binary_confined() -> Result<(), String> {
    const DECLARED: &str = "[package]\nname = 'demo'\nversion = '0.0.0'\nedition = '2024'\nautotests = false\n[[test]]\nname = 'pin'\npath = 'tests/pin.rs'\n";
    let outside = std::env::temp_dir().join(format!(
        "ripr-macro-crate-scope-outside-{}",
        std::process::id()
    ));
    std::fs::create_dir_all(&outside).map_err(|e| e.to_string())?;
    std::fs::write(outside.join("NOTICE"), "notice\n").map_err(|e| e.to_string())?;
    for (link, target, exposed) in [
        ("HomebrewFormula", PathBuf::from("pkg/brew"), true),
        ("fuzz-alias", PathBuf::from("fuzz"), false),
        ("outside", outside.clone(), false),
        // A file link's own name decides what Cargo reads through it.
        ("fuzz/extra.rs", PathBuf::from("../pkg/brew/rg.rb"), false),
        ("pkg/Cargo.toml", PathBuf::from("brew/rg.rb"), false),
        ("pkg/cargo.TOML", PathBuf::from("brew/rg.rb"), false),
        // A manifest or Rust source under another name is still one.
        ("pkg/manifest", PathBuf::from("../fuzz/Cargo.toml"), false),
        (
            "pkg/source.txt",
            PathBuf::from("../fuzz/parse_version.rs"),
            false,
        ),
        ("pkg/notice", outside.join("NOTICE"), false),
        ("fuzz/LICENSE-MIT", PathBuf::from("../pkg/brew/rg.rb"), true),
    ] {
        let subject = Subject::new(&[
            ("Cargo.toml", DECLARED),
            ("fuzz/Cargo.toml", BIN),
            ("fuzz/parse_version.rs", FUZZ),
            ("pkg/brew/rg.rb", "class Rg < Formula\nend\n"),
        ])?;
        std::os::unix::fs::symlink(&target, subject.0.join(link)).map_err(|e| e.to_string())?;
        let finding = subject.finding()?;
        if exposed {
            assert_eq!(finding["classification"], "exposed", "{link}: {finding}");
            assert_eq!(finding["ripr"]["discriminate"]["state"], "yes", "{link}");
        } else {
            assert_ne!(finding["classification"], "exposed", "{link}: {finding}");
            let test = finding["related_tests"]
                .as_array()
                .and_then(|tests| tests.iter().find(|test| test["name"] == "pins"))
                .ok_or("missing related test pins")?;
            assert_assertion_refusal_miss(test)?;
        }
    }
    let _ = std::fs::remove_dir_all(outside);
    Ok(())
}

/// #5940, ripgrep's shape: `autotests = false`, one `[[test]] path =
/// "tests/tests.rs"` crate, and an `rgtest!` wrapper in a module of it whose
/// closure argument calls `assert_eq!`. That crate cannot be a dependency, so
/// the wrapper cannot rebind the library's own unit-test assertion.
#[test]
fn declared_integration_test_wrapper_keeps_library_unit_test_credit() -> Result<(), String> {
    const RGTEST: &str = "macro_rules! rgtest {\n    ($name:ident, $fun:expr) => {\n        #[test]\n        fn $name() { $fun(1u8); }\n    };\n}\n";
    const FEATURE: &str = "rgtest!(r1, |x: u8| { assert_eq!(x, x); });\n";
    let unit = format!(
        "{LIB}#[cfg(test)]\nmod tests {{\n    #[test]\n    fn pins() {{ assert_eq!(super::answer(), 7); }}\n}}\n"
    );
    let package = "[package]\nname = 'demo'\nversion = '0.0.0'\nedition = '2024'\n".to_string();
    let declared = format!(
        "{package}autotests = false\n[[test]]\nname = 'integration'\npath = 'tests/tests.rs'\n"
    );
    let bridged = format!("{declared}[workspace]\nmembers = ['bridge']\n");
    let own_file = format!("{unit}{FEATURE}");
    for (label, manifest, bridge, lib, class, site) in [
        (
            "declared [[test]] path",
            &declared,
            false,
            &unit,
            "exposed",
            None,
        ),
        (
            "autodiscovered test",
            &package,
            false,
            &unit,
            "exposed",
            None,
        ),
        // #16197: a sibling package mounts the test crate as its library,
        // which can export what the wrapper expands to. The unit test is
        // compiled outside that expansion, where rustc refuses a rebound
        // `assert_eq!` as ambiguous (E0659), so the wrapper is not named. The
        // sibling itself withholds the credit, with or without a wrapper.
        (
            "sibling library mounts it",
            &bridged,
            true,
            &unit,
            "weakly_exposed",
            None,
        ),
        // #23459: the same holds in the wrapper's own file.
        (
            "wrapper in the unit test's file",
            &package,
            false,
            &own_file,
            "exposed",
            None,
        ),
    ] {
        let mut files = vec![
            ("Cargo.toml", manifest.as_str()),
            ("src/lib.rs", lib.as_str()),
            ("tests/pin.rs", ""),
            (
                "tests/tests.rs",
                "#[macro_use]\nmod macros;\nmod feature;\n",
            ),
            ("tests/macros.rs", RGTEST),
            ("tests/feature.rs", FEATURE),
        ];
        if bridge {
            files.push((
                "bridge/Cargo.toml",
                "[package]\nname = 'bridge'\nversion = '0.0.0'\n[lib]\npath = '../tests/tests.rs'\n",
            ));
        }
        let finding = Subject::new(&files)?.finding()?;
        let text = finding.to_string();
        assert_eq!(finding["classification"], class, "{label}: {finding}");
        match site {
            Some(site) => assert!(text.contains(site), "{label}: {finding}"),
            None => assert!(!text.contains("`rgtest!` at"), "{label}: {finding}"),
        }
    }
    Ok(())
}
