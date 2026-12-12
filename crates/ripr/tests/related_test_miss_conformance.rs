//! Shared related-test contract (#5567, RIPR-SPEC-0224). Reuse retained
//! language reports and exercise the actual TypeScript producer and renderer.
//! A miss describes the evidence for one row. It cannot supply a decision.

#![cfg(feature = "lang-typescript")]

use ripr::config::RiprConfig;
use ripr::domain::{
    LanguageId, ProbeFamily, RelatedTest, RelatedTestMiss as Miss, RelatedTestMissSupport,
    RelatedTestRole,
};
use ripr::{
    CheckInput, CheckOutput, Mode, OutputFormat, check_workspace_with_config, render_check,
};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{fs, path::Path};

const SPEC: &str =
    include_str!("../../../docs/specs/RIPR-SPEC-0224-examined-test-miss-evidence.md");

fn fixture(name: &str) -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures")
        .join(name)
}

/// Read the normative capability table, including its explicit Perl v1
/// boundary. Both script languages share the TypeScript producer.
fn supports(language: &str, token: &str) -> Result<bool, String> {
    let adapter = match language {
        "rust" => "Rust",
        "python" => "Python",
        "typescript" | "javascript" => "TypeScript",
        "perl" => "Perl v1",
        _ => return Err(format!("unknown producer {language}")),
    };
    let mut table = SPEC
        .split_once("### Adapter capability table")
        .ok_or("missing capability table")?
        .1
        .lines()
        .skip_while(|line| !line.starts_with("| miss |"))
        .take_while(|line| line.starts_with('|'));
    let column = table
        .next()
        .ok_or("missing header")?
        .split('|')
        .position(|cell| cell.trim() == adapter)
        .ok_or("missing producer")?;
    let key = format!("| `{token}` |");
    let row = table
        .find(|line| line.starts_with(&key))
        .ok_or_else(|| format!("undocumented miss {token}"))?;
    Ok(row
        .split('|')
        .nth(column)
        .ok_or("missing capability")?
        .trim_start()
        .starts_with("yes"))
}

#[test]
fn retained_reports_share_miss_tokens_without_inventing_reasons() -> Result<(), String> {
    // These are selected production rows. Other Rust findings can retain a
    // static relation miss for a neighbour even when the owner is exposed.
    for (language, name, class, expected) in [
        (
            "rust",
            "boundary_gap",
            "weakly_exposed",
            Some(Miss::MissingInput),
        ),
        (
            "rust",
            "assertion_shaped_control_production_owner",
            "exposed",
            None,
        ),
        (
            "rust",
            "constant_declaration_probe_reconciliation",
            "static_unknown",
            None,
        ),
        (
            "python",
            "python_api_json_field_repair_gap",
            "weakly_exposed",
            Some(Miss::WeakAssertion),
        ),
        (
            "python",
            "python_adversarial_attribute_sink_other_receiver",
            "weakly_exposed",
            None,
        ),
        (
            "python",
            "python_approx_default_band_rejects",
            "exposed",
            None,
        ),
        (
            "python",
            "python_approx_default_band_absorbs",
            "static_unknown",
            None,
        ),
        (
            "typescript",
            "typescript_dynamic_assertion_unresolved",
            "weakly_exposed",
            Some(Miss::ObservationUnconfirmed),
        ),
        (
            "typescript",
            "typescript_added_fallback_member_write",
            "weakly_exposed",
            None,
        ),
        (
            "typescript",
            "typescript_jest_vitest_assertion_facts",
            "exposed",
            None,
        ),
        (
            "javascript",
            "javascript_chain_identity_shared_boolean",
            "weakly_exposed",
            Some(Miss::AssertionNotObserving),
        ),
        (
            "javascript",
            "javascript_awaited_registration",
            "exposed",
            None,
        ),
        (
            "javascript",
            "javascript_commonjs_inline_export_private_value_reached",
            "static_unknown",
            None,
        ),
        (
            "perl",
            "perl_return_without_concrete_discriminator",
            "weakly_exposed",
            Some(Miss::ObservationUnconfirmed),
        ),
        (
            "perl",
            "perl_direct_owner_advisory_positive",
            "weakly_exposed",
            None,
        ),
        (
            "perl",
            "perl_sink_aligned_positive_control",
            "exposed",
            None,
        ),
        (
            "perl",
            "perl_dynamic_require_eval_dispatch",
            "static_unknown",
            None,
        ),
    ] {
        let path = if language == "perl" {
            fixture("evidence-promotion-honesty-corpus/reports").join(format!("{name}.json"))
        } else {
            fixture(name).join("expected/check.json")
        };
        let bytes = fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        let report: Value = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
        let finding = &report["findings"][0];
        assert_eq!(finding["language"], language, "{name}");
        assert_eq!(finding["classification"], class, "{name}");
        if name == "perl_direct_owner_advisory_positive" {
            assert_eq!(
                finding["activation"]["missing_discriminators"][0]["value"],
                "$amount == $threshold"
            );
        }
        let rows = finding["related_tests"]
            .as_array()
            .ok_or_else(|| format!("missing rows in {name}"))?;
        assert!(!rows.is_empty(), "{name}");
        for row in rows {
            if let Some(miss) = expected {
                let token = miss.as_str();
                assert!(supports(language, token)?, "{language}: {token}");
                assert_eq!(row["miss"], token, "{name}");
                let why = row["why"].as_str().ok_or("missing explanation")?;
                assert!(!why.trim().is_empty(), "{name}");
                match miss {
                    Miss::ObservationUnconfirmed => {
                        assert!(why.contains("could not confirm"), "{why}")
                    }
                    Miss::AssertionNotObserving => {
                        assert!(why.contains("not on the changed value"), "{why}")
                    }
                    _ => {}
                }
            } else {
                assert!(
                    row.get("miss").is_none() && row.get("why").is_none(),
                    "{name}: {row}"
                );
            }
        }
    }
    Ok(())
}

