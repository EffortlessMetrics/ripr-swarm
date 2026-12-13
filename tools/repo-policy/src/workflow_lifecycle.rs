//! Development publishes source and evidence without allocating Actions jobs.
//!
//! The legacy label subscriber remains bootstrap debt under #4838. Automatic
//! main-push workflows are retired while full H/G authority remains. Keep other
//! admission narrow until its replacement is verified. A job-level `if` cannot
//! make a subscribed event workflow-free.

use std::collections::BTreeMap;

const CALLER: &str = ".github/workflows/routed-rust.yml";
const QUALIFICATION_ROOT: &str = ".github/workflows/ripr-qualification.yml";
const MAIN_HEALTH: &str = ".github/workflows/main-health-sentinel.yml";

// Inspected existing deep-proof and maintenance authorities. This preparation
// preserves their named purposes and exact cadences; it grants no generic timer
// exception or permission to rename periodic main qualification.
const SCHEDULED_AUTHORITIES: &[(&str, &str)] = &[
    ("droid-security-scan.yml", "0 8 * * 1"),
    ("dx-scoreboard.yml", "17 7 * * *"),
    ("first-run-install.yml", "41 7 * * *"),
    ("fuzz.yml", "17 5 * * 0"),
    ("issue-staleness-watchdog.yml", "17 6 * * 1"),
    ("kani.yml", "41 4 * * *"),
    ("macos-advisory.yml", "53 5 * * *"),
    ("pilot-ranking.yml", "29 6 * * *"),
    ("pr-staleness-watchdog.yml", "*/30 * * * *"),
    ("printed-command-paste.yml", "43 5 * * *"),
    ("public-proof.yml", "41 7 * * *"),
    ("rust-corpus.yml", "43 6 * * *"),
    ("scratch-gc.yml", "17,47 * * * *"),
    ("security.yml", "17 6 * * *"),
    ("size-scaling.yml", "41 7 * * *"),
    ("source-of-truth.yml", "37 6 * * 1"),
    ("windows-advisory.yml", "17 5 * * *"),
];

/// Read the repository's explicit block-style event mapping. Unsupported YAML
/// forms fail closed rather than making aliases, quoted keys or flow mappings
/// invisible to the event policy. Job inputs and shell text are not events.
pub fn event_declarations(source: &str) -> Result<BTreeMap<String, Vec<String>>, String> {
    let mut declarations = BTreeMap::new();
    let mut active = false;
    let mut found = false;
    let mut leading_marker_allowed = true;
    let mut current: Option<String> = None;
    for raw in source.lines() {
        let line = raw.split(" #").next().unwrap_or(raw).trim_end();
        if line.trim().is_empty() || line.trim_start().starts_with('#') {
            continue;
        }
        // Only one leading document is supported. Consume the allowance on
        // either its marker or its first content. Indented markers remain text.
        if line == "---" && leading_marker_allowed {
            leading_marker_allowed = false;
            continue;
        }
        leading_marker_allowed = false;
        if !line.starts_with(' ') {
            active = false;
            current = None;
            // Obfuscated or duplicate YAML keys must not let a later `on :`,
            // quoted key, or alias replace the literal mapping we inspected.
            let key = line.split_once(':').map(|(key, _)| key);
            if !matches!(
                key,
                Some(
                    "name"
                        | "run-name"
                        | "on"
                        | "permissions"
                        | "env"
                        | "defaults"
                        | "concurrency"
                        | "jobs"
                )
            ) {
                return Err("workflow root keys must use static unquoted names".into());
            }
            if line == "on:" {
                if found {
                    return Err("duplicate on mapping".into());
                }
                found = true;
                active = true;
            } else if line.starts_with("on:")
                || line.starts_with("'on':")
                || line.starts_with("\"on\":")
            {
                return Err("events must use the explicit block-style on mapping".into());
            }
            continue;
        }
        if !active {
            continue;
        }
        if line.starts_with("  ") && !line.starts_with("   ") {
            let name = line
                .trim()
                .strip_suffix(':')
                .ok_or_else(|| "events must use explicit two-space block-style keys".to_string())?;
            if name.is_empty() || !name.bytes().all(|c| c.is_ascii_lowercase() || c == b'_') {
                return Err("event key is not a static unquoted name".into());
            }
            if declarations.insert(name.to_owned(), Vec::new()).is_some() {
                return Err(format!("duplicate event {name}"));
            }
            current = Some(name.to_owned());
        } else if line.starts_with("    ") {
            let name = current
                .as_ref()
                .ok_or_else(|| "event configuration is not under a declared event".to_string())?;
            declarations
                .get_mut(name)
                .ok_or_else(|| "event configuration has no owner".to_string())?
                .push(line.trim().to_owned());
        } else {
            return Err("event indentation is not auditable".into());
        }
    }
    if !found || declarations.is_empty() {
        return Err("workflow has no explicit nonempty on mapping".into());
    }
    Ok(declarations)
}

