//! Accepted document disposition is independent of current evidence existence (#8002).

use std::fs;
use std::path::Path;

use super::with_temp_cwd;
use crate::{check_spec_format, check_spec_numbering, check_traceability};

const SPEC: &str = "docs/specs/RIPR-SPEC-9999-obligation.md";
const PLANNED: &str = "Planned tests:\n\n- `boundary_disclosure_is_not_promoted`\n";

fn fixture(
    root: &Path,
    status: &str,
    mapping: &str,
    tests: &str,
    fixtures: &str,
) -> Result<(), String> {
    for directory in ["docs/specs", ".ripr", "tests", "fixtures"] {
        fs::create_dir_all(root.join(directory)).map_err(|error| error.to_string())?;
    }
    let text = format!(
        "# RIPR-SPEC-9999: Evidence obligation\n\nStatus: {status}\n\n\
         ## Problem\nKeep acceptance independent.\n\n\
         ## Behavior\nDisclose an unknown boundary.\n\n\
         ## Required Evidence\nA boundary discriminator is owed.\n\n\
         ## Non-Goals\nNo implementation or support promotion.\n\n\
         ## Acceptance Examples\nMissing proof stays missing.\n\n\
         ## Test Mapping\n{mapping}\n\
         ## Implementation Mapping\nNo implementation claim.\n\n\
         ## Metrics\nboundary_disclosure\n"
    );
    fs::write(root.join(SPEC), text).map_err(|error| error.to_string())?;
    fs::write(
        root.join("docs/specs/README.md"),
        "[RIPR-SPEC-9999](RIPR-SPEC-9999-obligation.md)\n",
    )
    .map_err(|error| error.to_string())?;
    fs::write(
        root.join("tests/current.rs"),
        "// File reference only; no symbol or execution proof.\n",
    )
    .map_err(|error| error.to_string())?;
    fs::write(
        root.join("fixtures/current.txt"),
        "Fixture reference only.\n",
    )
    .map_err(|error| error.to_string())?;
    fs::write(root.join(".ripr/traceability.toml"), format!(
        "[[behavior]]\nid = \"RIPR-SPEC-9999\"\nname = \"Evidence obligation\"\n\
         spec = \"{SPEC}\"\ntests = {tests}\nfixtures = {fixtures}\ncode = []\noutputs = []\nmetrics = [\"boundary_disclosure\"]\n"
    )).map_err(|error| error.to_string())?;
    Ok(())
}

#[test]
fn accepted_planned_obligation_reaches_real_checks_without_fake_current_path() -> Result<(), String>
{
    with_temp_cwd("trace-planned-obligation", |root| {
        fixture(root, "accepted", PLANNED, "[]", "[]")?;
        check_spec_format()?;
        check_spec_numbering()?;
        check_traceability()?;
        let report = fs::read_to_string("target/ripr/reports/traceability.md")
            .map_err(|error| error.to_string())?;
        assert!(
            report.contains(
                "explicit planned test mapping and no current test or fixture references"
            )
        );
        assert!(
            report.contains("obligation, not implemented behavior or executed/sufficient evidence")
        );
        assert!(
            !root
                .join("tests/boundary_disclosure_is_not_promoted.rs")
                .exists()
        );
        Ok(())
    })
}

