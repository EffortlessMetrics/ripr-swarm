use super::*;
use sha2::{Digest, Sha256};
use std::fs;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

// Fixed read-only observations; the caller supplies no executable or shell text.
fn observation_output_bytes(program: &str, args: &[&str]) -> Result<Vec<u8>, String> {
    let output = std::process::Command::new(program)
        .args(args)
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|error| format!("failed to observe {program}: {error}"))?;
    if !output.status.success() {
        return Err(format!("{program} observation failed: {}", output.status));
    }
    Ok(output.stdout)
}

fn observation_output(program: &str, args: &[&str]) -> Result<String, String> {
    String::from_utf8(observation_output_bytes(program, args)?)
        .map_err(|error| format!("non-UTF8 {program} observation: {error}"))
}

fn validate_build_environment(names: impl IntoIterator<Item = String>) -> Result<(), String> {
    for key in names {
        let key = key.to_ascii_uppercase();
        if key.starts_with("CARGO_PROFILE_") && key != "CARGO_PROFILE_DEV_DEBUG"
            || key.starts_with("CARGO_TARGET_") && key != "CARGO_TARGET_DIR"
            || key.starts_with("CARGO_BUILD_") && key != "CARGO_BUILD_JOBS"
            || matches!(
                key.as_str(),
                "RUSTFLAGS"
                    | "CARGO_ENCODED_RUSTFLAGS"
                    | "RUSTDOCFLAGS"
                    | "CARGO_ENCODED_RUSTDOCFLAGS"
                    | "RUSTC_WRAPPER"
                    | "RUSTC_WORKSPACE_WRAPPER"
                    | "RUSTC"
                    | "RUSTDOC"
            )
        {
            return Err(format!("unsupported build configuration override: {key}"));
        }
    }
    Ok(())
}

// The pinned toolchain action selects the ordinary Cargo home and disables
// incremental compilation. Accept exactly that configuration (or local default),
// and bind the distinction. Unreviewed Cargo config search paths fail closed.
fn build_configuration() -> Result<String, String> {
    if let Some(value) = std::env::var_os("CARGO_PROFILE_DEV_DEBUG")
        && value != "0"
    {
        return Err("unsupported dev debug profile".into());
    }
    let home_key = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    let home = std::env::var_os(home_key).ok_or("missing platform home")?;
    let expected = std::path::PathBuf::from(home).join(".cargo");
    if !expected.is_absolute() {
        return Err("platform Cargo home must be absolute".into());
    }
    let selected = std::env::var_os("CARGO_HOME")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| expected.clone());
    if selected != expected {
        return Err("unsupported build configuration override: CARGO_HOME".into());
    }
    let incremental = match std::env::var("CARGO_INCREMENTAL") {
        Ok(value) if value == "0" => Some(value),
        Err(std::env::VarError::NotPresent) => None,
        _ => return Err("unsupported build configuration override: CARGO_INCREMENTAL".into()),
    };
    let root = std::env::current_dir().map_err(|e| e.to_string())?;
    // Config files in ancestors and Cargo home are independent inputs to Cargo.
    // This staged repository-default route does not silently inherit them.
    let mut refused = vec![
        root.join(".cargo/config"),
        selected.join("config"),
        selected.join("config.toml"),
    ];
    refused.extend(root.ancestors().skip(1).flat_map(|ancestor| {
        [
            ancestor.join(".cargo/config"),
            ancestor.join(".cargo/config.toml"),
        ]
    }));
    for path in refused {
        match fs::symlink_metadata(&path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(format!("cannot inspect inherited Cargo configuration: {e}")),
            Ok(_) => return Err("unsupported inherited Cargo configuration".into()),
        }
    }
    let actual = observation_output("git", &["hash-object", ".cargo/config.toml"])?;
    let tracked = git(&["rev-parse", "HEAD:.cargo/config.toml"])?;
    if actual.trim() != tracked {
        return Err("untracked or changed Cargo configuration".into());
    }
    serde_json::to_string(&(
        selected.to_str().ok_or("non-UTF8 Cargo home")?,
        incremental,
        tracked,
    ))
    .map_err(|e| e.to_string())
}