// Add one independent smoke test to an existing predicate fixture. The
// exact test never reaches the boundary. The smoke test reaches it.
fn mixed() -> Result<(tempfile::TempDir, CheckOutput), String> {
    let case = analyze(|file, text| {
        if file.ends_with(".test.ts") {
            text.push_str("\ntest('on the boundary', () => { expect(formatShort(10, 0, 10)).toBeTruthy(); });\n");
        }
    })?;
    assert_eq!(case.1.findings[0].related_tests.len(), 2);
    Ok(case)
}

fn analyze(edit: impl Fn(&str, &mut String)) -> Result<(tempfile::TempDir, CheckOutput), String> {
    let base = fixture("typescript_boundary_operand_unicode_unrelated_pair");
    let scratch = tempfile::tempdir().map_err(|e| e.to_string())?;
    let root = scratch.path();
    for file in [
        "src/format.ts",
        "package.json",
        "ripr.toml",
        "test/format.test.ts",
    ] {
        let target = root.join(file);
        fs::create_dir_all(target.parent().ok_or("fixture parent")?).map_err(|e| e.to_string())?;
        let mut text =
            fs::read_to_string(base.join("input").join(file)).map_err(|e| e.to_string())?;
        edit(file, &mut text);
        fs::write(target, text).map_err(|e| e.to_string())?;
    }
    let mut config = RiprConfig::default();
    config.languages.enabled = vec![LanguageId::TypeScript];
    let output = check_workspace_with_config(
        CheckInput {
            root: root.to_owned(),
            diff_file: Some(base.join("diff.patch")),
            mode: Mode::Ready,
            format: OutputFormat::Json,
            include_unchanged_tests: true,
            ..CheckInput::default()
        },
        &config,
    )?;
    let [finding] = output.findings.as_slice() else {
        return Err("expected one predicate finding".into());
    };
    assert_eq!(finding.probe.family, ProbeFamily::Predicate);
    Ok((scratch, output))
}

fn rendered(output: &CheckOutput) -> Result<Value, String> {
    let report: Value = serde_json::from_str(&render_check(output, &OutputFormat::Json)?)
        .map_err(|e| e.to_string())?;
    Ok(report["findings"][0].clone())
}

fn row<'a>(finding: &'a Value, name: &str) -> Result<&'a Value, String> {
    let mut matches = finding["related_tests"]
        .as_array()
        .ok_or("missing related tests")?
        .iter()
        .filter(|r| r["name"] == name);
    let found = matches.next().ok_or_else(|| format!("lost row {name}"))?;
    assert!(matches.next().is_none(), "duplicate row {name}");
    Ok(found)
}

