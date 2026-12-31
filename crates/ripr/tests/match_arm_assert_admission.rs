//! Public assertion execution admission controls for MatchArm (#7788).
use ripr::{
    CheckInput, CheckOutput, ExposureClass, Finding, Mode, OutputFormat, ProbeFamily,
    check_workspace, render_check,
};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
struct Scratch(PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
fn scratch() -> Result<Scratch, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let root = Scratch(std::env::temp_dir().join(format!(
        "ripr-matcharm-admission-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    )));
    std::fs::create_dir_all(root.0.join("src")).map_err(|e| e.to_string())?;
    Ok(root)
}
fn analyze_output(definition: &str, body: &str) -> Result<CheckOutput, String> {
    let root = scratch()?;
    for (path, text) in [
        (
            "Cargo.toml",
            include_str!("../../../fixtures/match_arm_shadowed_assert/input/Cargo.toml").to_owned(),
        ),
        (
            "src/lib.rs",
            format!(
                "{}{}",
                if body == GLOB_BINDABLE_BODY {
                    NO_STD
                } else {
                    ""
                },
                include_str!("../../../fixtures/match_arm_shadowed_assert/input/src/lib.rs")
            ),
        ),
        (
            "diff.patch",
            include_str!("../../../fixtures/match_arm_shadowed_assert/diff.patch").to_owned(),
        ),
        (
            "src/tests.rs",
            format!(
                "{definition}\n#[test]\nfn checks_unknown() {{\nlet argv = [\"cargo\", \"test\", \"--locked\", \"-p\", \"alpha\", \"--test\", \"plain_probe\", \"--mystery\"].map(str::to_owned);\nlet actual = super::selection_request(&argv);\n{body}\n}}\n"
            ),
        ),
    ] {
        std::fs::write(root.0.join(path), text).map_err(|e| e.to_string())?;
    }
    let output = check_workspace(CheckInput {
        root: root.0.clone(),
        diff_file: Some(root.0.join("diff.patch")),
        mode: Mode::Ready,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    let findings: Vec<_> = output
        .findings
        .iter()
        .filter(|f| f.probe.family == ProbeFamily::MatchArm)
        .collect();
    assert_eq!(findings.len(), 1, "{output:?}");
    Ok(output)
}

/// The repository grip and the changed-arm finding must agree about which
/// equality actually compares the price. All sources share the same arm edit.
#[test]
fn a_rebound_equality_supplies_no_match_arm_discriminator() -> Result<(), String> {
    const REBOUND: &str =
        include_str!("../../../fixtures/rust_match_arm_rebound_assert_eq/input/src/lib.rs");
    const STANDARD: &str = include_str!(
        "../../../fixtures/evidence-promotion-honesty-corpus/repo-exposure-subjects/unselected-match-arm/src/lib.rs"
    );
    const LATE: &str = include_str!(
        "../../../fixtures/evidence-promotion-honesty-corpus/repo-exposure-subjects/late-assert-eq-definition-match-arms/src/lib.rs"
    );
    const LARGE_CALL: &str = "assert_eq!(price_cents(Size::Large), 500)";
    let mixed = REBOUND.replace(LARGE_CALL, &format!("::std::{LARGE_CALL}"));
    for (case, source, compared) in [
        ("rebound", REBOUND, false),
        ("standard", STANDARD, true),
        ("late definition", LATE, true),
        ("one genuine equality", mixed.as_str(), true),
    ] {
        let root = scratch()?;
        let patch = root.0.join("change.diff");
        std::fs::write(root.0.join("src/lib.rs"), source).map_err(|e| e.to_string())?;
        std::fs::write(
            root.0.join("Cargo.toml"),
            include_str!("../../../fixtures/rust_match_arm_rebound_assert_eq/input/Cargo.toml"),
        )
        .map_err(|e| e.to_string())?;
        std::fs::write(
            &patch,
            include_str!("../../../fixtures/rust_match_arm_rebound_assert_eq/diff.patch"),
        )
        .map_err(|e| e.to_string())?;
        let output = check_workspace(CheckInput {
            root: root.0.clone(),
            diff_file: Some(patch),
            mode: Mode::Draft,
            format: OutputFormat::Json,
            ..CheckInput::default()
        })?;
        let [arm] = output.findings.as_slice() else {
            return Err(format!(
                "{case}: expected one changed arm, got {:?}",
                output.findings
            ));
        };
        assert_eq!(arm.probe.family, ProbeFamily::MatchArm, "{case}");
        assert_eq!(arm.probe.expression, "Size::Large =>", "{case}");
        assert_eq!(
            arm.class == ExposureClass::Exposed,
            compared,
            "{case}: {arm:?}"
        );
        assert_eq!(
            arm.ripr.reveal.discriminate.state.as_str() == "yes",
            compared,
            "{case}"
        );
        if !compared {
            let text = render_check(&output, &OutputFormat::Human)?;
            assert!(text.contains("Not credited: `assert_eq!`"), "{text}");
            assert!(text.contains("defines a macro named `assert_eq`"), "{text}");
        }
        let format = OutputFormat::RepoExposureJson;
        let inventory = ripr::app::repo_seam_inventory_input(CheckInput {
            root: root.0.clone(),
            mode: Mode::Draft,
            format,
            ..CheckInput::default()
        });
        let document: serde_json::Value =
            serde_json::from_str(&render_check(&inventory, &format)?).map_err(|e| e.to_string())?;
        let seams = document["seams"].as_array().ok_or("missing seams")?;
        let arms: Vec<_> = seams
            .iter()
            .filter(|seam| seam["kind"] == "match_arm" && seam["expression"] == "Size::Large =>")
            .collect();
        let [arm] = arms.as_slice() else {
            return Err(format!(
                "{case}: expected one repository seam, got {arms:?}"
            ));
        };
        let grip = if compared {
            "strongly_gripped"
        } else {
            "discrimination_unknown"
        };
        assert_eq!(arm["grip_class"], grip, "{case}: {arm}");
    }
    Ok(())
}
fn analyze(definition: &str, body: &str) -> Result<Finding, String> {
    analyze_output(definition, body)?
        .findings
        .into_iter()
        .find(|finding| finding.probe.family == ProbeFamily::MatchArm)
        .ok_or("MatchArm must be present".to_string())
}
fn check(definition: &str, body: &str, admitted: bool) -> Result<(), String> {
    let finding = analyze(definition, body)?;
    assert_eq!(
        format!("{:?}", finding.ripr.reveal.observe.state) == "Yes",
        admitted,
        "{finding:?}"
    );
    assert_eq!(finding.related_tests.len(), 1, "{finding:?}");
    let related = &finding.related_tests[0];
    if admitted {
        assert_eq!(
            format!("{:?}", related.oracle_strength),
            "Strong",
            "{finding:?}"
        );
    } else {
        assert!(related.oracle.is_none(), "{finding:?}");
        assert_eq!(
            format!("{:?}", related.oracle_strength),
            "None",
            "{finding:?}"
        );
        assert_eq!(
            format!("{:?}", related.oracle_kind),
            "Unknown",
            "{finding:?}"
        );
        assert_eq!(
            format!("{:?}", finding.ripr.reveal.discriminate.state),
            "No",
            "{finding:?}"
        );
    }
    Ok(())
}
#[test]
fn direct_and_eager_helper_assertions_remain_admitted() -> Result<(), String> {
    check(
        "",
        "assert!(matches!(actual, super::SelectionRequest::Unresolved(_)));",
        true,
    )?;
    check(
        "fn verify(actual: super::SelectionRequest) { assert!(matches!(actual, super::SelectionRequest::Unresolved(_))); }",
        "verify(actual);",
        true,
    )?;
    check(
        "fn verify() {\nlet argv = [\"cargo\", \"test\", \"--locked\", \"-p\", \"alpha\", \"--test\", \"plain_probe\", \"--mystery\"].map(str::to_owned);\nlet actual = super::selection_request(&argv);\nassert!(matches!(actual, super::SelectionRequest::Unresolved(_)));\n}",
        "verify();",
        true,
    )
}
#[test]
fn shadowed_and_skipped_assertions_are_refused() -> Result<(), String> {
    check(
        "macro_rules! assert { ($cond:expr) => { let _ = $cond; }; }",
        "assert!(matches!(actual, super::SelectionRequest::Unresolved(_)));",
        false,
    )?;
    check(
        "",
        "if false { assert!(matches!(actual, super::SelectionRequest::Unresolved(_))); }",
        false,
    )?;
    check(
        "",
        "let _unused = || { assert!(matches!(actual, super::SelectionRequest::Unresolved(_))); };",
        false,
    )?;
    check("", "let _ = actual;", false)
}
#[test]
fn shadowed_and_deferred_helper_assertions_are_refused() -> Result<(), String> {
    let helper = "fn verify(actual: super::SelectionRequest) { assert!(matches!(actual, super::SelectionRequest::Unresolved(_))); }";
    check(helper, "if false { verify(actual); }", false)?;
    check(helper, "let _unused = || { verify(actual); };", false)?;
    check(
        &format!("macro_rules! assert {{ ($cond:expr) => {{ let _ = $cond; }}; }}\n{helper}"),
        "verify(actual);",
        false,
    )
}
/// `vec!` is a name a foreign glob can bind in a `no_std` crate; a glob cannot
/// rebind the bare `assert!` or `matches!` (#16060), nor `vec!` where the `std`
/// prelude has it too (#21719).
const GLOB_BINDABLE_BODY: &str =
    "let _ = vec![0u8];\nassert!(matches!(actual, super::SelectionRequest::Unresolved(_)));";
/// It stands on the line of the first item, so the diff's line numbers hold.
const NO_STD: &str = "#![no_std] extern crate std; ";
#[test]
fn plain_import_binding_the_std_root_keeps_the_glob_foreign() -> Result<(), String> {
    let body = GLOB_BINDABLE_BODY;
    check("use other::std;\nuse std::prelude::v1::*;", body, false)
}
#[test]
fn self_import_binding_the_std_root_keeps_the_glob_foreign() -> Result<(), String> {
    let body = GLOB_BINDABLE_BODY;
    check(
        "use other::std::{self};\nuse std::prelude::v1::*;",
        body,
        false,
    )
}
#[test]
fn grouped_and_nested_imports_binding_the_std_root_keep_the_glob_foreign() -> Result<(), String> {
    let body = GLOB_BINDABLE_BODY;
    for binding in [
        "use other::{std};",
        "use other::{inner::{std}};",
        "use r#std;",
    ] {
        check(&format!("{binding}\nuse std::prelude::v1::*;"), body, false)?;
    }
    Ok(())
}
#[test]
fn unrelated_assertion_remains_unconfirmed() -> Result<(), String> {
    let finding = analyze("", "assert!(true);")?;
    assert_ne!(finding.class, ExposureClass::Exposed, "{finding:?}");
    assert_ne!(
        format!("{:?}", finding.ripr.reveal.discriminate.state),
        "Yes",
        "{finding:?}"
    );
    Ok(())
}
#[test]
fn unestablished_plain_assertion_names_its_macro_in_human_and_json() -> Result<(), String> {
    let output = analyze_output("use rayon::prelude::*;", GLOB_BINDABLE_BODY)?;
    let finding = output
        .findings
        .iter()
        .find(|finding| finding.probe.family == ProbeFamily::MatchArm)
        .ok_or("MatchArm must be present")?;
    assert_eq!(finding.class, ExposureClass::StaticUnknown, "{finding:?}");
    for format in [
        OutputFormat::Human,
        OutputFormat::HumanFull,
        OutputFormat::Json,
    ] {
        let text = render_check(&output, &format)?;
        assert!(text.contains("`assert!`"), "{text}");
        assert!(!text.contains("`assert_eq!`"), "{text}");
    }
    Ok(())
}

#[test]
fn shadowed_reachable_unrevealed_assertion_names_its_macro_in_all_formats() -> Result<(), String> {
    let output = analyze_output(
        "macro_rules! assert { ($cond:expr) => { let _ = $cond; }; }",
        "assert!(matches!(actual, super::SelectionRequest::Unresolved(_)));",
    )?;
    let finding = output
        .findings
        .iter()
        .find(|finding| finding.probe.family == ProbeFamily::MatchArm)
        .ok_or("MatchArm must be present")?;
    assert_eq!(
        finding.class,
        ExposureClass::ReachableUnrevealed,
        "{finding:?}"
    );
    for format in [
        OutputFormat::Human,
        OutputFormat::HumanFull,
        OutputFormat::Json,
    ] {
        let text = render_check(&output, &format)?;
        if format == OutputFormat::Human {
            assert!(text.contains("standard `assert!`"), "{text}");
            assert!(text.contains("Not credited: `assert!`"), "{text}");
        }
        // Full human and JSON retain their existing refusal representation.
        assert!(
            text.contains("rust_assertion_context_unestablished"),
            "{text}"
        );
        assert!(!text.contains("`assert_eq!`"), "{text}");
    }
    Ok(())
}
