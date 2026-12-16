//! Literal public-path and compiling runtime controls for #7966.

use super::{Scratch, compiles, run};
use ripr::{
    CheckInput, ExposureClass, Mode, OutputFormat, ProbeFamily, check_workspace, render_check,
};
use std::path::Path;

// Independent literals: case, observation credited, wrong value rejected,
// deleted push rejected. Custom length equality has deliberately asymmetric grip.
const CASES: &[(&str, bool, bool, bool)] = &[
    ("tuple", true, true, true),
    ("named", true, true, true),
    ("free_vector_contents", true, true, true),
    ("free_vector_rebound", false, false, false),
    ("plain", true, true, true),
    ("plain_rebound", false, false, false),
    ("wrong_field", false, false, false),
    ("wrong_receiver", false, false, false),
    ("unrelated", false, false, false),
    ("rebound", false, false, false),
    ("mutated", false, false, false),
    ("raw_mutated", false, false, false),
    ("raw_rebound", false, false, false),
    ("alias", false, true, true),
    ("ambiguous", false, false, false),
    ("guarded", false, false, false),
    ("computed_expected", false, false, false),
    ("custom_equality", false, false, true),
    ("coerced_equality", false, false, true),
    ("constructor_shadow", false, false, true),
    ("qualified_vec", true, true, true),
    ("root_shadow", false, false, true),
    ("raw_type_alias", false, false, true),
    ("raw_imported_vec", false, false, true),
    ("imported_constructor", false, false, true),
    ("macro_constructor", false, false, true),
    ("proc_constructor", false, false, true),
];

#[test]
fn field_projected_collection_public_check_pins_exact_observation() -> Result<(), String> {
    for &(case, credited, _, _) in CASES {
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join(format!("../../fixtures/collection_argument_{case}"));
        let report = check_workspace(CheckInput {
            root: fixture.join("input"),
            diff_file: Some(fixture.join("diff.patch")),
            mode: Mode::Fast,
            format: OutputFormat::Json,
            include_unchanged_tests: true,
            ..CheckInput::default()
        })?;
        let json: serde_json::Value =
            serde_json::from_str(&render_check(&report, &OutputFormat::Json)?)
                .map_err(|error| error.to_string())?;
        assert_eq!(
            json["analysis_outcome"]["analysis_complete"], true,
            "{case}"
        );
        let effects: Vec<_> = report
            .findings
            .iter()
            .filter(|finding| {
                matches!(
                    finding.probe.family,
                    ProbeFamily::CallDeletion | ProbeFamily::SideEffect
                )
            })
            .collect();
        assert_eq!(effects.len(), 2, "{case}: nonempty intended probe families");
        for finding in effects {
            assert_eq!(
                finding.probe.expression.trim().trim_end_matches(';'),
                "v.push(x * 1)",
                "{case}: exact changed sink"
            );
            assert_eq!(
                finding.class,
                if credited {
                    ExposureClass::Exposed
                } else if case == "unrelated" {
                    // #14968: `assert_eq!(11, 11)` reads no value at all.
                    ExposureClass::ReachableUnrevealed
                } else {
                    ExposureClass::WeaklyExposed
                },
                "{case}: {finding:?}"
            );
            assert_eq!(finding.related_tests.len(), 1, "{case}");
            assert_eq!(
                finding.related_tests[0].name, "records_into_the_bag",
                "{case}"
            );
            assert_eq!(
                finding.related_tests[0].file,
                Path::new("src/lib.rs"),
                "{case}"
            );
            assert_eq!(
                finding.related_tests[0]
                    .relation_reason
                    .map(|reason| reason.as_str()),
                Some("direct_owner_call"),
                "{case}: preserve call identity"
            );
        }
    }
    Ok(())
}

