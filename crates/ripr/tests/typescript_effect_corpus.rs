//! RIPR-SPEC-0027: public CLI, per-execution Effect evidence and warm-cache parity.

#![cfg(feature = "lang-typescript")]

use serde::Deserialize;
use serde_json::Value;
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Deserialize)]
struct Corpus {
    schema_version: u32,
    kind: String,
    cases: Vec<Case>,
}

#[derive(Deserialize)]
struct Case {
    id: String,
    profiles: Vec<String>,
    source_before: String,
    source_after: String,
    test_source: String,
    expected_class: String,
    expected_execution: Option<String>,
    rationale: String,
}

fn corpus() -> Result<Corpus, String> {
    let text = include_str!("../../../fixtures/effect-corpus/static/corpus.json");
    serde_json::from_str(text).map_err(|error| format!("Effect static corpus: {error}"))
}

fn write_file(root: &Path, relative: &str, contents: &str) -> Result<(), String> {
    let path = root.join(relative);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|error| format!("create {}: {error}", parent.display()))?;
    }
    fs::write(&path, contents).map_err(|error| format!("write {}: {error}", path.display()))
}

fn manifest(profile: &str) -> Result<String, String> {
    let (effect, adapter, vitest) = match profile {
        "v3" => ("3.22.6", "0.30.1", "3.2.4"),
        "v4" => ("4.2.1", "4.2.1", "5.1.2"),
        _ => return Err(format!("unsupported Effect corpus profile {profile}")),
    };
    Ok(serde_json::json!({
        "private": true,
        "type": "module",
        "scripts": {"test": "vitest run"},
        "dependencies": {"effect": effect},
        "devDependencies": {"@effect/vitest": adapter, "vitest": vitest}
    })
    .to_string())
}

fn change_diff(case: &Case) -> Result<String, String> {
    let before: Vec<_> = case.source_before.lines().collect();
    let after: Vec<_> = case.source_after.lines().collect();
    if before.len() != after.len() || before.iter().zip(&after).filter(|(a, b)| a != b).count() != 1
    {
        return Err(format!(
            "{} must contain one concrete changed line",
            case.id
        ));
    }
    Ok(source_diff(&case.source_before, &case.source_after))
}

fn source_diff(before: &str, after: &str) -> String {
    let before: Vec<_> = before.lines().collect();
    let after: Vec<_> = after.lines().collect();
    assert_eq!(before.len(), after.len(), "one-for-one source replacement");
    let mut diff = format!(
        "diff --git a/src/price.ts b/src/price.ts\n--- a/src/price.ts\n+++ b/src/price.ts\n@@ -1,{} +1,{} @@\n",
        before.len(),
        after.len()
    );
    for (old, new) in before.iter().zip(after) {
        if *old == new {
            diff.push_str(&format!(" {new}\n"));
        } else {
            diff.push_str(&format!("-{old}\n+{new}\n"));
        }
    }
    diff
}

fn prepare(root: &Path, case: &Case, profile: &str) -> Result<(), String> {
    write_file(root, "ripr.toml", "[languages]\nenabled = ['typescript']\n")?;
    write_file(root, "package.json", &manifest(profile)?)?;
    write_file(root, "src/price.ts", &case.source_after)?;
    write_file(root, "tests/price.test.ts", &case.test_source)?;
    write_file(root, "change.diff", &change_diff(case)?)
}

fn findings(root: &Path) -> Result<Vec<Value>, String> {
    run(root).map(|(findings, _)| findings)
}

fn check_command(root: &Path, format: &str) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_ripr"));
    command
        .current_dir(root)
        .args(["check", "--verbose", "--format", format, "--root"])
        .arg(root)
        .arg("--diff")
        .arg(root.join("change.diff"))
        .env("RIPR_CACHE_DIR", root.join("cache"));
    command
}

