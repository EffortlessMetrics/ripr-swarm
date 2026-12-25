//! Behaviour the source-only carriers must keep on this tree (#16132).
//!
//! The ledger check in `source_only_workflows.rs` proves the guards and that
//! each required context has a producer. These tests cover what a producer can
//! still get wrong while keeping its name: a reusable call GitHub refuses for
//! missing token scopes, an MSRV job that runs the build compiler, and an
//! aggregate that is skipped (reported as passing) instead of failing.

use super::workflow_action_pins::test_support;
use std::collections::BTreeMap;
use yaml_rust2::{Yaml, YamlLoader};

const SOURCE_CI: &str = ".github/workflows/source-only-ci.yml";

fn load(text: &str) -> Result<Yaml, String> {
    YamlLoader::load_from_str(text)
        .map_err(|error| error.to_string())?
        .into_iter()
        .next()
        .ok_or_else(|| "empty workflow".to_owned())
}

fn workflows() -> Result<BTreeMap<String, String>, String> {
    let root = test_support::workspace_root()?;
    let mut texts = BTreeMap::new();
    for entry in
        std::fs::read_dir(root.join(".github/workflows")).map_err(|error| error.to_string())?
    {
        let path = entry.map_err(|error| error.to_string())?.path();
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or("workflow filename must be UTF-8")?;
        if name.ends_with(".yml") || name.ends_with(".yaml") {
            let text = std::fs::read_to_string(&path).map_err(|error| error.to_string())?;
            texts.insert(format!(".github/workflows/{name}"), text);
        }
    }
    Ok(texts)
}

fn level(access: &str) -> u8 {
    match access {
        "write" => 2,
        "read" => 1,
        _ => 0,
    }
}

/// `None` when the block is absent and the token falls back to its parent's.
fn scopes(node: &Yaml) -> Result<Option<BTreeMap<String, u8>>, String> {
    match &node["permissions"] {
        Yaml::BadValue => Ok(None),
        Yaml::Hash(entries) => entries
            .iter()
            .map(|(scope, access)| match (scope.as_str(), access.as_str()) {
                (Some(scope), Some(access)) => Ok((scope.to_owned(), level(access))),
                _ => Err("permissions entries must be strings".to_owned()),
            })
            .collect::<Result<_, _>>()
            .map(Some),
        other => Err(format!("unsupported permissions form {other:?}")),
    }
}

fn jobs(workflow: &Yaml) -> Result<Vec<(String, &Yaml)>, String> {
    workflow["jobs"]
        .as_hash()
        .ok_or("workflow has no jobs")?
        .iter()
        .map(|(id, job)| {
            Ok((
                id.as_str().ok_or("job id must be a string")?.to_owned(),
                job,
            ))
        })
        .collect()
}

/// Scopes a called job requests beyond what its caller grants. GitHub refuses
/// such a run before any job starts.
fn missing_scopes(
    path: &str,
    texts: &BTreeMap<String, String>,
) -> Result<(usize, Vec<String>), String> {
    let caller = load(texts.get(path).ok_or(format!("{path} is missing"))?)?;
    let inherited = scopes(&caller)?;
    let mut calls = 0;
    let mut missing = Vec::new();
    for (id, job) in jobs(&caller)? {
        let Some(callee_path) = job["uses"]
            .as_str()
            .and_then(|uses| uses.strip_prefix("./"))
        else {
            continue;
        };
        calls += 1;
        let granted = scopes(job)?
            .or_else(|| inherited.clone())
            .ok_or(format!("{path}: `{id}` relies on the default token"))?;
        let callee = load(
            texts
                .get(callee_path)
                .ok_or(format!("{callee_path} is missing"))?,
        )?;
        let callee_default = scopes(&callee)?.unwrap_or_default();
        for (callee_id, callee_job) in jobs(&callee)? {
            for (scope, wanted) in scopes(callee_job)?.unwrap_or_else(|| callee_default.clone()) {
                if granted.get(&scope).copied().unwrap_or(0) < wanted {
                    missing.push(format!("{id} -> {callee_id}: {scope}"));
                }
            }
        }
    }
    Ok((calls, missing))
}

