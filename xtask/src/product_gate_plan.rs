//! Compatibility view of the canonical product-gate authority in repo-policy.
//!
//! Workflow, nextest, and documentation consumers remain here; pure plan
//! definitions and selection tests live with the shared authority.

pub(crate) use repo_policy::product_gate_plan::*;

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    // #3825 runner contract: bind the typed rows to the producer bytes so a
    // workflow, nextest-config, or documentation edit cannot silently drop,
    // filter, or restate a required test proposition. The pure parity test in
    // repo-policy compares the plan with itself; these read the real files.
    const REQUIRED_WORKFLOW: &str = include_str!("../../.github/workflows/rust-gates.yml");
    const NEXTEST_CONFIG: &str = include_str!("../../.config/nextest.toml");
    const GATE_PLAN_DOC: &str = include_str!("../../docs/ci/PRODUCT_GATE_PLAN.md");
    const MEASURED_POLICY_PREFLIGHT: &str =
        "cargo run --locked -p repo-policy --message-format=json-render-diagnostics -- preflight";
    const MEASURED_CI_POLICY: &str =
        "cargo run -p xtask --message-format=json-render-diagnostics -- ci-policy";

    /// Shell command lines with `run:` unwrapped and the two exact measured
    /// alias expansions mapped to their existing owners. Decorations and other
    /// Cargo invocations retain their original text and cannot claim that credit.
    fn workflow_command_lines(workflow: &str) -> Vec<&str> {
        workflow
            .lines()
            .map(str::trim)
            .map(|line| line.strip_prefix("run: ").unwrap_or(line))
            .map(|line| match line {
                MEASURED_POLICY_PREFLIGHT => "cargo policy preflight",
                MEASURED_CI_POLICY => "cargo xtask ci-policy",
                _ => line,
            })
            .filter(|line| line.starts_with("cargo "))
            .collect()
    }

    /// Whether a shell line invokes a Cargo test runner however it is
    /// spelled: behind a wrapper (`env`, `timeout`, `&&`), with flags or a
    /// `+toolchain` before the subcommand, or through the `t`/`r` aliases.
    /// Aliases a repository defines in `.cargo/config.toml` are not resolved.
    fn invokes_test_runner(line: &str) -> bool {
        let tokens: Vec<&str> = line
            .split(|c: char| c.is_whitespace() || matches!(c, ';' | '&' | '|' | '(' | ')'))
            .filter(|token| !token.is_empty())
            .collect();
        tokens.iter().enumerate().any(|(index, token)| {
            let program = token.rsplit('/').next().unwrap_or(token);
            if program == "cargo-nextest" {
                return true;
            }
            if program != "cargo" {
                return false;
            }
            let mut rest = tokens[index + 1..].iter();
            let mut positional = Vec::new();
            while let Some(token) = rest.next() {
                if matches!(*token, "--config" | "-Z" | "-C" | "--color") {
                    rest.next();
                } else if !token.starts_with('-') && !token.starts_with('+') {
                    positional.push(*token);
                    if positional.len() == 2 {
                        break;
                    }
                }
            }
            matches!(
                positional.as_slice(),
                ["test" | "t", ..] | ["nextest", "run" | "r", ..]
            )
        })
    }

    /// The required job's steps, each as its YAML lines.
    fn workflow_steps(workflow: &str) -> Vec<Vec<&str>> {
        let mut steps: Vec<Vec<&str>> = Vec::new();
        let mut in_steps = false;
        for line in workflow.lines() {
            if line.trim_end() == "    steps:" {
                in_steps = true;
            } else if in_steps && line.starts_with("      - ") {
                steps.push(vec![line]);
            } else if let Some(step) = steps.last_mut() {
                step.push(line);
            }
        }
        steps
    }

    /// Whether a YAML line (already trimmed) sets `key`, bare or quoted.
    fn sets_key(trimmed: &str, key: &str) -> bool {
        [
            format!("{key}:"),
            format!("\"{key}\":"),
            format!("'{key}':"),
        ]
        .iter()
        .any(|spelled| trimmed.starts_with(spelled.as_str()))
    }

    /// A step-level key such as `if` on a step's own lines.
    fn step_has_key(step: &[&str], key: &str) -> bool {
        step.iter().any(|line| {
            let trimmed = line.trim_start();
            let indent = line.len() - trimmed.len();
            let trimmed = trimmed.strip_prefix("- ").unwrap_or(trimmed);
            matches!(indent, 6 | 8) && sets_key(trimmed, key)
        })
    }

    /// The one condition a declared runner step may carry (#10507): the hosted caller
    /// passes `test-shards: 2` and `rust-test-shards.yml` runs the same selection as
    /// two partitions. Only the nextest row may carry it, spelled exactly, so the
    /// doctest row and every other `if:` spelling stay rejected.
    const SANCTIONED_SHARD_CONDITION: &str = "        if: inputs.test-shards == 1";

    fn is_sanctioned_shard_condition(step: &[&str]) -> bool {
        let conditions: Vec<_> = step
            .iter()
            .filter(|line| step_has_key(&[**line], "if"))
            .collect();
        let nextest_row = product_gate_definitions()
            .into_iter()
            .find(|gate| gate.id == ProductGateId::WorkspaceTests)
            .map(|gate| gate.command)
            .unwrap_or_default();
        conditions.len() == 1
            && *conditions[0] == SANCTIONED_SHARD_CONDITION
            && step.iter().any(|line| line.trim().ends_with(nextest_row))
    }

    /// Workflow lines with shell `\` continuations joined, so a runner split
    /// across lines is read as the command the shell executes.
    fn logical_lines(workflow: &str) -> Vec<String> {
        let mut lines = Vec::new();
        let mut pending = String::new();
        for line in workflow.lines() {
            let trimmed = line.trim();
            match trimmed.strip_suffix('\\') {
                Some(head) => {
                    pending.push_str(head);
                    pending.push(' ');
                }
                None => {
                    pending.push_str(trimmed);
                    lines.push(std::mem::take(&mut pending));
                }
            }
        }
        if !pending.is_empty() {
            lines.push(pending);
        }
        lines
    }

    /// Environment variables that re-policy a runner row without changing its
    /// text: nextest settings, doctest filters, and target runner wrappers.
    fn overrides_runner_environment(trimmed: &str) -> bool {
        trimmed.contains("NEXTEST_")
            || trimmed.contains("RUSTDOCFLAGS")
            || (trimmed.contains("CARGO_TARGET_") && trimmed.contains("_RUNNER"))
    }

    fn required_workflow_runner_violations(workflow: &str) -> Vec<String> {
        let lines = workflow_command_lines(workflow);
        let mut violations = Vec::new();
        for gate in product_gate_definitions() {
            // The canonical leaf commands remain valid focused reruns. The
            // required workflow executes these predicates inside ci-policy,
            // whose original leaf owners and failure propagation are retained.
            let command = match gate.id {
                ProductGateId::Dependencies
                | ProductGateId::ProcessPolicy
                | ProductGateId::NetworkPolicy => "cargo xtask ci-policy",
                _ => gate.command,
            };
            // The shared producer preserves two obligations, not a blanket
            // credit for other evidence gates or an earlier report on disk.
            let joint_fixture_producer =
                matches!(gate.id, ProductGateId::Goldens | ProductGateId::Fixtures)
                    && lines.contains(&"cargo xtask goldens check-with-fixtures");
            if !lines.contains(&command) && !joint_fixture_producer {
                violations.push(format!(
                    "{} command `{}` is not executed by the required workflow",
                    gate.id.as_str(),
                    command
                ));
            }
        }
        let runner_rows: BTreeSet<_> = [
            ProductGateId::WorkspaceTests,
            ProductGateId::WorkspaceDocTests,
        ]
        .into_iter()
        .filter_map(|id| {
            product_gate_definitions()
                .into_iter()
                .find(|gate| gate.id == id)
                .map(|gate| gate.command)
        })
        .collect();
        // Any executed line that invokes a test runner must be a declared row.
        for line in logical_lines(workflow) {
            let line = line.strip_prefix("run: ").unwrap_or(&line);
            if !line.starts_with('#') && invokes_test_runner(line) && !runner_rows.contains(line) {
                violations.push(format!(
                    "required workflow runs undeclared test command `{line}`"
                ));
            }
        }
        // Step- and job-level keys that could skip a declared row, ignore
        // its failure, or run it under another shell are rejected by text.
        for step in workflow_steps(workflow) {
            let runs_row = step.iter().any(|line| {
                let line = line.trim();
                runner_rows.contains(line.strip_prefix("run: ").unwrap_or(line))
            });
            if !runs_row {
                continue;
            }
            let name = step[0].trim().trim_start_matches("- ");
            for key in ["if", "continue-on-error", "shell"] {
                if step_has_key(&step, key)
                    && !(key == "if" && is_sanctioned_shard_condition(&step))
                {
                    violations.push(format!(
                        "required runner step `{name}` declares `{key}:`, so the row can be skipped, ignored, or run by another shell"
                    ));
                }
            }
            // The doctest row has no guard of its own: its step must be the
            // bare command, so nothing in the step can swallow its exit.
            let doc_row = product_gate_definitions()
                .into_iter()
                .find(|gate| gate.id == ProductGateId::WorkspaceDocTests)
                .map(|gate| gate.command)
                .unwrap_or_default();
            let runs_doc_row = step.iter().any(|line| line.trim().ends_with(doc_row));
            if runs_doc_row
                && !step
                    .iter()
                    .any(|line| line.trim() == format!("run: {doc_row}"))
            {
                violations.push(format!(
                    "required runner step `{name}` must be exactly `run: {doc_row}`"
                ));
            }
        }
        for line in workflow.lines() {
            let trimmed = line.trim_start();
            if trimmed.starts_with('#') {
                continue;
            }
            let indent = line.len() - trimmed.len();
            for key in ["if", "continue-on-error"] {
                if indent == 4 && sets_key(trimmed, key) {
                    violations.push(format!(
                        "a job in the required workflow declares `{key}:`, so a skipped or failing row can report success"
                    ));
                }
            }
            if indent <= 4 && sets_key(trimmed, "defaults") {
                violations.push(
                    "required workflow declares `defaults:`, which can replace the runner shell"
                        .to_string(),
                );
            }
            if overrides_runner_environment(trimmed) {
                violations.push(format!(
                    "required workflow re-policies a runner through the environment: `{trimmed}`"
                ));
            }
        }
        violations
    }

    const NATIVE_ACTIVATION_OUTPUT_FILTER: &str = concat!(
        "package(=xtask) & binary(=rust_activation) & ",
        "test(=installed_rustup_activation_keeps_the_exact_fixture_compiler)"
    );

    // #13123 needs the native SDK identity in JUnit. This one closed output-only
    // row changes neither test selection nor execution policy. Compare path
    // components so a quoted dotted key cannot impersonate the actual CI scope.
    fn native_activation_output_override(path: &[&str], value: &toml::Value) -> bool {
        if path != ["profile", "ci", "overrides"] {
            return false;
        }
        let Some(rows) = value.as_array() else {
            return false;
        };
        let [row] = rows.as_slice() else {
            return false;
        };
        let Some(row) = row.as_table() else {
            return false;
        };
        row.len() == 2
            && row.get("filter").and_then(toml::Value::as_str)
                == Some(NATIVE_ACTIVATION_OUTPUT_FILTER)
            && row
                .get("junit")
                .and_then(toml::Value::as_table)
                .is_some_and(|junit| {
                    junit.len() == 1
                        && junit
                            .get("store-success-output")
                            .and_then(toml::Value::as_bool)
                            == Some(true)
                })
    }

    /// #17352: the public source-promotion production control runs every
    /// governance command in a freshly materialized tree, a cold nested
    /// compile of every covered_by test target that cannot fit the shards'
    /// hang window. The required `ci` profile may leave out exactly this one
    /// test; `rust-test-shards.yml` runs it in its own required job, which
    /// `rust_gate_workflow_contract` binds. Any other filter value is refused.
    const SOURCE_PROMOTION_CONTROL_EXCLUSION: &str = concat!(
        "not (binary(=source_promotion_workflow_contract) & ",
        "test(=green_historical_diagnostics_are_rejected_by_the_real_final_gate))"
    );

    fn source_promotion_control_exclusion(path: &[&str], value: &toml::Value) -> bool {
        path == ["profile", "ci", "default-filter"]
            && value.as_str() == Some(SOURCE_PROMOTION_CONTROL_EXCLUSION)
    }

    /// Reserve runner slots without changing test selection or retry policy.
    fn is_scheduling_only_overrides(value: &toml::Value) -> bool {
        let Some(items) = value.as_array() else {
            return false;
        };
        !items.is_empty()
            && items.iter().all(|item| {
                item.as_table().is_some_and(|table| {
                    table
                        .keys()
                        .all(|key| key == "filter" || key == "threads-required")
                        && table.get("threads-required").and_then(toml::Value::as_str)
                            == Some("num-test-threads")
                })
            })
    }

    /// Keys that change test selection or retries, wherever they appear in
    /// the parsed config, quoted or inline.
    /// Closed output-only and scheduling-only rows preserve test selection.
    fn collect_selection_keys(value: &toml::Value, path: &[&str], violations: &mut Vec<String>) {
        match value {
            toml::Value::Table(table) => {
                for (key, child) in table {
                    let mut child_path = path.to_vec();
                    child_path.push(key.as_str());
                    if (key == "default-filter"
                        && !source_promotion_control_exclusion(&child_path, child))
                        || (key == "overrides"
                            && !native_activation_output_override(&child_path, child)
                            && !is_scheduling_only_overrides(child))
                    {
                        violations.push(format!(
                            "nextest config declares `{}`, which narrows or re-policies the selected tests",
                            child_path.join(".")
                        ));
                    }
                    if key == "overrides" && is_scheduling_only_overrides(child) {
                        continue;
                    }
                    collect_selection_keys(child, &child_path, violations);
                }
            }
            toml::Value::Array(items) => {
                for item in items {
                    collect_selection_keys(item, path, violations);
                }
            }
            _ => {}
        }
    }

    fn nextest_config_violations(config: &str) -> Vec<String> {
        let value = match toml::from_str::<toml::Value>(config) {
            Ok(value) => value,
            Err(err) => return vec![format!("nextest config does not parse: {err}")],
        };
        let mut violations = Vec::new();
        collect_selection_keys(&value, &[], &mut violations);
        let ci = value.get("profile").and_then(|profile| profile.get("ci"));
        if ci
            .and_then(|ci| ci.get("retries"))
            .and_then(toml::Value::as_integer)
            != Some(0)
        {
            violations.push("`[profile.ci]` must pin `retries = 0`".to_string());
        }
        if ci
            .and_then(|ci| ci.get("junit"))
            .and_then(|junit| junit.get("path"))
            .and_then(toml::Value::as_str)
            != Some("junit.xml")
        {
            violations.push("`[profile.ci.junit]` must write `junit.xml`".to_string());
        }
        violations
    }

    #[test]
    fn required_workflow_executes_exactly_the_declared_runner_rows() {
        assert_eq!(
            required_workflow_runner_violations(REQUIRED_WORKFLOW),
            Vec::<String>::new()
        );
    }

    #[test]
    fn collected_policy_predicates_require_their_workflow_owner() {
        assert_eq!(REQUIRED_WORKFLOW.matches(MEASURED_CI_POLICY).count(), 1);
        let missing = REQUIRED_WORKFLOW.replace(MEASURED_CI_POLICY, "echo omitted");
        assert_ne!(missing, REQUIRED_WORKFLOW);
        let violations = required_workflow_runner_violations(&missing);
        for id in [
            ProductGateId::Precommit,
            ProductGateId::Dependencies,
            ProductGateId::ProcessPolicy,
            ProductGateId::NetworkPolicy,
        ] {
            assert!(
                violations
                    .iter()
                    .any(|message| message.starts_with(id.as_str()))
            );
        }
    }

    #[test]
    fn measured_policy_commands_require_exact_alias_expansions() {
        for (measured, alias, owner) in [
            (
                MEASURED_POLICY_PREFLIGHT,
                "cargo policy preflight",
                ProductGateId::AgentSkills,
            ),
            (
                MEASURED_CI_POLICY,
                "cargo xtask ci-policy",
                ProductGateId::Precommit,
            ),
        ] {
            assert_eq!(REQUIRED_WORKFLOW.matches(measured).count(), 1);
            let canonical = REQUIRED_WORKFLOW.replace(measured, alias);
            assert!(required_workflow_runner_violations(&canonical).is_empty());
            for replacement in [
                "echo omitted".to_string(),
                format!("# {measured}"),
                format!("{measured} || true"),
                format!("{measured} --skip"),
                measured.replace("-p ", "-p other "),
                measured.replace("--message-format=json-render-diagnostics", ""),
                measured.replace("run ", "build "),
            ] {
                let changed = REQUIRED_WORKFLOW.replace(measured, &replacement);
                assert_ne!(changed, REQUIRED_WORKFLOW);
                assert!(
                    required_workflow_runner_violations(&changed)
                        .iter()
                        .any(|violation| violation.starts_with(owner.as_str())),
                    "{replacement} must not discharge {}",
                    owner.as_str()
                );
            }
        }
    }

    #[test]
    fn joint_fixture_command_preserves_both_required_obligations() {
        let joint = "cargo xtask goldens check-with-fixtures";
        for (replacement, missing) in [
            ("cargo xtask goldens check", ProductGateId::Fixtures),
            ("cargo xtask fixtures", ProductGateId::Goldens),
            ("true", ProductGateId::Goldens),
            ("true", ProductGateId::Fixtures),
            (
                "cargo xtask goldens check-with-fixtures || true",
                ProductGateId::Fixtures,
            ),
        ] {
            let changed = REQUIRED_WORKFLOW.replace(joint, replacement);
            assert_ne!(changed, REQUIRED_WORKFLOW);
            assert!(
                required_workflow_runner_violations(&changed)
                    .iter()
                    .any(|violation| violation.starts_with(missing.as_str()))
            );
        }
        let missing = REQUIRED_WORKFLOW.replace(
            "run: cargo xtask check-evidence-promotion-honesty",
            "run: true",
        );
        assert_ne!(missing, REQUIRED_WORKFLOW);
        assert!(
            required_workflow_runner_violations(&missing)
                .iter()
                .any(|violation| violation.contains("check-evidence-promotion-honesty"))
        );
    }

    #[test]
    fn shard_condition_is_sanctioned_only_on_the_nextest_row() {
        // The real workflow carries the sanctioned condition on the nextest row.
        assert!(REQUIRED_WORKFLOW.contains(SANCTIONED_SHARD_CONDITION));
        let sanctioned_step = "        id: rust-tests\n        if: inputs.test-shards == 1\n";
        assert_eq!(REQUIRED_WORKFLOW.matches(sanctioned_step).count(), 1);
        for (from, to) in [
            // Any other spelling or condition on the nextest row.
            (
                sanctioned_step,
                "        id: rust-tests\n        if: always()\n",
            ),
            (
                sanctioned_step,
                "        id: rust-tests\n        \"if\": inputs.test-shards == 1\n",
            ),
            (
                sanctioned_step,
                "        id: rust-tests\n        if: inputs.test-shards == 1\n        continue-on-error: true\n",
            ),
            // The same condition on the doctest row.
            (
                "      - name: Required Rust doctests\n",
                "      - name: Required Rust doctests\n        if: inputs.test-shards == 1\n",
            ),
        ] {
            let edited = REQUIRED_WORKFLOW.replacen(from, to, 1);
            assert_ne!(edited, REQUIRED_WORKFLOW, "fixture must change the step");
            assert!(
                !required_workflow_runner_violations(&edited).is_empty(),
                "`{to}` was not rejected"
            );
        }
    }

    #[test]
    fn dropping_or_filtering_a_required_runner_row_is_a_violation() {
        let dropped_doctests =
            REQUIRED_WORKFLOW.replace("run: cargo test --workspace --doc", "run: true");
        assert_ne!(
            dropped_doctests, REQUIRED_WORKFLOW,
            "fixture must remove the doctest row"
        );
        assert!(
            required_workflow_runner_violations(&dropped_doctests)
                .iter()
                .any(|violation| violation.contains("product.rust.workspace_doc_tests"))
        );

        let filtered = REQUIRED_WORKFLOW.replace(
            "          cargo nextest run --workspace --profile ci\n",
            "          cargo nextest run --workspace --profile ci -E 'not test(framed_lsp_)'\n",
        );
        assert_ne!(
            filtered, REQUIRED_WORKFLOW,
            "fixture must filter the nextest row"
        );
        let violations = required_workflow_runner_violations(&filtered);
        assert!(
            violations
                .iter()
                .any(|v| v.contains("product.rust.workspace_tests"))
        );
        assert!(
            violations
                .iter()
                .any(|v| v.contains("undeclared test command"))
        );

        let wrapped = REQUIRED_WORKFLOW.replace(
            "        run: cargo test --workspace --doc\n",
            "        run: |\n          cargo test --workspace --doc\n          timeout 60 cargo test --workspace --lib -- --skip framed_lsp_\n",
        );
        assert_ne!(
            wrapped, REQUIRED_WORKFLOW,
            "fixture must add a wrapped runner line"
        );
        assert!(
            required_workflow_runner_violations(&wrapped)
                .iter()
                .any(|v| v.contains("timeout 60 cargo test"))
        );

        // Respelled runners, a skipped or ignored row, and environment
        // overrides of the `ci` profile each keep the row text intact.
        let doctest_step = "      - name: Required Rust doctests\n";
        let tests_step = "      - name: Required Rust tests\n        id: rust-tests\n";
        let cases = [
            (
                doctest_step,
                "      - name: Required Rust doctests\n        if: false\n",
                "declares `if:`",
            ),
            (
                doctest_step,
                "      - name: Required Rust doctests\n        continue-on-error: true\n",
                "declares `continue-on-error:`",
            ),
            (
                "    timeout-minutes: ${{ inputs.job-timeout-minutes }}\n",
                "    timeout-minutes: ${{ inputs.job-timeout-minutes }}\n    continue-on-error: true\n",
                "a job in the required workflow declares `continue-on-error:`",
            ),
            (
                tests_step,
                "      - name: Required Rust tests\n        id: rust-tests\n        env:\n          NEXTEST_RETRIES: \"3\"\n",
                "through the environment",
            ),
            (
                "        run: cargo test --workspace --doc\n",
                "        run: |\n          cargo test --workspace --doc\n          cargo --locked test --workspace --lib -- --skip framed_lsp_\n",
                "cargo --locked test",
            ),
            (
                "        run: cargo test --workspace --doc\n",
                "        run: |\n          cargo test --workspace --doc\n          cargo +1.95.0 nextest r --workspace -E 'not test(framed_lsp_)'\n",
                "cargo +1.95.0 nextest r",
            ),
            (
                "    timeout-minutes: ${{ inputs.job-timeout-minutes }}\n",
                "    timeout-minutes: ${{ inputs.job-timeout-minutes }}\n    if: ${{ false }}\n",
                "a job in the required workflow declares `if:`",
            ),
            (
                doctest_step,
                "      - name: Required Rust doctests\n        \"if\": false\n",
                "declares `if:`",
            ),
            (
                doctest_step,
                "      - name: Required Rust doctests\n        shell: bash -c 'exit 0' {0}\n",
                "declares `shell:`",
            ),
            (
                "    steps:\n",
                "    defaults:\n      run:\n        shell: bash -c 'exit 0' {0}\n    steps:\n",
                "declares `defaults:`",
            ),
            (
                doctest_step,
                "      - name: Required Rust doctests\n        env:\n          RUSTDOCFLAGS: --test-args=--skip=value_resolution\n",
                "through the environment",
            ),
            (
                tests_step,
                "      - name: Required Rust tests\n        id: rust-tests\n        env:\n          CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUNNER: true\n",
                "through the environment",
            ),
            (
                "        run: cargo test --workspace --doc\n",
                "        run: |\n          trap 'exit 0' EXIT\n          cargo test --workspace --doc\n",
                "must be exactly `run: cargo test --workspace --doc`",
            ),
            (
                "        run: cargo test --workspace --doc\n",
                "        run: |\n          cargo test --workspace --doc\n          cargo \\\n            nextest run --workspace -E 'not test(framed_lsp_)'\n",
                "nextest run --workspace -E 'not test(framed_lsp_)'`",
            ),
        ];
        for (anchor, replacement, expected) in cases {
            assert_eq!(
                REQUIRED_WORKFLOW.matches(anchor).count(),
                1,
                "fixture anchor must be unique: {anchor}"
            );
            let edited = REQUIRED_WORKFLOW.replacen(anchor, replacement, 1);
            let violations = required_workflow_runner_violations(&edited);
            assert!(
                violations.iter().any(|v| v.contains(expected)),
                "{expected}: {violations:#?}"
            );
        }
        for spelled in [
            "cargo --locked test --workspace",
            "env CARGO_TERM_COLOR=never cargo t --workspace",
            "cargo --config net.offline=true nextest run --workspace",
            "true && ~/.cargo/bin/cargo-nextest nextest run",
        ] {
            assert!(invokes_test_runner(spelled), "{spelled}");
        }
        for not_a_runner in [
            "cargo nextest --version",
            "cargo xtask test-oracle-report",
            "cargo clippy --workspace --all-targets -- -D warnings",
            "printf 'profile=ci\\ncommand=cargo nextest run --workspace --profile ci\\n'",
        ] {
            assert!(!invokes_test_runner(not_a_runner), "{not_a_runner}");
        }
    }

    /// #17352: only the exact closed exclusion of the source-promotion
    /// production control may filter the required profile.
    #[test]
    fn required_profile_accepts_only_the_closed_source_promotion_exclusion() {
        let exclusion = format!("default-filter = {SOURCE_PROMOTION_CONTROL_EXCLUSION:?}\n");
        assert!(
            NEXTEST_CONFIG.contains(&exclusion.replace('"', "'")),
            "the committed ci profile carries the closed exclusion"
        );
        let base = NEXTEST_CONFIG.replace(&exclusion.replace('"', "'"), "");
        assert!(nextest_config_violations(&base).is_empty());
        let with = |row: &str| base.replace("[profile.ci]\n", &format!("[profile.ci]\n{row}"));
        assert!(nextest_config_violations(&with(&exclusion)).is_empty());
        for widened in [
            "default-filter = 'not binary(=source_promotion_workflow_contract)'\n".to_string(),
            exclusion.replace("green_historical", "green_hist"),
            exclusion.replace("not (", "not (kind(test) | "),
        ] {
            assert!(
                nextest_config_violations(&with(&widened))
                    .iter()
                    .any(|violation| violation.contains("profile.ci.default-filter")),
                "{widened}"
            );
        }
        let elsewhere = base.replace(
            "[profile.default]\n",
            &format!("[profile.default]\n{exclusion}"),
        );
        assert!(
            nextest_config_violations(&elsewhere)
                .iter()
                .any(|violation| violation.contains("profile.default.default-filter"))
        );
    }

    #[test]
    fn required_nextest_profile_cannot_filter_retry_or_drop_junit() -> Result<(), String> {
        assert_eq!(
            nextest_config_violations(NEXTEST_CONFIG),
            Vec::<String>::new()
        );

        // The committed config already declares `[profile.default]`; add the filter
        // inside it so the refusal names the filter, not a duplicate-table error.
        let filtered = NEXTEST_CONFIG.replace(
            "[profile.default]\n",
            "[profile.default]\ndefault-filter = \"not test(slow)\"\n",
        );
        assert_ne!(
            filtered, NEXTEST_CONFIG,
            "fixture must add a default filter"
        );
        assert!(
            nextest_config_violations(&filtered)
                .iter()
                .any(|v| v.contains("profile.default.default-filter"))
        );

        let overridden =
            format!("{NEXTEST_CONFIG}\n[[profile.ci.overrides]]\nfilter = \"test(slow)\"\n");
        assert!(!nextest_config_violations(&overridden).is_empty());

        let retried = NEXTEST_CONFIG.replace("retries = 0", "retries = 2");
        assert_ne!(retried, NEXTEST_CONFIG, "fixture must change retries");
        assert!(!nextest_config_violations(&retried).is_empty());

        let no_junit = NEXTEST_CONFIG.replace("path = \"junit.xml\"", "");
        assert_ne!(no_junit, NEXTEST_CONFIG, "fixture must drop the JUnit path");
        assert!(!nextest_config_violations(&no_junit).is_empty());

        // Quoted and inline spellings parse to the same keys nextest reads.
        // Drop the committed closed exclusion first so the quoted key is the
        // profile's only filter rather than a duplicate-key parse error.
        let quoted = NEXTEST_CONFIG
            .replace(
                &format!("default-filter = '{SOURCE_PROMOTION_CONTROL_EXCLUSION}'\n"),
                "",
            )
            .replace(
                "[profile.ci]\n",
                "[profile.ci]\n\"default-filter\" = \"not test(framed_lsp_)\"\n",
            );
        assert_ne!(quoted, NEXTEST_CONFIG, "fixture must add a quoted filter");
        assert!(
            nextest_config_violations(&quoted)
                .iter()
                .any(|v| v.contains("profile.ci.default-filter"))
        );
        let mut without_override: toml::Value =
            toml::from_str(NEXTEST_CONFIG).map_err(|error| error.to_string())?;
        without_override
            .get_mut("profile")
            .and_then(|profile| profile.get_mut("ci"))
            .and_then(toml::Value::as_table_mut)
            .ok_or("committed CI table is missing")?
            .remove("overrides");
        let without_override =
            toml::to_string(&without_override).map_err(|error| error.to_string())?;
        let inline = without_override.replace(
            "[profile.ci]\n",
            "[profile.ci]\noverrides = [{ filter = \"test(slow)\", retries = 3 }]\n",
        );
        assert_ne!(
            inline, without_override,
            "fixture must add inline overrides"
        );
        toml::from_str::<toml::Value>(&inline).map_err(|error| error.to_string())?;
        assert!(
            nextest_config_violations(&inline)
                .iter()
                .any(|v| v.contains("profile.ci.overrides"))
        );
        let table_retries = NEXTEST_CONFIG.replace(
            "retries = 0",
            "retries = { backoff = \"fixed\", count = 2 }",
        );
        assert_ne!(table_retries, NEXTEST_CONFIG, "fixture must retry");
        assert!(!nextest_config_violations(&table_retries).is_empty());
        assert!(!nextest_config_violations("[profile.ci\n").is_empty());
        Ok(())
    }

    #[test]
    fn native_activation_junit_override_refuses_execution_and_scope_changes() -> Result<(), String>
    {
        let mut parsed: toml::Value =
            toml::from_str(NEXTEST_CONFIG).map_err(|error| error.to_string())?;
        let retained = parsed
            .get_mut("profile")
            .and_then(|profile| profile.get_mut("ci"))
            .and_then(toml::Value::as_table_mut)
            .ok_or("committed CI table is missing")?
            .remove("overrides")
            .ok_or("native identity receipt override is missing")?;
        let base = toml::to_string(&parsed).map_err(|error| error.to_string())?;
        let filter = NATIVE_ACTIVATION_OUTPUT_FILTER;
        let row = format!(
            "[[profile.ci.overrides]]\nfilter = {filter:?}\njunit.store-success-output = true\n"
        );
        assert!(nextest_config_violations(&format!("{base}\n{row}")).is_empty());

        let quoted = row
            .replace("profile.ci.overrides", "\"profile\".\"ci\".\"overrides\"")
            .replace(
                "junit.store-success-output",
                "\"junit\".\"store-success-output\"",
            );
        assert!(nextest_config_violations(&format!("{base}\n{quoted}")).is_empty());
        let inline = format!(
            "[profile.ci]\nretries = 0\noverrides = [{{ filter = {filter:?}, junit = {{ store-success-output = true }} }}]\n[profile.ci.junit]\npath = 'junit.xml'\n"
        );
        assert!(nextest_config_violations(&inline).is_empty());

        let refuse = |label: &str, config: &str| -> Result<(), String> {
            toml::from_str::<toml::Value>(config)
                .map_err(|error| format!("{label}: negative fixture must parse: {error}"))?;
            assert!(
                nextest_config_violations(config)
                    .iter()
                    .any(|violation| violation.contains("overrides")),
                "{label} was not refused: {config}"
            );
            Ok(())
        };
        for extra in [
            "retries = 0",
            "retries = 1",
            "slow-timeout = { period = '1s', terminate-after = 1 }",
            "test-group = 'serial'",
            "threads-required = 1",
            "run-ignored = 'all'",
            "default-filter = 'all()'",
            "success-output = 'immediate'",
            "platform = 'cfg(unix)'",
            "junit.path = 'elsewhere.xml'",
            "junit.store-failure-output = false",
        ] {
            refuse(extra, &format!("{base}\n{row}{extra}\n"))?;
        }
        for replacement in [
            "all()",
            "test(=installed_rustup_activation_keeps_the_exact_fixture_compiler)",
            "package(=xtask) & binary(=rust_activation)",
            "package(xtask) & binary(rust_activation) & test(installed_rustup_activation)",
            "package(=xtask) & binary(=rust_activation) & test(=other)",
        ] {
            refuse(
                replacement,
                &format!("{base}\n{}", row.replace(filter, replacement)),
            )?;
        }
        for changed in [
            row.replace(" = true", " = false"),
            row.replace(" = true", " = 'true'"),
            row.replace(&format!("filter = {filter:?}\n"), ""),
            row.replace("junit.store-success-output = true\n", ""),
            format!("{row}\n{row}"),
            row.replace("profile.ci.overrides", "profile.default.overrides"),
            row.replace("profile.ci.overrides", "profile.windows-advisory.overrides"),
            row.replace("profile.ci.overrides", "profile.ci.nested.overrides"),
            row.replace("profile.ci.overrides", "\"profile.ci\".overrides"),
        ] {
            refuse("changed receipt row", &format!("{base}\n{changed}"))?;
        }
        let retained_row = retained
            .as_array()
            .and_then(|rows| rows.first())
            .ok_or("native identity receipt row is missing")?
            .clone();
        for replacement in [
            toml::Value::Array(Vec::new()),
            retained_row,
            toml::Value::Array(vec![toml::Value::String("not a table".to_string())]),
        ] {
            let mut changed = parsed.clone();
            changed
                .get_mut("profile")
                .and_then(|profile| profile.get_mut("ci"))
                .and_then(toml::Value::as_table_mut)
                .ok_or("committed CI table is missing")?
                .insert("overrides".to_string(), replacement);
            let changed = toml::to_string(&changed).map_err(|error| error.to_string())?;
            refuse("wrong override shape", &changed)?;
        }
        Ok(())
    }

    /// Runs the real `Required Rust tests` step body under the Actions
    /// default shell (`bash -eo pipefail`) with `cargo`, `git`, and `rustc`
    /// stubbed, so the fresh-report guard and exit propagation are executed,
    /// not string-matched.
    #[cfg(target_os = "linux")]
    mod required_test_step {
        use std::process::Command;

        use super::REQUIRED_WORKFLOW;

        const STUBS: &str = r#"
cargo() {
  if [ "$1 $2" = "nextest run" ]; then
    if [ -n "${STUB_JUNIT:-}" ]; then printf '%s\n' "$STUB_JUNIT" > target/nextest/ci/junit.xml; fi
    return "$STUB_EXIT"
  fi
  echo "cargo stub $*"
}
git() { echo 0000000000000000000000000000000000000000; }
rustc() { echo "rustc stub"; }
"#;

        fn step_body() -> String {
            crate::extract_workflow_run_blocks(REQUIRED_WORKFLOW)
                .into_iter()
                .find(|block| {
                    block
                        .text
                        .contains("cargo nextest run --workspace --profile ci")
                        && block.text.contains("junit.xml")
                })
                .map(|block| block.text)
                .unwrap_or_default()
        }

        /// Returns the step's exit code and the run context it wrote.
        fn run(
            label: &str,
            stub_exit: u8,
            junit: &str,
            stale: bool,
        ) -> Result<(Option<i32>, String), String> {
            let body = step_body();
            assert!(!body.is_empty(), "Required Rust tests step not found");
            let dir = crate::tests::temp_dir(&format!("required-test-step-{label}"));
            let ci = dir.join("target/nextest/ci");
            std::fs::create_dir_all(&ci).map_err(|err| err.to_string())?;
            if stale {
                let stale_report = r#"<testsuites name="nextest-run" tests="9">"#;
                std::fs::write(ci.join("junit.xml"), stale_report)
                    .map_err(|err| err.to_string())?;
            }
            let script = dir.join("step.sh");
            std::fs::write(&script, format!("{STUBS}\n{body}\n")).map_err(|err| err.to_string())?;
            let output = Command::new("bash")
                .args(["--noprofile", "--norc", "-eo", "pipefail"])
                .arg(&script)
                .current_dir(&dir)
                .env("STUB_EXIT", stub_exit.to_string())
                .env("STUB_JUNIT", junit)
                .env("GITHUB_REPOSITORY", "EffortlessMetrics/ripr-swarm")
                .env("GITHUB_RUN_ID", "1")
                .env("GITHUB_RUN_ATTEMPT", "1")
                .output();
            let context = std::fs::read_to_string(ci.join("run-context.txt")).unwrap_or_default();
            let _ = std::fs::remove_dir_all(&dir);
            let code = output.ok().and_then(|output| output.status.code());
            Ok((code, context))
        }

        const NAMED: &str = r#"<testsuites name="nextest-run" tests="3" failures="0">"#;

        #[test]
        fn a_fresh_report_naming_tests_passes() -> Result<(), String> {
            let (code, context) = run("pass", 0, NAMED, false)?;
            assert_eq!(code, Some(0));
            assert!(context.contains("nextest_exit=0"), "{context}");
            assert!(
                context.contains("command=cargo nextest run --workspace --profile ci"),
                "{context}"
            );
            Ok(())
        }

        #[test]
        fn a_green_run_without_a_fresh_named_report_fails() -> Result<(), String> {
            for (label, junit, stale) in [
                (
                    "zero",
                    r#"<testsuites name="nextest-run" tests="0">"#,
                    false,
                ),
                (
                    "leading-zero",
                    r#"<testsuites name="nextest-run" tests="05">"#,
                    false,
                ),
                ("junk", "not xml", false),
                ("missing", "", false),
                ("stale", "", true),
            ] {
                let (code, _) = run(label, 0, junit, stale)?;
                assert_eq!(code, Some(1), "{label}");
            }
            Ok(())
        }

        #[test]
        fn a_failing_run_keeps_its_exit_code_and_context() -> Result<(), String> {
            let (code, context) = run("fail", 100, NAMED, false)?;
            assert_eq!(code, Some(100));
            assert!(context.contains("nextest_exit=100"), "{context}");
            Ok(())
        }
    }

    #[test]
    fn gate_plan_document_restates_exactly_the_typed_rows() {
        let documented: BTreeSet<(&str, &str)> = GATE_PLAN_DOC
            .lines()
            .filter_map(|line| {
                let cells: Vec<_> = line.split('|').map(str::trim).collect();
                let id = cells.get(1)?.strip_prefix('`')?.strip_suffix('`')?;
                let command = cells.get(2)?.strip_prefix('`')?.strip_suffix('`')?;
                id.starts_with("product.").then_some((id, command))
            })
            .collect();
        let typed: BTreeSet<(&str, &str)> = product_gate_definitions()
            .into_iter()
            .map(|gate| (gate.id.as_str(), gate.command))
            .collect();

        assert_eq!(documented, typed);
    }
}