fn run(root: &Path) -> Result<(Vec<Value>, usize), String> {
    let output = check_command(root, "json")
        .output()
        .map_err(|error| format!("run ripr Effect corpus: {error}"))?;
    let report: Value = serde_json::from_slice(&output.stdout).map_err(|error| {
        format!(
            "ripr {} returned invalid JSON: {error}\n{}\n{}",
            output.status,
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        )
    })?;
    if !matches!(output.status.code(), Some(0 | 1)) {
        return Err(format!("ripr {}: {report}", output.status));
    }
    let findings = report["findings"]
        .as_array()
        .cloned()
        .ok_or_else(|| format!("ripr report has no findings array: {report}"))?;
    let stderr = String::from_utf8_lossy(&output.stderr);
    let reused = stderr
        .lines()
        .find_map(|line| {
            line.split_once("typescript per-file facts:")?
                .1
                .split_whitespace()
                .next()?
                .parse::<usize>()
                .ok()
        })
        .ok_or_else(|| format!("missing TypeScript fact-cache counters: {stderr}"))?;
    Ok((findings, reused))
}

fn assert_case(case: &Case, profile: &str, finding: &Value) {
    let actual = finding["classification"].as_str();
    if case.expected_class == "not_exposed" {
        assert_ne!(
            actual,
            Some("exposed"),
            "{} / {profile}: {}\n{finding}",
            case.id,
            case.rationale
        );
    } else {
        assert_eq!(
            actual,
            Some(case.expected_class.as_str()),
            "{} / {profile}: {}\n{finding}",
            case.id,
            case.rationale
        );
    }
    if let Some(expected) = &case.expected_execution {
        let needle = format!("typescript_effect_execution: {expected}");
        assert!(
            finding["evidence"]
                .as_array()
                .is_some_and(|lines| lines.iter().any(|line| line.as_str() == Some(&needle))),
            "{} / {profile} missing execution evidence {needle}: {finding}",
            case.id
        );
        if expected == "unresolved" {
            assert!(
                finding["typescript_preview_card"]["static_limits"]
                    .as_array()
                    .is_some_and(|limits| limits
                        .iter()
                        .any(|limit| limit == "typescript_effect_execution_unresolved")),
                "{} / {profile}: unresolved Effect evidence lost its public limitation: {finding}",
                case.id
            );
            assert!(
                finding["typescript_preview_card"]["suggested_assertion_shape"]
                    .as_str()
                    .is_some_and(|shape| shape.contains("static limitation")),
                "{} / {profile}: unresolved analysis must not request a redundant assertion: {finding}",
                case.id
            );
        }
    }
}

#[test]
fn effect_static_corpus_uses_the_cli_and_keeps_warm_facts_honest() -> Result<(), String> {
    let corpus = corpus()?;
    assert_eq!(corpus.schema_version, 1);
    assert_eq!(corpus.kind, "effect_static_contract");
    assert!(!corpus.cases.is_empty());
    let temp_root = std::env::temp_dir();
    fs::create_dir_all(&temp_root).map_err(|error| error.to_string())?;
    let workspace = tempfile::Builder::new()
        .prefix("ripr-effect-corpus-")
        .tempdir_in(temp_root)
        .map_err(|error| error.to_string())?;
    let mut identities = BTreeSet::new();
    for case in &corpus.cases {
        assert!(identities.insert(&case.id), "duplicate case {}", case.id);
        assert!(!case.profiles.is_empty(), "{} has no profile", case.id);
        for profile in &case.profiles {
            let root: PathBuf = workspace.path().join(&case.id).join(profile);
            prepare(&root, case, profile)?;
            let (cold, cold_hits) = run(&root)?;
            assert_eq!(
                cold_hits, 0,
                "{} / {profile}: first run was not cold",
                case.id
            );
            assert_eq!(cold.len(), 1, "{} / {profile}: {cold:?}", case.id);
            let finding = cold.first().ok_or("expected one Effect finding")?;
            assert_case(case, profile, finding);
            let (warm, warm_hits) = run(&root)?;
            assert!(
                warm_hits > 0,
                "{} / {profile}: repeated analysis reused no facts",
                case.id
            );
            assert_eq!(
                cold, warm,
                "{} / {profile}: cached evidence changed",
                case.id
            );
        }
    }
    Ok(())
}