#[test]
fn source_only_callers_grant_every_scope_the_called_jobs_request() -> Result<(), String> {
    let texts = workflows()?;
    let mut calls = 0;
    for path in texts
        .keys()
        .filter(|path| path.starts_with(".github/workflows/source-only-"))
    {
        let (found, missing) = missing_scopes(path, &texts)?;
        assert_eq!(missing, Vec::<String>::new(), "{path}");
        calls += found;
    }
    assert_eq!(calls, 3, "gates, test shards and extension e2e");

    // Dropping `checks: read` must be reported on both Rust edges.
    let mut mutated = texts.clone();
    let text = mutated.get_mut(SOURCE_CI).ok_or("source CI is missing")?;
    assert_eq!(text.matches("      checks: read\n").count(), 2);
    *text = text.replace("      checks: read\n", "");
    let (_, missing) = missing_scopes(SOURCE_CI, &mutated)?;
    assert_eq!(
        missing,
        [
            "rust-gates -> rust-gates: checks",
            "rust-tests -> rust-test-shard: checks"
        ]
    );
    Ok(())
}

/// The compiler the MSRV job really runs. `rust-toolchain.toml` overrides the
/// action's default toolchain, so only an explicit selector counts.
fn msrv_is_explicit(text: &str, msrv: &str) -> Result<bool, String> {
    let workflow = load(text)?;
    let job = &workflow["jobs"]["msrv"];
    let commands = job["steps"]
        .as_vec()
        .ok_or("msrv has no steps")?
        .iter()
        .filter_map(|step| step["run"].as_str())
        .collect::<Vec<_>>();
    Ok(!tolerates_failure(job)
        && job["env"]["RUSTUP_TOOLCHAIN"].as_str() == Some(msrv)
        && commands
            == [format!(
                "cargo +{msrv} check --locked --workspace --all-targets"
            )])
}

#[test]
fn source_msrv_selects_the_declared_minimum_compiler() -> Result<(), String> {
    let texts = workflows()?;
    let text = texts.get(SOURCE_CI).ok_or("source CI is missing")?;
    let root = test_support::workspace_root()?;
    let manifest =
        std::fs::read_to_string(root.join("Cargo.toml")).map_err(|error| error.to_string())?;
    let declared = manifest
        .lines()
        .find_map(|line| line.strip_prefix("rust-version = "))
        .map(|value| value.trim().trim_matches('"'))
        .ok_or("workspace declares no rust-version")?;
    let msrv = if declared.matches('.').count() == 1 {
        format!("{declared}.0")
    } else {
        declared.to_owned()
    };
    assert!(msrv_is_explicit(text, &msrv)?);
    let implicit = text.replace(&format!("cargo +{msrv} check"), "cargo check");
    assert_ne!(&implicit, text);
    assert!(!msrv_is_explicit(&implicit, &msrv)?);
    let command = format!("      - run: cargo +{msrv} check");
    let tolerated = text.replace(
        &command,
        &format!("      - continue-on-error: true\n        run: cargo +{msrv} check"),
    );
    assert_ne!(&tolerated, text);
    assert!(!msrv_is_explicit(&tolerated, &msrv)?);
    Ok(())
}

/// A job or step that tolerates its own failure cannot be a required check.
fn tolerates_failure(job: &Yaml) -> bool {
    !job["continue-on-error"].is_badvalue()
        || job["steps"].as_vec().is_some_and(|steps| {
            steps
                .iter()
                .any(|step| !step["continue-on-error"].is_badvalue())
        })
}

/// GitHub reports a skipped required job as passing. An aggregate must run
/// whatever its lanes did, read every lane's result, and end on that verdict.
fn aggregate_fails_closed(text: &str, id: &str) -> Result<bool, String> {
    let workflow = load(text)?;
    let job = &workflow["jobs"][id];
    let needs = job["needs"].as_vec().ok_or(format!("{id} has no needs"))?;
    let steps = job["steps"].as_vec().ok_or(format!("{id} has no steps"))?;
    let [step] = steps.as_slice() else {
        return Ok(false);
    };
    let environment = step["env"].as_hash().ok_or(format!("{id} reads no lane"))?;
    let script = step["run"].as_str().ok_or(format!("{id} has no script"))?;
    let runs = job["if"]
        .as_str()
        .is_some_and(|condition| condition.contains("&& (always() && ("))
        && step["if"].is_badvalue();
    let mut echoed = Vec::new();
    let mut verdict = Vec::new();
    for lane in needs {
        let lane = lane.as_str().ok_or("lane must be a string")?;
        let result = format!("${{{{ needs.{lane}.result }}}}");
        let Some(name) = environment
            .iter()
            .find(|(_, value)| value.as_str() == Some(result.as_str()))
            .and_then(|(name, _)| name.as_str())
        else {
            return Ok(false);
        };
        echoed.push(format!("{lane}=${name}"));
        verdict.push(format!("test \"${name}\" = success"));
    }
    // The whole script, so nothing can follow or soften the verdict.
    let expected = format!("echo \"{}\"\n{}", echoed.join(" "), verdict.join(" && "));
    Ok(runs && !tolerates_failure(job) && script.trim_end() == expected)
}