#[test]
fn accepted_empty_placeholder_fenced_and_unrelated_plans_remain_failures() -> Result<(), String> {
    let mappings = [
        "",
        "Planned tests:\n",
        "Planned tests:\n- TODO: add tests\n",
        "Planned tests:\n- TBD\n",
        "Planned tests:\n- `TBD.`\n",
        "Planned tests:\n- TODO.\n",
        "Planned tests:\n- None.\n",
        "Planned tests:\n- N/A.\n",
        "Planned tests:\n- planned.\n",
        "Planned tests:\n- ...\n",
        "Planned tests:\n- !!!\n",
        "Planned tests:\n- [ ]\n",
        "Planned tests:\n- [x]\n",
        "Planned tests:\n- **[x]**\n",
        "Planned tests:\n- `[x]`\n",
        "Planned tests:\n- ***\n",
        "Planned tests:\n- [ ] **TODO**\n",
        "Planned tests:\n- None yet\n",
        "Planned tests:\n- planned\n",
        "Planned tests:\n- Add tests\n",
        "Planned tests:\n- add tests\n",
        "\n\n# Appendix\n\nPlanned tests:\n- boundary_obligation\n",
        "Planned tests:\n- <test name>\n",
        "```text\nPlanned tests:\n- boundary_obligation\n```\n",
        "```text <!--\n-->\nPlanned tests:\n- boundary_obligation\n```\n",
        "~~~text <!--\n-->\nPlanned tests:\n- boundary_obligation\n~~~\n",
        "````text\n```\nPlanned tests:\n- boundary_obligation\n````\n",
        "````text\n    ````\nPlanned tests:\n- boundary_obligation\n````\n",
        "````text\n\t````\nPlanned tests:\n- boundary_obligation\n````\n",
        "````text\n````\u{00a0}\nPlanned tests:\n- boundary_obligation\n````\n",
        "    Planned tests:\n    - boundary_obligation\n",
        "```text\n```not-a-close\nPlanned tests:\n- boundary_obligation\n```\n",
        "<!--\nPlanned tests:\n- boundary_obligation\n-->\n",
        "Visible prose <!--\nPlanned tests:\n- boundary_obligation\n-->\n",
        "Visible prose <!-- closed --> <!--\nPlanned tests:\n- boundary_obligation\n-->\n",
        "Visible prose <!--\n```\n-->\n```\nPlanned tests:\n- boundary_obligation\n```\n",
        "A planned release is not a test mapping.\n",
        "Planned tests:\n\n## Implementation Mapping\n- boundary_obligation\n",
        "\n## Other Section\nPlanned tests:\n- boundary_obligation\n",
    ];
    for mapping in mappings {
        with_temp_cwd("trace-planned-negative", |root| -> Result<(), String> {
            fixture(root, "accepted", mapping, "[]", "[]")?;
            let result = check_traceability();
            assert!(
                result.is_err(),
                "unsupported mapping cleared acceptance: {mapping:?}"
            );
            let report = fs::read_to_string("target/ripr/reports/traceability.md")
                .map_err(|error| error.to_string())?;
            assert!(
                report.contains(
                    "no current test or fixture mapping or explicit planned test mapping"
                )
            );
            Ok(())
        })?;
    }
    Ok(())
}

#[test]
fn real_planned_mapping_after_closed_example_remains_valid() -> Result<(), String> {
    with_temp_cwd("trace-planned-after-example", |root| {
        let mapping = format!("````text\n```\nExample only.\n````\n\n{PLANNED}");
        fixture(root, "accepted", &mapping, "[]", "[]")?;
        check_traceability()
    })
}

#[test]
fn visible_named_obligations_after_comments_and_task_markers_remain_valid() -> Result<(), String> {
    for mapping in [
        "Visible prose <!-- hidden -->\nPlanned tests:\n- boundary_obligation\n",
        "Visible prose <!--\n```\n-->\nPlanned tests:\n- boundary_obligation\n",
        "Planned tests:\n- [ ] **boundary_obligation**\n",
        "Planned tests:\n- [x] `boundary_obligation`\n",
        "Planned tests:\n- boundary_obligation <!-- tracked in issue 8002 -->\n",
        "````text\nExample only.\n   ````\nPlanned tests:\n- boundary_obligation\n",
    ] {
        with_temp_cwd("trace-visible-named-obligation", |root| {
            fixture(root, "accepted", mapping, "[]", "[]")?;
            check_traceability()
        })?;
    }
    Ok(())
}

