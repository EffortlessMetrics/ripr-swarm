//! Retained inputs and denominators for the Effect runtime/static corpus.
//! This gate validates the instrument; executable runtime proof is opt-in.

use serde_json::Value;
use std::collections::BTreeSet;
use std::path::{Component, Path};

const REQUIRED_CORPUS_FILES: [&str; 10] = [
    "SPEC.md",
    "README.md",
    "corpus.json",
    "static/corpus.json",
    "static/SPEC.md",
    "runtime/replay.mjs",
    "runtime/harness.test.mjs",
    "runtime/static-contract.test.mjs",
    "runtime/test-support.mjs",
    "runtime/timeout-observer.ts",
];

const REQUIRED_PROFILE_FILES: [&str; 5] = [
    "package.json",
    "package-lock.json",
    "tsconfig.json",
    "vitest.config.ts",
    "version.ts",
];

pub(super) fn validate(violations: &mut Vec<String>) -> Result<(), String> {
    validate_in(Path::new("fixtures/effect-corpus"), violations)
}

fn validate_in(root: &Path, violations: &mut Vec<String>) -> Result<(), String> {
    for path in REQUIRED_CORPUS_FILES {
        if !root.join(path).is_file() {
            violations.push(format!(
                "Effect corpus is missing {}",
                root.join(path).display()
            ));
        }
    }
    let runtime = read_json(&root.join("corpus.json"), violations)?;
    if let Some(runtime) = runtime {
        validate_runtime(root, &runtime, violations)?;
    }
    let static_manifest = read_json(&root.join("static/corpus.json"), violations)?;
    if let Some(static_manifest) = static_manifest {
        validate_static(&static_manifest, violations);
    }
    Ok(())
}

fn read_json(path: &Path, violations: &mut Vec<String>) -> Result<Option<Value>, String> {
    if !path.is_file() {
        return Ok(None);
    }
    let text = std::fs::read_to_string(path)
        .map_err(|error| format!("read {}: {error}", path.display()))?;
    match serde_json::from_str(&text) {
        Ok(value) => Ok(Some(value)),
        Err(error) => {
            violations.push(format!("{} is invalid JSON: {error}", path.display()));
            Ok(None)
        }
    }
}

fn cases<'a>(manifest: &'a Value, label: &str, violations: &mut Vec<String>) -> &'a [Value] {
    match manifest["cases"].as_array() {
        Some(cases) if !cases.is_empty() => cases,
        _ => {
            violations.push(format!("{label} must contain nonempty cases"));
            &[]
        }
    }
}

fn identifiers<'a>(
    rows: &'a [Value],
    label: &str,
    violations: &mut Vec<String>,
) -> BTreeSet<&'a str> {
    let mut ids = BTreeSet::new();
    for case in rows {
        let Some(id) = case["id"].as_str().filter(|id| !id.is_empty()) else {
            violations.push(format!("{label} contains a case without an id"));
            continue;
        };
        if !ids.insert(id) {
            violations.push(format!("{label} repeats case {id}"));
        }
    }
    ids
}

fn profile_ids(case: &Value, label: &str, violations: &mut Vec<String>) {
    let Some(profiles) = case["profiles"]
        .as_array()
        .filter(|profiles| !profiles.is_empty())
    else {
        violations.push(format!("{label} has no profiles"));
        return;
    };
    let mut seen = BTreeSet::new();
    for profile in profiles {
        match profile.as_str() {
            Some("v3" | "v4") if seen.insert(profile.as_str()) => {}
            _ => violations.push(format!("{label} has an unsupported or duplicate profile")),
        }
    }
}

fn safe_relative(text: &str) -> bool {
    !text.is_empty()
        && !text.contains('\\')
        && Path::new(text)
            .components()
            .all(|part| matches!(part, Component::Normal(_)))
}

fn test_denominator(case: &Value) -> bool {
    matches!((case["expected_tests"].as_u64(), case["expected_active_tests"].as_u64()),
        (Some(total), Some(active)) if active > 0 && active <= total)
}

fn exact_version(version: &str) -> bool {
    let parts: Vec<_> = version.split('.').collect();
    parts.len() == 3
        && parts
            .iter()
            .all(|part| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()))
}

fn static_expectation(case: &Value) -> bool {
    match case["analyzer_support"].as_str() {
        Some("runtime_only") => case.get("static_expectation").is_none(),
        Some("static_contract") => {
            let expectation = &case["static_expectation"];
            matches!(
                expectation["classification"].as_str(),
                Some("exposed" | "not_exposed" | "static_unknown")
            ) && expectation["finding_count"]
                .as_u64()
                .is_some_and(|count| count > 0)
                && expectation["rationale"]
                    .as_str()
                    .is_some_and(|text| !text.trim().is_empty())
        }
        _ => false,
    }
}