#[test]
fn source_aggregates_fail_when_a_lane_fails_or_is_cancelled() -> Result<(), String> {
    let texts = workflows()?;
    let text = texts.get(SOURCE_CI).ok_or("source CI is missing")?;
    let skippable = text.replace("(always() && (", "(!cancelled() && (");
    let unread = text
        .replace("needs.rust-tests.result", "needs.rust-gates.result")
        .replace("test \"$E2E\" = success", "true");
    let softened = text
        .replace(
            "test \"$TESTS\" = success",
            "test \"$TESTS\" = success || true",
        )
        .replace("test \"$E2E\" = success", "test \"$E2E\" = success || true");
    let tolerated = text
        .replace(
            "      - name: Require both source rust lanes\n",
            "      - name: Require both source rust lanes\n        continue-on-error: true\n",
        )
        .replace(
            "      - name: Require the source VS Code lane\n",
            "      - name: Require the source VS Code lane\n        continue-on-error: true\n",
        );
    for id in ["rust", "vscode"] {
        assert!(aggregate_fails_closed(text, id)?, "{id}");
        assert!(!aggregate_fails_closed(&skippable, id)?, "{id} skippable");
        assert!(!aggregate_fails_closed(&unread, id)?, "{id} unread lane");
        assert!(!aggregate_fails_closed(&softened, id)?, "{id} softened");
        assert!(!aggregate_fails_closed(&tolerated, id)?, "{id} tolerated");
    }
    Ok(())
}

/// GitHub matches a required check by commit and name, not by event. A context
/// that judges a pull request must therefore fail, not skip or pass, when the
/// source repository dispatches it.
fn source_dispatch_is_refused(text: &str, id: &str) -> Result<bool, String> {
    let workflow = load(text)?;
    let job = &workflow["jobs"][id];
    let condition = job["if"].as_str().ok_or(format!("{id} has no guard"))?;
    // Either the bare repository guard, or a guard whose extra condition admits
    // the source dispatch so that the refusal below runs.
    let reached = condition.starts_with("(github.repository == 'EffortlessMetrics/ripr' || ")
        && (!condition.contains(")) && (")
            || condition.ends_with(
                "|| (github.event_name == 'workflow_dispatch' && github.repository == 'EffortlessMetrics/ripr'))",
            ));
    let first = &job["steps"][0];
    let refuses = first["if"].as_str()
        == Some(
            "github.event_name == 'workflow_dispatch' && github.repository == 'EffortlessMetrics/ripr'",
        )
        && first["run"]
            .as_str()
            .is_some_and(|script| script.trim_end().ends_with("\nexit 1"));
    Ok(reached && refuses && !tolerates_failure(job))
}

#[test]
fn source_dispatch_cannot_satisfy_a_pull_request_context() -> Result<(), String> {
    let texts = workflows()?;
    for (path, id) in [
        (
            ".github/workflows/source-only-promotion-composition.yml",
            "composition-check",
        ),
        (
            ".github/workflows/source-only-security.yml",
            "dependency-review",
        ),
    ] {
        let text = texts.get(path).ok_or(format!("{path} is missing"))?;
        assert!(source_dispatch_is_refused(text, id)?, "{id}");
        for (from, to) in [
            ("          exit 1\n", "          exit 0\n"),
            (
                "      - name: Refuse a dispatch in the source repository\n",
                "      - name: Refuse a dispatch in the source repository\n        continue-on-error: true\n",
            ),
            (
                "        if: github.event_name == 'workflow_dispatch' && github.repository == 'EffortlessMetrics/ripr'\n",
                "        if: github.event_name == 'workflow_dispatch' && inputs.rehearse_in_swarm\n",
            ),
        ] {
            let mutated = text.replace(from, to);
            assert_ne!(&mutated, text, "{id}: {from}");
            assert!(!source_dispatch_is_refused(&mutated, id)?, "{id}: {to}");
        }
    }
    // A skipped required job reads as passing, so skipping the dispatch is not
    // a refusal.
    let path = ".github/workflows/source-only-security.yml";
    let text = texts.get(path).ok_or(format!("{path} is missing"))?;
    let skipped = text.replace(
        "(github.event_name == 'pull_request' || (github.event_name == 'workflow_dispatch' && github.repository == 'EffortlessMetrics/ripr'))",
        "(github.event_name == 'pull_request')",
    );
    assert_ne!(&skipped, text);
    assert!(!source_dispatch_is_refused(&skipped, "dependency-review")?);
    Ok(())
}