#[test]
fn planned_prose_does_not_excuse_broken_current_references() -> Result<(), String> {
    for (tests, fixtures) in [
        ("[\"tests/missing.rs\"]", "[]"),
        ("[]", "[\"fixtures/missing.txt\"]"),
        ("[\"\"]", "[]"),
    ] {
        with_temp_cwd(
            "trace-planned-broken-current",
            |root| -> Result<(), String> {
                fixture(root, "accepted", PLANNED, tests, fixtures)?;
                assert!(check_traceability().is_err());
                let report = fs::read_to_string("target/ripr/reports/traceability.md")
                    .map_err(|error| error.to_string())?;
                assert!(
                    report.contains("path does not exist") || report.contains("empty `tests` path")
                );
                Ok(())
            },
        )?;
    }
    Ok(())
}

#[test]
fn current_file_and_fixture_mappings_keep_their_contract() -> Result<(), String> {
    for (tests, fixtures) in [
        ("[\"tests/current.rs\"]", "[]"),
        ("[]", "[\"fixtures/current.txt\"]"),
    ] {
        with_temp_cwd("trace-current-mapping", |root| -> Result<(), String> {
            fixture(
                root,
                "accepted",
                "Current reference in the manifest.\n",
                tests,
                fixtures,
            )?;
            check_spec_format()?;
            check_traceability()?;
            let report = fs::read_to_string("target/ripr/reports/traceability.md")
                .map_err(|error| error.to_string())?;
            assert!(!report.contains("accepted with an explicit planned test mapping"));
            Ok(())
        })?;
    }
    Ok(())
}

#[test]
fn malformed_identity_manifest_and_absent_row_still_fail_real_traceability() -> Result<(), String> {
    for case in [
        "duplicate",
        "malformed-id",
        "absent-row",
        "malformed-manifest",
        "wrong-spec-id",
    ] {
        with_temp_cwd("trace-structural-negative", |root| -> Result<(), String> {
            fixture(root, "accepted", PLANNED, "[]", "[]")?;
            let path = root.join(".ripr/traceability.toml");
            let original = fs::read_to_string(&path).map_err(|error| error.to_string())?;
            let malformed = match case {
                "duplicate" => format!("{original}\n{original}"),
                "malformed-id" => {
                    original.replace("id = \"RIPR-SPEC-9999\"", "id = \"RIPR-SPEC-999\"")
                }
                "absent-row" => String::new(),
                "malformed-manifest" => original.replace("tests = []", "tests = [\n"),
                _ => original.replace("id = \"RIPR-SPEC-9999\"", "id = \"RIPR-SPEC-9998\""),
            };
            fs::write(path, malformed).map_err(|error| error.to_string())?;
            assert!(
                check_traceability().is_err(),
                "structural control passed: {case}"
            );
            Ok(())
        })?;
    }
    Ok(())
}

#[test]
fn planned_obligation_does_not_excuse_broken_code_or_output_paths() -> Result<(), String> {
    for field in ["code", "outputs"] {
        with_temp_cwd("trace-planned-other-path", |root| -> Result<(), String> {
            fixture(root, "accepted", PLANNED, "[]", "[]")?;
            let path = root.join(".ripr/traceability.toml");
            let text = fs::read_to_string(&path).map_err(|error| error.to_string())?;
            fs::write(
                path,
                text.replace(
                    &format!("{field} = []"),
                    &format!("{field} = [\"missing/reference.rs\"]"),
                ),
            )
            .map_err(|error| error.to_string())?;
            assert!(check_traceability().is_err());
            let report = fs::read_to_string("target/ripr/reports/traceability.md")
                .map_err(|error| error.to_string())?;
            assert!(report.contains(&format!("`{field}` path does not exist")));
            Ok(())
        })?;
    }
    Ok(())
}

#[test]
fn duplicate_spec_files_still_fail_the_numbering_owner() -> Result<(), String> {
    with_temp_cwd("trace-duplicate-spec-file", |root| {
        fixture(root, "accepted", PLANNED, "[]", "[]")?;
        fs::copy(
            root.join(SPEC),
            root.join("docs/specs/RIPR-SPEC-9999-duplicate.md"),
        )
        .map_err(|error| error.to_string())?;
        assert!(check_spec_numbering().is_err());
        Ok(())
    })
}