/// Enforce the source migration perimeter without weakening the still-installed
/// required H/G qualification route. Its ordinary main replay is retired; the
/// remaining label and observer-timer edges retain their existing cutover owners.
pub fn violations(path: &str, source: &str) -> Vec<String> {
    let events = match event_declarations(source) {
        Ok(events) => events,
        Err(error) => return vec![format!("{path}: workflow lifecycle: {error}")],
    };
    if path == QUALIFICATION_ROOT {
        // Git forbids ':' in any ref. Ordinary event delivery must allocate zero jobs.
        // Required workflows ignore event filters when dispatched by an organization rule.
        let dormant = ["merge_group", "pull_request"];
        if events.len() == dormant.len()
            && dormant.iter().all(|event| {
                events
                    .get(*event)
                    .is_some_and(|fields| fields == &["branches: ['ripr:ruleset-only']"])
            })
        {
            return Vec::new();
        }
        return vec![format!(
            "{path}: expected only the two ruleset-only branch filters"
        )];
    }
    events
        .into_iter()
        .filter_map(|(event, configuration)| {
            let allowed = match event.as_str() {
                "workflow_call" | "workflow_dispatch" => true,
                // The retained sentinel timer reads native qualification without
                // product execution. Further timer retirement stays with #4842.
                "schedule" => {
                    (path == MAIN_HEALTH
                        && (configuration == ["- cron: '9,39 * * * *'"]
                            || configuration == ["- cron: \"9,39 * * * *\""]))
                        || SCHEDULED_AUTHORITIES.iter().any(|(file, cron)| {
                            path == format!(".github/workflows/{file}")
                                && (configuration == [format!("- cron: '{cron}'")]
                                    || configuration == [format!("- cron: \"{cron}\"")])
                        })
                }
                "merge_group" => {
                    path == CALLER && configuration == ["types: [checks_requested]"]
                }
                "pull_request" => path == CALLER && configuration == ["types: [labeled]"],
                _ => false,
            };
            (!allowed).then(|| {
                let schedule_hint = if event == "schedule" {
                    "; retained schedules require their exact declared cadence as `- cron: '<cron>'` or `- cron: \"<cron>\"`"
                } else {
                    ""
                };
                format!(
                    "{path}: `{event}` starts Actions outside the retained qualification/maintenance authorities; development checks and review belong in the owning session, not skipped-job wrappers (#4984, #4842){schedule_hint}"
                )
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn workflow(event: &str, fields: &str) -> String {
        format!(
            "name: fixture\non:\n  {event}:\n{fields}permissions: {{}}\njobs:\n  work:\n    if: false\n    runs-on: ubuntu-latest\n    steps:\n      - run: ':'\n"
        )
    }

    #[test]
    fn qualification_root_is_dormant_on_every_ordinary_ref() -> Result<(), String> {
        let root = crate::test_support::workspace_root()?;
        let source =
            std::fs::read_to_string(root.join(QUALIFICATION_ROOT)).map_err(|e| e.to_string())?;
        assert!(violations(QUALIFICATION_ROOT, &source).is_empty());
        assert!(!violations(".github/workflows/copy.yml", &source).is_empty());
        let filter = "branches: ['ripr:ruleset-only']";
        for changed in [
            source.replacen(filter, "branches: ['main']", 1),
            source.replace(filter, "branches: ['ripr:ruleset-only', '**']"),
            source.replace(filter, "branches-ignore: ['ripr:ruleset-only']"),
            source.replace("  merge_group:", "  workflow_call:"),
            source.replace("on:\n", "on:\n  workflow_dispatch:\n"),
            source.replace("  pull_request:", "  pull_request_target:"),
            source.replace("  merge_group:", "  merge_group:\n  merge_group:"),
        ] {
            assert!(!violations(QUALIFICATION_ROOT, &changed).is_empty());
        }
        Ok(())
    }

    #[test]
    fn dormant_qualification_requires_origin_and_each_selected_outcome() -> Result<(), String> {
        let root = crate::test_support::workspace_root()?;
        let load = |path: &str| -> Result<yaml_rust2::Yaml, String> {
            let source = std::fs::read_to_string(root.join(path)).map_err(|e| e.to_string())?;
            let mut docs =
                yaml_rust2::YamlLoader::load_from_str(&source).map_err(|e| e.to_string())?;
            if docs.len() != 1 {
                return Err("expected one workflow".into());
            }
            Ok(docs.remove(0))
        };
        let doc = load(QUALIFICATION_ROOT)?;
        let legacy = load(CALLER)?;
        let jobs = &doc["jobs"];
        assert_eq!(doc["permissions"].as_hash().map(|m| m.len()), Some(0));
        assert_eq!(jobs["origin"]["steps"][0], jobs["result"]["steps"][0]);
        assert_eq!(jobs["origin"]["steps"].as_vec().map(Vec::len), Some(1));
        assert_eq!(jobs["result"]["if"].as_str(), Some("always()"));
        let dependencies: Vec<_> = jobs["result"]["needs"]
            .as_vec()
            .ok_or("missing dependencies")?
            .iter()
            .filter_map(|v| v.as_str())
            .collect();
        assert_eq!(
            dependencies,
            [
                "origin",
                "admission",
                "head-policy",
                "rust",
                "docs-gate",
                "vscode-select",
                "vscode-e2e"
            ]
        );
        for key in ["docs-gate", "vscode-select"] {
            assert_eq!(jobs[key]["steps"], legacy["jobs"][key]["steps"], "{key}");
        }
        assert_eq!(
            jobs["vscode-e2e"]["uses"],
            legacy["jobs"]["vscode-e2e"]["uses"]
        );
        assert_eq!(
            jobs["rust"]["uses"].as_str(),
            Some("./.github/workflows/rust-gates-dag.yml")
        );
        for job in jobs.as_hash().ok_or("missing jobs")?.values() {
            assert!(job["continue-on-error"].is_badvalue());
            if let Some(scopes) = job["permissions"].as_hash() {
                assert!(scopes.values().all(|value| value.as_str() == Some("read")));
            }
        }
        Ok(())
    }

    #[test]
    fn every_development_event_is_refused_even_when_all_jobs_skip() {
        for event in [
            "pull_request",
            "pull_request_target",
            "pull_request_review",
            "pull_request_review_comment",
            "issue_comment",
            "issues",
            "push",
            "workflow_run",
        ] {
            assert_eq!(
                violations(".github/workflows/advisory.yml", &workflow(event, "")).len(),
                1,
                "{event} must not hide behind a cheap or skipped job"
            );
        }
    }

    #[test]
    fn bootstrap_label_exception_cannot_expand_or_move_to_another_file() {
        let event = "pull_request";
        let fields = "    types: [labeled]\n";
        let source = workflow(event, fields);
        assert!(violations(CALLER, &source).is_empty());
        assert!(!violations(".github/workflows/copy.yml", &source).is_empty());
        assert!(!violations(CALLER, &workflow(event, "")).is_empty());
        let expanded = format!("{fields}    paths: ['**']\n");
        assert!(!violations(CALLER, &workflow(event, &expanded)).is_empty());
        for action in [
            "opened",
            "synchronize",
            "reopened",
            "ready_for_review",
            "edited",
            "unlabeled",
        ] {
            let source = workflow("pull_request", &format!("    types: [labeled, {action}]\n"));
            assert!(!violations(CALLER, &source).is_empty(), "{action}");
        }
    }

    #[test]
    fn ordinary_main_pushes_have_no_workflow_exception() {
        for path in [CALLER, ".github/workflows/hard-cut-watch.yml"] {
            for branches in ["main", "main, master"] {
                let source = workflow("push", &format!("    branches: [{branches}]\n"));
                assert_eq!(violations(path, &source).len(), 1);
            }
            assert!(violations(path, &workflow("workflow_dispatch", "")).is_empty());
        }
    }

    #[test]
    fn retired_conflict_notice_has_no_label_event_exception() {
        for event in ["pull_request_target", "pull_request"] {
            let source = workflow(event, "    types: [labeled]\n");
            assert_eq!(
                violations(".github/workflows/merge-ready-conflict-notice.yml", &source).len(),
                1,
                "retired {event} companion must not be restored behind a skipped job",
            );
        }
    }

    #[test]
    fn queue_requires_the_actual_check_request_event() {
        assert!(
            violations(
                CALLER,
                &workflow("merge_group", "    types: [checks_requested]\n")
            )
            .is_empty()
        );
        assert!(!violations(CALLER, &workflow("merge_group", "")).is_empty());
        assert!(
            !violations(CALLER, &workflow("merge_group", "    types: [destroyed]\n")).is_empty()
        );
    }

    #[test]
    fn retained_health_timer_cannot_change_cadence_or_workflow() {
        assert!(violations(MAIN_HEALTH, &workflow("workflow_dispatch", "")).is_empty());
        let timer = workflow("schedule", "    - cron: '9,39 * * * *'\n");
        assert!(violations(MAIN_HEALTH, &timer).is_empty());
        assert!(!violations(".github/workflows/renamed-main-health.yml", &timer).is_empty());
        assert!(
            !violations(
                MAIN_HEALTH,
                &workflow("schedule", "    - cron: '*/5 * * * *'\n")
            )
            .is_empty()
        );
        assert!(
            violations(
                ".github/workflows/security.yml",
                &workflow("schedule", "    - cron: '17 6 * * *'\n")
            )
            .is_empty()
        );
    }

    #[test]
    fn scheduled_exceptions_are_named_and_cannot_expand_or_hide_a_main_timer() {
        for path in [
            ".github/workflows/renamed-main-health.yml",
            ".github/workflows/unclassified.yml",
        ] {
            assert!(
                !violations(path, &workflow("schedule", "    - cron: '9,39 * * * *'\n")).is_empty()
            );
        }
        for (file, cron) in SCHEDULED_AUTHORITIES {
            let path = format!(".github/workflows/{file}");
            let fields = format!("    - cron: '{cron}'\n");
            assert!(violations(&path, &workflow("schedule", &fields)).is_empty());
            assert!(
                !violations(&path, &workflow("schedule", "    - cron: '* * * * *'\n")).is_empty()
            );
            let expanded = format!("{fields}    - cron: '9,39 * * * *'\n");
            assert!(!violations(&path, &workflow("schedule", &expanded)).is_empty());
        }
    }

    #[test]
    fn ambiguous_yaml_does_not_hide_an_event() {
        for header in [
            "on: [pull_request]",
            "on: push",
            "on: {pull_request: {}}",
            "on: *events",
            "'on':",
            "\"on\":",
            "on:\n  'pull_request':",
            "on:\n  pull_request: {}",
            "on:\n    pull_request:",
            "on:\n  workflow_dispatch:\non:\n  pull_request:",
            "on:\n  workflow_dispatch:\n  workflow_dispatch:",
            "on:\n  workflow_dispatch:\non :\n  pull_request:",
            "on:\n  workflow_dispatch:\n\"o\\u006e\":\n  pull_request:",
            "on:\n  workflow_dispatch:\n&events on:\n  pull_request:",
        ] {
            assert!(!violations(CALLER, header).is_empty(), "{header}");
        }
    }

    #[test]
    fn leading_document_marker_preserves_allowed_events() {
        let source = workflow("workflow_dispatch", "");
        let expected = BTreeMap::from([("workflow_dispatch".into(), Vec::new())]);
        for prefix in ["", "---\n", "\n# prelude\n\n--- # document\n"] {
            let marked = format!("{prefix}{source}");
            assert_eq!(
                event_declarations(&marked),
                Ok(expected.clone()),
                "{prefix:?}"
            );
            assert!(violations(MAIN_HEALTH, &marked).is_empty());
        }
    }

    #[test]
    fn document_markers_cannot_join_multiple_documents() {
        let source = workflow("workflow_dispatch", "");
        for invalid in [
            format!("---\n---\n{source}"),
            format!("--- # first\n\n# comment\n--- # second\n{source}"),
            format!("name: prelude\n---\n{source}"),
            format!("name: prelude\n--- # later\n{source}"),
            format!("{source}---\non:\n  workflow_dispatch:\n"),
            format!("{source}--- # later\nname: no events\n"),
            format!("{source}---\n"),
            format!("...\n{source}"),
            format!("{source}...\n"),
            format!("{source}...\n---\nname: later\n"),
        ] {
            assert!(event_declarations(&invalid).is_err(), "{invalid}");
            assert!(!violations(MAIN_HEALTH, &invalid).is_empty(), "{invalid}");
        }
    }

    #[test]
    fn document_marker_does_not_relax_event_policy() {
        for source in [
            "on: [push]\n",
            "on: *events\n",
            "'on':\n  workflow_dispatch:\n",
            "on:\n  workflow_dispatch: {}\n",
            "on:\n  workflow_dispatch:\non:\n  workflow_dispatch:\n",
            "on:\n  workflow_dispatch:\n  workflow_dispatch:\n",
        ] {
            assert!(
                event_declarations(&format!("---\n{source}")).is_err(),
                "{source}"
            );
        }
        assert!(!violations(MAIN_HEALTH, &format!("---\n{}", workflow("push", ""))).is_empty());
    }

    #[test]
    fn nested_input_or_script_cannot_impersonate_an_event() {
        let source = "# on: push\n# ---\non:\n  workflow_dispatch:\n    inputs:\n      pull_request:\n        type: string\njobs:\n  job:\n    steps:\n      - run: |\n          ---\n          on:\n            pull_request:\n";
        assert_eq!(
            event_declarations(source).map(|v| v.into_keys().collect::<Vec<_>>()),
            Ok(vec!["workflow_dispatch".into()])
        );
        assert!(violations(CALLER, source).is_empty());
    }

    #[test]
    fn imported_proof_workflows_remain_manual_without_automatic_roots() -> Result<(), String> {
        let root = crate::test_support::workspace_root()?;
        for (file, cron) in [
            ("first-run-archive.yml", "37 6 * * 2"),
            ("published-install-matrix.yml", "23 6 * * 1"),
            ("outcome-nightly.yml", "47 6 * * *"),
            ("mutation-spot-check.yml", "23 4 * * 0"),
            ("mutation-spot-check-typescript.yml", "17 5 * * 3"),
            ("mutation-spot-check-python.yml", "43 5 * * 4"),
        ] {
            let path = format!(".github/workflows/{file}");
            let source = std::fs::read_to_string(root.join(&path)).map_err(|e| e.to_string())?;
            let events = event_declarations(&source)?;
            assert_eq!(
                events.into_keys().collect::<Vec<_>>(),
                ["workflow_dispatch"],
                "{file}"
            );
            assert!(violations(&path, &source).is_empty(), "{file}");
            let restored = source.replacen(
                "on:\n",
                &format!("on:\n  schedule:\n    - cron: '{cron}'\n"),
                1,
            );
            assert_ne!(
                restored, source,
                "{file}: restoration must alter the fixture"
            );
            assert!(!violations(&path, &restored).is_empty(), "{file}");
        }
        Ok(())
    }

    #[test]
    fn imported_pr_proof_workflows_remain_manual_without_pr_subscription() -> Result<(), String> {
        let root = crate::test_support::workspace_root()?;
        for file in ["workflow-lint.yml", "completions-smoke.yml"] {
            let path = format!(".github/workflows/{file}");
            let source = std::fs::read_to_string(root.join(&path)).map_err(|e| e.to_string())?;
            assert_eq!(
                event_declarations(&source)?.into_keys().collect::<Vec<_>>(),
                ["workflow_dispatch"],
                "{file}: explicit proof remains available without a development subscriber"
            );
            assert!(violations(&path, &source).is_empty());
            let restored = source.replacen(
                "on:\n",
                "on:\n  pull_request:\n    paths:\n      - '.github/**'\n",
                1,
            );
            assert_ne!(restored, source, "restoration must alter the fixture");
            assert!(!violations(&path, &restored).is_empty());
        }
        Ok(())
    }

    #[test]
    fn automatic_dogfood_reviewer_is_retired() -> Result<(), String> {
        let root = crate::test_support::workspace_root()?;
        let path = ".github/workflows/ripr-pr.yml";
        assert!(
            !root.join(path).exists(),
            "PR-only reviewer must remain retired"
        );
        let restored = workflow(
            "pull_request",
            "    types: [opened, reopened, synchronize, ready_for_review]\n",
        );
        assert!(!violations(path, &restored).is_empty());
        Ok(())
    }

    #[test]
    fn live_repository_keeps_development_outside_actions() -> Result<(), String> {
        let root = crate::test_support::workspace_root()?;
        let mut findings = Vec::new();
        let mut count = 0;
        for path in crate::collect_files(&root.join(".github/workflows"))? {
            if !matches!(
                path.extension().and_then(|ext| ext.to_str()),
                Some("yml" | "yaml")
            ) {
                continue;
            }
            count += 1;
            let relative = path.strip_prefix(&root).map_err(|e| e.to_string())?;
            let text = std::fs::read_to_string(&path).map_err(|e| e.to_string())?;
            findings.extend(violations(&crate::normalize_path(relative), &text));
        }
        assert!(count > 0, "must inspect real workflows");
        assert!(
            findings.is_empty(),
            "{} lifecycle violations:\n{}",
            findings.len(),
            findings.join("\n")
        );
        Ok(())
    }
}
