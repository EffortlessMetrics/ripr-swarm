//! RIPR-SPEC-0243 rule 4 through `analyze_diff`: the classifier reads the
//! changed line's removed side, and an error payload that cannot tell the
//! two versions apart reads `broad_error` / weak.
//!
//! The subject is examples 12 and 13: `throw new Error("empty")` becomes
//! `throw new Error("blank")`. Each test first pins the parsed assertion's
//! payload, then the class.

use super::*;

const OWNER: &str = "export function parse(s: string): string {\n  if (s === \"\") {\n    throw new Error(\"blank\");\n  }\n  return s;\n}\n";
const ADDED: (usize, &str) = (3, "    throw new Error(\"blank\");");
const REMOVED: &str = "    throw new Error(\"empty\");";

fn test_source(matcher: &str) -> String {
    format!(
        "import {{ parse }} from \"../src/lib\";\n\ntest(\"parse\", () => {{\n  expect(() => parse(\"\")).{matcher};\n}});\n"
    )
}

/// The finding on the changed line, with the removed side paired when
/// `with_old_line` is set.
fn finding_for(label: &str, matcher: &str, with_old_line: bool) -> Result<Finding, String> {
    let test = test_source(matcher);
    let tests = extract_tests(Path::new("tests/parse.test.ts"), &test);
    let [parsed] = tests.as_slice() else {
        return Err(format!("{label}: expected one test, got {tests:?}"));
    };
    let [assertion] = parsed.assertions.as_slice() else {
        return Err(format!(
            "{label}: expected one assertion, got {:?}",
            parsed.assertions
        ));
    };
    if assertion.oracle_kind != OracleKind::ExactErrorVariant || assertion.error_payload.is_none() {
        return Err(format!(
            "{label}: the extractor must read an exact error payload, got {assertion:?}"
        ));
    }
    finding_for_change(label, &test, with_old_line.then_some(REMOVED), ADDED.1)
}

fn finding_for_change(
    label: &str,
    test: &str,
    removed: Option<&str>,
    added: &str,
) -> Result<Finding, String> {
    let root = ts_unique_tempdir(label)?;
    ts_write_file(&root.join("src/lib.ts"), &OWNER.replace(ADDED.1, added))?;
    ts_write_file(&root.join("tests/parse.test.ts"), test)?;
    let mut changed = ChangedFile {
        path: PathBuf::from("src/lib.ts"),
        added_lines: vec![crate::analysis::diff::ChangedLine {
            line: ADDED.0,
            text: added.to_string(),
            new_side_line: ADDED.0,
        }],
        removed_lines: Vec::new(),
    };
    if let Some(removed) = removed {
        changed
            .removed_lines
            .push(crate::analysis::diff::ChangedLine {
                line: ADDED.0,
                text: removed.to_string(),
                new_side_line: ADDED.0,
            });
    }
    let result = TypeScriptAdapter.analyze_diff(
        &ts_analysis_options(root.clone()),
        &OraclePolicy::default(),
        &[changed],
    );
    let _ = std::fs::remove_dir_all(&root);
    result?
        .findings
        .into_iter()
        .find(|finding| finding.probe.location.line == ADDED.0)
        .ok_or_else(|| format!("{label}: expected a finding on the changed line"))
}

fn assert_observed_kind(finding: &Finding, kind: &str) {
    let summary = &finding.ripr.reveal.observe.summary;
    assert!(
        summary.contains(&format!("oracle kind: `{kind}`")),
        "expected `{kind}` in the observe summary: {summary}"
    );
}

/// Example 13: a class payload passes on both versions of a message-only
/// change, and `toThrow(Error)` matches every thrown error.
#[test]
fn rule4_ex13_class_payload_reads_broad_on_a_message_only_change() -> Result<(), String> {
    let finding = finding_for("rule4-ex13", "toThrow(Error)", true)?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    assert_observed_kind(&finding, "broad_error");
    Ok(())
}