#[test]
fn planned_deprecated_and_invalid_lifecycle_keep_existing_owners() -> Result<(), String> {
    for status in ["planned", "deprecated"] {
        with_temp_cwd("trace-nonaccepted", |root| {
            fixture(root, status, "No current test claim.\n", "[]", "[]")?;
            check_spec_format()?;
            check_traceability()
        })?;
    }
    with_temp_cwd("trace-invalid-lifecycle", |root| {
        fixture(root, "implemented", PLANNED, "[]", "[]")?;
        assert!(
            check_spec_format().is_err(),
            "format owner must reject invalid lifecycle"
        );
        Ok(())
    })
}

#[test]
fn traceability_checks_rust_functions_in_the_named_module() -> Result<(), String> {
    with_temp_cwd("trace-function", |root| {
        let owner = "tests/current.rs";
        fixture(root, "accepted", "", "[]", "[]")?;
        fs::create_dir(root.join("tests/current")).map_err(|e| e.to_string())?;
        fs::write(
            owner,
            r##"
            mod tests;
            #[path = "sibling.rs"] mod other;
            #[path = "../common/words.rs"] mod common;
            #[path = "../../traceability-outside.rs"] mod outside;
            #[cfg(unix)] #[path = "unix.rs"] mod platform;
            #[cfg(not(unix))] #[path = "other.rs"] mod platform;
            mod inline { #[test] fn shared() {} }
            proptest::proptest! {
                #![proptest_config({
                    #[test] fn config_helper() {}
                    ProptestConfig::default()
                })]
                #[test] #[doc = "property"] fn property(n in 0u8..10) { prop_assert!(n < 10); }
            }
            // fn decoy() {}
            const SAMPLE: &str = r#"fn decoy() {}"#;
        "##,
        )
        .map_err(|e| e.to_string())?;
        fs::write(
            "tests/current/tests.rs",
            "#[test] fn shared() {}\n#[test] fn relocated() {}",
        )
        .map_err(|e| e.to_string())?;
        fs::write(
            "tests/sibling.rs",
            "#[test] fn shared() {}\n#[test] fn sibling_only() {}",
        )
        .map_err(|e| e.to_string())?;
        fs::write("tests/unix.rs", "#[test] fn unix_only() {}").map_err(|e| e.to_string())?;
        fs::write("tests/other.rs", "#[test] fn other_only() {}").map_err(|e| e.to_string())?;
        // `#[path]` may leave the directory, but not the checkout: the second
        // file exists beside it and is never read.
        fs::create_dir(root.join("common")).map_err(|e| e.to_string())?;
        fs::write("common/words.rs", "#[test] fn common_only() {}").map_err(|e| e.to_string())?;
        fs::write("../traceability-outside.rs", "#[test] fn outside_only() {}")
            .map_err(|e| e.to_string())?;
        let manifest = ".ripr/traceability.toml";
        let template = fs::read_to_string(manifest).map_err(|e| e.to_string())?;
        let valid = [
            "inline::shared",
            "shared",
            "tests::shared",
            "other::shared",
            "tests::relocated",
            "relocated",
            "tests",
            "inline",
            "other::sibling_only",
            "common::common_only",
            "platform::unix_only",
            "platform::other_only",
            "property",
        ];
        let keys = valid
            .map(|suffix| format!("\"{owner}::{suffix}\",\n"))
            .concat();
        let accepted = format!("tests = [\n{keys}]");
        fs::write(manifest, template.replace("tests = []", &accepted))
            .map_err(|e| e.to_string())?;
        check_traceability()?;
        for suffix in [
            "missing",
            "decoy",
            "config_helper",
            "tests::share",
            "inline::relocated",
            "tests::sibling_only",
            "other::relocated",
            "platform::sibling_only",
            "tests::typo::shared",
            "sibling_only",
            "outside::outside_only",
            "",
        ] {
            let key = format!("{owner}::{suffix}");
            let invalid = format!("tests = [\n{keys}\"{key}\",\n]");
            fs::write(manifest, template.replace("tests = []", &invalid))
                .map_err(|e| e.to_string())?;
            let Err(error) = check_traceability() else {
                return Err(format!("missing declaration accepted: {key}"));
            };
            assert!(error.contains(&key), "{error}");
        }
        fs::remove_file("../traceability-outside.rs").map_err(|e| e.to_string())?;
        Ok(())
    })
}