#[test]
fn module_entry_and_unproven_assertion_are_not_negative_evidence() -> Result<(), String> {
    // Only the module wrapper is imported. ModuleEntryCall projects as
    // helper_owner_call, even when the custom matcher is unresolved.
    let (_scratch, output) = analyze(|file, text| match file {
        "src/format.ts" => text.push_str(
            "\nexport function entry(x: number): string {\n  return formatShort(x, 0, 10);\n}\n",
        ),
        "test/format.test.ts" => {
            *text = concat!(
                "import { test, expect } from '@jest/globals';\n",
                "import { entry } from '../src/format';\n",
                "test('via entry', () => {\n  expect(entry(10)).toBeEven();\n});\n"
            )
            .into()
        }
        _ => {}
    })?;
    let finding = rendered(&output)?;
    assert_eq!(finding["classification"], "weakly_exposed");
    let test = row(&finding, "via entry")?;
    assert_eq!(test["relation_reason"], "helper_owner_call");
    assert_eq!(test["oracle_kind"], "unknown");
    assert!(test.get("miss").is_none() && test.get("why").is_none());
    Ok(())
}

#[test]
fn two_test_reasons_survive_reordering_and_support_removal() -> Result<(), String> {
    let (_scratch, mut output) = mixed()?;
    let first = rendered(&output)?;
    assert_eq!(first["classification"], "weakly_exposed");
    assert_eq!(rendered(&output)?, first);
    let (_other_root, another) = mixed()?;
    assert_eq!(decision_digest(&another)?, decision_digest(&output)?);
    let human = render_check(&output, &OutputFormat::HumanFull)?;
    for (name, miss, excerpt) in [
        ("format", Miss::MissingInput, "時 == limit"),
        ("on the boundary", Miss::WeakAssertion, "too weak"),
    ] {
        let test = row(&first, name)?;
        assert!(supports("typescript", miss.as_str())?, "{name}");
        assert_eq!(test["miss"], miss.as_str());
        let why = test["why"].as_str().ok_or("missing why")?;
        assert!(why.contains(excerpt), "{why}");
        let identity = format!(
            "{}:{} {name}",
            test["file"].as_str().ok_or("file")?,
            test["line"]
        );
        assert!(
            human
                .lines()
                .any(|line| line.contains(&identity) && line.contains(why)),
            "{identity}: {why}"
        );
    }
    let card = &first["typescript_preview_card"]["related_test"];
    let selected = row(&first, "format")?;
    for field in ["file", "line", "name"] {
        assert_eq!(card[field], selected[field]);
    }
    output.findings[0].related_tests.reverse();
    let reversed = rendered(&output)?;
    for name in ["format", "on the boundary"] {
        assert_eq!(row(&reversed, name)?, row(&first, name)?);
    }
    let finding = &mut output.findings[0];
    assert!(!finding.activation.missing_discriminators.is_empty());
    let format = finding
        .related_tests
        .iter_mut()
        .find(|t| t.name == "format")
        .ok_or("format")?;
    assert_eq!(
        format
            .miss_support
            .take()
            .ok_or("expected row support")?
            .value,
        "時 == limit"
    );
    let missing = rendered(&output)?;
    assert_eq!(
        row(&missing, "format")?["why"],
        "no input this test passes was seen reaching the changed boundary"
    );
    assert_eq!(
        row(&missing, "on the boundary")?,
        row(&first, "on the boundary")?
    );
    Ok(())
}

/// Serialize the complete typed finding except the explanation fields.
/// Include actual decision-facing renderer state and contributor identity,
/// neither of which is an input to the producer mutation below.
fn decision_digest(output: &CheckOutput) -> Result<[u8; 32], String> {
    let finding = &output.findings[0];
    let mut payload = serde_json::to_value(finding).map_err(|e| e.to_string())?;
    for row in payload["related_tests"]
        .as_array_mut()
        .ok_or("related tests")?
    {
        let obj = row.as_object_mut().ok_or("row")?;
        obj.remove("miss");
        obj.remove("miss_support");
    }
    let eligible: Vec<_> = finding
        .oracle_related_tests()
        .map(|r| (&r.file, r.line, &r.name))
        .collect();
    let rendered = rendered(output)?;
    let card = &rendered["typescript_preview_card"];
    assert!(card["repair_packet_ready"].is_boolean());
    let bytes = serde_json::to_vec(&(
        payload,
        eligible,
        &rendered["preview_actionability"],
        &rendered["repair_placement"],
        &card["repair_packet_ready"],
        &card["verify"],
        &card["repair_route"],
    ))
    .map_err(|e| e.to_string())?;
    Ok(Sha256::digest(bytes).into())
}

