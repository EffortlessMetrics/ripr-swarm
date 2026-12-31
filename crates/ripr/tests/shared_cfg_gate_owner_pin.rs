//! Public-API controls for a test module that carries the owner's `cfg` gate
//! (#9643, RIPR-SPEC-0240).
//!
//! When the changed owner and the test that pins it sit under the same
//! unevaluated `cfg`, the test is compiled whenever the changed code is. No
//! run without the gate holds the changed code at all, so the `assert_eq!`
//! keeps its credit and the finding names the condition (#22553), provided
//! that some known run of the tests satisfies it: a plain `cargo test`, or a
//! command in the project's files. A gate only
//! the test carries, a different gate, a provably disabled gate and an
//! `#[ignore]` test keep the gap. The same holds for an out-of-line
//! `mod name;` declaration that brings in both the owner and the test
//! (#14463).

use ripr::{CheckInput, ExposureClass, Finding, Mode, OutputFormat, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

/// `stamp` on line 3 with the changed tail on line 4, inside `owner_gate`'s
/// module (line 1 attribute, line 2 `pub mod v4 {`); the test module carries
/// `test_gate`.
fn source(owner_gate: &str, test_gate: &str, test_attrs: &str) -> String {
    // Keep `stamp`'s changed line at a fixed number: a missing gate line is
    // replaced by a comment.
    let first = if owner_gate.is_empty() {
        "// ungated"
    } else {
        owner_gate
    };
    let open = format!("{first}\npub mod v4 {{");
    format!(
        "{open}
    pub fn stamp(raw: u16) -> u16 {{
        0x4000 | (raw & 0x0fff)
    }}

    {test_gate}
    mod tests {{
        use super::stamp;

        #[test]
        {test_attrs}
        fn stamp_sets_the_version_nibble() {{
            assert_eq!(stamp(0xffff), 0x4fff);
            assert_eq!(stamp(0x0000), 0x4000);
        }}
    }}
}}
"
    )
}

const DIFF: &str = "diff --git a/src/lib.rs b/src/lib.rs
index 1111111..2222222 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -1,6 +1,6 @@
 // ungated
 pub mod v4 {
     pub fn stamp(raw: u16) -> u16 {
-        (raw & 0x0fff) | 0x4000
+        0x4000 | (raw & 0x0fff)
     }
 }
";

struct TempRepo {
    root: PathBuf,
}