#[test]
fn a_listed_unresolved_test_reference_is_an_advisory_and_an_unlisted_one_fails()
-> Result<(), String> {
    with_temp_cwd("trace-known-unresolved", |root| {
        fixture(root, "accepted", "", "[]", "[]")?;
        fs::write("tests/current.rs", "#[test] fn real() {}").map_err(|e| e.to_string())?;
        let manifest = ".ripr/traceability.toml";
        let template = fs::read_to_string(manifest).map_err(|e| e.to_string())?;
        let tests = |names: &[&str]| {
            let keys = names
                .iter()
                .map(|name| format!("\"tests/current.rs::{name}\",\n"))
                .collect::<String>();
            fs::write(
                manifest,
                template.replace("tests = []", &format!("tests = [\n{keys}]")),
            )
            .map_err(|e| e.to_string())
        };
        fs::create_dir_all("policy").map_err(|e| e.to_string())?;
        fs::write(
            "policy/traceability-unresolved-tests.txt",
            "# known\ntests/current.rs::old_gap\n",
        )
        .map_err(|e| e.to_string())?;
        let report =
            || fs::read_to_string("target/ripr/reports/traceability.md").map_err(|e| e.to_string());

        tests(&["real", "old_gap"])?;
        check_traceability()?;
        assert!(report()?.contains(
            "no matching Rust function declaration: tests/current.rs::old_gap (listed in"
        ));

        tests(&["real", "old_gap", "new_gap"])?;
        let Err(error) = check_traceability() else {
            return Err("an unlisted unresolved reference passed".into());
        };
        assert!(error.contains("tests/current.rs::new_gap"), "{error}");
        assert!(!error.contains("tests/current.rs::old_gap"), "{error}");

        // A repaired reference leaves a stale row: reported, never a failure.
        tests(&["real"])?;
        check_traceability()?;
        assert!(report()?.contains("remove the line: tests/current.rs::old_gap"));
        Ok(())
    })
}

#[test]
fn planned_semantics_require_each_declared_control_and_refuse_promotion() -> Result<(), String> {
    with_temp_cwd("spec-only-semantics", |root| {
        fixture(root, "proposed", PLANNED, "[]", "[]")?;
        let path = root.join(SPEC);
        let spec = fs::read_to_string(&path).map_err(|error| error.to_string())?;
        fs::write(path, spec.replace("Missing proof stays missing.",
            "<a id=\"intent-non-claim-unknown-reach\"></a>\nScope alone cannot establish reach.\nAn inline sample: `<a id=\"intent-negative-inline\"></a>`.\n    <a id=\"intent-negative-indented\"></a>"))
            .map_err(|error| error.to_string())?;
        let path = root.join(".ripr/traceability.toml");
        let manifest = fs::read_to_string(&path).map_err(|error| error.to_string())?;
        for (field, diagnostic) in [
            ("", "missing semantic intent"),
            (
                "semantic_intent = [\"intent-non-claim-unknown-reach implemented_fixture\"]",
                "expected not_proven",
            ),
            (
                "semantic_intent = [\"intent-non-claim-unknown-reach not_proven\"]",
                "",
            ),
        ] {
            fs::write(&path, format!("{manifest}{field}\n")).map_err(|error| error.to_string())?;
            let result = check_traceability();
            if diagnostic.is_empty() {
                result?;
            } else {
                assert!(result.unwrap_err().contains(diagnostic));
            }
        }
        Ok(())
    })
}