#[test]
fn unresolved_effect_human_output_preserves_its_limit_without_competing_repair_advice()
-> Result<(), String> {
    let source = "import { Effect } from 'effect';\nexport function price() {\n  return Effect.succeed(41);\n}\n";
    let case = Case {
        id: "failed-layer-human-output".to_string(),
        profiles: vec!["v3".to_string(), "v4".to_string()],
        source_before: source.to_string(),
        source_after: source.replace("41", "42"),
        test_source: "import { it, expect } from '@effect/vitest';\nimport { Effect, Layer } from 'effect';\nimport { price } from '../src/price';\nit.layer(Layer.fail('setup'))('suite', (it) => {\n  it.effect('price', () => Effect.gen(function* () {\n    expect(yield* price()).toBe(41);\n  }));\n});\n".to_string(),
        expected_class: "static_unknown".to_string(),
        expected_execution: Some("unresolved".to_string()),
        rationale: "An unproved layer setup supplies an analysis limit, not a missing assertion."
            .to_string(),
    };
    let workspace = tempfile::Builder::new()
        .prefix("ripr-effect-human-limit-")
        .tempdir()
        .map_err(|error| error.to_string())?;
    for profile in &case.profiles {
        let root = workspace.path().join(profile);
        prepare(&root, &case, profile)?;
        let observed = findings(&root)?;
        assert_eq!(observed.len(), 1, "{profile}: {observed:?}");
        let finding = observed.first().ok_or("missing failed-layer finding")?;
        assert_case(&case, profile, finding);
        assert!(finding["static_limit_kind"].is_null(), "{finding}");
        assert_eq!(
            finding["stop_reasons"],
            serde_json::json!(["gap_evidence_unresolved"]),
            "{finding}"
        );
        let output = check_command(&root, "human-full")
            .output()
            .map_err(|error| format!("run ripr Effect human output: {error}"))?;
        assert!(
            matches!(output.status.code(), Some(0 | 1)),
            "{profile}: ripr {}: {}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
        );
        let human = String::from_utf8(output.stdout).map_err(|error| error.to_string())?;
        for retained in [
            "static_unknown (note",
            "(gap_evidence_unresolved)",
            "TypeScript preview card (advisory)",
            "static limits: typescript_effect_execution_unresolved",
            "Resolve the named static limitation before selecting an assertion shape.",
            "Review this Effect path with its existing test and pinned package version; no test repair is inferred from unresolved execution evidence",
        ] {
            assert!(
                human.contains(retained),
                "{profile}: missing {retained}: {human}"
            );
        }
        assert!(
            !human.contains("assert_eq!"),
            "{profile}: an Effect execution limit must not request a Rust assertion: {human}"
        );
    }
    Ok(())
}

#[test]
fn effect_version_changes_are_not_hidden_by_source_fact_cache() -> Result<(), String> {
    let corpus = corpus()?;
    let case = corpus
        .cases
        .iter()
        .find(|case| case.id == "legacy-scoped-v3")
        .ok_or("missing legacy scoped cache witness")?;
    let temp_root = std::env::temp_dir();
    fs::create_dir_all(&temp_root).map_err(|error| error.to_string())?;
    let workspace = tempfile::Builder::new()
        .prefix("ripr-effect-profile-")
        .tempdir_in(temp_root)
        .map_err(|error| error.to_string())?;
    prepare(workspace.path(), case, "v3")?;
    let first = findings(workspace.path())?;
    assert_eq!(first.len(), 1);
    assert_eq!(first[0]["classification"], "exposed");
    write_file(workspace.path(), "package.json", &manifest("v4")?)?;
    let (second, reused) = run(workspace.path())?;
    assert!(
        reused > 0,
        "profile change must exercise reused source facts"
    );
    assert_eq!(second.len(), 1);
    assert_eq!(second[0]["classification"], "static_unknown");
    Ok(())
}

