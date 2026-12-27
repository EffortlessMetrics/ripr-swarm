//! The Julia preview repair loop on `fixtures/julia_preview/SmallNumerics`:
//! edit, `check`, add the one test, `check` again. `reproduce.jl` in that
//! directory runs the same edits and tests in Julia. Static evidence only.
#![cfg(feature = "lang-julia")]

use ripr::config::RiprConfig;
use ripr::domain::LanguageId;
use ripr::{CheckInput, CheckOutput, Mode, OutputFormat, check_workspace_with_config};
use std::fs;
use std::path::{Path, PathBuf};

const SOURCE: &str = "src/SmallNumerics.jl";

struct Case {
    name: &'static str,
    line: usize,
    from: &'static str,
    to: &'static str,
    class: &'static str,
    /// Text the finding must hold: the missing check, or why it is unknown.
    says: &'static str,
    /// The one-line test that notices the edit, and the class once it exists.
    added: Option<(&'static str, &'static str)>,
}

const CASES: &[Case] = &[
    // The generic method's equal case is asserted; the BigInt method's is not.
    Case {
        name: "bigint_method_boundary",
        line: 24,
        from: "k > n",
        to: "k >= n",
        class: "weakly_exposed",
        says: "k == n",
        added: Some(("@test falling(big(5), big(5)) == 1", "exposed")),
    },
    Case {
        name: "generic_method_boundary_asserted",
        line: 12,
        from: "k > n",
        to: "k >= n",
        class: "exposed",
        says: "already asserts",
        added: None,
    },
    Case {
        name: "domain_edge_type_checks_only",
        line: 35,
        from: ">=",
        to: ">",
        class: "weakly_exposed",
        says: "xf == -1",
        added: Some(("@test logrisk(-1.0) === -Inf", "exposed")),
    },
    Case {
        name: "array_value_shape_checks_only",
        line: 46,
        from: "x .- m",
        to: "x .+ m",
        class: "weakly_exposed",
        says: "none asserts the value",
        added: Some((
            "@test center([1.0, 2.0, 6.0]) == [-2.0, -1.0, 3.0]",
            "exposed",
        )),
    },
    Case {
        name: "chain_boundary_asserted",
        line: 49,
        from: "x < 1",
        to: "x <= 1",
        class: "exposed",
        says: "already asserts",
        added: None,
    },
    // The gap is real, but the method exists only after `@eval` runs.
    Case {
        name: "generated_method_unknown",
        line: 40,
        from: "<= 1",
        to: "< 1",
        class: "static_unknown",
        says: "@eval",
        added: Some((
            "@test SmallNumerics.safe_asin(1.0) == asin(1.0)",
            "static_unknown",
        )),
    },
];