// Independent acceptance floor: retaining a case id while downgrading its
// promised static behavior to runtime-only must not make qualification green.
const STATIC_CORE: [(&str, &str); 7] = [
    ("yielded-sync-value", "exposed"),
    ("runsync-value", "exposed"),
    ("runpromise-awaited", "exposed"),
    ("aliased-effect-registration", "exposed"),
    ("empty-layer-registration", "exposed"),
    ("deferred-unrun", "not_exposed"),
    ("raw-returned-effect", "not_exposed"),
];

fn validate_runtime_core(rows: &[Value], violations: &mut Vec<String>) {
    for (id, classification) in STATIC_CORE {
        let retained = rows.iter().any(|case| {
            case["id"] == id
                && case["analyzer_support"] == "static_contract"
                && case["static_expectation"]["classification"] == classification
                && case["static_expectation"]["finding_count"] == 1
                && case["profiles"].as_array().is_some_and(|profiles| {
                    profiles.len() == 2
                        && profiles.iter().any(|profile| profile == "v3")
                        && profiles.iter().any(|profile| profile == "v4")
                })
        });
        if !retained {
            violations.push(format!(
                "Effect runtime core {id} must retain one {classification} finding under both major profiles"
            ));
        }
    }
}

fn validate_runtime(
    root: &Path,
    manifest: &Value,
    violations: &mut Vec<String>,
) -> Result<(), String> {
    if manifest["schema_version"] != 1
        || manifest["evidence_kind"] != "executed_effect_semantics"
        || manifest["static_manifest"] != "static/corpus.json"
    {
        violations
            .push("Effect runtime corpus has an unsupported schema or evidence kind".to_string());
    }
    let rows = cases(manifest, "Effect runtime corpus", violations);
    identifiers(rows, "Effect runtime corpus", violations);
    validate_runtime_core(rows, violations);
    for case in rows {
        let id = case["id"].as_str().unwrap_or("<missing>");
        let label = format!("Effect runtime case {id}");
        profile_ids(case, &label, violations);
        for key in ["area", "rationale", "analyzer_support"] {
            if case[key].as_str().is_none_or(str::is_empty) {
                violations.push(format!("{label} is missing {key}"));
            }
        }
        if !test_denominator(case) {
            violations.push(format!("{label} has an invalid or empty test denominator"));
        }
        if !static_expectation(case) {
            violations.push(format!(
                "{label} must separate runtime evidence from an explicit static contract"
            ));
        }
        let mut source = None;
        for key in ["source", "test"] {
            let Some(relative) = case[key].as_str().filter(|path| safe_relative(path)) else {
                violations.push(format!("{label} has an invalid {key} path"));
                continue;
            };
            let path = root.join(relative);
            if !path.is_file() {
                violations.push(format!("{label} is missing {}", path.display()));
            } else if key == "source" {
                source = Some(
                    std::fs::read_to_string(&path)
                        .map_err(|error| format!("read {}: {error}", path.display()))?,
                );
            }
        }
        let Some(mutants) = case["mutants"].as_array().filter(|rows| !rows.is_empty()) else {
            violations.push(format!("{label} has no semantic mutant"));
            continue;
        };
        identifiers(mutants, &format!("{label} mutants"), violations);
        for mutant in mutants {
            let find = mutant["find"].as_str().unwrap_or_default();
            let replacement = mutant["replace"].as_str();
            if find.is_empty()
                || replacement.is_none_or(|replacement| replacement == find)
                || source
                    .as_ref()
                    .is_some_and(|source| source.matches(find).count() != 1)
            {
                violations.push(format!(
                    "{label} mutant must replace exactly one nonempty source span"
                ));
            }
            if !matches!(
                mutant["expected"].as_str(),
                Some("killed" | "survived" | "timeout") // ripr-allow: static-language: These are separately executed corpus outcomes, never static finding labels.
            ) {
                violations.push(format!(
                    "{label} mutant has an unsupported executed outcome"
                ));
            }
        }
    }
    let Some(profiles) = manifest["profiles"].as_array() else {
        violations.push("Effect runtime corpus is missing profiles".to_string());
        return Ok(());
    };
    let ids = identifiers(profiles, "Effect runtime profiles", violations);
    if ids != BTreeSet::from(["v3", "v4"]) {
        violations.push("Effect runtime corpus must retain both pinned major profiles".to_string());
    }
    for profile in profiles {
        let Some(directory) = profile["directory"]
            .as_str()
            .filter(|path| safe_relative(path))
        else {
            violations.push("Effect runtime profile has an invalid directory".to_string());
            continue;
        };
        for name in REQUIRED_PROFILE_FILES {
            if !root.join(directory).join(name).is_file() {
                violations.push(format!("Effect profile {directory} is missing {name}"));
            }
        }
        let package = read_json(&root.join(directory).join("package.json"), violations)?;
        let lock = read_json(&root.join(directory).join("package-lock.json"), violations)?;
        for (key, dependency) in [
            ("effect", "effect"),
            ("vitest_adapter", "@effect/vitest"),
            ("vitest", "vitest"),
            ("typescript", "typescript"),
        ] {
            let expected = profile["versions"][key].as_str();
            if expected.is_none_or(|version| !exact_version(version)) {
                violations.push(format!(
                    "Effect profile {directory} must pin {dependency} exactly"
                ));
                continue;
            }
            if let Some(package) = &package {
                let declared = package["dependencies"][dependency]
                    .as_str()
                    .or_else(|| package["devDependencies"][dependency].as_str());
                if declared != expected {
                    violations.push(format!(
                        "Effect profile {directory} manifest disagrees for {dependency}"
                    ));
                }
            }
            if let Some(lock) = &lock {
                let entry = format!("node_modules/{dependency}");
                if lock["packages"][&entry]["version"].as_str() != expected {
                    violations.push(format!(
                        "Effect profile {directory} lock disagrees for {dependency}"
                    ));
                }
            }
        }
    }
    Ok(())
}