/// Example 12 and its counterparts: a string payload credits when it
/// matches exactly one of the old and new messages.
#[test]
fn rule4_string_payload_credits_only_when_it_separates_the_messages() -> Result<(), String> {
    let new_message = finding_for("rule4-new-message", "toThrow(\"blank\")", true)?;
    assert_eq!(new_message.class, ExposureClass::Exposed);
    assert_observed_kind(&new_message, "exact_error_variant");

    let old_message = finding_for("rule4-old-message", "toThrow(\"empty\")", true)?;
    assert_eq!(old_message.class, ExposureClass::Exposed);

    // `"x"` is a substring of neither message: it passes on neither side.
    let neither = finding_for("rule4-neither", "toThrow(\"x\")", true)?;
    assert_eq!(neither.class, ExposureClass::WeaklyExposed);
    assert_observed_kind(&neither, "broad_error");

    // Without the removed side nothing is message-only, so the same test
    // keeps RIPR-SPEC-0097's exact reading: the guard reads the old line.
    let unpaired = finding_for("rule4-neither-unpaired", "toThrow(\"x\")", false)?;
    assert_eq!(unpaired.class, ExposureClass::Exposed);
    assert_observed_kind(&unpaired, "exact_error_variant");
    Ok(())
}

/// #6594. The selected assertion and its credit on this edit are distinct.
/// The class still records a miss, and the recommendation must not prescribe
/// the same class check that already failed to distinguish these messages.
#[test]
fn a_message_miss_explains_the_extracted_assertion_and_its_usable_strength() -> Result<(), String> {
    use crate::domain::ConfidenceCap;

    for (label, matcher) in [
        ("class", "toThrow(Error)"),
        ("neither", "toThrow(\"other\")"),
    ] {
        let finding = finding_for(label, matcher, true)?;
        let [row] = finding.related_tests.as_slice() else {
            return Err(format!("{label}: expected one related test"));
        };
        assert_eq!(row.oracle_kind, OracleKind::ExactErrorVariant);
        assert_eq!(row.oracle_strength, OracleStrength::Strong);
        assert_eq!(finding.class, ExposureClass::WeaklyExposed);
        assert_observed_kind(&finding, "broad_error");
        let observe = &finding.ripr.reveal.observe;
        assert_eq!(observe.state, StageState::Weak);
        assert!(
            observe.summary.contains("`exact_error_variant`"),
            "{}",
            observe.summary
        );
        assert!(
            finding
                .confidence_basis
                .contains(&ConfidenceCap::ObservationNotConfirmed)
        );
        assert!(
            !finding
                .confidence_basis
                .contains(&ConfidenceCap::OracleBelowStrong)
        );
        let next = finding
            .recommended_next_step
            .as_deref()
            .ok_or("missing next step")?;
        assert!(next.contains("matches only one"), "{next}");
        assert!(!next.contains("class reference"), "{next}");
    }
    Ok(())
}

#[test]
fn message_advice_requires_two_distinct_readable_messages_and_an_exact_check() -> Result<(), String>
{
    let class = test_source("toThrow(Error)");
    let mixed =
        format!("{class}\ntest('pin', () => {{ expect(() => parse('')).toThrow('blank'); }});\n");
    let findings = [
        finding_for_change(
            "cause-only",
            &class,
            Some(r#"    throw new Error("blank", { cause: "old" });"#),
            r#"    throw new Error("blank", { cause: "new" });"#,
        )?,
        finding_for_change(
            "opaque",
            &class,
            Some(r#"    throw new Error("empty " + s);"#),
            r#"    throw new Error("blank " + s);"#,
        )?,
        finding_for_change("bare", &test_source("toThrow()"), Some(REMOVED), ADDED.1)?,
        finding_for_change("unpaired", &class, None, ADDED.1)?,
        finding_for_change("mixed", &mixed, Some(REMOVED), ADDED.1)?,
    ];
    assert_observed_kind(&findings[0], "broad_error");
    assert_eq!(
        findings[0].related_tests[0].oracle_kind,
        OracleKind::ExactErrorVariant
    );
    assert_observed_kind(&findings[4], "exact_error_variant");
    for finding in findings {
        let observe = &finding.ripr.reveal.observe;
        assert!(
            !observe.summary.contains("Effective oracle kind"),
            "{}",
            observe.summary
        );
        let next = finding.recommended_next_step.as_deref().unwrap_or_default();
        assert!(!next.contains("matches only one"), "{next}");
    }
    Ok(())
}