#[test]
fn effect_adapter_declarations_are_checked_even_with_warm_source_facts() -> Result<(), String> {
    let corpus = corpus()?;
    let case = corpus
        .cases
        .iter()
        .find(|case| case.id == "effect-test-yield")
        .ok_or("missing Effect registration profile witness")?;
    let temp_root = std::env::temp_dir();
    fs::create_dir_all(&temp_root).map_err(|error| error.to_string())?;
    let workspace = tempfile::Builder::new()
        .prefix("ripr-effect-adapter-")
        .tempdir_in(temp_root)
        .map_err(|error| error.to_string())?;
    prepare(workspace.path(), case, "v4")?;
    assert_eq!(findings(workspace.path())?[0]["classification"], "exposed");
    for declaration in [
        r#"{"dependencies":{"effect":"4.2.1"},"devDependencies":{"@effect/vitest":"0.30.1"}}"#,
        r#"{"dependencies":{"effect":"4.2.1"}}"#,
        r#"{"dependencies":{"effect":"4.2.1"},"devDependencies":{"@effect/vitest":"catalog:"}}"#,
        r#"{"dependencies":{"effect":"4.2.1","@effect/vitest":"4.2.1"},"peerDependencies":{"@effect/vitest":"0.30.1"}}"#,
        r#"{"dependencies":{"effect":"4.2.1-beta.1","@effect/vitest":"4.2.1"}}"#,
        r#"{"dependencies":{"effect":"^3.0.0 || ^4.0.0","@effect/vitest":"4.2.1"}}"#,
        r#"{"dependencies":{"effect":"3.0.0"},"devDependencies":{"@effect/vitest":"0.30.1","vitest":"3.2.4"}}"#,
        r#"{"dependencies":{"effect":"4.1.0"},"devDependencies":{"@effect/vitest":"4.2.1","vitest":"5.1.2"}}"#,
        r#"{"dependencies":{"effect":"4.2.1"},"devDependencies":{"@effect/vitest":"4.1.0","vitest":"5.1.2"}}"#,
        r#"{"dependencies":{"effect":"4.2.1"},"devDependencies":{"@effect/vitest":"4.2.1","vitest":"4.0.2"}}"#,
        r#"{"dependencies":{"effect":"3.22.6"},"devDependencies":{"@effect/vitest":"0.30.1","vitest":"3.1.0"}}"#,
        r#"{"dependencies":{"effect":"3.22.6"},"devDependencies":{"@effect/vitest":"0.30.1","vitest":"5.1.2"}}"#,
    ] {
        write_file(workspace.path(), "package.json", declaration)?;
        let observed = findings(workspace.path())?;
        assert_eq!(observed.len(), 1, "{declaration}: {observed:?}");
        assert_eq!(
            observed[0]["classification"], "static_unknown",
            "{declaration}: {observed:?}"
        );
    }
    for declaration in [
        r#"{"dependencies":{"effect":"^3.22.4"},"devDependencies":{"@effect/vitest":"~0.30.1","vitest":"4.0.0"}}"#,
        r#"{"dependencies":{"effect":"~4.2.1"},"devDependencies":{"@effect/vitest":"^4.2.1","vitest":"5.0.0"}}"#,
    ] {
        write_file(workspace.path(), "package.json", declaration)?;
        assert_eq!(
            findings(workspace.path())?[0]["classification"],
            "exposed",
            "{declaration}"
        );
    }
    let ordinary = corpus
        .cases
        .iter()
        .find(|case| case.id == "run-sync-exact")
        .ok_or("missing ordinary runner profile witness")?;
    prepare(workspace.path(), ordinary, "v4")?;
    write_file(
        workspace.path(),
        "package.json",
        r#"{"dependencies":{"effect":"^4.2.1"}}"#,
    )?;
    assert_eq!(findings(workspace.path())?[0]["classification"], "exposed");
    Ok(())
}

#[test]
fn effect_multiline_changes_do_not_invent_a_hybrid_old_program() -> Result<(), String> {
    let before = "import { Effect } from 'effect';\nexport function price() {\n  return Effect.succeed(1 +\n    1);\n}\n";
    let after = before
        .replace("succeed(1 +", "succeed(2 +")
        .replace("    1);", "    0);");
    let workspace = tempfile::Builder::new()
        .prefix("ripr-effect-multiline-")
        .tempdir()
        .map_err(|error| error.to_string())?;
    let root = workspace.path();
    write_file(root, "ripr.toml", "[languages]\nenabled = ['typescript']\n")?;
    write_file(root, "package.json", &manifest("v4")?)?;
    write_file(root, "src/price.ts", &after)?;
    write_file(
        root,
        "tests/price.test.ts",
        "import { it, expect } from 'vitest';\nimport { Effect } from 'effect';\nimport { price } from '../src/price';\nit('price', () => expect(Effect.runSync(price())).toBe(2));\n",
    )?;
    write_file(root, "change.diff", &source_diff(before, &after))?;
    let findings = findings(root)?;
    assert_eq!(findings.len(), 2, "{findings:?}");
    for finding in findings {
        assert_eq!(finding["classification"], "static_unknown", "{finding}");
        assert!(
            finding
                .to_string()
                .contains("effect_before_program_unresolved"),
            "{finding}"
        );
    }
    Ok(())
}