fn env(name: &str) -> Result<String, String> {
    std::env::var(name)
        .ok()
        .filter(|value| !value.is_empty())
        .ok_or_else(|| format!("missing {name}"))
}

fn git(args: &[&str]) -> Result<String, String> {
    observation_output("git", args).map(|value| value.trim().to_string())
}

fn validate_scalar_identities(
    subject: &serde_json::Value,
    run: &str,
    attempt: &str,
) -> Result<(), String> {
    for key in ["head", "base", "merge", "tree", "workflow_generation"] {
        let value = subject
            .get(key)
            .and_then(serde_json::Value::as_str)
            .ok_or_else(|| format!("missing {key}"))?;
        if value.len() != 40
            || !value
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        {
            return Err(format!("invalid exact Git identity: {key}"));
        }
    }
    for (key, value) in [("run_id", run), ("run_attempt", attempt)] {
        if value.starts_with('0')
            || value.is_empty()
            || !value.bytes().all(|b| b.is_ascii_digit())
            || subject.get(key).and_then(serde_json::Value::as_str) != Some(value)
        {
            return Err(format!("invalid or stale {key}"));
        }
    }
    Ok(())
}

fn observed_plan() -> Result<Plan, String> {
    validate_build_environment(
        std::env::vars_os().map(|(key, _)| key.to_string_lossy().into_owned()),
    )?;
    let subject: serde_json::Value =
        serde_json::from_str(&env("RIPR_DAG_SUBJECT")?).map_err(|e| e.to_string())?;
    validate_scalar_identities(
        &subject,
        &env("GITHUB_RUN_ID")?,
        &env("GITHUB_RUN_ATTEMPT")?,
    )?;
    let field = |key: &str| {
        subject
            .get(key)
            .and_then(serde_json::Value::as_str)
            .ok_or_else(|| format!("missing subject {key}"))
    };
    if subject.get("version").and_then(serde_json::Value::as_u64) != Some(3)
        || field("kind")? != "merge-group"
        || field("repository")? != env("GITHUB_REPOSITORY")?
        || field("request_id")?
            != format!("{}-{}", env("GITHUB_RUN_ID")?, env("GITHUB_RUN_ATTEMPT")?)
        || field("merge")? != git(&["rev-parse", "HEAD"])?
        || field("tree")? != git(&["rev-parse", "HEAD^{tree}"])?
    {
        return Err("native caller subject/request does not match this execution".into());
    }
    let parents: Vec<_> = git(&["show", "-s", "--format=%P", "HEAD"])?
        .split_whitespace()
        .map(str::to_owned)
        .collect();
    if subject.get("parents") != Some(&serde_json::json!(parents)) {
        return Err("actual ordered parents mismatch".into());
    }
    git(&["diff", "--exit-code", "HEAD", "--"])?;
    let base = field("base")?;
    // This guard deliberately blocks broad policy/config changes, not just a
    // head-authored selector's claimed relevant files. No path-based exemption.
    git(&[
        "diff",
        "--exit-code",
        base,
        "HEAD",
        "--",
        "xtask",
        "tools/repo-policy",
        ".github",
        ".cargo",
        ".config",
        "policy",
        "Cargo.toml",
        "Cargo.lock",
        "rust-toolchain.toml",
    ])?;
    let inventory = observation_output_bytes(
        "git",
        &[
            "diff",
            "--raw",
            "--no-abbrev",
            "--no-renames",
            "-z",
            base,
            "HEAD",
            "--",
        ],
    )?;
    let mut configuration = build_configuration()?;
    configuration.push_str(&observation_output("rustc", &["-vV"])?);
    configuration.push_str(&observation_output("cargo", &["--version"])?);
    for path in [
        "Cargo.toml",
        "Cargo.lock",
        "rust-toolchain.toml",
        ".cargo/config.toml",
        ".config/nextest.toml",
    ] {
        configuration.push_str(&git(&["rev-parse", &format!("HEAD:{path}")])?);
    }
    for key in [
        "RUSTFLAGS",
        "CARGO_ENCODED_RUSTFLAGS",
        "RUSTC_WRAPPER",
        "CARGO_BUILD_TARGET",
        "CARGO_PROFILE_DEV_DEBUG",
    ] {
        configuration.push_str(key);
        configuration.push_str(&std::env::var(key).unwrap_or_default());
        configuration.push('\0');
    }
    let members: serde_json::Value =
        serde_json::from_str(&env("RIPR_DAG_MEMBERS")?).map_err(|e| e.to_string())?;
    let [member] = members
        .as_array()
        .ok_or("missing native member array")?
        .as_slice()
    else {
        return Err("expected one native queue entry".into());
    };
    let number = subject["pr_number"]
        .as_u64()
        .filter(|n| *n > 0)
        .ok_or("missing PR identity")?;
    if member["pr"].as_u64() != Some(number)
        || member["head"].as_str() != Some(field("head")?)
        || member["queue_entry"].as_str().is_none_or(str::is_empty)
    {
        return Err("queue entry differs from the native subject".into());
    }
    Ok(Plan {
        version: 2,
        members,
        subject: subject.clone(),
        // Hex is lossless for NUL-separated inventory and non-UTF8 Git paths.
        inventory: inventory.iter().map(|byte| format!("{byte:02x}")).collect(),
        configuration: format!("{:x}", Sha256::digest(configuration.as_bytes())),
        producer: git(&["rev-parse", "HEAD:.github/workflows/rust-gates.yml"])?,
        rows: rows(),
    })
}

