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
    let [assertion] = parsed_assertions(label, &test)?.try_into().map_err(
        |assertions: Vec<TypeScriptAssertion>| {
            format!("{label}: expected one assertion, got {assertions:?}")
        },
    )?;
    if assertion.oracle_kind != OracleKind::ExactErrorVariant || assertion.error_payload.is_none() {
        return Err(format!(
            "{label}: the extractor must read an exact error payload, got {assertion:?}"
        ));
    }
    let removed = with_old_line.then_some((ADDED.0, REMOVED));
    finding_in(label, OWNER, Some(ADDED), removed, &test, ADDED.0)
}

/// [`finding_for`] for another pair of thrown messages on the same line.
fn finding_for_change(
    label: &str,
    test: &str,
    removed: Option<&str>,
    added: &str,
) -> Result<Finding, String> {
    finding_in(
        label,
        &OWNER.replace(ADDED.1, added),
        Some((ADDED.0, added)),
        removed.map(|text| (ADDED.0, text)),
        test,
        ADDED.0,
    )
}

/// The assertions of the one test in `test`.
fn parsed_assertions(label: &str, test: &str) -> Result<Vec<TypeScriptAssertion>, String> {
    let tests = extract_tests(Path::new("tests/parse.test.ts"), test);
    let [parsed] = tests.as_slice() else {
        return Err(format!("{label}: expected one test, got {tests:?}"));
    };
    Ok(parsed.assertions.clone())
}