#[test]
fn each_edit_gets_its_verdict_and_the_added_test_changes_it() -> Result<(), String> {
    let mut wrong = Vec::new();
    for case in CASES {
        let (root, diff) = stage(case)?;
        let before = check(&root, &diff)?;
        let Some(finding) = on_edit(&before, case) else {
            wrong.push(format!("{}: no finding on the edited line", case.name));
            continue;
        };
        let rendered = format!("{finding:?}");
        if finding.class.as_str() != case.class || !rendered.contains(case.says) {
            wrong.push(format!(
                "{}: {} without {:?}: {rendered}",
                case.name,
                finding.class.as_str(),
                case.says
            ));
        }
        let gap = finding.canonical_gap.as_ref().map(|gap| gap.id.clone());
        let Some((added, class)) = case.added else {
            continue;
        };
        let tests = root.join("test/runtests.jl");
        let suite = fs::read_to_string(&tests).map_err(|e| e.to_string())?;
        fs::write(&tests, format!("{suite}\n{added}\n")).map_err(|e| e.to_string())?;
        let after = check(&root, &diff)?;
        let Some(finding) = on_edit(&after, case) else {
            wrong.push(format!("{}: no finding after the added test", case.name));
            continue;
        };
        if finding.class.as_str() != class {
            wrong.push(format!(
                "{} after `{added}`: {}",
                case.name,
                finding.class.as_str()
            ));
        }
        // `ripr outcome` pairs the two checks by this id.
        if finding.canonical_gap.as_ref().map(|gap| gap.id.clone()) != gap || gap.is_none() {
            wrong.push(format!("{}: the gap id moved with a test edit", case.name));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    Ok(())
}

/// A failing suite cannot be described as passing evidence, and no static
/// result may claim a runtime outcome.
#[test]
fn unknown_findings_carry_a_stop_reason_and_no_suggested_edit_packet() -> Result<(), String> {
    for case in CASES.iter().filter(|case| case.class.ends_with("unknown")) {
        let (root, diff) = stage(case)?;
        let output = check(&root, &diff)?;
        let finding = on_edit(&output, case).ok_or("no finding")?;
        assert!(!finding.stop_reasons.is_empty(), "{}", case.name);
        assert!(finding.missing.is_empty(), "{}", case.name);
        assert!(finding.static_limit_kind.is_some(), "{}", case.name);
    }
    Ok(())
}

#[test]
fn a_test_only_change_is_reported_as_evidence_not_as_clean() -> Result<(), String> {
    let root = copy("test_only")?;
    let diff = "diff --git a/test/reals.jl b/test/reals.jl\n--- a/test/reals.jl\n+++ b/test/reals.jl\n@@ -28,1 +28,1 @@\n-    @test spread(3, 5) == 9\n+    @test spread(3, 5) == 2\n";
    let output = check(&root, diff)?;
    assert!(output.findings.is_empty());
    assert!(format!("{output:?}").contains("EvidenceOnlyChange"));
    Ok(())
}

fn on_edit<'a>(output: &'a CheckOutput, case: &Case) -> Option<&'a ripr::Finding> {
    output.findings.iter().find(|finding| {
        finding.probe.location.line == case.line && finding.probe.expression.contains(case.to)
    })
}

fn copy(name: &str) -> Result<PathBuf, String> {
    let fixture =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/julia_preview/SmallNumerics");
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("julia_preview")
        .join(name);
    for file in [
        "Project.toml",
        "ripr.toml",
        SOURCE,
        "test/runtests.jl",
        "test/integers.jl",
        "test/reals.jl",
    ] {
        let target = root.join(file);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let text = fs::read_to_string(fixture.join(file)).map_err(|e| format!("{file}: {e}"))?;
        fs::write(target, text).map_err(|e| e.to_string())?;
    }
    Ok(root)
}

/// The package with the edit applied, and the diff that made it.
fn stage(case: &Case) -> Result<(PathBuf, String), String> {
    let root = copy(case.name)?;
    let path = root.join(SOURCE);
    let text = fs::read_to_string(&path).map_err(|e| e.to_string())?;
    let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
    let slot = case
        .line
        .checked_sub(1)
        .and_then(|index| lines.get_mut(index))
        .ok_or("line out of range")?;
    let before = slot.clone();
    if before.matches(case.from).count() != 1 {
        return Err(format!(
            "{}: {:?} is not on {before:?}",
            case.name, case.from
        ));
    }
    *slot = before.replace(case.from, case.to);
    let diff = format!(
        "diff --git a/{SOURCE} b/{SOURCE}\n--- a/{SOURCE}\n+++ b/{SOURCE}\n@@ -{line},1 +{line},1 @@\n-{before}\n+{slot}\n",
        line = case.line
    );
    let edited = lines.join("\n") + "\n";
    fs::write(&path, edited).map_err(|e| e.to_string())?;
    Ok((root, diff))
}

fn check(root: &Path, diff: &str) -> Result<CheckOutput, String> {
    let diff_file = root.join("diff.patch");
    fs::write(&diff_file, diff).map_err(|e| e.to_string())?;
    let mut config = RiprConfig::default();
    config.languages.enabled = vec![LanguageId::Julia];
    check_workspace_with_config(
        CheckInput {
            root: root.to_path_buf(),
            diff_file: Some(diff_file),
            mode: Mode::Ready,
            format: OutputFormat::Json,
            include_unchanged_tests: true,
            ..CheckInput::default()
        },
        &config,
    )
}