impl TempRepo {
    fn create(lib: &str) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-shared-cfg-gate-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(root.join("src"))
            .map_err(|error| format!("create source directory failed: {error}"))?;
        std::fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"gates\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[features]\nv4 = []\nv7 = []\na = []\nb = []\nc = []\n\n[workspace]\n",
        )
        .map_err(|error| format!("write Cargo.toml failed: {error}"))?;
        // The project says that it runs its tests with every feature.
        std::fs::write(
            root.join("Makefile"),
            "check:\n\tcargo test --all-features\n",
        )
        .map_err(|error| format!("write Makefile failed: {error}"))?;
        std::fs::write(root.join("src/lib.rs"), lib)
            .map_err(|error| format!("write source failed: {error}"))?;
        std::fs::write(root.join("diff.patch"), DIFF)
            .map_err(|error| format!("write diff failed: {error}"))?;
        Ok(Self { root })
    }
}

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// The only `return_value` finding on the changed line 4.
fn finding(owner_gate: &str, test_gate: &str, test_attrs: &str) -> Result<Finding, String> {
    let repo = TempRepo::create(&source(owner_gate, test_gate, test_attrs))?;
    let output = check_workspace(CheckInput {
        root: repo.root.clone(),
        base: None,
        diff_file: Some(repo.root.join("diff.patch")),
        mode: Mode::Ready,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    let mut on_line = output.findings.iter().filter(|finding| {
        finding.probe.location.line == 4 && finding.probe.family == ripr::ProbeFamily::ReturnValue
    });
    match (on_line.next(), on_line.next()) {
        (Some(finding), None) => Ok(finding.clone()),
        other => Err(format!(
            "premise: exactly one return_value finding on line 4, got {other:?} in {:?}",
            output.findings
        )),
    }
}

/// The assertion counts, and the finding names what a test run must switch on.
fn assert_credited(finding: &Finding, conditions: &str, what: &str) {
    assert_eq!(finding.class, ExposureClass::Exposed, "{what}: {finding:?}");
    assert_eq!(finding.static_limit_kind, None, "{what}");
    let note = format!("build condition: the changed code is compiled only with {conditions};");
    assert!(
        finding.evidence.iter().any(|line| line.starts_with(&note)),
        "{what}: {:?}",
        finding.evidence
    );
}

fn assert_gap(finding: &Finding, what: &str) {
    assert!(
        matches!(
            finding.class,
            ExposureClass::WeaklyExposed | ExposureClass::ReachableUnrevealed
        ),
        "{what}: {finding:?}"
    );
    assert_eq!(finding.static_limit_kind, None, "{what}");
}

#[test]
fn a_test_module_under_the_owners_gate_keeps_its_credit() -> Result<(), String> {
    let feature = "#[cfg(feature = \"v4\")]";
    // The #9643 shape: the test module sits inside the gated owner module and
    // carries only `cfg(test)`, so it inherits the owner's gate.
    let found = finding(feature, "#[cfg(test)]", "")?;
    assert_credited(
        &found,
        "`feature=\"v4\"`",
        "test module nested in the gated owner module",
    );

    let found = finding(feature, &format!("{feature}\n    #[cfg(test)]"), "")?;
    assert_credited(
        &found,
        "`feature=\"v4\"`",
        "shared feature gate plus cfg(test)",
    );
    // Whitespace in the attribute does not make the gates differ.
    let found = finding(
        "#[cfg( feature = \"v4\" )]",
        "#[cfg(feature=\"v4\")]\n    #[cfg(test)]",
        "",
    )?;
    assert_credited(
        &found,
        "`feature=\"v4\"`",
        "shared gate spelled with different whitespace",
    );
    Ok(())
}

#[test]
fn a_gate_the_owner_does_not_share_keeps_the_gap() -> Result<(), String> {
    let feature = "#[cfg(feature = \"v4\")]";
    let test_gate = format!("{feature}\n    #[cfg(test)]");
    let found = finding("", &test_gate, "")?;
    assert_gap(
        &found,
        "owner ungated: the default run never compiles the test",
    );

    let found = finding("#[cfg(feature = \"v7\")]", &test_gate, "")?;
    assert_gap(&found, "owner gated by another feature");

    let found = finding("#[cfg(any())]", "#[cfg(any())]\n    #[cfg(test)]", "")?;
    assert_gap(&found, "a shared gate that is provably off");

    let found = finding(feature, &test_gate, "#[ignore]")?;
    assert_gap(&found, "an ignored test under the shared gate");
    Ok(())
}

/// `lib` with its changed expression on `line`, diffed without context.
fn finding_in(lib: &str, line: usize) -> Result<Finding, String> {
    let diff = format!(
        "diff --git a/src/lib.rs b/src/lib.rs\nindex 1111111..2222222 100644\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -{line},1 +{line},1 @@\n-        (raw & 0x0fff) | 0x4000\n+        0x4000 | (raw & 0x0fff)\n"
    );
    let repo = TempRepo::create(lib)?;
    std::fs::write(repo.root.join("diff.patch"), diff).map_err(|error| error.to_string())?;
    let output = check_workspace(CheckInput {
        root: repo.root.clone(),
        base: None,
        diff_file: Some(repo.root.join("diff.patch")),
        mode: Mode::Ready,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    let mut on_line = output.findings.iter().filter(|finding| {
        finding.probe.location.line == line
            && finding.probe.family == ripr::ProbeFamily::ReturnValue
    });
    match (on_line.next(), on_line.next()) {
        (Some(finding), None) => Ok(finding.clone()),
        other => Err(format!("premise: one return_value finding, got {other:?}")),
    }
}

/// Two nested gated modules around the owner and the test; `inner_test_gate`
/// is an extra attribute on the test module.
fn nested(inner_test_gate: &str) -> String {
    format!(
        "#[cfg(feature = \"a\")]
pub mod a {{
    #[cfg(feature = \"b\")]
    pub mod b {{
        pub fn stamp(raw: u16) -> u16 {{
        0x4000 | (raw & 0x0fff)
        }}

        {inner_test_gate}
        #[cfg(test)]
        mod tests {{
            use super::stamp;

            #[test]
            fn stamp_sets_the_version_nibble() {{
                assert_eq!(stamp(0xffff), 0x4fff);
            }}
        }}
    }}
}}
"
    )
}

#[test]
fn every_test_gate_must_be_carried_by_the_owner() -> Result<(), String> {
    // Two nesting levels, both shared with the owner.
    let found = finding_in(&nested(""), 6)?;
    assert_credited(
        &found,
        "`feature=\"a\"` and `feature=\"b\"`",
        "two shared gate levels",
    );
    // A shared gate beside an extra independent one on the test: the extra
    // gate can keep the test out of a run the owner is in, so the gap stays.
    let found = finding_in(&nested("#[cfg(feature = \"c\")]"), 6)?;
    assert_gap(&found, "shared gates plus an extra independent test gate");
    // The extra gate is also refused when it is only a negation of a shared one.
    let found = finding_in(&nested("#[cfg(not(feature = \"b\"))]"), 6)?;
    assert_gap(&found, "shared gates plus a negated shared feature");
    Ok(())
}

#[test]
fn the_ungated_owner_control_refuses_for_the_gate_not_for_a_comment() -> Result<(), String> {
    // The helper writes `// ungated` where the owner's attribute would be;
    // the test still carries a real gate, so the refusal exists and is a gap.
    let feature = "#[cfg(feature = \"v4\")]";
    let lib = source("", &format!("{feature}\n    #[cfg(test)]"), "");
    assert!(lib.starts_with("// ungated\npub mod v4"), "{lib}");
    let found = finding("", &format!("{feature}\n    #[cfg(test)]"), "")?;
    assert_gap(&found, "owner ungated");
    assert!(
        found
            .evidence
            .iter()
            .any(|line| line.contains("cannot evaluate for test builds")),
        "the test's gate must be the named refusal: {:?}",
        found.evidence
    );
    Ok(())
}

/// A repository of `files` with `changed` holding `stamp`'s changed tail on
/// `line`, diffed without context (#14463).
fn finding_in_files(files: &[(&str, &str)], changed: &str, line: usize) -> Result<Finding, String> {
    let repo = TempRepo::create("")?;
    for (path, text) in files {
        let path = repo.root.join(path);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        std::fs::write(path, text).map_err(|error| error.to_string())?;
    }
    let diff = format!(
        "diff --git a/{changed} b/{changed}\nindex 1111111..2222222 100644\n--- a/{changed}\n+++ b/{changed}\n@@ -{line},1 +{line},1 @@\n-    (raw & 0x0fff) | 0x4000\n+    0x4000 | (raw & 0x0fff)\n"
    );
    std::fs::write(repo.root.join("diff.patch"), diff).map_err(|error| error.to_string())?;
    let output = check_workspace(CheckInput {
        root: repo.root.clone(),
        base: None,
        diff_file: Some(repo.root.join("diff.patch")),
        mode: Mode::Ready,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    let mut on_line = output.findings.iter().filter(|finding| {
        finding.probe.location.line == line
            && finding.probe.family == ripr::ProbeFamily::ReturnValue
    });
    match (on_line.next(), on_line.next()) {
        (Some(finding), None) => Ok(finding.clone()),
        other => Err(format!(
            "premise: one return_value finding in {changed}:{line}, got {other:?} in {:?}",
            output.findings
        )),
    }
}

const STAMP: &str = "pub fn stamp(raw: u16) -> u16 {\n    0x4000 | (raw & 0x0fff)\n}\n";

const STAMP_TEST: &str = "    #[test]
    fn stamp_sets_the_version_nibble() {
        assert_eq!(stamp(0xffff), 0x4fff);
        assert_eq!(stamp(0x0000), 0x4000);
    }
";

#[test]
fn an_out_of_line_module_gate_shared_with_the_owner_keeps_the_credit() -> Result<(), String> {
    // `#[cfg(feature = "v4")] mod v4;` brings in both the owner and its test
    // module: the test is compiled exactly when the owner is.
    let same_file =
        format!("{STAMP}\n#[cfg(test)]\nmod tests {{\n    use super::stamp;\n\n{STAMP_TEST}}}\n");
    let found = finding_in_files(
        &[
            ("src/lib.rs", "#[cfg(feature = \"v4\")]\nmod v4;\n"),
            ("src/v4.rs", &same_file),
        ],
        "src/v4.rs",
        2,
    )?;
    assert_credited(
        &found,
        "`feature=\"v4\"`",
        "owner and test in the gated module's file",
    );
    // The owner and the test in sibling files under the one gated declaration.
    let found = finding_in_files(
        &[
            ("src/lib.rs", "#[cfg(feature = \"v4\")]\nmod v4;\n"),
            (
                "src/v4/mod.rs",
                "pub mod stamp;\n#[cfg(test)]\nmod tests;\n",
            ),
            ("src/v4/stamp.rs", STAMP),
            (
                "src/v4/tests.rs",
                &format!("use super::stamp::stamp;\n\n{STAMP_TEST}"),
            ),
        ],
        "src/v4/stamp.rs",
        2,
    )?;
    assert_credited(
        &found,
        "`feature=\"v4\"`",
        "owner and test in sibling files of the gated module",
    );

    // A sibling `mod` on the gated declaration's line: the edge's own
    // declaration text names which module carries the gate.
    let found = finding_in_files(
        &[
            (
                "src/lib.rs",
                "#[cfg(feature = \"v4\")] mod v4; mod helpers;\n",
            ),
            ("src/helpers.rs", "pub fn help() {}\n"),
            ("src/v4.rs", &same_file),
        ],
        "src/v4.rs",
        2,
    )?;
    assert_credited(
        &found,
        "`feature=\"v4\"`",
        "a sibling `mod` on the gated declaration's line",
    );
    Ok(())
}

#[test]
fn an_out_of_line_module_gate_only_the_test_carries_keeps_the_gap() -> Result<(), String> {
    // The owner is ungated; only the test file's declaration carries the
    // feature, so a default run never compiles the test.
    let found = finding_in_files(
        &[
            ("src/lib.rs", "pub mod v4;\n"),
            (
                "src/v4.rs",
                &format!("{STAMP}\n#[cfg(test)]\n#[cfg(feature = \"v4\")]\nmod extra;\n"),
            ),
            (
                "src/v4/extra.rs",
                &format!("use super::stamp;\n\n{STAMP_TEST}"),
            ),
        ],
        "src/v4.rs",
        2,
    )?;
    assert_gap(&found, "a gated declaration only the test's chain carries");

    // Owner under one gated declaration, test under a different one.
    let found = finding_in_files(
        &[
            (
                "src/lib.rs",
                "#[cfg(feature = \"v4\")]\npub mod v4;\n#[cfg(feature = \"v7\")]\nmod v7;\n",
            ),
            ("src/v4.rs", STAMP),
            (
                "src/v7.rs",
                &format!(
                    "#[cfg(test)]\nmod tests {{\n    use crate::v4::stamp;\n\n{STAMP_TEST}}}\n"
                ),
            ),
        ],
        "src/v4.rs",
        2,
    )?;
    assert_gap(&found, "owner and test under different gated declarations");

    // A shared declaration gate that is provably off: no build compiles
    // `src/v4.rs`, so its change is not behavior and reports nothing
    // (#15877).
    let same_file =
        format!("{STAMP}\n#[cfg(test)]\nmod tests {{\n    use super::stamp;\n\n{STAMP_TEST}}}\n");
    let found = finding_in_files(
        &[
            ("src/lib.rs", "#[cfg(any())]\nmod v4;\n"),
            ("src/v4.rs", &same_file),
        ],
        "src/v4.rs",
        2,
    );
    assert!(
        found
            .as_ref()
            .is_err_and(|error| error.contains("got (None, None)")),
        "a shared declaration gate that is provably off: {found:?}"
    );

    // A shared gated declaration, plus a gate only the test carries below it:
    // the test needs `slow`, which the owner does not.
    let found = finding_in_files(
        &[
            ("src/lib.rs", "#[cfg(feature = \"v4\")]\nmod v4;\n"),
            (
                "src/v4/mod.rs",
                "pub mod stamp;\n#[cfg(test)]\n#[cfg(feature = \"slow\")]\nmod tests;\n",
            ),
            ("src/v4/stamp.rs", STAMP),
            (
                "src/v4/tests.rs",
                &format!("use super::stamp::stamp;\n\n{STAMP_TEST}"),
            ),
        ],
        "src/v4/stamp.rs",
        2,
    )?;
    assert_gap(&found, "a test-only declaration gate below the shared one");

    // The same extra gate written on the test's inline module.
    let extra_inline = format!(
        "{STAMP}\n#[cfg(test)]\n#[cfg(feature = \"slow\")]\nmod tests {{\n    use super::stamp;\n\n{STAMP_TEST}}}\n"
    );
    let found = finding_in_files(
        &[
            ("src/lib.rs", "#[cfg(feature = \"v4\")]\nmod v4;\n"),
            ("src/v4.rs", &extra_inline),
        ],
        "src/v4.rs",
        2,
    )?;
    assert_gap(
        &found,
        "a test-only inline gate under the shared declaration",
    );
    Ok(())
}

#[test]
fn a_shared_module_gate_never_hides_the_tests_own_refusal() -> Result<(), String> {
    // The gated declaration binds owner and test alike, but the test's own
    // shape still keeps its assertion from settling the outcome: ignored, an
    // expected panic, or an assertion only one path reaches (#14463).
    let shapes = [
        (
            "an ignored test",
            "    #[test]\n    #[ignore]\n    fn stamp_sets_the_version_nibble() {\n        assert_eq!(stamp(0xffff), 0x4fff);\n    }\n",
        ),
        (
            "an expected-panic test",
            "    #[test]\n    #[should_panic]\n    fn stamp_sets_the_version_nibble() {\n        assert_eq!(stamp(0xffff), 0x4fff);\n    }\n",
        ),
        (
            "an assertion behind a condition",
            "    #[test]\n    fn stamp_sets_the_version_nibble() {\n        if std::env::var(\"STAMP\").is_ok() {\n            assert_eq!(stamp(0xffff), 0x4fff);\n        }\n    }\n",
        ),
    ];
    for (what, test) in shapes {
        let same_file =
            format!("{STAMP}\n#[cfg(test)]\nmod tests {{\n    use super::stamp;\n\n{test}}}\n");
        let found = finding_in_files(
            &[
                ("src/lib.rs", "#[cfg(feature = \"v4\")]\nmod v4;\n"),
                ("src/v4.rs", &same_file),
            ],
            "src/v4.rs",
            2,
        )?;
        assert_gap(&found, what);
    }
    Ok(())
}

#[test]
fn a_test_that_also_runs_against_the_twin_gives_no_credit() -> Result<(), String> {
    // Without `v4` the same path names the other file, and the test is there
    // in both builds.
    let test = "use gates::v4::stamp;\n\n#[test]\nfn sets_the_nibble() {\n    assert_eq!(stamp(0xffff), 0x4fff);\n}\n";
    let gate = "#[cfg(feature = \"v4\")]";
    let twin = format!(
        "{gate}\npub mod v4;\n#[cfg(not(feature = \"v4\"))]\n#[path = \"plain.rs\"]\npub mod v4;\n"
    );
    let found = |lib: &str, test: &str| {
        finding_in_files(
            &[
                ("src/lib.rs", lib),
                ("src/v4.rs", STAMP),
                (
                    "src/plain.rs",
                    "pub fn stamp(raw: u16) -> u16 {\n    0x4000 | (raw % 0x1000)\n}\n",
                ),
                ("tests/pin.rs", test),
            ],
            "src/v4.rs",
            2,
        )
    };
    let ungated = found(&twin, test)?;
    assert_ne!(ungated.class, ExposureClass::Exposed, "{ungated:?}");
    // The same test in a file that asks for the feature.
    let gated = found(
        &format!("{gate}\npub mod v4;\n"),
        &format!("#![cfg(feature = \"v4\")]\n{test}"),
    )?;
    assert_credited(&gated, "`feature=\"v4\"`", "an integration test file");
    Ok(())
}

#[test]
fn a_gate_no_known_test_run_satisfies_keeps_the_gap() -> Result<(), String> {
    let module = |gate: &str| {
        format!(
            "#[cfg({gate})]\npub mod v4 {{\n    pub fn stamp(raw: u16) -> u16 {{\n        0x4000 | (raw & 0x0fff)\n    }}\n\n    #[cfg(test)]\n    mod tests {{\n        #[test]\n        fn sets_the_nibble() {{\n            assert_eq!(super::stamp(0xffff), 0x4fff);\n        }}\n    }}\n}}\n"
        )
    };
    let v4 = module("feature = \"v4\"");
    let shaky = module("shaky");
    let workflow = ".github/workflows/ci.yml";
    let mut wrong = Vec::new();
    for (what, lib, extra, credited) in [
        ("no command", &v4, ("Makefile", ""), false),
        (
            "a plain run",
            &v4,
            ("Makefile", "check:\n\tcargo test\n"),
            false,
        ),
        (
            "another feature",
            &v4,
            ("Makefile", "check:\n\tcargo test --features v7\n"),
            false,
        ),
        (
            "a build only",
            &v4,
            ("Makefile", "check:\n\tcargo build --all-features\n"),
            false,
        ),
        (
            "the feature",
            &v4,
            ("Makefile", "check:\n\tcargo test --features v7,v4\n"),
            true,
        ),
        (
            "another package",
            &v4,
            ("Makefile", "check:\n\tcargo test -p other --features v4\n"),
            false,
        ),
        (
            "this package",
            &v4,
            ("Makefile", "check:\n\tcargo test -p gates --features v4\n"),
            true,
        ),
        (
            "a custom flag nobody sets",
            &shaky,
            ("Makefile", "check:\n\tcargo test --all-features\n"),
            false,
        ),
        (
            "a custom flag",
            &shaky,
            (
                "Makefile",
                "check:\n\tRUSTFLAGS=\"--cfg shaky\" cargo test\n",
            ),
            true,
        ),
        ("a platform", &module("unix"), ("Makefile", ""), true),
        (
            "a feature that is on by default",
            &v4,
            (
                "Cargo.toml",
                "[package]\nname = \"gates\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[features]\ndefault = [\"v4\"]\nv4 = []\n\n[workspace]\n",
            ),
            true,
        ),
    ] {
        let mut files = vec![("Makefile", ""), ("src/lib.rs", lib.as_str())];
        files.push(extra);
        let found = finding_in_files(&files, "src/lib.rs", 4)?;
        if (found.class == ExposureClass::Exposed) != credited {
            wrong.push((what, found.class.as_str().to_string()));
        }
    }
    let ci = "jobs:\n  test:\n    steps:\n      - run: cargo test --workspace --all-features\n";
    let found = finding_in_files(
        &[("Makefile", ""), ("src/lib.rs", &v4), (workflow, ci)],
        "src/lib.rs",
        4,
    )?;
    assert_credited(&found, "`feature=\"v4\"`", "a workflow");
    assert_eq!(wrong, []);
    Ok(())
}