#[test]
fn pilot_examples_still_require_registration_when_anchor_and_row_are_both_absent() {
    for (id, spec, anchor) in [
        (
            "RIPR-SPEC-0395",
            include_str!(
                "../../../docs/specs/RIPR-SPEC-0395-apple-shared-project-swift-objective-c-evidence-contracts.md"
            ),
            "intent-non-claim-target-membership-is-not-reach",
        ),
        (
            "RIPR-SPEC-0397",
            include_str!(
                "../../../docs/specs/RIPR-SPEC-0397-beam-shared-application-facts-and-actor-test-contracts.md"
            ),
            "intent-non-claim-shared-facts-do-not-strengthen-semantics",
        ),
    ] {
        let marker = format!("<a id=\"{anchor}\"></a>");
        assert!(spec.contains(&marker));
        let mut errors = Vec::new();
        crate::validate_semantic_intent(
            &Default::default(),
            id,
            &spec.replace(&marker, ""),
            &mut errors,
            &mut Vec::new(),
        );
        assert!(
            errors
                .iter()
                .any(|error| error.contains("acceptance example is missing its semantic anchor"))
        );
    }
}

#[test]
fn pilot_list_items_require_an_anchor_and_a_registered_row() {
    for prefix in ["- ", "* ", "+ ", " - ", "   + ", "9) ", "23.  ", "-\t"] {
        for (item, diagnostic) in [
            (
                "**Unbound receive.** No reach.",
                "missing its semantic anchor",
            ),
            (
                "<a id=\"intent-negative-unbound-receive\"></a> **Unbound receive.** No reach.",
                "missing semantic intent intent-negative-unbound-receive",
            ),
        ] {
            let spec = format!("## Acceptance Examples\n{prefix}{item}\n");
            let mut errors = Vec::new();
            crate::validate_semantic_intent(
                &Default::default(),
                "RIPR-SPEC-0397",
                &spec,
                &mut errors,
                &mut Vec::new(),
            );
            assert!(errors.iter().any(|error| error.contains(diagnostic)));
        }
    }
}

#[test]
fn fixture_link_fragment_round_trips_and_only_adds_declared_missing_links() -> Result<(), String> {
    with_temp_cwd("trace-fixture-links", |root| {
        fixture(root, "proposed", PLANNED, "[]", "[\"fixtures/base\"]")?;
        let fragment_dir = root.join(".ripr/traceability.d");
        fs::create_dir_all(&fragment_dir).map_err(|err| err.to_string())?;
        fs::write(
            fragment_dir.join("manual.toml"),
            "[[extend]]\nid = \"RIPR-SPEC-9999\"\nfixtures = [\"fixtures/manual\"]\n",
        )
        .map_err(|err| err.to_string())?;
        for (name, body) in [
            ("z-last", "Spec: RIPR-SPEC-9999\nSpec: RIPR-SPEC-9999\n"),
            ("other", "Spec: RIPR-SPEC-0002\n"),
            ("base", "Spec: RIPR-SPEC-9999\n"),
            ("manual", "Spec: RIPR-SPEC-9999\n"),
            ("a-first", "Spec: RIPR-SPEC-9999\n"),
            ("mention", "Related: RIPR-SPEC-9999\n"),
        ] {
            let path = root.join("fixtures").join(name);
            fs::create_dir_all(&path).map_err(|err| err.to_string())?;
            fs::write(path.join("SPEC.md"), body).map_err(|err| err.to_string())?;
        }
        let spec = "RIPR-SPEC-9999";
        let fragment = crate::fixture_traceability::fragment(spec)?;
        let expected = "[[extend]]\nid = \"RIPR-SPEC-9999\"\nfixtures = [\n  \"fixtures/a-first\",\n  \"fixtures/z-last\",\n]\n";
        if fragment != expected || crate::fixture_traceability::fragment(spec)? != fragment {
            return Err(format!("unexpected or unstable fragment: {fragment}"));
        }
        fs::write(fragment_dir.join("derived.toml"), fragment).map_err(|err| err.to_string())?;
        if crate::fixture_traceability::fragment(spec)?
            != "# No unregistered fixture declarations for RIPR-SPEC-9999.\n"
        {
            return Err(
                "the generated fragment did not round-trip through the manifest loader".into(),
            );
        }
        for bad in ["RIPR-SPEC-5555", "not-a-spec"] {
            if crate::fixture_traceability::fragment(bad).is_ok() {
                return Err(format!("accepted unknown or malformed spec: {bad}"));
            }
        }
        Ok(())
    })
}