/// The payload and deletion probes describe different edits. A zero input
/// hides a factor change while still detecting a missing push.
#[test]
fn field_projected_collection_distinguishes_payload_infection_from_deletion() -> Result<(), String>
{
    let template = include_str!(
        "../../../../fixtures/collection_argument_free_vector_contents/input/src/lib.rs"
    );
    let manifest = include_str!(
        "../../../../fixtures/collection_argument_free_vector_contents/input/Cargo.toml"
    );
    let diff = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,3 +1,3 @@\n pub fn fill(x: u32, v: &mut Vec<u32>) {\n-    v.push(x * 2);\n+    v.push(x * 3);\n }\n";
    let source_for = |input: &str, declaration: &str, expected: u32| {
        template
            .replace("    v.push(3);\n", "")
            .replace("x * 1", "x * 3")
            .replace("    #[test]", &format!("    {declaration}\n    #[test]"))
            .replace("fill(11,", &format!("fill({input},"))
            .replace("vec![3, 11]", &format!("vec![{expected}]"))
    };
    let check = |source: &str, diff: &str| {
        let scratch = Scratch::create()?;
        let src = scratch.0.join("src");
        std::fs::create_dir(&src).map_err(|error| error.to_string())?;
        std::fs::write(src.join("lib.rs"), source).map_err(|error| error.to_string())?;
        std::fs::write(scratch.0.join("Cargo.toml"), manifest)
            .map_err(|error| error.to_string())?;
        let patch = scratch.0.join("diff.patch");
        std::fs::write(&patch, diff).map_err(|error| error.to_string())?;
        check_workspace(CheckInput {
            root: scratch.0.clone(),
            diff_file: Some(patch),
            mode: Mode::Fast,
            include_unchanged_tests: true,
            ..CheckInput::default()
        })
    };
    for (input, declaration, expected, separates) in [
        ("0", "", 0, false),
        ("4", "", 12, true),
        ("INPUT", "const INPUT: u32 = 0;", 0, false),
        ("INPUT", "const INPUT: u32 = 4;", 12, true),
        ("INPUT", "const INPUT: u32 = 1 - 1;", 0, false),
    ] {
        let source = source_for(input, declaration, expected);
        let report = check(&source, diff)?;
        assert_eq!(report.findings.len(), 2);
        for finding in &report.findings {
            match finding.probe.family {
                ProbeFamily::SideEffect if !separates => {
                    assert_eq!(finding.ripr.infect.state, ripr::domain::StageState::Weak);
                    assert_ne!(finding.class, ExposureClass::Exposed);
                }
                ProbeFamily::SideEffect | ProbeFamily::CallDeletion => {
                    assert_eq!(finding.class, ExposureClass::Exposed)
                }
                _ => return Err(format!("unexpected probe {:?}", finding.probe.family)),
            }
        }
        for (phase, version, fails) in [
            ("current", source.clone(), false),
            ("baseline", source.replace("x * 3", "x * 2"), separates),
            ("wrong", source.replace("x * 3", "1"), true),
            ("deleted", source.replace("v.push(x * 3);", ""), true),
        ] {
            super::source_runtime_control(&version, &format!("input {input}, {phase}"), 1, fails)?;
        }
    }
    // Equivalent syntax, converging arithmetic and opaque expressions all use
    // the same bounded payload proof. Deleting any of these pushes is visible.
    for (before, after, input, expected, detects, exposed) in [
        (
            "v.push(x * 2); // payload",
            "v.push(x * 3); // payload",
            "0",
            0,
            false,
            false,
        ),
        (
            "v . push (x * 2);",
            "v . push (x * 3);",
            "0",
            0,
            false,
            false,
        ),
        (
            "v . push ((2u32 * x));",
            "v . push ((3u32 * x));",
            "4",
            12,
            true,
            true,
        ),
        ("v.push(x + 1);", "v.push(x + 2);", "4", 6, true, true),
        ("v.push(x * x);", "v.push(x * 2);", "2", 4, false, false),
        ("v.push(x * x);", "v.push(x * 2);", "3", 6, true, true),
        (
            "v.push(x.wrapping_mul(2));",
            "v.push(x.wrapping_mul(3));",
            "0",
            0,
            false,
            false,
        ),
        (
            "v.push(x.wrapping_mul(2));",
            "v.push(x.wrapping_mul(3));",
            "4",
            12,
            true,
            false,
        ),
        ("v.push(x);", "v.push(x * 1);", "4", 4, false, true),
    ] {
        let source = source_for(input, "", expected).replace("v.push(x * 3);", after);
        let patch = format!(
            "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,3 +1,3 @@\n pub fn fill(x: u32, v: &mut Vec<u32>) {{\n-    {before}\n+    {after}\n }}\n"
        );
        let report = check(&source, &patch)?;
        for (family, expected_exposure) in [
            (ProbeFamily::CallDeletion, true),
            (ProbeFamily::SideEffect, exposed),
        ] {
            let finding = report
                .findings
                .iter()
                .find(|f| f.probe.family == family)
                .ok_or_else(|| format!("missing {family:?} for {after}"))?;
            assert_eq!(
                finding.class == ExposureClass::Exposed,
                expected_exposure,
                "{family:?}: {after} at {input}"
            );
        }
        for (version, fails) in [(&source, false), (&source.replace(after, before), detects)] {
            super::source_runtime_control(version, after, 1, fails)?;
        }
    }
    // With the lint allowed, 256 is received as zero by a u8 parameter.
    let narrowed = format!(
        "#![allow(overflowing_literals)]\n{}",
        source_for("256", "", 0)
    )
    .replace("u32", "u8")
    .replace("x * 3", "x / 4");
    let patch = diff
        .replace("@@ -1,3 +1,3 @@", "@@ -2,3 +2,3 @@")
        .replace("u32", "u8")
        .replace("x * 2", "x / 2")
        .replace("x * 3", "x / 4");
    let report = check(&narrowed, &patch)?;
    assert!(report.findings.iter().any(|f| f.probe.family == ProbeFamily::SideEffect && f.class != ExposureClass::Exposed));
    for source in [&narrowed, &narrowed.replace("x / 4", "x / 2")] {
        super::source_runtime_control(source, "out-of-range input", 1, false)?;
    }
    // A previous unconditional push may call a function that mutates a scalar
    // parameter. Its value at the later push is no longer the call argument.
    let mutated = source_for("4", "", 0)
        .replace("fn fill(x:", "fn fill(mut x:")
        .replace(
            "    v.push(x * 3);",
            "    v.push(reset(&mut x));\n    v.push(x * 3);",
        )
        .replace(
            "#[cfg(test)]",
            "fn reset(x: &mut u32) -> u32 { *x = 0; 0 }\n\n#[cfg(test)]",
        )
        .replace("vec![0]", "vec![0, 0]");
    let patch = diff
        .replace("@@ -1,3 +1,3 @@", "@@ -1,4 +1,4 @@")
        .replace("fn fill(x:", "fn fill(mut x:")
        .replace(
            "-    v.push(x * 2);",
            "     v.push(reset(&mut x));\n-    v.push(x * 2);",
        );
    let report = check(&mutated, &patch)?;
    let payload = report
        .findings
        .iter()
        .find(|f| f.probe.family == ProbeFamily::SideEffect)
        .ok_or("missing later payload")?;
    assert_ne!(payload.class, ExposureClass::Exposed);
    for (source, fails) in [
        (mutated.clone(), false),
        (mutated.replace("x * 3", "x * 2"), false),
        (mutated.replace("v.push(x * 3);", ""), true),
    ] {
        super::source_runtime_control(&source, "mutated input", 1, fails)?;
    }
    // Distinct payloads still give the same failing oracle when neither
    // entire vector equals the independent expectation. A removed push is a
    // separate alternative, including when it alone makes the assertion pass.
    for (lead, want, old_pass, current_pass, omitted_pass) in [
        (false, "99", false, false, false),
        (false, "12", false, true, false),
        (false, "8", true, false, false),
        (false, "", false, false, true),
        (true, "12, 3", false, false, false),
        (true, "3, 12", false, true, false),
        (true, "3, 8", true, false, false),
        (true, "3", false, false, true),
        (true, "3, 8, 12", false, false, false),
        (true, "99, 12", false, false, false),
        (true, "3, 99", false, false, false),
    ] {
        let mut source = source_for("4", "", 12).replace("vec![12]", &format!("vec![{want}]"));
        let mut patch = diff.to_owned();
        if lead {
            source = source.replace("    v.push(x * 3);", "    v.push(3);\n    v.push(x * 3);");
            patch = patch.replace("@@ -1,3 +1,3 @@", "@@ -1,4 +1,4 @@").replace(
                "-    v.push(x * 2);",
                "     v.push(3);\n-    v.push(x * 2);",
            );
        }
        let report = check(&source, &patch)?;
        assert_eq!(report.findings.len(), 2);
        for finding in &report.findings {
            let exposed = !want.is_empty()
                && (old_pass
                    || current_pass
                    || (finding.probe.family == ProbeFamily::CallDeletion && omitted_pass));
            assert_eq!(
                finding.class == ExposureClass::Exposed,
                exposed,
                "{:?} with vec![{want}]",
                finding.probe.family
            );
            assert_eq!(
                finding.ripr.infect.state,
                ripr::domain::StageState::Yes,
                "values separate at four"
            );
        }
        for (side, version, passes) in [
            ("current", source.clone(), current_pass),
            ("old", source.replace("x * 3", "x * 2"), old_pass),
            (
                "omitted",
                source.replace("    v.push(x * 3);\n", ""),
                omitted_pass,
            ),
        ] {
            super::source_runtime_control(&version, &format!("{side}, vec![{want}]"), 1, !passes)?;
        }
    }
    // A one-sided diff changes push presence independently of payload folding.
    for added in [true, false] {
        let after = if added { "v.push(x);" } else { "v.push(3);" };
        let source =
            source_for("4", "", if added { 4 } else { 3 }).replace("v.push(x * 3);", after);
        let (range, body, baseline) = if added {
            (
                "-1,2 +1,3",
                "+    v.push(x);",
                source.replace("    v.push(x);\n", ""),
            )
        } else {
            (
                "-1,4 +1,3",
                "     v.push(3);\n-    v.push(x);",
                source.replace(after, "v.push(3);\n    v.push(x);"),
            )
        };
        let patch = format!(
            "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ {range} @@\n pub fn fill(x: u32, v: &mut Vec<u32>) {{\n{body}\n }}\n"
        );
        let report = check(&source, &patch)?;
        assert_eq!(report.findings.len(), 2);
        assert!(
            report
                .findings
                .iter()
                .all(|finding| finding.class == ExposureClass::Exposed)
        );
        super::source_runtime_control(&source, "one-sided current", 1, false)?;
        super::source_runtime_control(&baseline, "one-sided baseline", 1, true)?;
    }
    // A second test can activate the multiplier without comparing its
    // payload. Only a contents assertion at that input separates the versions.
    for (assertion, exposed) in [
        ("assert_eq!(more.len(), 1);", false),
        ("assert_eq!(more, vec![12]);", true),
    ] {
        let zero = source_for("0", "", 0);
        let module = zero
            .trim_end()
            .strip_suffix('}')
            .ok_or("missing test module")?;
        let source = format!(
            "{module}\n#[test]\nfn second() {{\n    let mut more = Vec::new();\n    fill(4, &mut more);\n    {assertion}\n}}\n}}\n"
        );
        let report = check(&source, diff)?;
        assert_eq!(report.findings.len(), 2);
        for finding in &report.findings {
            assert_eq!(
                finding.class == ExposureClass::Exposed,
                finding.probe.family == ProbeFamily::CallDeletion || exposed,
                "{assertion}"
            );
        }
    }
    Ok(())
}

