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
    Ok(job["env"]["RUSTUP_TOOLCHAIN"].as_str() == Some(msrv)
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
    Ok(())
}

/// GitHub reports a skipped required job as passing. An aggregate must run
/// whatever its lanes did, and must read every lane's result.
fn aggregate_fails_closed(text: &str, id: &str) -> Result<bool, String> {
    let workflow = load(text)?;
    let job = &workflow["jobs"][id];
    let needs = job["needs"].as_vec().ok_or(format!("{id} has no needs"))?;
    let step = &job["steps"][0];
    let environment = step["env"].as_hash().ok_or(format!("{id} reads no lane"))?;
    let script = step["run"].as_str().ok_or(format!("{id} has no script"))?;
    let runs = job["if"]
        .as_str()
        .is_some_and(|condition| condition.contains("&& (always() && ("));
    let reads_every_lane = needs.iter().all(|lane| {
        let result = format!("${{{{ needs.{}.result }}}}", lane.as_str().unwrap_or(""));
        environment.iter().any(|(name, value)| {
            value.as_str() == Some(result.as_str())
                && script.contains(&format!(
                    "test \"${}\" = success",
                    name.as_str().unwrap_or("")
                ))
        })
    });
    Ok(runs && reads_every_lane)
}

#[test]
fn source_aggregates_fail_when_a_lane_fails_or_is_cancelled() -> Result<(), String> {
    let texts = workflows()?;
    let text = texts.get(SOURCE_CI).ok_or("source CI is missing")?;
    let skippable = text.replace("(always() && (", "(!cancelled() && (");
    let unread = text
        .replace("needs.rust-tests.result", "needs.rust-gates.result")
        .replace("test \"$E2E\" = success", "true");
    for id in ["rust", "vscode"] {
        assert!(aggregate_fails_closed(text, id)?, "{id}");
        assert!(!aggregate_fails_closed(&skippable, id)?, "{id} skippable");
        assert!(!aggregate_fails_closed(&unread, id)?, "{id} unread lane");
    }
    Ok(())
}