#[test]
fn effect_current_value_credit_requires_a_completed_test_for_a_new_owner() -> Result<(), String> {
    let source = "import { Effect } from 'effect';\nexport function price() {\n  return Effect.succeed(41);\n}\n";
    let workspace = tempfile::Builder::new()
        .prefix("ripr-effect-addition-")
        .tempdir()
        .map_err(|error| error.to_string())?;
    for profile in ["v3", "v4"] {
        for (name, later_assertion, expected) in [
            ("completed", "expect(value).toBe(41);", "exposed"),
            ("later-failure", "expect(value).toBe(0);", "static_unknown"),
        ] {
            let root = workspace.path().join(profile).join(name);
            write_file(
                &root,
                "ripr.toml",
                "[languages]\nenabled = ['typescript']\n",
            )?;
            write_file(&root, "package.json", &manifest(profile)?)?;
            write_file(&root, "src/price.ts", source)?;
            write_file(
                &root,
                "tests/price.test.ts",
                &format!(
                    "import {{ it, expect }} from 'vitest';\nimport {{ Effect }} from 'effect';\nimport {{ price }} from '../src/price';\nit('price', () => {{ const value = Effect.runSync(price()); expect(value).toBe(41); {later_assertion} }});\n"
                ),
            )?;
            let added = source
                .lines()
                .map(|line| format!("+{line}\n"))
                .collect::<String>();
            write_file(
                &root,
                "change.diff",
                &format!(
                    "diff --git a/src/price.ts b/src/price.ts\n--- /dev/null\n+++ b/src/price.ts\n@@ -0,0 +1,4 @@\n{added}"
                ),
            )?;
            let observed = findings(&root)?;
            let payload = observed
                .iter()
                .find(|finding| finding["probe"]["line"] == 3)
                .ok_or_else(|| {
                    format!("{profile}/{name}: missing payload subject: {observed:?}")
                })?;
            assert_eq!(
                payload["classification"], expected,
                "{profile}/{name}: {payload}"
            );
            if name == "later-failure" {
                assert!(
                    payload
                        .to_string()
                        .contains("effect_discriminator_unresolved"),
                    "{payload}"
                );
            }
        }
    }
    Ok(())
}

#[test]
fn effect_owner_insertions_do_not_invent_current_value_witnesses() -> Result<(), String> {
    let workspace = tempfile::Builder::new()
        .prefix("ripr-effect-unpaired-")
        .tempdir()
        .map_err(|error| error.to_string())?;
    for (name, source, diff, expected) in [
        (
            "uneven-replacement",
            "import { Effect } from 'effect';\nexport function price() {\n  return Effect.succeed(\n    1 +\n    1\n  );\n}\n",
            "diff --git a/src/price.ts b/src/price.ts\n--- a/src/price.ts\n+++ b/src/price.ts\n@@ -1,4 +1,7 @@\n import { Effect } from 'effect';\n export function price() {\n-  return Effect.succeed(2);\n+  return Effect.succeed(\n+    1 +\n+    1\n+  );\n }\n",
            2,
        ),
        (
            "inserted-neutral-term",
            "import { Effect } from 'effect';\nexport function price() {\n  return Effect.succeed(\n    1\n    + 0\n  );\n}\n",
            "diff --git a/src/price.ts b/src/price.ts\n--- a/src/price.ts\n+++ b/src/price.ts\n@@ -1,6 +1,7 @@\n import { Effect } from 'effect';\n export function price() {\n   return Effect.succeed(\n     1\n+    + 0\n   );\n }\n",
            1,
        ),
    ] {
        let root = workspace.path().join(name);
        write_file(
            &root,
            "ripr.toml",
            "[languages]\nenabled = ['typescript']\n",
        )?;
        write_file(&root, "package.json", &manifest("v4")?)?;
        write_file(&root, "src/price.ts", source)?;
        write_file(&root, "change.diff", diff)?;
        write_file(
            &root,
            "tests/price.test.ts",
            &format!(
                "import {{ it, expect }} from 'vitest';\nimport {{ Effect }} from 'effect';\nimport {{ price }} from '../src/price';\nit('price', () => expect(Effect.runSync(price())).toBe({expected}));\n"
            ),
        )?;
        let observed = findings(&root)?;
        assert!(!observed.is_empty(), "{name}: missing changed expression");
        assert!(
            observed.iter().any(|finding| {
                finding["probe"]["line"]
                    .as_u64()
                    .is_some_and(|line| line == 4 || line == 5)
            }),
            "{name}: missing changed numeric subject: {observed:?}"
        );
        for finding in observed {
            assert_eq!(
                finding["classification"], "static_unknown",
                "{name}: {finding}"
            );
            if finding["probe"]["line"]
                .as_u64()
                .is_some_and(|line| line == 4 || line == 5)
            {
                assert!(
                    finding
                        .to_string()
                        .contains("effect_before_program_unresolved"),
                    "{name}: {finding}"
                );
            }
        }
    }
    Ok(())
}