#[test]
fn field_projected_collection_compiling_behavioral_mutants() -> Result<(), String> {
    for &(case, _, catches_wrong_value, catches_deleted_push) in CASES {
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!(
            "../../fixtures/collection_argument_{case}/input/src/lib.rs"
        ));
        let original = std::fs::read_to_string(&fixture).map_err(|error| error.to_string())?;
        assert_eq!(original.matches("v.push(x * 1);").count(), 1, "{case}");
        for (version, replacement, expected_success) in [
            ("neutral", "v.push(x * 1);", true),
            ("wrong_value", "v.push(x + 1);", !catches_wrong_value),
            ("deleted_push", "let _ = x;", !catches_deleted_push),
        ] {
            let scratch = Scratch::create()?;
            let source = scratch.0.join("lib.rs");
            for companion in std::fs::read_dir(fixture.parent().ok_or("fixture parent missing")?)
                .map_err(|error| error.to_string())?
            {
                let companion = companion.map_err(|error| error.to_string())?;
                if companion.path().extension() == Some("rs".as_ref())
                    && companion.file_name() != "lib.rs"
                {
                    std::fs::copy(companion.path(), scratch.0.join(companion.file_name()))
                        .map_err(|error| error.to_string())?;
                }
            }
            let executable = scratch
                .0
                .join(format!("control{}", std::env::consts::EXE_SUFFIX));
            std::fs::write(&source, original.replace("v.push(x * 1);", replacement))
                .map_err(|error| error.to_string())?;
            let mut arguments = vec![
                "--edition=2024".into(),
                "--test".into(),
                source.clone().into_os_string(),
                "-o".into(),
                executable.clone().into_os_string(),
            ];
            if case == "proc_constructor" {
                let factory_source = fixture
                    .parent()
                    .and_then(Path::parent)
                    .ok_or("fixture input missing")?
                    .join("factory/src/lib.rs");
                let library = scratch.0.join(format!(
                    "{}factory{}",
                    std::env::consts::DLL_PREFIX,
                    std::env::consts::DLL_SUFFIX
                ));
                compiles(
                    run(
                        Path::new("rustc"),
                        &[
                            "--edition=2024".as_ref(),
                            "--crate-type=proc-macro".as_ref(),
                            "--crate-name=factory".as_ref(),
                            factory_source.as_os_str(),
                            "-o".as_ref(),
                            library.as_os_str(),
                        ],
                    )?,
                    &format!("{case}/{version}/factory"),
                )?;
                arguments.push("--extern".into());
                arguments.push(format!("factory={}", library.display()).into());
            }
            let arguments: Vec<_> = arguments
                .iter()
                .map(std::ffi::OsString::as_os_str)
                .collect();
            compiles(
                run(Path::new("rustc"), &arguments)?,
                &format!("{case}/{version}"),
            )?;
            let result = run(&executable, &["--nocapture".as_ref()])?;
            let stdout = String::from_utf8_lossy(&result.stdout);
            let stderr = String::from_utf8_lossy(&result.stderr);
            assert!(
                stdout.contains("running 1 test") && stdout.contains("records_into_the_bag"),
                "{case}/{version}: intended test must execute: {stdout}"
            );
            assert!(stdout.contains("0 ignored"), "{case}/{version}: {stdout}");
            assert_eq!(
                result.status.success(),
                expected_success,
                "{case}/{version}: {stdout} {stderr}"
            );
            if !expected_success {
                assert!(
                    stderr.contains("assertion `left == right` failed"),
                    "{case}/{version}: intended behavioral failure: {stderr}"
                );
                assert!(stdout.contains("1 failed"), "{case}/{version}: {stdout}");
            }
        }
    }
    Ok(())
}

