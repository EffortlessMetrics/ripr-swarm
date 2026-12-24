//! Real product-independent controller commands over an actual Git integration.
//! GitHub step outcomes below are simulated; this is not product gate execution.
use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::process::Output;

#[path = "../test_support.rs"]
mod support;

struct Fixture {
    root: PathBuf,
    binary: PathBuf,
    subject: serde_json::Value,
}
impl Fixture {
    fn git(&self, args: &[&str]) -> Result<String, String> {
        let output = Command::new("git")
            .args(args)
            .current_dir(&self.root)
            .output()
            .map_err(|e| e.to_string())?;
        if !output.status.success() {
            return Err(String::from_utf8_lossy(&output.stderr).into_owned());
        }
        Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
    }
    fn new() -> Result<Self, String> {
        Self::with_format(true)
    }
    fn with_format(formatted: bool) -> Result<Self, String> {
        let source = support::workspace_root()?;
        // Keep this Git fixture outside the source checkout's Cargo-config
        // ancestry, as the real Actions workspace is. Cargo forces TMPDIR to
        // the source target directory, so std::env::temp_dir is not isolated.
        let temp = if let Some(location) = std::env::var_os("RUNNER_TEMP") {
            let dir = PathBuf::from(location)
                .canonicalize()
                .map_err(|e| e.to_string())?;
            if !dir.is_dir() || dir.starts_with(&source) {
                return Err("DAG fixture needs runner storage outside the checkout".into());
            }
            dir
        } else if cfg!(windows) {
            PathBuf::from(std::env::var_os("LOCALAPPDATA").ok_or("missing native temporary root")?)
                .join("Temp")
        } else {
            PathBuf::from("/tmp")
        };
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|e| e.to_string())?
            .as_nanos();
        let owner = temp.join(format!("ripr-dag-cli-{}-{stamp}", std::process::id()));
        fs::create_dir(&owner).map_err(|e| e.to_string())?;
        let root = owner.join("checkout");
        fs::create_dir(&root).map_err(|e| e.to_string())?;
        let mut fixture = Self {
            root,
            binary: support::policy_binary(env!("CARGO_BIN_EXE_repo-policy"))?,
            subject: serde_json::Value::Null,
        };
        for path in [
            ".github/workflows/rust-gates.yml",
            ".github/workflows/rust-gates-dag-branch.yml",
            ".github/workflows/rust-gates-dag.yml",
            "Cargo.toml",
            "Cargo.lock",
            "rust-toolchain.toml",
            ".cargo/config.toml",
            ".config/nextest.toml",
        ] {
            let dest = fixture.root.join(path);
            fs::create_dir_all(dest.parent().ok_or("missing parent")?)
                .map_err(|e| e.to_string())?;
            fs::copy(source.join(path), dest).map_err(|e| e.to_string())?;
        }
        fs::write(fixture.root.join("Cargo.toml"), "[package]\nname=\"allocation-control\"\nversion=\"0.0.0\"\nedition=\"2024\"\n[workspace]\n").map_err(|e| e.to_string())?;
        fs::create_dir(fixture.root.join("src")).map_err(|e| e.to_string())?;
        fs::write(
            fixture.root.join("src/lib.rs"),
            if formatted {
                "pub fn value() -> u32 {\n    1\n}\n"
            } else {
                "pub fn value()->u32{1}\n"
            },
        )
        .map_err(|e| e.to_string())?;
        fixture.git(&["init", "-b", "main"])?;
        fixture.git(&["config", "user.email", "fixture@example.invalid"])?;
        fixture.git(&["config", "user.name", "DAG fixture"])?;
        fixture.git(&["add", "."])?;
        fixture.git(&["-c", "commit.gpgsign=false", "commit", "-m", "base"])?;
        let base = fixture.git(&["rev-parse", "HEAD"])?;
        fixture.git(&["switch", "-c", "feature"])?;
        fs::write(fixture.root.join("payload.txt"), "subject\n").map_err(|e| e.to_string())?;
        fixture.git(&["add", "payload.txt"])?;
        fixture.git(&["-c", "commit.gpgsign=false", "commit", "-m", "subject"])?;
        let head = fixture.git(&["rev-parse", "HEAD"])?;
        fixture.git(&["switch", "main"])?;
        fixture.git(&[
            "-c",
            "commit.gpgsign=false",
            "merge",
            "--no-ff",
            "feature",
            "-m",
            "actual integration",
        ])?;
        fixture.subject = serde_json::json!({"version":3,"pr_number":7,"kind":"merge-group","repository":"EffortlessMetrics/ripr-swarm","request_id":"42-1","run_id":"42","run_attempt":"1","base":base,"head":head,"merge":fixture.git(&["rev-parse","HEAD"])?,"tree":fixture.git(&["rev-parse","HEAD^{tree}"])?,"parents":fixture.git(&["show","-s","--format=%P","HEAD"])?.split_whitespace().collect::<Vec<_>>(),"workflow_generation":base});
        Ok(fixture)
    }
    fn packed_receipt(&self) -> (String, serde_json::Value) {
        use sha2::{Digest, Sha256};
        let identity = format!("{:x}", Sha256::digest(self.subject.to_string()));
        let proof = serde_json::json!({
            "schema":"ripr-packed-qualification-v2","repository":self.subject["repository"],
            "generation":self.subject["workflow_generation"],"group":self.subject["merge"],"tree":self.subject["tree"],
            "subject_identity":identity,"run_id":"42","run_attempt":"1","producer_sha256":"d".repeat(64),
            "artifact_ids":[11,12],"job_id":13,"workspace_preparation":"success","ci_policy":"success","workspace_nextest":"success","rust_only_clippy":"success",
            "perl_library_tests":"success","covered_by":"success"
        });
        (identity, proof)
    }
    fn call(&self, args: &[&str], overrides: &[(&str, &str)]) -> Result<Output, String> {
        let mut cmd = Command::new(&self.binary);
        cmd.arg("product-gate-dag")
            .args(args)
            .current_dir(&self.root);
        self.configure(&mut cmd, overrides)?;
        cmd.output().map_err(|e| e.to_string())
    }
    fn configure(&self, cmd: &mut Command, overrides: &[(&str, &str)]) -> Result<(), String> {
        // Remove Cargo's test-runner configuration, then explicitly test the
        // unsupported overrides against the real executable, never a stub.
        for (key, _) in std::env::vars_os() {
            let name = key.to_string_lossy();
            if name.starts_with("CARGO_PROFILE_")
                || name.starts_with("CARGO_BUILD_")
                || name.starts_with("CARGO_TARGET_")
                || matches!(
                    name.as_ref(),
                    "CARGO_HOME"
                        | "CARGO_INCREMENTAL"
                        | "RUSTC"
                        | "RUSTDOC"
                        | "RUSTFLAGS"
                        | "RUSTDOCFLAGS"
                        | "CARGO_ENCODED_RUSTFLAGS"
                        | "CARGO_ENCODED_RUSTDOCFLAGS"
                        | "RUSTC_WRAPPER"
                        | "RUSTC_WORKSPACE_WRAPPER"
                )
            {
                cmd.env_remove(key);
            }
        }
        // dtolnay/rust-toolchain@683b588c487a69d01f6c6ddf40f036ff682cc2c8
        // emits CARGO_HOME and CARGO_INCREMENTAL=0 before every staged job.
        let home = self.root.join("action-home");
        fs::create_dir_all(home.join(".cargo")).map_err(|e| e.to_string())?;
        let home_key = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
        let rustup = std::env::var_os("RUSTUP_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os(home_key).map(|p| PathBuf::from(p).join(".rustup")))
            .ok_or("missing original rustup home")?;
        cmd.env(home_key, &home)
            .env("CARGO_HOME", home.join(".cargo"))
            .env("CARGO_INCREMENTAL", "0")
            .env("RUSTUP_HOME", rustup);
        cmd.env("RIPR_DAG_SUBJECT", self.subject.to_string())
            .env(
                "RIPR_DAG_MEMBERS",
                serde_json::json!([{"pr":7,"head":self.subject["head"],"queue_entry":"entry-1"}])
                    .to_string(),
            )
            .env("GITHUB_REPOSITORY", "EffortlessMetrics/ripr-swarm")
            .env("GITHUB_RUN_ID", "42")
            .env("GITHUB_RUN_ATTEMPT", "1")
            .envs(overrides.iter().copied());
        Ok(())
    }
    #[cfg(target_os = "linux")]
    fn shell(&self, script: &str, overrides: &[(&str, &str)]) -> Result<Output, String> {
        let mut cmd = Command::new("timeout");
        cmd.args([
            "--kill-after=1s",
            "20s",
            "bash",
            "--noprofile",
            "--norc",
            "-c",
            script,
        ])
        .current_dir(&self.root);
        self.configure(&mut cmd, overrides)?;
        cmd.output().map_err(|e| e.to_string())
    }
}
fn success(output: Output) -> Result<(), String> {
    if output.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&output.stderr).into_owned())
    }
}
#[test]
fn native_controller_refuses_configuration_stale_subject_and_incomplete_results()
-> Result<(), String> {
    for workflow in [
        include_str!("../../../.github/workflows/rust-gates-dag.yml"),
        include_str!("../../../.github/workflows/rust-gates-dag-branch.yml"),
    ] {
        assert!(
            workflow.contains("dtolnay/rust-toolchain@683b588c487a69d01f6c6ddf40f036ff682cc2c8"),
            "re-evaluate action environment when the toolchain action changes"
        );
    }
    let fixture = Fixture::new()?;
    success(fixture.call(&["plan", "plan.json"], &[])?)?;
    success(fixture.call(&["verify", "plan.json"], &[])?)?;
    // Effective Cargo configuration is never ignored: an inherited or
    // extensionless file, including an untracked one, must refuse admission.
    for path in [
        "action-home/.cargo/config",
        "action-home/.cargo/config.toml",
        ".cargo/config",
        "../.cargo/config.toml",
    ] {
        let path = fixture.root.join(path);
        fs::create_dir_all(path.parent().ok_or("config parent")?).map_err(|e| e.to_string())?;
        fs::write(&path, "[build]\nrustflags = [\"--cfg=unreviewed\"]\n")
            .map_err(|e| e.to_string())?;
        assert!(
            !fixture
                .call(&["verify", "plan.json"], &[])?
                .status
                .success(),
            "inherited config must refuse"
        );
        assert!(
            !fixture
                .call(&["plan", "refused-config.json"], &[])?
                .status
                .success(),
            "inherited config must refuse admission"
        );
        assert!(!fixture.root.join("refused-config.json").exists());
        fs::remove_file(path).map_err(|e| e.to_string())?;
    }
    for (key, value) in [
        ("CARGO_HOME", "/other/cargo"),
        ("CARGO_PROFILE_DEV_DEBUG", "2"),
        ("CARGO_INCREMENTAL", "1"),
        ("rustdocflags", "--cfg=unreviewed"),
    ] {
        assert!(
            !fixture
                .call(&["verify", "plan.json"], &[(key, value)])?
                .status
                .success(),
            "incompatible override {key}"
        );
    }
    let plan: serde_json::Value = serde_json::from_slice(
        &fs::read(fixture.root.join("plan.json")).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    let moved =
        serde_json::json!([{"pr":7,"head":fixture.subject["head"],"queue_entry":"replacement"}])
            .to_string();
    assert!(
        !fixture
            .call(&["verify", "plan.json"], &[("RIPR_DAG_MEMBERS", &moved)])?
            .status
            .success()
    );
    let rows = plan["rows"].as_array().ok_or("missing rows")?;
    assert_eq!(rows.len(), 25);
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
        "CARGO_INCREMENTAL",
        "CARGO_HOME",
    ] {
        let output = fixture.call(&["verify", "plan.json"], &[(key, "")])?;
        assert!(!output.status.success(), "{key}");
        assert!(
            String::from_utf8_lossy(&output.stderr)
                .contains("unsupported build configuration override"),
            "{key}"
        );
        let output = fixture.call(&["plan", "refused.json"], &[(key, "")])?;
        assert!(!output.status.success(), "{key}");
        assert!(!fixture.root.join("refused.json").exists());
    }
    assert!(
        !fixture
            .call(&["verify", "plan.json"], &[("GITHUB_RUN_ATTEMPT", "2")])?
            .status
            .success()
    );
    let branches = [
        "preflight",
        "rust_only",
        "base_matcher",
        "all_features",
        "clippy",
        "doctests",
        "tests",
        "corpus",
        "pr_schema",
    ];
    for branch in branches {
        let dir = format!("results/rust-dag-result-{branch}-42-1");
        fs::create_dir_all(fixture.root.join(&dir)).map_err(|e| e.to_string())?;
        let steps: serde_json::Map<String, serde_json::Value> = rows.iter().map(|row| Ok((row["step"].as_str().ok_or("step")?.to_owned(),serde_json::json!({"outcome":if row["branch"] == branch {"success"} else {"skipped"}})))).collect::<Result<_,String>>()?;
        success(fixture.call(
            &[
                "record",
                "plan.json",
                branch,
                &format!("{dir}/result-{branch}.json"),
                "0",
            ],
            &[(
                "RIPR_DAG_STEPS",
                &serde_json::Value::Object(steps).to_string(),
            )],
        )?)?;
    }
    success(fixture.call(&["finalize", "plan.json", "results"], &[])?)?;
    let result = fixture
        .root
        .join("results/rust-dag-result-tests-42-1/result-tests.json");
    let original = fs::read(&result).map_err(|e| e.to_string())?;
    for outcome in ["failure", "cancelled", "skipped", "missing"] {
        let mut value: serde_json::Value =
            serde_json::from_slice(&original).map_err(|e| e.to_string())?;
        let preparation = value["rows"]
            .as_array_mut()
            .ok_or("rows")?
            .iter_mut()
            .find(|row| row["step"] == "workspace_preparation")
            .ok_or("preparation missing")?;
        preparation["outcome"] = outcome.into();
        fs::write(&result, value.to_string()).map_err(|e| e.to_string())?;
        assert!(
            !fixture
                .call(&["finalize", "plan.json", "results"], &[])?
                .status
                .success(),
            "{outcome}"
        );
    }
    fs::write(&result, original).map_err(|e| e.to_string())?;
    fs::rename(&result, fixture.root.join("held-result.json")).map_err(|e| e.to_string())?;
    assert!(
        !fixture
            .call(&["finalize", "plan.json", "results"], &[])?
            .status
            .success()
    );
    fs::write(fixture.root.join("payload.txt"), "dirty subject\n").map_err(|e| e.to_string())?;
    assert!(
        !fixture
            .call(&["verify", "plan.json"], &[])?
            .status
            .success()
    );
    fs::remove_dir_all(fixture.root.parent().ok_or("fixture owner")?).map_err(|e| e.to_string())?;
    Ok(())
}