#[test]
fn unchanged_effect_outputs_point_to_inputs_without_requesting_duplicate_assertions()
-> Result<(), String> {
    let source = "import { Effect } from 'effect';\nexport const price = (input: number) => Effect.sync(() => input >= 10 ? 'eligible' : 'blocked');\n";
    let workspace = tempfile::Builder::new()
        .prefix("ripr-effect-infection-")
        .tempdir()
        .map_err(|error| error.to_string())?;
    for (name, call, infection) in [
        (
            "same",
            "expect(Effect.runSync(price(9))).toBe('blocked');",
            "no",
        ),
        (
            "discarded",
            "Effect.runSync(price(10)); expect(Effect.runSync(price(9))).toBe('blocked');",
            "yes",
        ),
    ] {
        let root = workspace.path().join(name);
        let case = Case {
            id: name.to_string(),
            profiles: vec!["v4".to_string()],
            source_before: source.to_string(),
            source_after: source.replace(">=", ">"),
            test_source: format!(
                "import {{ it, expect }} from 'vitest';\nimport {{ Effect }} from 'effect';\nimport {{ price }} from '../src/price';\nit('price', () => {{ {call} }});\n"
            ),
            expected_class: "weakly_exposed".to_string(),
            expected_execution: Some("executed_unobserved".to_string()),
            rationale: "Infection and observation belong to their own invocation.".to_string(),
        };
        prepare(&root, &case, "v4")?;
        let finding = findings(&root)?
            .into_iter()
            .next()
            .ok_or("missing infection finding")?;
        assert_case(&case, "v4", &finding);
        assert!(
            finding.to_string().contains(&format!(
                "typescript_infection: {infection} (effect_program)"
            )),
            "{finding}"
        );
        if infection == "no" {
            assert!(
                finding
                    .to_string()
                    .contains("existing exact assertion is not missing"),
                "{finding}"
            );
        }
    }
    Ok(())
}

#[test]
fn an_ordinary_witness_survives_an_unresolved_additional_effect_test() -> Result<(), String> {
    let source = "export function price() {\n  return 41;\n}\n";
    let case = Case {
        id: "ordinary-witness".to_string(), profiles: vec!["v4".to_string()],
        source_before: source.to_string(), source_after: source.replace("41", "42"),
        test_source: "import { it, expect } from 'vitest';\nimport { it as effectIt } from '@effect/vitest';\nimport { Effect } from 'effect';\nimport { price } from '../src/price';\nit('exact', () => expect(price()).toBe(41));\neffectIt.effect('extra', () => Effect.succeed(price()));\n".to_string(),
        expected_class: "exposed".to_string(), expected_execution: Some("observed".to_string()),
        rationale: "A genuine ordinary witness is independent of an unresolved Effect test.".to_string(),
    };
    let workspace = tempfile::Builder::new()
        .prefix("ripr-effect-ordinary-")
        .tempdir()
        .map_err(|error| error.to_string())?;
    prepare(workspace.path(), &case, "v4")?;
    write_file(
        workspace.path(),
        "package.json",
        r#"{"dependencies":{"effect":"catalog:"},"devDependencies":{"@effect/vitest":"4.2.1","vitest":"5.1.2"}}"#,
    )?;
    let finding = findings(workspace.path())?
        .into_iter()
        .next()
        .ok_or("missing ordinary witness")?;
    assert_case(&case, "v4", &finding);
    assert_eq!(
        finding["typescript_preview_card"]["related_test"]["name"], "exact",
        "{finding}"
    );
    Ok(())
}