#[test]
fn source_links_emit_only_missing_explicit_declarations_in_order() -> Result<(), String> {
    with_temp_cwd("trace-source-links", |root| {
        let mapping = r#"
A literal `<!--` and a longer ``a ` <!--`` are examples.
   ```` ```should_panic ```` is an inline example.
A second `<!--` precedes a real comment. <!--
- `tests/hidden.rs::missing`
-->
- `tests/current.rs::z_last`
- `tests/current.rs::a_first`
- `tests/current.rs::z_last`
- `tests/current.rs::manual`
- `tests/current.rs::base`
- `tests/current.rs::module::qualified`
A mention of `tests/ignored.rs::missing`.
<!--
- `tests/hidden.rs::missing`
-->
~~~text
- `tests/ignored.rs::missing`
~~~
Planned tests:
- `tests/future.rs::planned`
"#;
        fixture(
            root,
            "proposed",
            mapping,
            "[\"tests/current.rs::base\"]",
            "[]",
        )?;
        let spec = root.join(SPEC);
        let text = fs::read_to_string(&spec).map_err(|err| err.to_string())?;
        fs::write(
            &spec,
            text.replace(
                "No implementation claim.",
                "- `tests/current.rs`\n- `tests/current.rs`",
            ),
        )
        .map_err(|err| err.to_string())?;
        fs::write(root.join("tests/current.rs"),
            "#[test] fn a_first() {}\n#[test] fn z_last() {}\n#[test] fn base() {}\n#[test] fn manual() {}\n")
            .map_err(|err| err.to_string())?;
        let dir = root.join(".ripr/traceability.d");
        fs::create_dir_all(&dir).map_err(|err| err.to_string())?;
        fs::write(
            dir.join("manual.toml"),
            "[[extend]]\nid = \"RIPR-SPEC-9999\"\ntests = [\"tests/current.rs::manual\"]\n",
        )
        .map_err(|err| err.to_string())?;
        let generate = || crate::source_traceability::fragment("RIPR-SPEC-9999");
        let actual = generate()?;
        let expected = r#"[[extend]]
id = "RIPR-SPEC-9999"
tests = [
  "tests/current.rs::a_first",
  "tests/current.rs::z_last",
]
code = [
  "tests/current.rs",
]
"#;
        if actual != expected || generate()? != actual {
            return Err(format!("unexpected source links: {actual}"));
        }
        fs::write(dir.join("derived.toml"), actual).map_err(|err| err.to_string())?;
        if generate()? != "# No new explicit Rust source links for RIPR-SPEC-9999.\n" {
            return Err("reloaded source links were generated twice".into());
        }
        Ok(())
    })
}

#[test]
fn source_links_reject_stale_ambiguous_or_escaping_references() -> Result<(), String> {
    with_temp_cwd("trace-source-errors", |root| {
        for (reference, reason) in [
            ("tests/../tests/current.rs::real", "invalid repository path"),
            ("/outside.rs::real", "invalid repository path"),
            ("tests/missing.rs::real", "missing source mapping file"),
            ("tests/current.rs::hidden", "one test declaration"),
            ("tests/current.rs::helper", "one test declaration"),
            ("tests/current.rs::repeated", "one test declaration"),
        ] {
            fixture(root, "proposed", &format!("- `{reference}`"), "[]", "[]")?;
            fs::write(
                root.join("tests/current.rs"),
                r#"
#[test] fn real() {}
// #[test] fn hidden() {}
fn helper() {}
mod a { #[test] fn repeated() {} }
mod b { #[test] fn repeated() {} }
"#,
            )
            .map_err(|err| err.to_string())?;
            let result = crate::source_traceability::fragment("RIPR-SPEC-9999");
            if !matches!(&result, Err(message) if message.contains(reason)) {
                return Err(format!(
                    "{reference} should report {reason}, got {result:?}"
                ));
            }
        }
        Ok(())
    })
}