/// The finding on `line` of `src/lib.ts` for one changed line pair.
fn finding_in(
    label: &str,
    owner: &str,
    added: Option<(usize, &str)>,
    removed: Option<(usize, &str)>,
    test: &str,
    line: usize,
) -> Result<Finding, String> {
    let root = ts_unique_tempdir(label)?;
    ts_write_file(&root.join("src/lib.ts"), owner)?;
    ts_write_file(&root.join("tests/parse.test.ts"), test)?;
    let changed_line = |(line, text): (usize, &str)| crate::analysis::diff::ChangedLine {
        line,
        text: text.to_string(),
        new_side_line: line,
    };
    let changed = ChangedFile {
        path: PathBuf::from("src/lib.ts"),
        added_lines: added.into_iter().map(changed_line).collect(),
        removed_lines: removed.into_iter().map(changed_line).collect(),
    };
    let result = TypeScriptAdapter.analyze_diff(
        &ts_analysis_options(root.clone()),
        &OraclePolicy::default(),
        &[changed],
    );
    let _ = std::fs::remove_dir_all(&root);
    result?
        .findings
        .into_iter()
        .find(|finding| finding.probe.location.line == line)
        .ok_or_else(|| format!("{label}: expected a finding on line {line}"))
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

    // Without the removed side the line is a new throw of `"blank"`. A test
    // that passes with it and needs `"x"` saw another error (#22811); one
    // that needs `"blank"` keeps RIPR-SPEC-0097's exact reading.
    let unpaired = finding_for("rule4-neither-unpaired", "toThrow(\"x\")", false)?;
    assert_eq!(unpaired.class, ExposureClass::WeaklyExposed);
    assert_observed_kind(&unpaired, "broad_error");
    let own = finding_for("rule4-own-unpaired", "toThrow(\"blank\")", false)?;
    assert_eq!(own.class, ExposureClass::Exposed);
    assert_observed_kind(&own, "exact_error_variant");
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

/// #19535 beside #6594: when the asserted callback is the gap, the message
/// may already match only one version, so neither line asks for that.
#[test]
fn a_payload_of_another_callback_is_not_called_a_message_miss() -> Result<(), String> {
    let test_with = |binding: &str, observed: &str| {
        format!(
            "import {{ parse }} from \"../src/lib\";\nimport {{ other, wrap }} from \"../src/other\";\n\ntest(\"parse\", () => {{\n  parse(\"a\");\n{binding}  expect({observed}).toThrow(\"blank\");\n}});\n"
        )
    };
    for (label, binding, observed, summary, next_step) in [
        (
            "other-callback",
            "",
            "() => other(\"\")",
            "checks a callback that does not call `parse`",
            "callback does not call the edited function `parse`",
        ),
        (
            "unread-callback",
            "  const run = wrap();\n",
            "run",
            "is not tied to a call of `parse`",
            "broad error evidence does not establish the missing check",
        ),
    ] {
        let finding =
            finding_for_change(label, &test_with(binding, observed), Some(REMOVED), ADDED.1)?;
        assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{label}");
        assert_observed_kind(&finding, "broad_error");
        let observe = &finding.ripr.reveal.observe.summary;
        assert!(observe.contains(summary), "{label}: {observe}");
        assert!(!observe.contains("two messages"), "{label}: {observe}");
        let next = finding.recommended_next_step.as_deref().unwrap_or_default();
        assert!(next.contains(next_step), "{label}: {next}");
        assert!(!next.contains("matches only one"), "{label}: {next}");
    }
    Ok(())
}

/// #18987: a template literal with no `${...}` substitution is exactly a
/// string, so `toThrow(`blank`)` reads as `toThrow("blank")` does, both in
/// the extractor and in the message-change guard.
#[test]
fn substitution_free_template_payload_reads_as_its_string() -> Result<(), String> {
    let [assertion] = parsed_assertions("template-extract", &test_source("toThrow(`blank`)"))?
        .try_into()
        .map_err(|assertions: Vec<TypeScriptAssertion>| format!("{assertions:?}"))?;
    assert_eq!(
        assertion.error_payload,
        Some(TypeScriptErrorPayload {
            expected: "`blank`".to_string(),
            kind: TypeScriptErrorPayloadKind::ThrowsLiteral,
        })
    );

    let new_message = finding_for("template-new-message", "toThrow(`blank`)", true)?;
    assert_eq!(new_message.class, ExposureClass::Exposed);
    assert_observed_kind(&new_message, "exact_error_variant");

    let old_message = finding_for("template-old-message", "toThrow(`empty`)", true)?;
    assert_eq!(old_message.class, ExposureClass::Exposed);
    assert_observed_kind(&old_message, "exact_error_variant");

    // A substring of neither message passes on both versions.
    let neither = finding_for("template-neither", "toThrow(`x`)", true)?;
    assert_eq!(neither.class, ExposureClass::WeaklyExposed);
    assert_observed_kind(&neither, "broad_error");

    // The same holds when the thrown messages are templates too.
    let owner = OWNER.replace("\"blank\"", "`blank`");
    let template_throws = |label: &str, matcher: &str| {
        finding_in(
            label,
            &owner,
            Some((3, "    throw new Error(`blank`);")),
            Some((3, "    throw new Error(`empty`);")),
            &test_source(matcher),
            3,
        )
    };
    let credited = template_throws("template-both-old", "toThrow(`empty`)")?;
    assert_eq!(credited.class, ExposureClass::Exposed);
    let uncredited = template_throws("template-both-neither", "toThrow(`x`)")?;
    assert_eq!(uncredited.class, ExposureClass::WeaklyExposed);
    assert_observed_kind(&uncredited, "broad_error");
    Ok(())
}

/// #18987: a template with a substitution, or one holding a backslash
/// escape, is not read as a fixed string; it keeps the broad reading.
#[test]
fn template_payload_with_substitution_or_escape_stays_broad() -> Result<(), String> {
    for matcher in [
        "toThrow(`bl${\"a\"}nk`)",
        "toThrow(`blank\\n`)",
        "toThrow(`bl\\${a}nk`)",
        "rejects.toThrow(`${reason}`)",
    ] {
        let assertions = parsed_assertions(matcher, &test_source(matcher))?;
        assert!(
            assertions.iter().all(|assertion| {
                assertion.error_payload.is_none()
                    && assertion.oracle_kind != OracleKind::ExactErrorVariant
            }),
            "{matcher}: {assertions:?}"
        );
    }
    let finding = finding_in(
        "template-substitution",
        OWNER,
        Some(ADDED),
        Some((ADDED.0, REMOVED)),
        &test_source("toThrow(`bl${\"a\"}nk`)"),
        ADDED.0,
    )?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    assert_observed_kind(&finding, "broad_error");
    Ok(())
}

/// #18987 (es-toolkit `trimEnd`): deleting the `throw` is caught by a
/// `toThrow` whose message is a substitution-free template, as it is by
/// the same message in quotes; a template with a substitution stays weak.
#[test]
fn deleted_throw_is_exposed_by_a_template_message_payload() -> Result<(), String> {
    let owner =
        "export function parse(s: string): string {\n  if (s === \"\") {\n  }\n  return s;\n}\n";
    let deleted = |label: &str, matcher: &str| {
        finding_in(
            label,
            owner,
            None,
            Some((3, "    throw new Error(`blank input`);")),
            &test_source(matcher),
            3,
        )
    };
    let quoted = deleted("deleted-quoted", "toThrow(\"blank input\")")?;
    assert_eq!(quoted.class, ExposureClass::Exposed);
    let template = deleted("deleted-template", "toThrow(`blank input`)")?;
    assert_eq!(template.class, ExposureClass::Exposed);
    assert_observed_kind(&template, "exact_error_variant");
    let substituted = deleted("deleted-substituted", "toThrow(`blank ${\"input\"}`)")?;
    assert_eq!(substituted.class, ExposureClass::WeaklyExposed);
    assert_observed_kind(&substituted, "broad_error");
    Ok(())
}