#[test]
fn effect_preview_selects_the_payload_test_over_an_equal_strength_wrapper() -> Result<(), String> {
    let source = "import { Effect } from 'effect';\nexport function price() {\n  return Effect.succeed(41);\n}\n";
    let imports = "import { it, expect } from '@effect/vitest';\nimport { Effect } from 'effect';\nimport { price } from '../src/price';\n";
    let wrapper =
        "it('a-wrapper', () => expect(Effect.runSyncExit(price())._tag).toBe('Success'));\n";
    let payload = "it.effect('z-payload', () => Effect.gen(function* () { const n = yield* price(); expect(n).toBe(41); }));\n";
    let workspace = tempfile::Builder::new()
        .prefix("ripr-effect-selected-")
        .tempdir()
        .map_err(|error| error.to_string())?;
    for different_files in [false, true] {
        let root = workspace.path().join(if different_files {
            "cross-file"
        } else {
            "same-file"
        });
        let case = Case {
            id: "selected-payload".to_string(),
            profiles: vec!["v4".to_string()],
            source_before: source.to_string(),
            source_after: source.replace("41", "42"),
            test_source: format!(
                "{imports}{wrapper}{}",
                if different_files { "" } else { payload }
            ),
            expected_class: "exposed".to_string(),
            expected_execution: Some("observed".to_string()),
            rationale: "Preview and verification must retain the actual payload discriminator."
                .to_string(),
        };
        prepare(&root, &case, "v4")?;
        if different_files {
            write_file(
                &root,
                "tests/z-payload.test.ts",
                &format!("{imports}{payload}"),
            )?;
        }
        let finding = findings(&root)?
            .into_iter()
            .next()
            .ok_or("missing payload witness")?;
        assert_case(&case, "v4", &finding);
        assert_eq!(
            finding["typescript_preview_card"]["related_test"]["name"], "z-payload",
            "{finding}"
        );
        if different_files {
            assert!(
                finding["typescript_preview_card"]["related_test"]
                    .to_string()
                    .contains("z-payload.test.ts"),
                "{finding}"
            );
        }
    }
    Ok(())
}