fn read<T: serde::de::DeserializeOwned>(path: &str) -> Result<T, String> {
    serde_json::from_slice(&fs::read(path).map_err(|e| format!("{path}: {e}"))?)
        .map_err(|e| format!("{path}: {e}"))
}

fn write<T: Serialize>(path: &str, value: &T) -> Result<(), String> {
    fs::write(
        path,
        serde_json::to_vec_pretty(value).map_err(|e| e.to_string())?,
    )
    .map_err(|e| format!("{path}: {e}"))
}

fn verify(path: &str) -> Result<Plan, String> {
    let plan: Plan = read(path)?;
    if plan != observed_plan()? {
        return Err("stale or substituted admitted plan".into());
    }
    Ok(plan)
}

fn record(
    plan: Plan,
    branch: Branch,
    steps: &serde_json::Value,
    elapsed_seconds: u64,
) -> Result<BranchResult, String> {
    for row in &plan.rows {
        let outcome = steps
            .get(&row.step)
            .and_then(|value| value.get("outcome"))
            .and_then(serde_json::Value::as_str);
        if row.branch != branch && outcome.is_some_and(|value| value != "skipped") {
            return Err(format!("unselected obligation executed: {}", row.id));
        }
    }
    let rows = plan
        .rows
        .iter()
        .filter(|row| row.branch == branch)
        .map(|row| ResultRow {
            id: row.id.clone(),
            step: row.step.clone(),
            outcome: steps
                .get(&row.step)
                .and_then(|value| value.get("outcome"))
                .and_then(serde_json::Value::as_str)
                .unwrap_or("missing")
                .into(),
        })
        .collect();
    Ok(BranchResult {
        plan,
        branch,
        rows,
        elapsed_seconds,
    })
}