#[test]
fn cheap_failure_refuses_allocation_before_any_product_producer() -> Result<(), String> {
    for formatted in [false, true] {
        let fixture = Fixture::with_format(formatted)?;
        let admitted = fixture.call(&["plan", "plan.json"], &[])?;
        assert!(admitted.status.success(), "plan must admit the fixture");
        assert!(
            admitted.stdout.is_empty(),
            "planning alone must not allocate costly branches"
        );
        let formatting = Command::new("cargo")
            .args(["fmt", "--check"])
            .current_dir(&fixture.root)
            .output()
            .map_err(|e| e.to_string())?;
        assert_eq!(
            formatting.status.success(),
            formatted,
            "real rustfmt must discriminate the seeded source"
        );
        let outcome = if formatting.status.success() {
            "success"
        } else {
            "failure"
        };
        let steps = serde_json::json!({"formatting":{"outcome":outcome},"agent_skills":{"outcome":"success"}}).to_string();
        success(fixture.call(
            &["record", "plan.json", "preflight", "preflight.json", "0"],
            &[("RIPR_DAG_STEPS", &steps)],
        )?)?;
        let allocation = fixture.call(&["allocate", "plan.json", "preflight.json"], &[])?;
        assert_eq!(
            allocation.status.success(),
            formatted,
            "no expensive branch may allocate after cheap failure"
        );
        if formatted {
            let matrix: serde_json::Value =
                serde_json::from_slice(&allocation.stdout).map_err(|e| e.to_string())?;
            let branches = matrix["include"].as_array().ok_or("missing allocation")?;
            let actual: std::collections::BTreeSet<_> = branches
                .iter()
                .filter_map(|row| row["branch"].as_str())
                .collect();
            assert_eq!(
                actual,
                [
                    "rust_only",
                    "base_matcher",
                    "all_features",
                    "clippy",
                    "doctests",
                    "tests",
                    "corpus",
                    "pr_schema"
                ]
                .into_iter()
                .collect()
            );
            assert_eq!(branches.len(), 8);
        } else {
            assert!(
                allocation.stdout.is_empty(),
                "failure must emit no allocation"
            );
        }
        let receipt = fs::read(fixture.root.join("preflight.json")).map_err(|e| e.to_string())?;
        for bad in ["failure", "skipped", "cancelled", "missing", "pending"] {
            let mut value: serde_json::Value =
                serde_json::from_slice(&receipt).map_err(|e| e.to_string())?;
            value["rows"][1]["outcome"] = bad.into();
            fs::write(fixture.root.join("preflight.json"), value.to_string())
                .map_err(|e| e.to_string())?;
            let denied = fixture.call(&["allocate", "plan.json", "preflight.json"], &[])?;
            assert!(
                !denied.status.success() && denied.stdout.is_empty(),
                "{bad} must not allocate"
            );
        }
        fs::remove_dir_all(fixture.root.parent().ok_or("fixture owner")?)
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[test]
fn native_controller_refuses_recovery_helper_change() -> Result<(), String> {
    let mut fixture = Fixture::new()?;
    let path = fixture
        .root
        .join(".github/scripts/check-base-recovery-state.py");
    fs::create_dir_all(path.parent().ok_or("missing helper parent")?).map_err(|e| e.to_string())?;
    fs::write(path, "raise SystemExit(0)\n").map_err(|e| e.to_string())?;
    fixture.git(&["add", ".github/scripts/check-base-recovery-state.py"])?;
    fixture.git(&[
        "-c",
        "commit.gpgsign=false",
        "commit",
        "--amend",
        "--no-edit",
    ])?;
    fixture.subject["merge"] = fixture.git(&["rev-parse", "HEAD"])?.into();
    fixture.subject["tree"] = fixture.git(&["rev-parse", "HEAD^{tree}"])?.into();
    let output = fixture.call(&["plan", "refused.json"], &[])?;
    assert!(
        !output.status.success(),
        "changed recovery authority must refuse"
    );
    assert!(!fixture.root.join("refused.json").exists());
    Ok(())
}

#[cfg(target_os = "linux")]
fn step_run(workflow: &str, step: &str) -> Result<Option<String>, String> {
    let marker = format!("      - name: {step}\n");
    let Some((_, tail)) = workflow.split_once(&marker) else {
        return Ok(None);
    };
    let block = tail.split("      - ").next().ok_or("missing step block")?;
    let (_, run) = block
        .split_once("        run: ")
        .ok_or("missing step run")?;
    if let Some(body) = run.strip_prefix("|\n") {
        Ok(Some(
            body.lines()
                .take_while(|line| line.starts_with("          "))
                .map(|line| &line[10..])
                .collect::<Vec<_>>()
                .join("\n"),
        ))
    } else {
        Ok(Some(
            run.lines()
                .next()
                .ok_or("missing scalar run")?
                .trim_matches('\'')
                .to_owned(),
        ))
    }
}

#[cfg(target_os = "linux")]
fn required_step_run(workflow: &str, step: &str) -> Result<String, String> {
    step_run(workflow, step)?.ok_or_else(|| format!("missing workflow step: {step}"))
}

#[cfg(target_os = "linux")]
fn governed_fixture_files(
    root: &std::path::Path,
) -> Result<std::collections::BTreeSet<PathBuf>, String> {
    // Use the production filesystem walker: Git's untracked/ignored state is
    // deliberately irrelevant to file-policy's input domain.
    repo_policy::collect_files(root)?
        .into_iter()
        .filter(|path| {
            matches!(
                path.extension().and_then(|s| s.to_str()),
                Some("json" | "toml" | "yml" | "yaml")
            )
        })
        .map(|path| {
            path.strip_prefix(root)
                .map(std::path::Path::to_path_buf)
                .map_err(|e| e.to_string())
        })
        .collect::<Result<_, _>>()
}

#[cfg(target_os = "linux")]
#[test]
fn native_workflow_keeps_controller_and_plan_outside_product_inventory() -> Result<(), String> {
    let fixture = Fixture::new()?;
    let owner = fixture.root.parent().ok_or("fixture owner")?;
    let runner_temp = owner.join("runner temp");
    fs::create_dir(&runner_temp).map_err(|e| e.to_string())?;
    let env_file = owner.join("github-env");
    fs::write(&env_file, "").map_err(|e| e.to_string())?;
    let before = governed_fixture_files(&fixture.root)?;
    let base = fixture.subject["base"].as_str().ok_or("base")?;
    fixture.git(&["clone", "--no-hardlinks", ".", "controller"])?;
    fixture.git(&["-C", "controller", "checkout", "--detach", base])?;
    let caller = include_str!("../../../.github/workflows/rust-gates-dag.yml");
    let branch = include_str!("../../../.github/workflows/rust-gates-dag-branch.yml");
    let runner_temp = runner_temp.to_str().ok_or("runner temp path")?;
    let env_file = env_file.to_str().ok_or("environment path")?;
    let mut environment = vec![
        ("RUNNER_TEMP", runner_temp),
        ("GITHUB_ENV", env_file),
        ("BASE", base),
    ];
    // The old workflow has no isolation step. Execute that old placement too,
    // so the regression fails on the real added inventory, not a missing token.
    if let Some(isolate) = step_run(caller, "Isolate trusted controller and DAG artifacts")? {
        success(fixture.shell(&isolate, &environment)?)?;
    }
    let exported = fs::read_to_string(env_file).map_err(|e| e.to_string())?;
    let state = exported
        .trim()
        .strip_prefix("RIPR_DAG_STATE=")
        .unwrap_or("");
    environment.push(("RIPR_DAG_STATE", state));
    let compile = required_step_run(caller, "Compile trusted base controller in private state")?;
    let target = compile
        .split_once("--target-dir \"")
        .ok_or("controller target")?
        .1
        .split('"')
        .next()
        .ok_or("controller target path")?
        .replace("$RUNNER_TEMP", runner_temp)
        .replace("$RIPR_DAG_STATE", state);
    let binary = PathBuf::from(target).join("debug/repo-policy");
    fs::create_dir_all(binary.parent().ok_or("binary parent")?).map_err(|e| e.to_string())?;
    fs::copy(&fixture.binary, &binary).map_err(|e| e.to_string())?;
    success(fixture.shell(
        &required_step_run(caller, "Admit complete plan")?,
        &environment,
    )?)?;
    assert_eq!(
        governed_fixture_files(&fixture.root)?,
        before,
        "controller checkout or generated plan polluted the governed product inventory"
    );
    assert!(!state.is_empty(), "workflow must export its private state");
    assert!(!fixture.root.join("controller").exists());
    assert_eq!(
        fixture.git(&["-C", &format!("{state}/controller"), "rev-parse", "HEAD"])?,
        base
    );
    let plan = PathBuf::from(state).join("plan.json");
    let original = fs::read(&plan).map_err(|e| e.to_string())?;
    let expected: serde_json::Value =
        serde_json::from_slice(&original).map_err(|e| e.to_string())?;
    let rows = expected["rows"].as_array().ok_or("expected rows")?;
    let steps_for = |branch: &str| -> Result<String, String> {
        let steps: serde_json::Map<String, serde_json::Value> = rows.iter().map(|row| {
            Ok((row["step"].as_str().ok_or("step")?.to_owned(),
                serde_json::json!({"outcome": if row["branch"] == branch { "success" } else { "skipped" }})))
        }).collect::<Result<_, String>>()?;
        Ok(serde_json::Value::Object(steps).to_string())
    };
    let preflight_steps = steps_for("preflight")?;
    let output_file = owner.join("github-output");
    environment.extend([
        ("START", "0"),
        ("RIPR_DAG_STEPS", &preflight_steps),
        ("GITHUB_OUTPUT", output_file.to_str().ok_or("output path")?),
    ]);
    let mut native: serde_json::Value =
        serde_json::from_str(&preflight_steps).map_err(|e| e.to_string())?;
    native["elapsed_seconds"] = serde_json::json!(17);
    fs::write(
        PathBuf::from(state).join("native-preflight.json"),
        native.to_string(),
    )
    .map_err(|e| e.to_string())?;
    success(fixture.shell(
        &required_step_run(caller, "Record cheap preflight outcomes")?,
        &environment,
    )?)?;
    success(fixture.shell(
        &required_step_run(
            caller,
            "Allocate expensive branches only after exact cheap success",
        )?,
        &environment,
    )?)?;
    let allocation: serde_json::Value = serde_json::from_slice(
        &fs::read(PathBuf::from(state).join("matrix.json")).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    assert_eq!(allocation["include"].as_array().ok_or("matrix")?.len(), 6);
    // A second runner restores into a different absolute directory. Move the
    // original producer state away so a stale path cannot satisfy the consumer.
    let private_consumer = PathBuf::from(runner_temp).join("restored consumer");
    fs::create_dir(&private_consumer).map_err(|e| e.to_string())?;
    let moved_producer = PathBuf::from(runner_temp).join("producer unavailable");
    fs::rename(state, &moved_producer).map_err(|e| e.to_string())?;
    let state = private_consumer.to_str().ok_or("consumer path")?;
    environment.retain(|(key, _)| *key != "RIPR_DAG_STATE");
    environment.push(("RIPR_DAG_STATE", state));
    let binary = private_consumer.join("controller-target/debug/repo-policy");
    fs::create_dir_all(binary.parent().ok_or("consumer binary parent")?)
        .map_err(|e| e.to_string())?;
    fs::copy(&fixture.binary, &binary).map_err(|e| e.to_string())?;
    let restored = PathBuf::from(state).join("plan/plan.json");
    fs::create_dir_all(restored.parent().ok_or("restored plan parent")?)
        .map_err(|e| e.to_string())?;
    fs::copy(moved_producer.join("plan.json"), &restored).map_err(|e| e.to_string())?;
    assert!(!plan.exists(), "original producer path must be unavailable");
    let verify = required_step_run(
        branch,
        "Verify immutable plan before allocating producer commands",
    )?;
    success(fixture.shell(&verify, &environment)?)?;
    let mut substituted = expected.clone();
    substituted["subject"]["tree"] = "0".repeat(40).into();
    for invalid in [
        Vec::new(),
        b"not JSON".to_vec(),
        substituted.to_string().into_bytes(),
    ] {
        fs::write(&restored, invalid).map_err(|e| e.to_string())?;
        assert!(!fixture.shell(&verify, &environment)?.status.success());
    }
    fs::remove_file(&restored).map_err(|e| e.to_string())?;
    assert!(!fixture.shell(&verify, &environment)?.status.success());
    fs::write(&restored, &original).map_err(|e| e.to_string())?;
    success(fixture.shell(&verify, &environment)?)?;
    assert_eq!(fs::read(&restored).map_err(|e| e.to_string())?, original);
    let results = private_consumer.join("results");
    for branch_id in [
        "preflight",
        "base_matcher",
        "all_features",
        "clippy",
        "doctests",
        "corpus",
        "pr_schema",
    ] {
        let directory = results.join(format!("rust-dag-result-{branch_id}-42-1"));
        fs::create_dir_all(&directory).map_err(|e| e.to_string())?;
        let filename = format!("result-{branch_id}.json");
        if branch_id == "preflight" {
            fs::copy(moved_producer.join(&filename), directory.join(&filename))
                .map_err(|e| e.to_string())?;
        } else {
            let steps = steps_for(branch_id)?;
            let mut branch_environment = environment.clone();
            branch_environment.extend([
                ("BRANCH", branch_id),
                ("RIPR_DAG_STEPS", &steps),
                ("SHARDS", "2"),
            ]);
            success(fixture.shell(
                &required_step_run(branch, "Record native outcomes against expected rows")?,
                &branch_environment,
            )?)?;
            fs::rename(private_consumer.join(&filename), directory.join(&filename))
                .map_err(|e| e.to_string())?;
        }
    }
    let (subject_identity, proof) = fixture.packed_receipt();
    let receipt = proof.to_string();
    environment.extend([
        ("RIPR_DAG_PACKED_RECEIPT", receipt.as_str()),
        ("RIPR_DAG_SUBJECT_IDENTITY", subject_identity.as_str()),
    ]);
    let finalized = fixture.shell(
        &required_step_run(caller, "Reconcile every exact-subject obligation")?,
        &environment,
    )?;
    let final_json: serde_json::Value =
        serde_json::from_slice(&finalized.stdout).map_err(|e| e.to_string())?;
    success(finalized)?;
    assert_eq!(final_json["obligations"], 25);
    assert_eq!(final_json["branches"], 7);
    assert_eq!(final_json["packed_proof_job_id"], 13);
    assert_eq!(governed_fixture_files(&fixture.root)?, before);
    fs::remove_dir_all(owner).map_err(|e| e.to_string())?;
    Ok(())
}

#[cfg(target_os = "linux")]
#[test]
fn native_workflow_refuses_unsafe_isolation_roots_and_controller_identity() -> Result<(), String> {
    let caller = include_str!("../../../.github/workflows/rust-gates-dag.yml");
    let branch = include_str!("../../../.github/workflows/rust-gates-dag-branch.yml");
    let isolation = required_step_run(caller, "Isolate trusted controller and DAG artifacts")?;
    assert_eq!(
        required_step_run(branch, "Isolate trusted controller and DAG artifacts")?,
        isolation
    );
    let (_, result_job) = caller.split_once("  result:\n").ok_or("result job")?;
    assert!(step_run(result_job, "Isolate trusted controller and DAG artifacts")?.is_none());
    let private_state = required_step_run(
        result_job,
        "Create private consumer state outside product checkout",
    )?;
    let allocator = caller.split_once("  allocate:").ok_or("allocator")?.1;
    assert_eq!(
        required_step_run(
            allocator,
            "Create private consumer state outside product checkout"
        )?,
        private_state
    );
    for case in [
        "missing-temp",
        "relative-temp",
        "absent-temp",
        "product-temp",
        "linked-temp",
        "newline-temp",
        "trailing-newline-temp",
        "wrong-base",
        "missing-controller",
        "linked-controller",
        "not-a-checkout",
    ] {
        let fixture = Fixture::new()?;
        let owner = fixture.root.parent().ok_or("fixture owner")?;
        let runner_temp = owner.join("runner-temp");
        fs::create_dir(&runner_temp).map_err(|e| e.to_string())?;
        let base = fixture.subject["base"].as_str().ok_or("base")?;
        fixture.git(&["clone", "--no-hardlinks", ".", "controller"])?;
        fixture.git(&["-C", "controller", "checkout", "--detach", base])?;
        let environment_file = owner.join("github-env");
        fs::write(&environment_file, "").map_err(|e| e.to_string())?;
        let mut selected_temp = runner_temp.clone();
        let mut selected_base = base.to_owned();
        match case {
            "missing-temp" => selected_temp = PathBuf::new(),
            "relative-temp" => selected_temp = PathBuf::from("relative-temp"),
            "absent-temp" => selected_temp = owner.join("absent"),
            "product-temp" => selected_temp = fixture.root.clone(),
            "linked-temp" => {
                selected_temp = owner.join("linked-temp");
                std::os::unix::fs::symlink(&fixture.root, &selected_temp)
                    .map_err(|e| e.to_string())?;
            }
            "newline-temp" => {
                selected_temp = owner.join("newline\nroot");
                fs::create_dir(&selected_temp).map_err(|e| e.to_string())?;
            }
            "trailing-newline-temp" => {
                selected_temp = owner.join("runner-temp\n");
                fs::create_dir(&selected_temp).map_err(|e| e.to_string())?;
            }
            "wrong-base" => selected_base = "0".repeat(40),
            "missing-controller" => {
                fs::remove_dir_all(fixture.root.join("controller")).map_err(|e| e.to_string())?
            }
            "linked-controller" => {
                let moved = owner.join("linked-controller");
                fs::rename(fixture.root.join("controller"), &moved).map_err(|e| e.to_string())?;
                std::os::unix::fs::symlink(moved, fixture.root.join("controller"))
                    .map_err(|e| e.to_string())?;
            }
            "not-a-checkout" => {
                fs::remove_dir_all(fixture.root.join("controller/.git"))
                    .map_err(|e| e.to_string())?;
                selected_base = fixture.git(&["rev-parse", "HEAD"])?;
            }
            _ => return Err("unknown isolation control".into()),
        }
        let output = fixture.shell(
            &isolation,
            &[
                ("RUNNER_TEMP", selected_temp.to_str().ok_or("temp path")?),
                (
                    "GITHUB_ENV",
                    environment_file.to_str().ok_or("environment path")?,
                ),
                ("BASE", &selected_base),
            ],
        )?;
        assert!(!output.status.success(), "{case} must refuse");
        assert!(
            fs::read(environment_file)
                .map_err(|e| e.to_string())?
                .is_empty(),
            "{case} exported state"
        );
        assert_eq!(
            fs::read_dir(runner_temp)
                .map_err(|e| e.to_string())?
                .count(),
            0,
            "{case} allocated private state"
        );
        fs::remove_dir_all(owner).map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[cfg(target_os = "linux")]
#[test]
fn native_preflight_evidence_and_trusted_restore_fail_closed() -> Result<(), String> {
    let workflow = include_str!("../../../.github/workflows/rust-gates-dag.yml");
    let fixture = Fixture::new()?;
    let dir = fixture.root.to_str().ok_or("fixture path")?;
    let facts = required_step_run(workflow, "Read native preflight outcomes from this attempt")?;
    let api = "api --paginate repos/EffortlessMetrics/ripr-swarm/actions/runs/42/attempts/1/jobs?per_page=100";
    let script = format!(
        "gh() {{ test \"$*\" = \"$EXPECTED_API\" || return 17; cat \"$RIPR_DAG_STATE/pages.json\"; return \"$FETCH_EXIT\"; }}\n{facts}"
    );
    let sha = fixture.subject["merge"].as_str().ok_or("subject")?;
    let job = serde_json::json!({
        "name":"CI / RIPR candidate preflight","id":7,"run_id":42,"run_attempt":1,"head_sha":sha,
        "status":"completed","conclusion":"success",
        "started_at":"2026-12-13T13:00:00Z","completed_at":"2026-12-13T13:00:17Z",
        "steps":[{"name":"Formatting preflight","number":2,"status":"completed","conclusion":"success"},
                 {"name":"Agent skill contracts","number":3,"status":"completed","conclusion":"success"}]
    });
    for case in [
        "complete",
        "missing",
        "duplicate",
        "stale",
        "foreign",
        "cancelled",
        "skip",
        "partial",
        "transport",
    ] {
        let mut selected = job.clone();
        match case {
            "stale" => selected["run_attempt"] = 2.into(),
            "foreign" => selected["head_sha"] = "f".repeat(40).into(),
            "cancelled" => selected["conclusion"] = "cancelled".into(),
            "skip" => selected["steps"][1]["conclusion"] = "skipped".into(),
            _ => {}
        }
        let mut jobs = vec![selected];
        if case == "missing" {
            jobs.clear();
        }
        if case == "duplicate" {
            let mut duplicate = job.clone();
            duplicate["id"] = 8.into();
            jobs.push(duplicate);
        }
        let count = jobs.len() + 1 + usize::from(case == "partial");
        let page1 = serde_json::json!({"total_count":count,"jobs":[{"id":1,"name":"Unrelated"}]});
        let page2 = serde_json::json!({"total_count":count,"jobs":jobs});
        fs::write(fixture.root.join("pages.json"), format!("{page1}\n{page2}"))
            .map_err(|e| e.to_string())?;
        let observed = fixture.shell(
            &script,
            &[
                ("RIPR_DAG_STATE", dir),
                ("EXPECTED_API", api),
                ("GITHUB_SHA", sha),
                ("FETCH_EXIT", if case == "transport" { "1" } else { "0" }),
            ],
        )?;
        assert_eq!(
            observed.status.success(),
            case == "complete",
            "{case}: {}",
            String::from_utf8_lossy(&observed.stderr)
        );
        if case == "complete" {
            let data =
                fs::read(fixture.root.join("native-preflight.json")).map_err(|e| e.to_string())?;
            let value: serde_json::Value =
                serde_json::from_slice(&data).map_err(|e| e.to_string())?;
            assert_eq!(
                value,
                serde_json::json!({"formatting":{"outcome":"success"},"agent_skills":{"outcome":"success"},"elapsed_seconds":17})
            );
        }
    }
    let binary = fixture.root.join("controller-target/debug/repo-policy");
    fs::create_dir_all(binary.parent().ok_or("binary parent")?).map_err(|e| e.to_string())?;
    fs::write(&binary, b"approved bytes").map_err(|e| e.to_string())?;
    use sha2::{Digest, Sha256};
    let expected = format!("{:x}", Sha256::digest(b"approved bytes"));
    let restore = required_step_run(workflow, "Verify exact trusted producer before execution")?;
    let vars = [("EXPECTED", expected.as_str()), ("RIPR_DAG_STATE", dir)];
    success(fixture.shell(&restore, &vars)?)?;
    fs::remove_file(&binary).map_err(|e| e.to_string())?;
    fs::write(&binary, b"different bytes").map_err(|e| e.to_string())?;
    assert!(!fixture.shell(&restore, &vars)?.status.success());
    fs::remove_dir_all(fixture.root.parent().ok_or("fixture owner")?).map_err(|e| e.to_string())?;
    Ok(())
}

#[test]
fn only_isolated_candidate_job_runs_canonical_preflight() -> Result<(), String> {
    let workflow = include_str!("../../../.github/workflows/rust-gates-dag.yml");
    let (plan, others) = workflow
        .split_once("\n  preflight:\n")
        .ok_or("missing candidate job")?;
    let (preflight, others) = others
        .split_once("\n  allocate:\n")
        .ok_or("missing allocator")?;
    let (allocate, others) = others
        .split_once("\n  execute:\n")
        .ok_or("missing product jobs")?;
    let (_, result) = others
        .split_once("\n  result:\n")
        .ok_or("missing finalizer")?;
    for check in [
        "cargo fmt --check",
        "cargo run --locked -p repo-policy --message-format=json-render-diagnostics -- preflight",
    ] {
        assert_eq!(preflight.matches(check).count(), 1);
        for trusted in [plan, allocate, result] {
            assert!(!trusted.contains(check));
        }
    }
    for job in [plan, preflight, allocate, result] {
        assert!(job.contains("runs-on: ubuntu-latest"));
    }
    assert!(preflight.contains("\n    needs: plan\n"));
    for forbidden in [
        "outputs:",
        "actions: read",
        "GH_TOKEN:",
        "controller-target",
        "uses: actions/download-artifact",
    ] {
        assert!(!preflight.contains(forbidden), "{forbidden}");
    }
    assert!(allocate.contains("needs: [plan, preflight]"));
    assert!(allocate.contains("actions: read"));
    assert!(!plan.contains("actions: read") && !result.contains("actions: read"));
    for trusted in [allocate, result] {
        assert!(trusted.contains("artifact-ids: ${{ needs.plan.outputs.controller-id }}"));
        assert!(trusted.contains("PLANNED_GENERATION: ${{ needs.plan.outputs.generation }}"));
        assert!(trusted.contains("PRODUCER_ATTEMPT: ${{ needs.plan.outputs.attempt }}"));
        assert!(!trusted.contains("cargo build"));
    }
    Ok(())
}

#[cfg(target_os = "linux")]
#[test]
fn admission_requires_one_exact_native_member() -> Result<(), String> {
    let workflow = include_str!("../../../.github/workflows/rust-gates-dag.yml");
    let check = required_step_run(
        workflow,
        "Bind native singleton admission to the planned head",
    )?;
    let fixture = Fixture::new()?;
    let head = fixture.subject["head"].as_str().ok_or("missing head")?;
    let good = serde_json::json!({"pr":7,"head":head,"queue_entry":"entry-1"});
    let base = fixture.subject["base"].as_str().ok_or("base")?;
    fixture.git(&["update-ref", "refs/remotes/origin/main", base])?;
    let variants = [
        (serde_json::json!([good]), true),
        (serde_json::json!([]), false),
        (serde_json::json!([good, good]), false),
        (
            serde_json::json!([{"pr":7,"head":"foreign","queue_entry":"entry-1"}]),
            false,
        ),
        (
            serde_json::json!([{"pr":8,"head":head,"queue_entry":"entry-1"}]),
            false,
        ),
        (serde_json::json!([{"pr":7,"head":head}]), false),
        (
            serde_json::json!([{"pr":7,"head":head,"queue_entry":""}]),
            false,
        ),
    ];
    let rejected_prefix = fixture.shell(
        &check,
        &[
            ("HEAD", head),
            ("EVENT_BASE", head),
            ("NUMBER", "7"),
            ("MEMBERS", &serde_json::json!([good]).to_string()),
        ],
    )?;
    assert!(!rejected_prefix.status.success());
    for (members, expected) in variants {
        let text = members.to_string();
        assert_eq!(
            fixture
                .shell(
                    &check,
                    &[
                        ("HEAD", head),
                        ("NUMBER", "7"),
                        ("EVENT_BASE", base),
                        ("MEMBERS", &text)
                    ]
                )?
                .status
                .success(),
            expected,
            "{text}"
        );
    }
    Ok(())
}

#[test]
fn packed_controller_requires_one_bound_native_receipt_and_all_nonpacked_rows() -> Result<(), String>
{
    let f = Fixture::new()?;
    success(f.call(&["plan", "plan.json"], &[])?)?;
    let plan: serde_json::Value =
        serde_json::from_slice(&fs::read(f.root.join("plan.json")).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
    let rows = plan["rows"].as_array().ok_or("plan rows")?;
    let directory = |branch: &str| format!("packed-results/rust-dag-result-{branch}-42-1");
    let path = |branch: &str| format!("{}/result-{branch}.json", directory(branch));
    fs::create_dir_all(f.root.join(directory("preflight"))).map_err(|e| e.to_string())?;
    fs::write(f.root.join("preflight.json"), serde_json::json!({
        "formatting":{"outcome":"success"},"agent_skills":{"outcome":"success"},"elapsed_seconds":2
    }).to_string()).map_err(|e| e.to_string())?;
    success(f.call(
        &[
            "record-native-preflight",
            "plan.json",
            &path("preflight"),
            "preflight.json",
        ],
        &[],
    )?)?;
    let allocation = f.call(&["allocate-packed", "plan.json", &path("preflight")], &[])?;
    let matrix: serde_json::Value =
        serde_json::from_slice(&allocation.stdout).map_err(|e| e.to_string())?;
    success(allocation)?;
    let branches = matrix["include"].as_array().ok_or("matrix")?;
    assert_eq!(branches.len(), 6);
    for item in branches {
        let branch = item["branch"].as_str().ok_or("branch")?;
        assert!(!matches!(branch, "rust_only" | "tests"));
        fs::create_dir_all(f.root.join(directory(branch))).map_err(|e| e.to_string())?;
        let mut steps = serde_json::Map::new();
        for row in rows {
            let step = row["step"].as_str().ok_or("step")?;
            let executed = row["branch"] == branch;
            steps.insert(
                step.to_string(),
                serde_json::json!({"outcome":if executed {"success"} else {"skipped"}}),
            );
        }
        let record = |state: &serde_json::Map<String, serde_json::Value>| {
            f.call(
                &["record-packed", "plan.json", branch, &path(branch), "0"],
                &[(
                    "RIPR_DAG_STEPS",
                    &serde_json::Value::Object(state.clone()).to_string(),
                )],
            )
        };
        // A local job must never re-run any of the packed commands.
        if branch == "clippy" {
            for step in [
                "precommit",
                "workspace_preparation",
                "rust-tests",
                "rust_only_clippy",
            ] {
                let mut invalid = steps.clone();
                invalid.insert(step.into(), serde_json::json!({"outcome":"success"}));
                assert!(!record(&invalid)?.status.success(), "duplicate {step}");
            }
        }
        success(record(&steps)?)?;
    }

    let (identity, mut proof) = f.packed_receipt();
    let finalize = |p: &serde_json::Value| {
        f.call(
            &["finalize-packed", "plan.json", "packed-results"],
            &[
                ("RIPR_DAG_PACKED_RECEIPT", &p.to_string()),
                ("RIPR_DAG_SUBJECT_IDENTITY", &identity),
            ],
        )
    };
    let complete = finalize(&proof)?;
    let result: serde_json::Value =
        serde_json::from_slice(&complete.stdout).map_err(|e| e.to_string())?;
    success(complete)?;
    assert_eq!(result["obligations"], 25);
    assert_eq!(result["packed_proof_job_id"], 13);
    assert!(
        !f.call(&["finalize", "plan.json", "packed-results"], &[])?
            .status
            .success()
    );
    assert!(
        !f.call(&["finalize-packed", "plan.json", "packed-results"], &[])?
            .status
            .success()
    );
    proof["run_attempt"] = "2".into();
    assert!(!finalize(&proof)?.status.success());
    proof["run_attempt"] = "1".into();
    for step in ["workspace_preparation", "ci_policy", "workspace_nextest"] {
        proof[step] = "failure".into();
        assert!(!finalize(&proof)?.status.success(), "failed {step}");
        proof[step] = "success".into();
    }
    proof["schema"] = "ripr-packed-qualification-v1".into();
    assert!(
        !finalize(&proof)?.status.success(),
        "obsolete receipt accepted"
    );
    proof["schema"] = "ripr-packed-qualification-v2".into();
    fs::remove_file(f.root.join(path("doctests"))).map_err(|e| e.to_string())?;
    assert!(!finalize(&proof)?.status.success());
    fs::remove_dir_all(f.root.parent().ok_or("fixture owner")?).map_err(|e| e.to_string())?;
    Ok(())
}