/// The payload and deletion probes describe different edits. A zero input
/// hides a factor change while still detecting a missing push.
#[test]
fn field_projected_collection_distinguishes_payload_infection_from_deletion() -> Result<(), String>
{
    let template = include_str!(
        "../../../../fixtures/collection_argument_free_vector_contents/input/src/lib.rs"
    );
    let manifest = include_str!(
        "../../../../fixtures/collection_argument_free_vector_contents/input/Cargo.toml"
    );
    let diff = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,3 +1,3 @@\n pub fn fill(x: u32, v: &mut Vec<u32>) {\n-    v.push(x * 2);\n+    v.push(x * 3);\n }\n";
    let source_for = |input: &str, declaration: &str, expected: u32| {
        template
            .replace("    v.push(3);\n", "")
            .replace("x * 1", "x * 3")
            .replace("    #[test]", &format!("    {declaration}\n    #[test]"))
            .replace("fill(11,", &format!("fill({input},"))
            .replace("vec![3, 11]", &format!("vec![{expected}]"))
    };
    let check = |source: &str, diff: &str| {
        let scratch = Scratch::create()?;
        let src = scratch.0.join("src");
        std::fs::create_dir(&src).map_err(|error| error.to_string())?;
        std::fs::write(src.join("lib.rs"), source).map_err(|error| error.to_string())?;
        std::fs::write(scratch.0.join("Cargo.toml"), manifest)
            .map_err(|error| error.to_string())?;
        let patch = scratch.0.join("diff.patch");
        std::fs::write(&patch, diff).map_err(|error| error.to_string())?;
        check_workspace(CheckInput {
            root: scratch.0.clone(),
            diff_file: Some(patch),
            mode: Mode::Fast,
            include_unchanged_tests: true,
            ..CheckInput::default()
        })
    };
    for (input, declaration, expected, separates) in [
        ("0", "", 0, false),
        ("4", "", 12, true),
        ("INPUT", "const INPUT: u32 = 0;", 0, false),
        ("INPUT", "const INPUT: u32 = 4;", 12, true),
        ("INPUT", "const INPUT: u32 = 1 - 1;", 0, false),
    ] {
        let source = source_for(input, declaration, expected);
        let report = check(&source, diff)?;
        assert_eq!(report.findings.len(), 2);
        for finding in &report.findings {
            match finding.probe.family {
                ProbeFamily::SideEffect if !separates => {
                    assert_eq!(finding.ripr.infect.state, ripr::domain::StageState::Weak);
                    assert_ne!(finding.class, ExposureClass::Exposed);
                }
                ProbeFamily::SideEffect | ProbeFamily::CallDeletion => {
                    assert_eq!(finding.class, ExposureClass::Exposed)
                }
                _ => return Err(format!("unexpected probe {:?}", finding.probe.family)),
            }
        }
        for (phase, version, fails) in [
            ("current", source.clone(), false),
            ("baseline", source.replace("x * 3", "x * 2"), separates),
            ("wrong", source.replace("x * 3", "1"), true),
            ("deleted", source.replace("v.push(x * 3);", ""), true),
        ] {
            super::source_runtime_control(&version, &format!("input {input}, {phase}"), 1, fails)?;
        }
    }
    // Equivalent syntax, converging arithmetic and opaque expressions all use
    // the same bounded payload proof. Deleting any of these pushes is visible.
    for (before, after, input, expected, detects, exposed) in [
        (
            "v.push(x * 2); // payload",
            "v.push(x * 3); // payload",
            "0",
            0,
            false,
            false,
        ),
        (
            "v . push (x * 2);",
            "v . push (x * 3);",
            "0",
            0,
            false,
            false,
        ),
        (
            "v . push ((2u32 * x));",
            "v . push ((3u32 * x));",
            "4",
            12,
            true,
            true,
        ),
        ("v.push(x + 1);", "v.push(x + 2);", "4", 6, true, true),
        ("v.push(x * x);", "v.push(x * 2);", "2", 4, false, false),
        ("v.push(x * x);", "v.push(x * 2);", "3", 6, true, true),
        (
            "v.push(x.wrapping_mul(2));",
            "v.push(x.wrapping_mul(3));",
            "0",
            0,
            false,
            false,
        ),
        (
            "v.push(x.wrapping_mul(2));",
            "v.push(x.wrapping_mul(3));",
            "4",
            12,
            true,
            false,
        ),
        ("v.push(x);", "v.push(x * 1);", "4", 4, false, true),
    ] {
        let source = source_for(input, "", expected).replace("v.push(x * 3);", after);
        let patch = format!(
            "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,3 +1,3 @@\n pub fn fill(x: u32, v: &mut Vec<u32>) {{\n-    {before}\n+    {after}\n }}\n"
        );
        let report = check(&source, &patch)?;
        for (family, expected_exposure) in [
            (ProbeFamily::CallDeletion, true),
            (ProbeFamily::SideEffect, exposed),
        ] {
            let finding = report
                .findings
                .iter()
                .find(|f| f.probe.family == family)
                .ok_or_else(|| format!("missing {family:?} for {after}"))?;
            assert_eq!(
                finding.class == ExposureClass::Exposed,
                expected_exposure,
                "{family:?}: {after} at {input}"
            );
        }
        for (version, fails) in [(&source, false), (&source.replace(after, before), detects)] {
            super::source_runtime_control(version, after, 1, fails)?;
        }
    }
    // With the lint allowed, 256 is received as zero by a u8 parameter.
    let narrowed = format!(
        "#![allow(overflowing_literals)]\n{}",
        source_for("256", "", 0)
    )
    .replace("u32", "u8")
    .replace("x * 3", "x / 4");
    let patch = diff
        .replace("@@ -1,3 +1,3 @@", "@@ -2,3 +2,3 @@")
        .replace("u32", "u8")
        .replace("x * 2", "x / 2")
        .replace("x * 3", "x / 4");
    let report = check(&narrowed, &patch)?;
    assert!(report.findings.iter().any(|f| f.probe.family == ProbeFamily::SideEffect && f.class != ExposureClass::Exposed));
    for source in [&narrowed, &narrowed.replace("x / 4", "x / 2")] {
        super::source_runtime_control(source, "out-of-range input", 1, false)?;
    }
    // A previous unconditional push may call a function that mutates a scalar
    // parameter. Its value at the later push is no longer the call argument.
    let mutated = source_for("4", "", 0)
        .replace("fn fill(x:", "fn fill(mut x:")
        .replace(
            "    v.push(x * 3);",
            "    v.push(reset(&mut x));\n    v.push(x * 3);",
        )
        .replace(
            "#[cfg(test)]",
            "fn reset(x: &mut u32) -> u32 { *x = 0; 0 }\n\n#[cfg(test)]",
        )
        .replace("vec![0]", "vec![0, 0]");
    let patch = diff
        .replace("@@ -1,3 +1,3 @@", "@@ -1,4 +1,4 @@")
        .replace("fn fill(x:", "fn fill(mut x:")
        .replace(
            "-    v.push(x * 2);",
            "     v.push(reset(&mut x));\n-    v.push(x * 2);",
        );
    let report = check(&mutated, &patch)?;
    let payload = report
        .findings
        .iter()
        .find(|f| f.probe.family == ProbeFamily::SideEffect)
        .ok_or("missing later payload")?;
    assert_ne!(payload.class, ExposureClass::Exposed);
    for (source, fails) in [
        (mutated.clone(), false),
        (mutated.replace("x * 3", "x * 2"), false),
        (mutated.replace("v.push(x * 3);", ""), true),
    ] {
        super::source_runtime_control(&source, "mutated input", 1, fails)?;
    }
    // Distinct payloads still give the same failing oracle when neither
    // entire vector equals the independent expectation. A removed push is a
    // separate alternative, including when it alone makes the assertion pass.
    for (lead, want, old_pass, current_pass, omitted_pass) in [
        (false, "99", false, false, false),
        (false, "12", false, true, false),
        (false, "8", true, false, false),
        (false, "", false, false, true),
        (true, "12, 3", false, false, false),
        (true, "3, 12", false, true, false),
        (true, "3, 8", true, false, false),
        (true, "3", false, false, true),
        (true, "3, 8, 12", false, false, false),
        (true, "99, 12", false, false, false),
        (true, "3, 99", false, false, false),
    ] {
        let mut source = source_for("4", "", 12).replace("vec![12]", &format!("vec![{want}]"));
        let mut patch = diff.to_owned();
        if lead {
            source = source.replace("    v.push(x * 3);", "    v.push(3);\n    v.push(x * 3);");
            patch = patch.replace("@@ -1,3 +1,3 @@", "@@ -1,4 +1,4 @@").replace(
                "-    v.push(x * 2);",
                "     v.push(3);\n-    v.push(x * 2);",
            );
        }
        let report = check(&source, &patch)?;
        assert_eq!(report.findings.len(), 2);
        for finding in &report.findings {
            let exposed = !want.is_empty()
                && (old_pass
                    || current_pass
                    || (finding.probe.family == ProbeFamily::CallDeletion && omitted_pass));
            assert_eq!(
                finding.class == ExposureClass::Exposed,
                exposed,
                "{:?} with vec![{want}]",
                finding.probe.family
            );
            assert_eq!(
                finding.ripr.infect.state,
                ripr::domain::StageState::Yes,
                "values separate at four"
            );
        }
        for (side, version, passes) in [
            ("current", source.clone(), current_pass),
            ("old", source.replace("x * 3", "x * 2"), old_pass),
            (
                "omitted",
                source.replace("    v.push(x * 3);\n", ""),
                omitted_pass,
            ),
        ] {
            super::source_runtime_control(&version, &format!("{side}, vec![{want}]"), 1, !passes)?;
        }
    }
    // A one-sided diff changes push presence independently of payload folding.
    for added in [true, false] {
        let after = if added { "v.push(x);" } else { "v.push(3);" };
        let source =
            source_for("4", "", if added { 4 } else { 3 }).replace("v.push(x * 3);", after);
        let (range, body, baseline) = if added {
            (
                "-1,2 +1,3",
                "+    v.push(x);",
                source.replace("    v.push(x);\n", ""),
            )
        } else {
            (
                "-1,4 +1,3",
                "     v.push(3);\n-    v.push(x);",
                source.replace(after, "v.push(3);\n    v.push(x);"),
            )
        };
        let patch = format!(
            "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ {range} @@\n pub fn fill(x: u32, v: &mut Vec<u32>) {{\n{body}\n }}\n"
        );
        let report = check(&source, &patch)?;
        assert_eq!(report.findings.len(), 2);
        assert!(
            report
                .findings
                .iter()
                .all(|finding| finding.class == ExposureClass::Exposed)
        );
        super::source_runtime_control(&source, "one-sided current", 1, false)?;
        super::source_runtime_control(&baseline, "one-sided baseline", 1, true)?;
    }
    // A second test can activate the multiplier without comparing its
    // payload. Only a contents assertion at that input separates the versions.
    for (assertion, exposed) in [
        ("assert_eq!(more.len(), 1);", false),
        ("assert_eq!(more, vec![12]);", true),
    ] {
        let zero = source_for("0", "", 0);
        let module = zero
            .trim_end()
            .strip_suffix('}')
            .ok_or("missing test module")?;
        let source = format!(
            "{module}\n#[test]\nfn second() {{\n    let mut more = Vec::new();\n    fill(4, &mut more);\n    {assertion}\n}}\n}}\n"
        );
        let report = check(&source, diff)?;
        assert_eq!(report.findings.len(), 2);
        for finding in &report.findings {
            assert_eq!(
                finding.class == ExposureClass::Exposed,
                finding.probe.family == ProbeFamily::CallDeletion || exposed,
                "{assertion}"
            );
        }
    }
    Ok(())
}