pub fn run(args: &[String]) -> Result<(), String> {
    match args.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
        ["project"] => projection::project(false),
        ["project", "--check"] => projection::project(true),
        ["plan", path] => {
            projection::project(true)?;
            write(path, &observed_plan()?)?;
            Ok(())
        }
        [command @ ("allocate" | "allocate-packed"), path, receipt] => {
            let plan = verify(path)?;
            let result = read::<BranchResult>(receipt)?;
            if result.branch != Branch::Preflight {
                return Err("allocation requires the exact preflight receipt".into());
            }
            super::reconcile_branch(&plan, &result, Execution::Direct)?;
            let execution = if *command == "allocate-packed" { Execution::Packed } else { Execution::Direct };
            let branches: Vec<_> = execution.branches(&plan).into_iter().filter(|branch| *branch != Branch::Preflight).map(|branch| serde_json::json!({"branch":branch.name()})).collect();
            println!("{}", serde_json::json!({"include": branches}));
            Ok(())
        }
        ["verify", path] => verify(path).map(|_| ()),
        ["record-native-preflight", path, output, facts] => {
            let plan = verify(path)?;
            let facts: serde_json::Value = read(facts)?;
            let seconds = facts["elapsed_seconds"].as_u64().ok_or("invalid native job duration")?;
            let result = record(plan.clone(), Branch::Preflight, &facts, seconds)?;
            super::reconcile_branch(&plan, &result, Execution::Direct)?;
            write(output, &result)
        }
        [command @ ("record" | "record-packed"), path, branch, output, start] => {
            let plan = verify(path)?;
            let steps = serde_json::from_str(&env("RIPR_DAG_STEPS")?).map_err(|e| e.to_string())?;
            let now = SystemTime::now().duration_since(UNIX_EPOCH).map_err(|e| e.to_string())?.as_secs();
            let start: u64 = start.parse().map_err(|e| format!("invalid start: {e}"))?;
            let elapsed = now.checked_sub(start).ok_or("future branch start")?;
            let mut result = record(plan, Branch::parse(branch)?, &steps, elapsed)?;
            if *command == "record-packed" {
                for row in &result.rows {
                    if !Execution::Packed.local(&row.id) && row.outcome != "skipped" {
                        return Err(format!("packed obligation was not skipped locally: {}", row.id));
                    }
                }
                result.rows.retain(|row| Execution::Packed.local(&row.id));
                super::reconcile_branch(&result.plan, &result, Execution::Packed)?;
            }
            write(output, &result)
        }
        [command @ ("finalize" | "finalize-packed"), path, directory] => {
            let plan = verify(path)?;
            let proof = if *command == "finalize-packed" {
                let receipt: PackedReceipt = serde_json::from_str(&env("RIPR_DAG_PACKED_RECEIPT")?)
                    .map_err(|e| format!("invalid packed-proof output: {e}"))?;
                let subject_identity = env("RIPR_DAG_SUBJECT_IDENTITY")?;
                if format!("{:x}", Sha256::digest(env("RIPR_DAG_SUBJECT")?.as_bytes())) != subject_identity {
                    return Err("subject identity differs from exact admitted subject bytes".into());
                }
                receipt.verify(&plan, &subject_identity)?;
                Some(receipt)
            } else { None };
            let execution = if proof.is_some() { Execution::Packed } else { Execution::Direct };
            let branches = execution.branches(&plan);
            let entries = fs::read_dir(directory).map_err(|e| e.to_string())?.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())?;
            if entries.len() != branches.len() { return Err("missing or unexpected branch artifacts".into()); }
            let mut results = Vec::new();
            for branch in branches {
                let artifact = Path::new(directory).join(format!("rust-dag-result-{}-{}-{}", branch.name(), env("GITHUB_RUN_ID")?, env("GITHUB_RUN_ATTEMPT")?));
                let files = fs::read_dir(&artifact).map_err(|e| e.to_string())?.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())?;
                if files.len() != 1 { return Err("missing or extra files in branch artifact".into()); }
                let path = artifact.join(format!("result-{}.json", branch.name()));
                results.push(read::<BranchResult>(path.to_str().ok_or("invalid result path")?)?);
            }
            reconcile(&plan, &results, execution)?;
            let occupancy = results.iter().try_fold(0u64, |sum, result| sum.checked_add(result.elapsed_seconds).ok_or("branch timing overflow"))?;
            let longest = results.iter().map(|result| result.elapsed_seconds).max().ok_or("empty timing denominator")?;
            println!("{}", serde_json::json!({"version":1,"status":"passed","subject":plan.subject,"obligations":plan.rows.len(),"branches":results.len(),"packed_proof_job_id":proof.map(|r| r.job_id),"summed_branch_seconds":occupancy,"longest_branch_seconds":longest,"claim":"branch durations include local setup; packed work, admission, finalization, queue delays and complete hosted latency require separate run timing"}));
            Ok(())
        }
        _ => Err("usage: cargo xtask product-gate-dag project [--check] | plan <file> | verify <file> | allocate[-packed] <plan> <preflight-receipt> | record[-packed] <plan> <branch> <output> <start-epoch> | record-native-preflight <plan> <output> <native-facts> | finalize[-packed] <plan> <result-directory>".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unsupported_build_configuration_is_refused_even_when_empty() -> Result<(), String> {
        validate_build_environment(
            ["CARGO_BUILD_JOBS", "CARGO_TARGET_DIR", "PATH"].map(str::to_owned),
        )?;
        for key in [
            "RUSTFLAGS",
            "RUSTDOCFLAGS",
            "CARGO_ENCODED_RUSTFLAGS",
            "CARGO_ENCODED_RUSTDOCFLAGS",
            "RUSTC_WORKSPACE_WRAPPER",
            "RUSTC_WRAPPER",
            "CARGO_PROFILE_TEST_DEBUG",
            "CARGO_PROFILE_DEV_OPT_LEVEL",
            "CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUSTFLAGS",
            "CARGO_BUILD_TARGET",
            "cargo_profile_test_debug",
            "Rustc_Workspace_Wrapper",
        ] {
            assert!(
                validate_build_environment([key.to_owned()]).is_err(),
                "{key}"
            );
        }
        Ok(())
    }
    #[test]
    fn git_options_and_path_like_run_ids_are_refused_before_observation() -> Result<(), String> {
        let mut subject = serde_json::json!({"head":"a".repeat(40),"base":"b".repeat(40),"merge":"c".repeat(40),"tree":"d".repeat(40),"workflow_generation":"e".repeat(40),"run_id":"42","run_attempt":"1"});
        validate_scalar_identities(&subject, "42", "1")?;
        subject["base"] = "--output=untrusted".into();
        assert!(validate_scalar_identities(&subject, "42", "1").is_err());
        subject["base"] = "b".repeat(40).into();
        assert!(validate_scalar_identities(&subject, "../42", "1").is_err());
        assert!(validate_scalar_identities(&subject, "42", "2").is_err());
        Ok(())
    }
    #[test]
    fn canonical_base_step_ids_conserve_native_outcomes() -> Result<(), String> {
        let plan = super::super::tests::plan();
        let steps = serde_json::json!({
            "user_text_base": {"outcome":"success"},
            "user_text_recovery": {"outcome":"success"},
            "base_format_recovery": {"outcome":"success"},
            "user_text_matcher": {"outcome":"success"}
        });
        let result = record(plan.clone(), Branch::BaseMatcher, &steps, 1)?;
        reconcile_branch(&plan, &result, Execution::Direct)?;
        for id in [
            "user_text_base",
            "user_text_recovery",
            "base_format_recovery",
            "user_text_matcher",
        ] {
            let mut failed = steps.clone();
            failed[id]["outcome"] = "failure".into();
            assert!(
                reconcile_branch(
                    &plan,
                    &record(plan.clone(), Branch::BaseMatcher, &failed, 1)?,
                    Execution::Direct
                )
                .is_err(),
                "{id}"
            );
            failed
                .as_object_mut()
                .ok_or("steps must be an object")?
                .remove(id);
            assert!(
                reconcile_branch(
                    &plan,
                    &record(plan.clone(), Branch::BaseMatcher, &failed, 1)?,
                    Execution::Direct
                )
                .is_err(),
                "missing {id}"
            );
        }
        let stale = serde_json::json!({"base_preparation":{"outcome":"success"},"base_compiler_recovery":{"outcome":"success"},"base_format_recovery":{"outcome":"success"},"base_user_text":{"outcome":"success"}});
        assert!(
            reconcile_branch(
                &plan,
                &record(plan.clone(), Branch::BaseMatcher, &stale, 1)?,
                Execution::Direct
            )
            .is_err()
        );
        Ok(())
    }

    #[test]
    fn record_uses_native_outcome_not_successful_continue_on_error_conclusion() -> Result<(), String>
    {
        let plan = super::super::tests::plan();
        let steps = serde_json::json!({"clippy":{"outcome":"failure","conclusion":"success"}});
        let result = record(plan, Branch::Clippy, &steps, 1)?;
        assert_eq!(result.rows[0].outcome, "failure");
        Ok(())
    }
    #[test]
    fn record_refuses_extra_execution_and_retains_missing_results() -> Result<(), String> {
        let plan = super::super::tests::plan();
        assert!(
            record(
                plan.clone(),
                Branch::Clippy,
                &serde_json::json!({"goldens_fixtures":{"outcome":"success"}}),
                0
            )
            .is_err(),
            "unselected execution must refuse"
        );
        assert_eq!(
            record(plan, Branch::Clippy, &serde_json::json!({}), 0)?.rows[0].outcome,
            "missing"
        );
        Ok(())
    }
}