#[test]
fn decision_eligibility_and_legacy_rows_do_not_depend_on_the_explanation() -> Result<(), String> {
    let (_scratch, mut output) = mixed()?;
    let test = &output.findings[0].related_tests[0];
    let mut legacy = serde_json::to_value(test).map_err(|e| e.to_string())?;
    for field in ["miss", "role", "miss_support"] {
        legacy.as_object_mut().ok_or("row")?.remove(field);
    }
    let restored: RelatedTest = serde_json::from_value(legacy).map_err(|e| e.to_string())?;
    assert!(
        restored.is_contributing() && restored.miss.is_none() && restored.miss_support.is_none()
    );
    let policy = include_str!("../../../policy/output_contracts.txt");
    let tokens: std::collections::BTreeSet<_> = policy
        .lines()
        .filter_map(|line| line.strip_prefix("related_test_miss|")?.split('|').next())
        .collect();
    assert_eq!(tokens.len(), 10);
    for token in tokens {
        let miss: Miss =
            serde_json::from_value(Value::String(token.into())).map_err(|e| e.to_string())?;
        assert_eq!(miss.as_str(), token);
        assert_eq!(
            serde_json::to_value(miss).map_err(|e| e.to_string())?,
            token
        );
    }
    let before = decision_digest(&output)?;
    for miss in [
        None,
        Some(Miss::AssertionNotObserving),
        Some(Miss::WeakAssertion),
    ] {
        let target = &mut output.findings[0].related_tests[0];
        target.miss = miss;
        target.miss_support = None;
        assert_eq!(decision_digest(&output)?, before, "{miss:?}");
    }
    output.findings[0].related_tests[0].role = RelatedTestRole::ExaminedOnly;
    assert_eq!(output.findings[0].oracle_related_tests().count(), 1);
    assert_ne!(decision_digest(&output)?, before);
    Ok(())
}

#[test]
fn changing_the_family_changes_only_the_supported_explanation() -> Result<(), String> {
    let (_scratch, mut output) = mixed()?;
    let support = "left == right";
    for test in &mut output.findings[0].related_tests {
        test.miss = Some(Miss::MissingInput);
        test.miss_support = Some(RelatedTestMissSupport {
            value: if test.name == "format" {
                support
            } else {
                "sibling"
            }
            .into(),
            flow_sink: None,
        });
    }
    for (family, phrase) in [
        (ProbeFamily::Predicate, "reaching `left == right`"),
        (ProbeFamily::ReturnValue, "reaching `left == right`"),
        (ProbeFamily::SideEffect, "entering `left == right`"),
        (ProbeFamily::CallDeletion, "entering `left == right`"),
        (ProbeFamily::MatchArm, "selecting arm `left == right =>`"),
        (ProbeFamily::ErrorPath, "the changed boundary"),
        (ProbeFamily::FieldConstruction, "the changed boundary"),
        (ProbeFamily::StaticUnknown, "the changed boundary"),
    ] {
        output.findings[0].probe.family = family;
        let finding = rendered(&output)?;
        let why = row(&finding, "format")?["why"]
            .as_str()
            .ok_or("missing reason")?;
        assert!(why.ends_with(phrase), "{why}");
        let sibling = row(&finding, "on the boundary")?["why"]
            .as_str()
            .ok_or("sibling")?;
        assert_eq!(sibling, why.replace(support, "sibling"));
        output.findings[0].related_tests.reverse();
    }
    // Use a Rust renderer example for this field-specific reason. Other
    // adapters can add support for different surfaces independently.
    assert!(supports("rust", Miss::MissingExactAssertion.as_str())?);
    output.findings[0].language = Some(LanguageId::Rust);
    output.findings[0].probe.family = ProbeFamily::FieldConstruction;
    for test in &mut output.findings[0].related_tests {
        test.file = "tests/format.rs".into();
        test.miss = Some(Miss::MissingExactAssertion);
    }
    assert_eq!(
        row(&rendered(&output)?, "format")?["why"],
        "no assertion pins `left == right`"
    );
    Ok(())
}