#[test]
fn effect_library_remaps_are_refused_even_when_source_facts_are_warm() -> Result<(), String> {
    let corpus = corpus()?;
    let workspace = tempfile::Builder::new()
        .prefix("ripr-effect-remaps-")
        .tempdir()
        .map_err(|error| error.to_string())?;
    for (name, case_id, config_file, configuration, reason) in [
        (
            "typescript",
            "run-sync-exact",
            "tsconfig.json",
            r#"{"compilerOptions":{"paths":{"effect":["./fake-effect.ts"]}}}"#,
            "effect_import_remapped",
        ),
        (
            "vite",
            "run-sync-exact",
            "vite.config.ts",
            "export default { resolve: { alias: { effect: './fake-effect.ts' } } };",
            "effect_import_remapped",
        ),
        (
            "adapter",
            "effect-test-yield",
            "vitest.config.ts",
            "export default { resolve: { alias: { '@effect/vitest': './fake-adapter.ts' } } };",
            "effect_import_remapped",
        ),
        (
            "dynamic",
            "run-sync-exact",
            "vitest.config.ts",
            "import { defineConfig } from 'vitest/config'; export default defineConfig({ resolve: { alias: getAliases() } });",
            "effect_resolution_config_unresolved",
        ),
    ] {
        let case = corpus
            .cases
            .iter()
            .find(|case| case.id == case_id)
            .ok_or("missing resolution witness")?;
        let root = workspace.path().join(name);
        prepare(&root, case, "v4")?;
        assert_eq!(findings(&root)?[0]["classification"], "exposed", "{name}");
        write_file(
            &root,
            "fake-effect.ts",
            "export const Effect = { succeed: (value: unknown) => ({ value }), runSync: () => 41 };\n",
        )?;
        write_file(
            &root,
            "fake-adapter.ts",
            "export const it = { effect: (_name: string, _body: unknown) => undefined };\nexport const expect = (_value: unknown) => ({ toBe: (_expected: unknown) => undefined });\n",
        )?;
        write_file(&root, config_file, configuration)?;
        let (observed, cache_hits) = run(&root)?;
        if name != "typescript" {
            assert!(cache_hits > 0, "{name}: expected source facts to be reused");
        }
        assert_eq!(observed.len(), 1, "{name}: {observed:?}");
        assert_eq!(
            observed[0]["classification"], "static_unknown",
            "{name}: {observed:?}"
        );
        assert!(
            observed[0].to_string().contains(reason),
            "{name}: {observed:?}"
        );
        // A TypeScript paths edit changes the fact-cache digest. The second
        // unchanged run must reuse facts while preserving the refusal.
        let (warm, warm_hits) = run(&root)?;
        assert!(warm_hits > 0, "{name}: repeated analysis reused no facts");
        assert_eq!(warm, observed, "{name}: warm remap evidence changed");
        fs::remove_file(root.join(config_file)).map_err(|error| error.to_string())?;
        write_file(
            &root,
            "vitest.config.ts",
            "import { defineConfig } from 'vitest/config'; import { fileURLToPath } from 'node:url'; export default defineConfig({ resolve: { alias: { '@effect-corpus/version': fileURLToPath(new URL('./version.ts', import.meta.url)) } } });\n",
        )?;
        let (restored, cache_hits) = run(&root)?;
        if name != "typescript" {
            assert!(cache_hits > 0, "{name}: expected source facts to be reused");
        }
        assert_eq!(
            restored[0]["classification"], "exposed",
            "{name}: unrelated alias must not replace package identity: {restored:?}"
        );
        let (warm, warm_hits) = run(&root)?;
        assert!(
            warm_hits > 0,
            "{name}: repeated restored analysis reused no facts"
        );
        assert_eq!(warm, restored, "{name}: warm restored evidence changed");
    }
    Ok(())
}

#[test]
fn effect_public_metadata_and_card_keep_the_selected_payload_assertion() -> Result<(), String> {
    let source = "import { Effect } from 'effect';\nexport function price() {\n  return Effect.succeed({ code: 41, stable: 7 });\n}\n";
    let temp_root = std::env::temp_dir();
    fs::create_dir_all(&temp_root).map_err(|error| error.to_string())?;
    let workspace = tempfile::Builder::new()
        .prefix("ripr-effect-oracle-")
        .tempdir_in(temp_root)
        .map_err(|error| error.to_string())?;
    for assertions in [
        "expect(result.code).toBe(41); expect(result.stable).toBe(7);",
        "expect(result.stable).toBe(7); expect(result.code).toBe(41);",
    ] {
        let case = Case {
            id: "selected-oracle".to_string(),
            profiles: vec!["v4".to_string()],
            source_before: source.to_string(),
            source_after: source.replace("code: 41", "code: 42"),
            test_source: format!("import {{ Effect }} from 'effect';\nimport {{ it, expect }} from '@effect/vitest';\nimport {{ price }} from '../src/price';\nit.effect('observed', () => Effect.gen(function* () {{ const result = yield* price(); {assertions} }}));\nit.effect('discarded', () => Effect.gen(function* () {{ yield* price(); expect(1).toBe(1); }}));\n"),
            expected_class: "exposed".to_string(),
            expected_execution: Some("observed".to_string()),
            rationale: "The public witness must retain the actual discriminator, independent of assertion order and a second unrelated exact assertion.".to_string(),
        };
        prepare(workspace.path(), &case, "v4")?;
        let findings = findings(workspace.path())?;
        assert_eq!(findings.len(), 1);
        let finding = &findings[0];
        assert_case(&case, "v4", finding);
        let evidence = finding["evidence"].as_array().ok_or("missing evidence")?;
        for expected in [
            "typescript_oracle_observed: result.code",
            "typescript_oracle_expected: 41",
        ] {
            assert!(
                evidence.iter().any(|line| line.as_str() == Some(expected)),
                "{expected}: {finding}"
            );
        }
        assert_eq!(
            finding["typescript_preview_card"]["related_test"]["name"], "observed",
            "{finding}"
        );
    }
    Ok(())
}