fn validate_static(manifest: &Value, violations: &mut Vec<String>) {
    if manifest["schema_version"] != 1 || manifest["kind"] != "effect_static_contract" {
        violations.push("Effect static corpus has an unsupported schema".to_string());
    }
    let rows = cases(manifest, "Effect static corpus", violations);
    identifiers(rows, "Effect static corpus", violations);
    let mut classes = BTreeSet::new();
    for case in rows {
        let label = format!(
            "Effect static case {}",
            case["id"].as_str().unwrap_or("<missing>")
        );
        profile_ids(case, &label, violations);
        let before = case["source_before"].as_str().unwrap_or_default();
        let after = case["source_after"].as_str().unwrap_or_default();
        if before.is_empty()
            || before.lines().count() != after.lines().count()
            || before
                .lines()
                .zip(after.lines())
                .filter(|(a, b)| a != b)
                .count()
                != 1
        {
            violations.push(format!("{label} must retain one actual changed line"));
        }
        if case["test_source"].as_str().is_none_or(str::is_empty) {
            violations.push(format!("{label} has no test source"));
        }
        match case["expected_class"].as_str() {
            Some(class @ ("exposed" | "weakly_exposed" | "static_unknown" | "not_exposed")) => {
                classes.insert(class);
            }
            _ => violations.push(format!("{label} has an invalid static expectation")),
        }
    }
    if !["exposed", "weakly_exposed", "static_unknown"]
        .iter()
        .all(|class| classes.contains(class))
    {
        violations.push(
            "Effect static corpus must retain positive, negative and unresolved controls"
                .to_string(),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn removing_runtime_or_profile_support_fails_native_validation() -> Result<(), String> {
        use std::fs;

        let retained_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../fixtures/effect-corpus");
        let root = crate::tests::temp_dir("effect-required-inputs");
        let manifest: Value = serde_json::from_str(
            &fs::read_to_string(retained_root.join("corpus.json"))
                .map_err(|error| error.to_string())?,
        )
        .map_err(|error| error.to_string())?;
        let mut files: BTreeSet<String> = REQUIRED_CORPUS_FILES
            .iter()
            .map(|path| (*path).to_string())
            .collect();
        for case in manifest["cases"]
            .as_array()
            .ok_or("missing retained cases")?
        {
            for key in ["source", "test"] {
                files.insert(
                    case[key]
                        .as_str()
                        .ok_or("missing retained path")?
                        .to_string(),
                );
            }
        }
        for profile in manifest["profiles"]
            .as_array()
            .ok_or("missing retained profiles")?
        {
            let directory = profile["directory"]
                .as_str()
                .ok_or("missing retained profile directory")?;
            for file in REQUIRED_PROFILE_FILES {
                files.insert(format!("{directory}/{file}"));
            }
        }
        for file in files {
            let destination = root.join(&file);
            fs::create_dir_all(destination.parent().ok_or("missing destination parent")?)
                .map_err(|error| error.to_string())?;
            fs::copy(retained_root.join(file), destination).map_err(|error| error.to_string())?;
        }
        let mut violations = Vec::new();
        validate_in(&root, &mut violations)?;
        assert!(violations.is_empty(), "{violations:?}");

        // Independent removal subjects: an inventory edit cannot silently
        // drop the runtime entrypoint, observer, or either profile's setup.
        for file in [
            "runtime/replay.mjs",
            "runtime/harness.test.mjs",
            "runtime/static-contract.test.mjs",
            "runtime/test-support.mjs",
            "runtime/timeout-observer.ts",
            "profiles/v3/tsconfig.json",
            "profiles/v3/vitest.config.ts",
            "profiles/v3/version.ts",
            "profiles/v4/tsconfig.json",
            "profiles/v4/vitest.config.ts",
            "profiles/v4/version.ts",
        ] {
            fs::remove_file(root.join(file)).map_err(|error| error.to_string())?;
            let mut violations = Vec::new();
            validate_in(&root, &mut violations)?;
            assert_eq!(violations.len(), 1, "{file}: {violations:?}");
            assert!(violations[0].contains("missing"), "{file}: {violations:?}");
            fs::copy(retained_root.join(file), root.join(file))
                .map_err(|error| error.to_string())?;
        }
        fs::remove_dir_all(root).map_err(|error| error.to_string())?;
        Ok(())
    }

    #[test]
    fn runtime_core_cannot_be_downgraded_or_lost_behind_runtime_only_success() {
        let rows: Vec<_> = STATIC_CORE
            .iter()
            .map(|(id, classification)| {
                serde_json::json!({
                    "id": id, "profiles": ["v3", "v4"], "analyzer_support": "static_contract",
                    "static_expectation": {"classification": classification, "finding_count": 1}
                })
            })
            .collect();
        let mut violations = Vec::new();
        validate_runtime_core(&rows, &mut violations);
        assert!(violations.is_empty(), "{violations:?}");
        for (field, value) in [
            ("analyzer_support", serde_json::json!("runtime_only")),
            ("profiles", serde_json::json!(["v3"])),
            (
                "static_expectation",
                serde_json::json!({"classification": "static_unknown", "finding_count": 1}),
            ),
            (
                "static_expectation",
                serde_json::json!({"classification": "exposed", "finding_count": 0}),
            ),
        ] {
            let mut changed = rows.clone();
            changed[0][field] = value;
            let mut violations = Vec::new();
            validate_runtime_core(&changed, &mut violations);
            assert!(!violations.is_empty(), "{field}: {changed:?}");
        }
        let mut violations = Vec::new();
        validate_runtime_core(&rows[1..], &mut violations);
        assert_eq!(violations.len(), 1);
    }

    #[test]
    fn static_support_requires_a_nonempty_separate_expectation() {
        for case in [
            serde_json::json!({"analyzer_support":"static_contract"}),
            serde_json::json!({"analyzer_support":"static_contract","static_expectation":{"classification":"exposed","finding_count":0,"rationale":"no witness"}}),
            serde_json::json!({"analyzer_support":"runtime_only","static_expectation":{"classification":"exposed"}}),
        ] {
            assert!(!static_expectation(&case), "{case}");
        }
        assert!(static_expectation(
            &serde_json::json!({"analyzer_support":"static_contract","static_expectation":{"classification":"exposed","finding_count":1,"rationale":"literal boundary witness"}})
        ));
        assert!(static_expectation(
            &serde_json::json!({"analyzer_support":"runtime_only"})
        ));
    }

    #[test]
    fn empty_active_denominators_and_malformed_pins_are_rejected() {
        for row in [
            serde_json::json!({"expected_tests":1,"expected_active_tests":0}),
            serde_json::json!({"expected_tests":1,"expected_active_tests":2}),
            serde_json::json!({"expected_tests":0,"expected_active_tests":0}),
            serde_json::json!({"expected_tests":1}),
        ] {
            assert!(!test_denominator(&row), "{row}");
        }
        assert!(test_denominator(
            &serde_json::json!({"expected_tests":2,"expected_active_tests":1})
        ));
        for version in ["1..2", ".1.2", "1.2.", "1.2", "^1.2.3", "1.2.3-beta.1"] {
            assert!(!exact_version(version), "{version}");
        }
        assert!(exact_version("3.22.6"));
    }

    #[test]
    fn empty_effect_corpus_and_escaping_inputs_are_not_accepted() {
        let mut violations = Vec::new();
        validate_static(
            &serde_json::json!({"schema_version":1,"kind":"effect_static_contract","cases":[]}),
            &mut violations,
        );
        assert!(
            violations
                .iter()
                .any(|line| line.contains("nonempty cases"))
        );
        for path in [
            "../outside.ts",
            "/outside.ts",
            "runtime/../outside.ts",
            "runtime\\case.ts",
            "",
        ] {
            assert!(!safe_relative(path), "{path}");
        }
        assert!(safe_relative("runtime/cases/exact/subject.ts"));
    }

    #[test]
    fn duplicated_cases_and_profiles_are_not_new_evidence() {
        let rows = vec![
            serde_json::json!({"id":"same"}),
            serde_json::json!({"id":"same"}),
        ];
        let mut violations = Vec::new();
        identifiers(&rows, "Effect", &mut violations);
        profile_ids(
            &serde_json::json!({"profiles":["v3","v3"]}),
            "Effect",
            &mut violations,
        );
        assert_eq!(violations.len(), 2);
    }
}
