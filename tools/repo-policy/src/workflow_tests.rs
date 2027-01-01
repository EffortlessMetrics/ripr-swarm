use super::*;

#[test]
fn coverage_failure_capture_preserves_original_command_and_failure() -> Result<(), String> {
    let root = crate::test_support::workspace_root()?;
    let text = fs::read_to_string(root.join(".github/workflows/coverage.yml"))
        .map_err(|error| error.to_string())?;
    assert!(text.contains("id: generate-coverage"));
    let command = "run: target/debug/repo-policy run-coverage";
    assert!(text.contains(command));
    assert!(!text.contains("continue-on-error:"));
    assert!(text.contains("failure() && steps.generate-coverage.outcome == 'failure'"));
    assert!(text.contains("always() && steps.generate-coverage.outcome == 'failure'"));
    assert!(text.contains("name: coverage-failure-diagnostics"));
    Ok(())
}

#[test]
fn hosted_dev_builds_match_the_test_link_settings() -> Result<(), String> {
    let root = crate::test_support::workspace_root()?;
    let workspace = fs::read_to_string(root.join("Cargo.toml")).map_err(|e| e.to_string())?;
    let manifest: toml::Value = toml::from_str(&workspace).map_err(|e| e.to_string())?;
    let profile = &manifest["profile"]["test"];
    assert_eq!(profile["debug"].as_integer(), Some(0));
    assert_eq!(profile["strip"].as_str(), Some("symbols"));

    for (workflow, name) in [
        ("routed-rust.yml", "docs-gate"),
        ("vscode-e2e.yml", "vscode"),
        ("rust-test-shards.yml", "rust-test-shard"),
        ("focused-tests.yml", "focused-tests"),
        ("focused-tests.yml", "focused-checks"),
    ] {
        let path = root.join(".github/workflows").join(workflow);
        let text = fs::read_to_string(path).map_err(|e| e.to_string())?;
        let documents = yaml_rust2::YamlLoader::load_from_str(&text).map_err(|e| e.to_string())?;
        let [document] = documents.as_slice() else {
            return Err(format!("expected one workflow in {workflow}"));
        };
        let job = &document["jobs"][name];
        if job.is_badvalue() {
            return Err(format!("missing job {name} in {workflow}"));
        }
        let steps = job["steps"]
            .as_vec()
            .ok_or_else(|| format!("missing steps for job {name} in {workflow}"))?;
        for (key, test_key, value) in [
            ("CARGO_PROFILE_DEV_DEBUG", "CARGO_PROFILE_TEST_DEBUG", "0"),
            (
                "CARGO_PROFILE_DEV_STRIP",
                "CARGO_PROFILE_TEST_STRIP",
                "symbols",
            ),
        ] {
            assert_eq!(job["env"][key].as_str(), Some(value), "{name} needs {key}");
            for step in steps {
                assert_eq!(
                    step["env"][key],
                    yaml_rust2::Yaml::BadValue,
                    "{name} step shadows {key}"
                );
                let setting = [step, job, document]
                    .into_iter()
                    .map(|scope| &scope["env"][test_key])
                    .find(|env| !env.is_badvalue());
                if let Some(setting) = setting {
                    assert_eq!(setting.as_str(), Some(value), "{name} overrides {test_key}");
                }
            }
        }
    }
    // The gates workflow also runs on scratch hosts, so its three hosted jobs set
    // the pair in a step before the cache restore and any Cargo build.
    let gates = fs::read_to_string(root.join(".github/workflows/rust-gates.yml"))
        .map_err(|e| e.to_string())?;
    let setting = "run: printf '%s\\n' CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_DEV_STRIP=symbols >> \"$GITHUB_ENV\"\n";
    assert_eq!(gates.matches(setting).count(), 3);
    for key in ["CARGO_PROFILE_DEV_", "CARGO_PROFILE_TEST_"] {
        let expected = if key.contains("DEV") { 6 } else { 0 };
        assert_eq!(gates.matches(key).count(), expected, "{key}");
    }
    Ok(())
}

#[test]
fn coverage_strip_is_generate_only_and_requires_native_controls() -> Result<(), String> {
    let root = crate::test_support::workspace_root()?;
    let text = fs::read_to_string(root.join(".github/workflows/coverage.yml"))
        .map_err(|error| error.to_string())?;
    let generate = concat!(
        "name: Generate coverage\n",
        "        id: generate-coverage\n",
        "        env:\n",
        "          CARGO_PROFILE_TEST_STRIP: debuginfo\n",
        "          RIPR_TEST_BINARY: ${{ github.workspace }}/target/llvm-cov-target/debug/ripr\n",
        "          LLVM_PROFILE_FILE_NAME: ripr-%1m.profraw\n",
        "        run: target/debug/repo-policy run-coverage"
    );
    let controls = concat!(
        "name: Check diagnostic capture controls\n",
        "        run: cargo test -p repo-policy --lib coverage_diagnostics"
    );
    let retained = |workflow: &str| {
        let exact_step = |name: &str, expected: &str| {
            let mut steps = workflow
                .split("\n      - ")
                .filter(|step| step.lines().next() == Some(name))
                .map(str::trim_end);
            steps.next() == Some(expected) && steps.next().is_none()
        };
        workflow.matches("CARGO_PROFILE_TEST_STRIP").count() == 1
            && !workflow.contains("continue-on-error:")
            && exact_step("name: Generate coverage", generate)
            && exact_step("name: Check diagnostic capture controls", controls)
            && workflow.find(controls) < workflow.find(generate)
    };
    assert!(retained(&text));
    assert!(!retained(&text.replace(
        "target/llvm-cov-target/debug/ripr",
        "target/debug/ripr"
    )));
    // #16128: one profile per test process does not fit on the runner.
    assert!(!retained(&text.replace(
        "LLVM_PROFILE_FILE_NAME: ripr-%1m.profraw",
        "LLVM_PROFILE_FILE_NAME: ripr-%p-%1m.profraw"
    )));
    for replacement in ["symbols", "true", "none"] {
        assert!(!retained(&text.replace(
            "CARGO_PROFILE_TEST_STRIP: debuginfo",
            &format!("CARGO_PROFILE_TEST_STRIP: {replacement}"),
        )));
    }
    let setting = "        env:\n          CARGO_PROFILE_TEST_STRIP: debuginfo\n";
    let omitted = text.replace(setting, "");
    assert!(!retained(&omitted));
    assert!(!retained(&format!(
        "env:\n  CARGO_PROFILE_TEST_STRIP: debuginfo\n{omitted}"
    )));
    assert!(!retained(&format!(
        "env:\n  CARGO_PROFILE_TEST_STRIP: debuginfo\n{text}"
    )));
    assert!(!retained(&omitted.replace(
        "name: Pre-build spawned binaries\n",
        &format!("name: Pre-build spawned binaries\n{setting}"),
    )));
    for step in ["Generate coverage", "Check diagnostic capture controls"] {
        assert!(!retained(&text.replace(
            &format!("name: {step}\n"),
            &format!("name: {step}\n        if: false\n"),
        )));
    }
    for command in [
        "cargo llvm-cov -p ripr --lcov --output-path lcov.info",
        "cargo llvm-cov --workspace --lcov --output-path lcov.info",
        "true",
    ] {
        assert!(!retained(
            &text.replace("target/debug/repo-policy run-coverage", command)
        ));
    }
    assert!(!retained(&text.replace(
        "--lib coverage_diagnostics",
        "--lib coverage_diagnostics::process::tests::fixed_command",
    )));
    assert!(!retained(&text.replace(
        controls,
        &format!("{controls} -- --skip native_test_profile_strip"),
    )));
    Ok(())
}

#[test]
fn linux_llvm_proof_routes_prepare_the_pinned_component_before_tests() -> Result<(), String> {
    let root = crate::test_support::workspace_root()?;
    let routes = [
        (
            "rust-gates.yml",
            "cargo nextest run --workspace --profile ci",
        ),
        (
            "test-analytics.yml",
            "cargo nextest run --workspace --all-features --profile ci",
        ),
        (
            "coverage.yml",
            "cargo test -p repo-policy --lib coverage_diagnostics",
        ),
    ];
    for (route, command) in routes {
        let action = if matches!(route, "coverage.yml" | "test-analytics.yml") {
            "683b588c487a69d01f6c6ddf40f036ff682cc2c8 # master"
        } else {
            "683b588c487a69d01f6c6ddf40f036ff682cc2c8 # v1"
        };
        let prepared = |text: &str, command: &str| {
            let setup = format!(
                "      - uses: dtolnay/rust-toolchain@{action}\n        with:\n          toolchain: 1.100.0\n          components: llvm-tools-preview"
            );
            match (text.find(setup.as_str()), text.find(command)) {
                (Some(setup), Some(test)) => {
                    setup < test
                        && text[setup..]
                            .split("\n      - ")
                            .next()
                            .is_some_and(|step| {
                                !step.lines().any(|line| line.starts_with("        if:"))
                            })
                }
                _ => false,
            }
        };
        let text = fs::read_to_string(root.join(".github/workflows").join(route))
            .map_err(|error| error.to_string())?;
        assert!(
            prepared(&text, command),
            "{route}: mandatory LLVM proof lacks pinned preparation"
        );
        assert!(!prepared(
            &text.replace("components: llvm-tools-preview", "components: clippy"),
            command
        ));
        assert!(!prepared(
            &text.replace("components: llvm-tools-preview", ""),
            command
        ));
        assert!(!prepared(
            &text.replace("toolchain: 1.100.0", "toolchain: stable"),
            command
        ));
        let test_first = format!("{command}\n{text}");
        assert!(!prepared(&test_first, command));
        assert!(!prepared(
            &text.replace(
                "components: llvm-tools-preview",
                "components: llvm-tools-preview\n        if: false",
            ),
            command
        ));
    }
    Ok(())
}

#[test]
fn automatic_pr_plan_placeholder_is_retired() -> Result<(), String> {
    let root = crate::test_support::workspace_root()?;
    let workflow = ".github/workflows/pr-plan.yml";
    assert!(
        !root
            .join(workflow)
            .try_exists()
            .map_err(|e| e.to_string())?,
        "the retired PR Plan placeholder must not spend automatic runners"
    );
    let allowance = root.join("policy/workflow_allowlist.txt");
    let text = fs::read_to_string(&allowance).map_err(|e| e.to_string())?;
    let budgets = parse_workflow_budgets("policy/workflow_allowlist.txt", &text)?;
    assert!(
        budgets.iter().all(|budget| budget.path != workflow),
        "the retired PR Plan placeholder must not retain a workflow allowance"
    );
    Ok(())
}

#[test]
fn workflow_run_extraction_handles_step_shorthand_and_blocks() {
    let workflow = r#"
jobs:
  test:
    steps:
      - run: cargo fmt --check
      - name: block
        run: |
          cargo check
          cargo test
      - uses: actions/checkout@v4
"#;

    let blocks = extract_workflow_run_blocks(workflow);

    assert_eq!(blocks.len(), 2);
    assert_eq!(blocks[0].line_number, 5);
    assert_eq!(blocks[0].non_empty_lines, 1);
    assert_eq!(blocks[0].text, "cargo fmt --check");
    assert_eq!(blocks[1].line_number, 7);
    assert_eq!(blocks[1].non_empty_lines, 2);
    assert!(blocks[1].text.contains("cargo check"));
    assert!(blocks[1].text.contains("cargo test"));
}

#[test]
fn workflow_runtime_policy_flags_old_action_refs_and_node20_extension_builds() {
    let workflow = r#"
jobs:
  vscode:
    steps:
      - uses: actions/checkout@v4
      - uses: actions/setup-node@v4
        with:
          node-version: 20
      - uses: actions/upload-artifact@v4
"#;
    let violations =
        workflow_runtime_violations(".github/workflows/ci.yml", workflow, &BTreeMap::new());

    assert!(violations.iter().any(|violation| {
        violation.contains("actions/checkout@v4") && violation.contains("actions/checkout@v6")
    }));
    assert!(violations.iter().any(|violation| {
        violation.contains("actions/setup-node@v4") && violation.contains("actions/setup-node@v6")
    }));
    assert!(violations.iter().any(|violation| {
        violation.contains("actions/upload-artifact@v4")
            && violation.contains("actions/upload-artifact@v7")
    }));
    assert!(
        violations
            .iter()
            .any(|violation| { violation.contains("uses Node 20 for extension tooling") })
    );
}

#[test]
fn workflow_runtime_policy_allows_documented_dependency_review_exception() {
    let workflow = r#"
jobs:
  dependency-review:
    steps:
      - uses: actions/checkout@v6
      - uses: actions/dependency-review-action@2031cfc080254a8a887f58cffee85186f0e49e48 # v4.9.0
"#;
    let mut allowlist = BTreeMap::new();
    allowlist.insert(
        (
            ".github/workflows/security.yml".to_string(),
            "actions/dependency-review-action@".to_string(),
        ),
        1,
    );

    assert!(
        workflow_runtime_violations(".github/workflows/security.yml", workflow, &allowlist,)
            .is_empty()
    );
    assert!(
        !workflow_runtime_violations(".github/workflows/security.yml", workflow, &BTreeMap::new(),)
            .is_empty()
    );
}

#[test]
fn workflow_runtime_policy_flags_remaining_old_action_refs() {
    let workflow = r#"
jobs:
  release:
    steps:
      - uses: actions/download-artifact@v4
      - uses: codecov/codecov-action@v4
"#;
    let violations = workflow_runtime_violations(
        ".github/workflows/release-server-binaries.yml",
        workflow,
        &BTreeMap::new(),
    );

    assert!(violations.iter().any(|violation| {
        violation.contains("actions/download-artifact@v4")
            && violation.contains("actions/download-artifact@v8")
    }));
    assert!(violations.iter().any(|violation| {
        violation.contains("codecov/codecov-action@v4")
            && violation.contains("codecov/codecov-action@v6")
    }));
}

#[test]
fn workflow_runtime_policy_ignores_node20_outside_extension_workflows() {
    let workflow = r#"
jobs:
  coverage:
    steps:
      - uses: actions/setup-node@v6
        with:
          node-version: 20
"#;

    assert!(
        workflow_runtime_violations(".github/workflows/coverage.yml", workflow, &BTreeMap::new(),)
            .is_empty()
    );
}

#[test]
fn workflow_runtime_policy_rejects_unsupported_allowlist_patterns() {
    let workflow = r#"
jobs:
  security:
    steps:
      - uses: actions/checkout@v6
"#;
    let mut allowlist = BTreeMap::new();
    allowlist.insert(
        (
            ".github/workflows/security.yml".to_string(),
            "actions/unknown-action@v1".to_string(),
        ),
        1,
    );

    let violations =
        workflow_runtime_violations(".github/workflows/security.yml", workflow, &allowlist);

    assert!(violations.iter().any(|violation| {
        violation.contains("unsupported exception")
            && violation.contains("actions/unknown-action@v1")
    }));
}

#[test]
fn workflow_runtime_policy_rejects_dependency_review_over_allowlisted_count() {
    let workflow = r#"
jobs:
  dependency-review:
    steps:
      - uses: actions/dependency-review-action@2031cfc080254a8a887f58cffee85186f0e49e48 # v4.9.0
      - uses: actions/dependency-review-action@2031cfc080254a8a887f58cffee85186f0e49e48 # v4.9.0
"#;
    let mut allowlist = BTreeMap::new();
    allowlist.insert(
        (
            ".github/workflows/security.yml".to_string(),
            "actions/dependency-review-action@".to_string(),
        ),
        1,
    );

    let violations =
        workflow_runtime_violations(".github/workflows/security.yml", workflow, &allowlist);

    assert!(violations.iter().any(|violation| {
        violation.contains("uses `actions/dependency-review-action@` 2 time(s), allowed 1")
    }));
}

#[test]
fn workflow_review_thread_mutation_policy_rejects_graphql_resolver() {
    let verb = "resolve";
    let noun = "ReviewThread";
    let resolver_name = format!("{verb}{noun}");
    let workflow = format!(
        r#"
jobs:
  review:
    steps:
      - run: gh api graphql -f query='mutation {{ {resolver_name}(input: {{}}) {{ thread {{ isResolved }} }} }}'
"#
    );

    let violations =
        workflow_review_thread_mutation_violations(".github/workflows/review.yml", &workflow);

    assert_eq!(violations.len(), 1);
    assert!(violations[0].contains("review-thread resolution mutation"));
}

#[test]
fn workflow_review_thread_mutation_policy_rejects_runtime_constructed_resolver() {
    let workflow = r#"
jobs:
  review:
    steps:
      - run: const resolver = '__head__' + '__tail__'; gh api graphql "$resolver"
"#
    .replace("__head__", "resolve")
    .replace("__tail__", "ReviewThread");

    let violations =
        workflow_review_thread_mutation_violations(".github/workflows/review.yml", &workflow);

    assert_eq!(violations.len(), 1);
}

#[test]
fn workflow_review_thread_mutation_policy_rejects_token_split_across_lines() {
    let workflow = r#"
jobs:
  review:
    steps:
      - run: |
          R='__head__'
          T='__tail__'
          gh api graphql -f query="mutation { $R$T }"
"#
    .replace("__head__", "resolve")
    .replace("__tail__", "ReviewThread");

    let violations =
        workflow_review_thread_mutation_violations(".github/workflows/review.yml", &workflow);

    assert_eq!(violations.len(), 1);
}

#[test]
fn workflow_review_thread_mutation_policy_accepts_unrelated_adjacent_strings() {
    let workflow = r#"
jobs:
  review:
    steps:
      - run: |
          echo '__head__'
          echo '__tail__'
"#
    .replace("__head__", "resolve")
    .replace("__tail__", "ReviewThread");

    assert!(
        workflow_review_thread_mutation_violations(".github/workflows/review.yml", &workflow)
            .is_empty()
    );
}

#[test]
fn workflow_review_thread_mutation_policy_accepts_adjudication_guidance() {
    let workflow = r#"
name: Review guidance
jobs:
  review:
    steps:
      - run: echo "Reply with evidence before resolving review threads"
"#;

    assert!(
        workflow_review_thread_mutation_violations(".github/workflows/review.yml", workflow,)
            .is_empty()
    );
}

#[test]
fn routed_rust_workflow_contract_rejects_inline_implementation_authority() {
    let workflow = r#"
jobs:
  rust-github:
    runs-on: ubuntu-latest
    steps:
      - run: echo "inline proof must not replace the shared authority"
"#;
    let violations = routed_rust_workflow_contract_violations(workflow, None, None);
    assert!(
        violations
            .iter()
            .any(|violation| { violation.contains("must delegate the hosted implementation job") })
    );
}

#[test]
fn routed_rust_workflow_contract_accepts_reusable_implementation_authority() {
    let workflow = r#"
on:
  merge_group:
    types: [checks_requested]
env:
  GROUP_HEAD_REF: ${{ github.event.merge_group.head_ref }}
jobs:
  detect-docs-only:
    name: Detect Docs-Only Surface
    timeout-minutes: 10
  rust-github:
    needs: [admission, detect-docs-only]
    if: >-
      github.repository == 'EffortlessMetrics/ripr-swarm' && (
      !cancelled() &&
      needs.admission.result == 'success' &&
      needs.admission.outputs.proof_phase == 'qualification' &&
      (github.event_name != 'merge_group' || needs.admission.outputs.request == format('{0}-{1}', github.run_id, github.run_attempt)) &&
      needs.detect-docs-only.result == 'success' &&
      needs.admission.outputs.docs_only != 'true'
      )
    uses: ./.github/workflows/rust-gates.yml
    with:
      runner-config: '"ubuntu-latest"'
      disk-guard-threshold: 0
      use-scratch: false
      test-shards: 2
  rust-github-tests:
    needs: [admission, detect-docs-only]
    if: >-
      github.repository == 'EffortlessMetrics/ripr-swarm' && (
      !cancelled() &&
      needs.admission.result == 'success' &&
      needs.admission.outputs.proof_phase == 'qualification' &&
      (github.event_name != 'merge_group' || needs.admission.outputs.request == format('{0}-{1}', github.run_id, github.run_attempt)) &&
      needs.detect-docs-only.result == 'success' &&
      needs.admission.outputs.docs_only != 'true'
      )
    uses: ./.github/workflows/rust-test-shards.yml
  docs-gate:
    name: Ripr Docs Gate
    timeout-minutes: 20
    steps:
      - name: Upload docs-gate reports
        if: always()
  result:
    name: Ripr Rust Small Result
    timeout-minutes: 10
    env:
      DOCS_DETECT_RESULT: ${{ needs.detect-docs-only.result }}
    steps:
      - run: echo "docs-surface detection result was $DOCS_DETECT_RESULT"
"#;
    let reusable = r#"
on:
  workflow_call:
    inputs:
      runner-config:
        description: JSON string or object accepted by jobs.<job_id>.runs-on.
        required: true
        type: string
      disk-guard-threshold:
        type: number
        required: false
    outputs:
      scratch_status:
        value: ${{ jobs.rust-gates.outputs.scratch_status }}
jobs:
  rust-gates:
    runs-on: ${{ fromJSON(inputs.runner-config) }}
    timeout-minutes: 90
    outputs:
      scratch_status: ${{ steps.scratch.outputs.status }}
    env:
      CARGO_HOME: /mnt/ci-scratch/cargo-home/${{ github.run_id }}-${{ github.run_attempt }}
    steps:
      - name: Prepare toolchain temp
        run: mkdir -p "$TMPDIR"
      - name: Prepare scratch
        run: ci-disk-guard /mnt/ci-scratch "${{ inputs.disk-guard-threshold }}"
      - name: Proof route dry-run (advisory)
        run: cargo xtask proof route --base "$BASE_SHA" --head "$HEAD_SHA" || true
      - name: Clean scratch
        run: rm -rf "$CARGO_HOME" "$CARGO_TARGET_DIR" "$TMPDIR"
      - name: Advisory reports
        if: success() && inputs.run-advisory-reports
      - name: Upload RIPR reports
        if: failure() || inputs.upload-success-artifacts
  pr-evidence:
    runs-on: ${{ fromJSON(inputs.runner-config) }}
    timeout-minutes: 90
    steps:
      - name: Upload PR evidence
        if: failure() || inputs.upload-success-artifacts
  perl-lib-tests:
    runs-on: ${{ fromJSON(inputs.runner-config) }}
    timeout-minutes: 90
    steps:
      - name: Perl adapter library tests (lang-perl)
        run: cargo test -p ripr --lib --locked --features lang-perl -- perl
defaults:
  run:
    shell: bash
"#;
    let settings = r#"
repository:
  name: ripr-swarm
branches:
  - name: main
    protection:
      required_status_checks:
        contexts:
          - Ripr Rust Small Result
"#;
    let lane = r#"
[[lane]]
id = "routed-rust-small"
workflow = ".github/workflows/routed-rust.yml"
jobs = ["Ripr Rust Small Result"]
"#;

    let violations = routed_rust_workflow_contract_violations_with_reusable(
        workflow,
        Some(reusable),
        Some(settings),
        Some(lane),
    );
    assert!(violations.is_empty(), "{violations:#?}");

    let missing = routed_rust_workflow_contract_violations_with_reusable(
        workflow,
        None,
        Some(settings),
        Some(lane),
    );
    assert!(
        missing
            .iter()
            .any(|violation| violation.contains("delegates implementation jobs to missing"))
    );

    let no_jobs = reusable.replacen("jobs:\n", "missing-jobs:\n", 1);
    let no_jobs_violations = routed_rust_workflow_contract_violations_with_reusable(
        workflow,
        Some(&no_jobs),
        Some(settings),
        Some(lane),
    );
    assert!(
        no_jobs_violations
            .iter()
            .any(|violation| violation.contains("analyzed zero `jobs:` entries"))
    );

    let no_deadline = reusable.replace("    timeout-minutes: 90\n", "");
    let deadline_violations = routed_rust_workflow_contract_violations_with_reusable(
        workflow,
        Some(&no_deadline),
        Some(settings),
        Some(lane),
    );
    assert!(deadline_violations.iter().any(|violation| {
        violation.contains("rust-gates.yml job `rust-gates` must set an explicit `timeout-minutes`")
    }));

    let no_output = reusable.replace(
        "    outputs:\n      scratch_status:\n        value: ${{ jobs.rust-gates.outputs.scratch_status }}\n",
        "",
    );
    let output_violations = routed_rust_workflow_contract_violations_with_reusable(
        workflow,
        Some(&no_output),
        Some(settings),
        Some(lane),
    );
    assert!(
        output_violations
            .iter()
            .any(|violation| { violation.contains("workflow_call scratch-status output") })
    );

    let wrong_output_key = reusable.replacen(
        "      scratch_status:\n        value: ${{ jobs.rust-gates.outputs.scratch_status }}\n",
        "      renamed_status:\n        value: ${{ jobs.rust-gates.outputs.scratch_status }}\n",
        1,
    );
    let output_key_violations = routed_rust_workflow_contract_violations_with_reusable(
        workflow,
        Some(&wrong_output_key),
        Some(settings),
        Some(lane),
    );
    assert!(
        output_key_violations
            .iter()
            .any(|violation| violation.contains("workflow_call scratch-status output"))
    );

    let partial = workflow.replacen(
        "    uses: ./.github/workflows/rust-gates.yml\n",
        "    runs-on: ubuntu-latest\n",
        1,
    );
    let partial_violations = routed_rust_workflow_contract_violations_with_reusable(
        &partial,
        Some(reusable),
        Some(settings),
        Some(lane),
    );
    assert!(
        partial_violations
            .iter()
            .any(|violation| { violation.contains("must delegate the hosted implementation job") })
    );

    let wrong_threshold = workflow
        .replace("disk-guard-threshold: 0", "disk-guard-threshold: 35")
        .replace("use-scratch: false", "use-scratch: true");
    let threshold_violations = routed_rust_workflow_contract_violations_with_reusable(
        &wrong_threshold,
        Some(reusable),
        Some(settings),
        Some(lane),
    );
    for expected in ["with.disk-guard-threshold: 0", "with.use-scratch: false"] {
        assert!(
            threshold_violations
                .iter()
                .any(|violation| violation.contains(expected)),
            "hosted job must reject `{expected}` drift: {threshold_violations:#?}"
        );
    }
}

#[test]
fn routed_rust_live_contract_rejects_reviewed_semantic_regressions() {
    let workflow = include_str!("../../../.github/workflows/routed-rust.yml");
    let reusable = include_str!("../../../.github/workflows/rust-gates.yml");
    let settings = include_str!("../../../.github/settings.yml");
    let lane = include_str!("../../../policy/ci-lane-whitelist.toml");

    let violations = routed_rust_workflow_contract_violations_with_reusable(
        workflow,
        Some(reusable),
        Some(settings),
        Some(lane),
    );
    assert!(
        violations.is_empty(),
        "live workflow contract drift: {violations:#?}"
    );

    let regressions: Vec<(&str, String, String, &str)> = vec![
        (
            "delegated runner-config input",
            workflow.replace(
                "      runner-config: '\"ubuntu-latest\"'",
                "      runner-config-missing: '\"ubuntu-latest\"'",
            ),
            reusable.to_string(),
            "delegated job `rust-github`",
        ),
        (
            "delegated JSON-string runner-config count",
            workflow.replace(
                "      runner-config: '\"ubuntu-latest\"'",
                "      runner-config: ubuntu-latest",
            ),
            reusable.to_string(),
            "JSON-string runner-config values",
        ),
        (
            "runner input type",
            workflow.to_string(),
            reusable.replace(
                "runner-config:\n        description: JSON string or object accepted by jobs.<job_id>.runs-on.\n        required: true\n        type: string",
                "runner-config:\n        description: JSON string or object accepted by jobs.<job_id>.runs-on.\n        required: true\n        type: boolean",
            ),
            "required string contract",
        ),
        (
            "runner conversion",
            workflow.to_string(),
            reusable.replace(
                "runs-on: ${{ fromJSON(inputs.runner-config) }}",
                "runs-on: ${{ inputs.runner-config }}",
            ),
            "fromJSON",
        ),
        (
            "hosted admission cannot be bypassed",
            workflow.replace("!cancelled() &&", "!cancelled() ||"),
            reusable.to_string(),
            "must keep the admission, docs and cancellation guard",
        ),
        (
            "docs artifact retention",
            workflow.replace(
                "- name: Upload docs-gate reports\n        if: always()",
                "- name: Upload docs-gate reports\n        if: failure()",
            ),
            reusable.to_string(),
            "docs-gate artifacts",
        ),
        (
            "advisory gating",
            workflow.to_string(),
            reusable.replace(
                "if: success() && inputs.run-advisory-reports",
                "if: inputs.run-advisory-reports",
            ),
            "advisory reports",
        ),
        (
            "failure artifact retention",
            workflow.to_string(),
            reusable.replace(
                "if: failure() || inputs.upload-success-artifacts",
                "if: inputs.upload-success-artifacts",
            ),
            "failure artifacts",
        ),
    ];

    for (label, mutated_workflow, mutated_reusable, expected) in regressions {
        let violations = routed_rust_workflow_contract_violations_with_reusable(
            &mutated_workflow,
            Some(&mutated_reusable),
            Some(settings),
            Some(lane),
        );
        assert!(
            violations
                .iter()
                .any(|violation| violation.contains(expected)),
            "reviewed workflow regression `{label}` was not rejected by its expected contract: {violations:#?}"
        );
    }
}

#[test]
fn routed_rust_workflow_contract_rejects_unsafe_drift() {
    let workflow = r#"
jobs:
  route:
    steps:
      - run: |
          gh api repos/$REPOSITORY/actions/runners
          reason=no_idle_runner
  rust-cx53:
    if: github.event.pull_request.head.repo.full_name == github.repository
  result:
    name: Ripr Rust Small Result
"#;
    let settings = r#"
repository:
  name: ripr-swarm
branches:
  - name: main
    protection:
      required_status_checks:
        contexts:
          - Ripr Rust Small Result
          - Ripr Rust Small on CX53
"#;
    let lane = r#"
[[lane]]
id = "routed-rust-small"
workflow = ".github/workflows/routed-rust.yml"
jobs = ["Ripr Rust Small Result", "Ripr Rust Small on CX53"]
"#;

    let violations = routed_rust_workflow_contract_violations(workflow, Some(settings), Some(lane));

    for expected in [
        "must retire runner inventory and private-host routing",
        "must delegate the hosted implementation job",
        "must keep the admission, docs and cancellation guard",
        "self-hosted scratch tempfail output",
        "normalized docs detection failure",
        "Prepare toolchain temp",
        "scratch CARGO_HOME",
        "must not require conditional implementation job",
        "must list only `Ripr Rust Small Result`",
        "must set an explicit `timeout-minutes` job deadline",
    ] {
        assert!(
            violations
                .iter()
                .any(|violation| violation.contains(expected)),
            "unsafe workflow did not refuse `{expected}`: {violations:#?}"
        );
    }
}

#[test]
fn routed_rust_ready_event_matrix_withholds_draft_and_label_context() {
    let workflow = include_str!("../../../.github/workflows/routed-rust.yml");
    let cases = [
        (
            "pull_request",
            Some("labeled"),
            Some("merge-ready"),
            RoutedRustEventRoute::LaunchFullGate,
        ),
        (
            "pull_request",
            Some("labeled"),
            Some("Merge-Ready"),
            RoutedRustEventRoute::LaunchFullGate,
        ),
        (
            "pull_request",
            Some("ready_for_review"),
            None,
            RoutedRustEventRoute::WorkflowNotTriggered,
        ),
        (
            "pull_request",
            Some("opened"),
            None,
            RoutedRustEventRoute::WorkflowNotTriggered,
        ),
        (
            "pull_request",
            Some("reopened"),
            None,
            RoutedRustEventRoute::WorkflowNotTriggered,
        ),
        (
            "pull_request",
            Some("synchronize"),
            None,
            RoutedRustEventRoute::WorkflowNotTriggered,
        ),
        (
            "pull_request",
            Some("labeled"),
            Some("full-ci"),
            RoutedRustEventRoute::NonrequestLabel,
        ),
        (
            "pull_request",
            Some("labeled"),
            Some("windows-ci"),
            RoutedRustEventRoute::NonrequestLabel,
        ),
        (
            "pull_request",
            Some("labeled"),
            Some("macos-ci"),
            RoutedRustEventRoute::NonrequestLabel,
        ),
        (
            "pull_request",
            Some("unlabeled"),
            Some("full-ci"),
            RoutedRustEventRoute::WorkflowNotTriggered,
        ),
        (
            "merge_group",
            Some("checks_requested"),
            None,
            RoutedRustEventRoute::LaunchFullGate,
        ),
        (
            "merge_group",
            Some("destroyed"),
            None,
            RoutedRustEventRoute::WorkflowNotTriggered,
        ),
        (
            "push",
            None,
            None,
            RoutedRustEventRoute::WorkflowNotTriggered,
        ),
        (
            "workflow_dispatch",
            None,
            None,
            RoutedRustEventRoute::LaunchFullGate,
        ),
    ];
    for (event_name, action, label, expected) in cases {
        let actual = routed_rust_event_route(workflow, event_name, action, label);
        assert_eq!(
            actual, expected,
            "event={event_name} action={action:?} label={label:?}"
        );
    }

    let draft_resurrected =
        workflow.replace("    types: [labeled]", "    types: [labeled, synchronize]");
    assert!(
        routed_rust_ready_event_contract_violations(&draft_resurrected)
            .iter()
            .any(|violation| {
                violation.contains("must be exactly") && violation.contains("synchronize")
            }),
        "re-admitting synchronize must fail the merge-ready request contract: {:?}",
        routed_rust_ready_event_contract_violations(&draft_resurrected)
    );

    let ready_resurrected = workflow.replace(
        "    types: [labeled]",
        "    types: [labeled, ready_for_review]",
    );
    assert!(
        routed_rust_ready_event_contract_violations(&ready_resurrected)
            .iter()
            .any(|violation| {
                violation.contains("must be exactly") && violation.contains("ready_for_review")
            }),
        "re-admitting the Ready transition must fail the merge-ready contract: {:?}",
        routed_rust_ready_event_contract_violations(&ready_resurrected)
    );

    let edited_resurrected =
        workflow.replace("    types: [labeled]", "    types: [labeled, edited]");
    assert!(
        routed_rust_ready_event_contract_violations(&edited_resurrected)
            .iter()
            .any(|violation| {
                violation.contains("must be exactly") && violation.contains("edited")
            }),
        "re-admitting the edited activity type must fail the merge-ready request contract: {:?}",
        routed_rust_ready_event_contract_violations(&edited_resurrected)
    );

    let ready_dropped = workflow.replace(
        "    types: [labeled]",
        "    types: [opened, synchronize, reopened]",
    );
    assert!(
        routed_rust_ready_event_contract_violations(&ready_dropped)
            .iter()
            .any(|violation| violation.contains("must be exactly")),
        "dropping the Ready transition must fail closed: {:?}",
        routed_rust_ready_event_contract_violations(&ready_dropped)
    );

    let missing_types = workflow.replace("    types: [labeled]\n", "");
    assert!(
        routed_rust_ready_event_contract_violations(&missing_types)
            .iter()
            .any(|violation| violation.contains("inline pull_request types array")),
        "removing types must fail closed: {:?}",
        routed_rust_ready_event_contract_violations(&missing_types)
    );

    let no_triggers = workflow
        .replace("  pull_request:\n", "  pull_request_removed:\n")
        .replace("  merge_group:\n", "  merge_group_removed:\n");
    assert_ne!(no_triggers, workflow, "fixture must remove both triggers");
    assert!(
        routed_rust_ready_event_contract_violations(&no_triggers)
            .iter()
            .any(|violation| violation.contains("inline merge_group types array")),
        "a workflow with neither trigger must still fail the queue contract: {:?}",
        routed_rust_ready_event_contract_violations(&no_triggers)
    );
    let queue_dropped = workflow.replace("    types: [checks_requested]\n", "");
    assert_ne!(
        queue_dropped, workflow,
        "fixture must remove the queue types"
    );
    assert!(
        routed_rust_ready_event_contract_violations(&queue_dropped)
            .iter()
            .any(|violation| violation.contains("inline merge_group types array")),
        "removing the merge-queue types must fail closed: {:?}",
        routed_rust_ready_event_contract_violations(&queue_dropped)
    );
    let queue_widened = workflow.replace(
        "    types: [checks_requested]",
        "    types: [checks_requested, destroyed]",
    );
    assert_ne!(
        queue_widened, workflow,
        "fixture must widen the queue types"
    );
    assert!(
        routed_rust_ready_event_contract_violations(&queue_widened)
            .iter()
            .any(|violation| violation.contains("merge_group types must be exactly")),
        "extra merge_group activity types must fail: {:?}",
        routed_rust_ready_event_contract_violations(&queue_widened)
    );
    let queue_unbound = workflow.replace(
        "GROUP_HEAD_REF: ${{ github.event.merge_group.head_ref }}",
        "GROUP_HEAD_REF: ''",
    );
    assert_ne!(queue_unbound, workflow, "fixture must unbind the queued PR");
    assert!(
        routed_rust_ready_event_contract_violations(&queue_unbound)
            .iter()
            .any(|violation| violation.contains("resolve the queued PR")),
        "admission must stay bound to the queued PR: {:?}",
        routed_rust_ready_event_contract_violations(&queue_unbound)
    );

    for (needle, snippet) in [
        (
            "forward the queued PR's labels",
            "pr-labels: ${{ needs.admission.outputs.labels }}",
        ),
        (
            "retain same-repository head and base requirements",
            ".head.repo.full_name == $repo and",
        ),
        (
            "preserve the queue ref PR capture",
            "ref_pr=\"${BASH_REMATCH[1]}\" ref_sha=\"${BASH_REMATCH[2]}\"",
        ),
        (
            "single-parent linear chain",
            "[ -n \"${p1:-}\" ] && [ -z \"${p2_extra:-}\" ] && [ \"$p1\" = \"$expected_parent\" ]",
        ),
        (
            "bind the queue ref sha",
            "[ \"$ref_sha\" = \"$head\" ] || [ \"$ref_sha\" = \"$GROUP_BASE_SHA\" ]",
        ),
        (
            "PR ref to still name the live head",
            "[ \"$fetched\" = \"$c_head\" ]",
        ),
        (
            "constituent from its own changed paths",
            "if classify_constituent_docs \"$c_files\"",
        ),
        (
            "keep agent-contract markdown on the full-proof lane for merge-group constituents",
            ".agents/skills/*|.claude/skills/*|docs/agent-context/*) return 1 ;;",
        ),
        (
            "tip with its own docs-only classification",
            "docs-only: ${{ steps.entry.outputs.tip_docs_only || needs.detect-docs-only.outputs.docs_only || 'false' }}",
        ),
        (
            "constituents with their own docs-only classifications",
            "while IFS=$'\\t' read -r c_pr c_head c_docs_only; do",
        ),
        (
            "tree to the live head merged onto the group base",
            "[ \"${merged%%$'\\n'*}\" = \"$(git rev-parse \"${c_sha}^{tree}\")\" ]",
        ),
        (
            "same-head succession read as the last live eligibility check",
            "            read_succession\n          }\n",
        ),
        (
            "older run or a newer attempt of the same head",
            ".id != $id and .run_number >= $number)] | length) == 0",
        ),
        (
            "succession read to this run's own attempt",
            ".id == $id and .run_attempt == $attempt and .head_sha == $head",
        ),
    ] {
        let mutated = workflow.replace(snippet, "removed");
        assert_ne!(mutated, workflow, "fixture must remove {needle}");
        assert!(
            routed_rust_ready_event_contract_violations(&mutated)
                .iter()
                .any(|violation| violation.contains(needle)),
            "dropping the {needle} pin must fail: {:?}",
            routed_rust_ready_event_contract_violations(&mutated)
        );
    }
    let cancellation_disabled = workflow.replace(
        "  cancel-in-progress: ${{ github.event_name == 'pull_request' }}",
        "  cancel-in-progress: false",
    );
    assert!(
        routed_rust_ready_event_contract_violations(&cancellation_disabled)
            .iter()
            .any(|violation| violation.contains("cancel-in-progress")),
        "disabling merge-ready cancellation must fail: {:?}",
        routed_rust_ready_event_contract_violations(&cancellation_disabled)
    );

    let uncancellable_fallback = workflow.replace("      !cancelled() &&", "      always() &&");
    assert_ne!(
        uncancellable_fallback, workflow,
        "fixture must actually swap the hosted fallback condition"
    );
    assert!(
        routed_rust_ready_event_contract_violations(&uncancellable_fallback)
            .iter()
            .any(|violation| violation.contains("`rust-github`") && violation.contains("always()")),
        "a job-level always() on an implementation job must fail: it survives Ready-run cancellation: {:?}",
        routed_rust_ready_event_contract_violations(&uncancellable_fallback)
    );

    let spaced_uppercase = workflow.replace("      !cancelled() &&", "      Always () &&");
    assert!(
        routed_rust_ready_event_contract_violations(&spaced_uppercase)
            .iter()
            .any(|violation| violation.contains("`rust-github`")),
        "expression names are case-insensitive and may carry spaces: {:?}",
        routed_rust_ready_event_contract_violations(&spaced_uppercase)
    );

    let step_level_cleanup = workflow.replace(
        "    uses: ./.github/workflows/rust-gates.yml\n",
        "    uses: ./.github/workflows/rust-gates.yml\n    # cleanup may use always()\n",
    );
    assert_ne!(step_level_cleanup, workflow, "fixture must add the comment");
    assert!(
        !routed_rust_ready_event_contract_violations(&step_level_cleanup)
            .iter()
            .any(|violation| violation.contains("must not use `always()`")),
        "always() outside the job condition must not be rejected: {:?}",
        routed_rust_ready_event_contract_violations(&step_level_cleanup)
    );

    let shared_group = workflow.replace(
        "format('{0}-{1}-{2}', github.workflow, github.event.pull_request.number || github.ref, github.event_name)",
        "format('{0}-{1}', github.workflow, github.event.pull_request.number || github.ref)",
    );
    assert_ne!(shared_group, workflow, "fixture must rewrite the group");
    assert!(
        routed_rust_ready_event_contract_violations(&shared_group)
            .iter()
            .any(|violation| violation.contains("event-qualified concurrency group")),
        "sharing the push/manual concurrency group must fail: {:?}",
        routed_rust_ready_event_contract_violations(&shared_group)
    );

    let draft_guard = workflow.replace(
        "    name: Detect Docs-Only Surface",
        "    if: github.event.pull_request.draft != true\n    name: Detect Docs-Only Surface",
    );
    assert!(
        routed_rust_ready_event_contract_violations(&draft_guard)
            .iter()
            .any(|violation| violation.contains("github.event.pull_request.draft")),
        "a draft job guard must fail; a skipped required job reports success: {:?}",
        routed_rust_ready_event_contract_violations(&draft_guard)
    );

    let pseudo_result = workflow.replace(
        "'Merge-ready Nonrequest' }}",
        "'Ripr Rust Small Ignored Label Event' }}",
    );
    assert_ne!(
        pseudo_result, workflow,
        "fixture must rewrite the nonrequest name"
    );
    assert!(
        routed_rust_ready_event_contract_violations(&pseudo_result)
            .iter()
            .any(|violation| violation.contains("Ignored Label Event")),
        "resurrecting the ignored-label pseudo-result must fail: {:?}",
        routed_rust_ready_event_contract_violations(&pseudo_result)
    );

    let renamed_result = workflow.replace(
        "&& 'Ripr Rust Small Result' ||",
        "&& 'Ripr Rust Small Draft Result' ||",
    );
    assert_ne!(
        renamed_result, workflow,
        "fixture must rename the required context"
    );
    assert!(
        routed_rust_ready_event_contract_violations(&renamed_result)
            .iter()
            .any(|violation| violation.contains("result job must be named by exactly")),
        "renaming the required result context must fail: {:?}",
        routed_rust_ready_event_contract_violations(&renamed_result)
    );

    // Negative experiments for the skipped-required-job hazard: each mutation
    // would let a nonrequest event produce, or a request skip, the required
    // context, and must be rejected by name.
    let static_required_name = workflow.replace(
        "    name: ${{ (github.event_name != 'pull_request' || github.event.label.name == 'merge-ready') && 'Ripr Rust Small Result' || 'Merge-ready Nonrequest' }}",
        "    name: Ripr Rust Small Result",
    );
    assert_ne!(
        static_required_name, workflow,
        "fixture must rewrite the result name"
    );
    assert!(
        routed_rust_ready_event_contract_violations(&static_required_name)
            .iter()
            .any(|violation| violation.contains("result job must be named by exactly")),
        "a static result name posts the required context for ordinary labels: {:?}",
        routed_rust_ready_event_contract_violations(&static_required_name)
    );
    let any_label_request = workflow.replace(
        "github.event.label.name == 'merge-ready') && 'Ripr Rust Small Result'",
        "github.event.label.name != '') && 'Ripr Rust Small Result'",
    );
    assert_ne!(
        any_label_request, workflow,
        "fixture must widen the request label"
    );
    assert!(
        routed_rust_ready_event_contract_violations(&any_label_request)
            .iter()
            .any(|violation| violation.contains("result job must be named by exactly")),
        "any label must not earn the required context: {:?}",
        routed_rust_ready_event_contract_violations(&any_label_request)
    );
    let skippable_result = workflow.replace(
        "    if: github.repository == 'EffortlessMetrics/ripr-swarm' && (always())\n    runs-on: ubuntu-latest\n    timeout-minutes: 30\n    steps:\n      - name: Check out trusted admission bundle for the review recheck",
        "    if: github.repository == 'EffortlessMetrics/ripr-swarm' && (success())\n    runs-on: ubuntu-latest\n    timeout-minutes: 30\n    steps:\n      - name: Check out trusted admission bundle for the review recheck",
    );
    assert_ne!(
        skippable_result, workflow,
        "fixture must make the result skippable"
    );
    assert!(
        routed_rust_ready_event_contract_violations(&skippable_result)
            .iter()
            .any(|violation| violation.contains("result job must keep the job-level")),
        "a skippable result reports success when skipped: {:?}",
        routed_rust_ready_event_contract_violations(&skippable_result)
    );
    for (what, from, to, needle) in [
        (
            "the extension e2e result step",
            "      - name: Require the extension e2e result for the admitted head\n        id: vscode\n",
            "      - name: Read something else\n        id: other\n",
            "require the extension e2e result for the admitted head",
        ),
        (
            "the summary branch that fails the Result",
            "[ \"$VSCODE_CHECK_RESULT\" != success ]",
            "[ \"$VSCODE_CHECK_RESULT\" = never ]",
            "fail the Result when the selected extension e2e did not succeed",
        ),
        (
            "the e2e job of this run",
            "  vscode-e2e:\n    name: vscode extension e2e\n    needs: [vscode-select, admission]\n",
            "  vscode-e2e:\n    name: vscode extension e2e\n    needs: []\n",
            "run the extension e2e as a job of this run",
        ),
        (
            "the label selection",
            "case \",$LABELS,\" in *,full-ci,*|*,vscode,*) return 0 ;; esac",
            "case \",$LABELS,\" in *,never,*) return 0 ;; esac",
            "select the extension e2e from the admitted diff and the full-ci and vscode labels",
        ),
        (
            "the e2e job call and its selection condition",
            "    if: github.repository == 'EffortlessMetrics/ripr-swarm' && (!cancelled() && needs.admission.result == 'success' && needs.admission.outputs.proof_phase == 'qualification' && (github.event_name != 'merge_group' || needs.admission.outputs.request == format('{0}-{1}', github.run_id, github.run_attempt)) && needs.vscode-select.result == 'success' && needs.vscode-select.outputs.selected == 'true')\n    uses: ./.github/workflows/vscode-e2e.yml\n",
            "    if: ${{ !cancelled() }}\n    uses: ./.github/workflows/noop.yml\n",
            "run the extension e2e only when selected",
        ),
        (
            "the Result's reading of this run's results",
            "          SELECT_RESULT: ${{ needs.vscode-select.result }}\n          SELECTED: ${{ needs.vscode-select.outputs.selected }}\n          E2E_RESULT: ${{ needs.vscode-e2e.result }}\n",
            "          SELECT_RESULT: ${{ needs.vscode-select.result }}\n          SELECTED: ${{ needs.vscode-select.outputs.selected }}\n          E2E_RESULT: ${{ needs.vscode-select.result }}\n",
            "read this run's own selection and e2e results",
        ),
        (
            "the selection's admitted head and labels",
            "          HEAD_SHA: ${{ needs.admission.outputs.head }}\n          LABELS: ${{ needs.admission.outputs.labels }}\n",
            "          HEAD_SHA: ${{ github.sha }}\n          LABELS: ${{ needs.admission.outputs.labels }}\n",
            "classify the admitted head and labels",
        ),
        (
            "the Result's dependency on the extension jobs",
            "docs-gate, vscode-select, vscode-e2e]",
            "docs-gate]",
            "make the Result depend on the extension selection and e2e jobs",
        ),
        (
            "the selected-and-succeeded pass",
            "true:success)",
            "true:never)",
            "pass a selected extension e2e only when it succeeded",
        ),
        (
            "the unselected-and-skipped pass",
            "false:skipped)",
            "false:never)",
            "pass an unselected extension e2e only when it was skipped",
        ),
    ] {
        let mutated = workflow.replacen(from, to, 1);
        assert_ne!(mutated, workflow, "fixture must remove {what}");
        assert!(
            routed_rust_ready_event_contract_violations(&mutated)
                .iter()
                .any(|violation| violation.contains(needle)),
            "removing {what} must be rejected (#12122): {:?}",
            routed_rust_ready_event_contract_violations(&mutated)
        );
    }
    for job in ["detect-docs-only", "admission"] {
        let unguarded = workflow.replace(
            "github.event_name != 'pull_request' || github.event.label.name == 'merge-ready'\n",
            "true\n",
        )
        .replace(
            "github.event_name != 'pull_request' || github.event.label.name == 'merge-ready')\n",
            "true)\n",
        )
        // Inside the ripr-swarm repository guard the admission condition
        // closes two parentheses.
        .replace(
            "github.event_name != 'pull_request' || github.event.label.name == 'merge-ready'))\n",
            "true))\n",
        );
        assert_ne!(
            unguarded, workflow,
            "fixture must remove the request guards"
        );
        let violations = routed_rust_ready_event_contract_violations(&unguarded);
        assert!(
            violations.iter().any(|violation| violation
                .contains(&format!("job `{job}` must carry the request guard"))),
            "job {job} must be guarded against nonrequest labels: {violations:?}"
        );
    }
    // #19868: dropping the refusal hygiene, or widening it beyond an admission
    // failure, must fail the contract so a refused request keeps its label
    // only by an explicit contract change.
    let hygiene_dropped =
        workflow.replace("admission-refusal-hygiene:", "admission-refusal-removed:");
    assert_ne!(
        hygiene_dropped, workflow,
        "fixture must rename the hygiene job"
    );
    assert!(
        routed_rust_ready_event_contract_violations(&hygiene_dropped)
            .iter()
            .any(|violation| violation.contains("admission-refusal-hygiene job must")),
        "removing refusal hygiene must fail the contract: {:?}",
        routed_rust_ready_event_contract_violations(&hygiene_dropped)
    );
    let hygiene_widened = workflow.replacen(
        "needs.admission.result == 'failure'",
        "needs.admission.result == 'success'",
        1,
    );
    assert_ne!(
        hygiene_widened, workflow,
        "fixture must widen the hygiene guard"
    );
    assert!(
        routed_rust_ready_event_contract_violations(&hygiene_widened)
            .iter()
            .any(|violation| violation.contains("only on an admission failure")),
        "running hygiene on admission success must fail the contract: {:?}",
        routed_rust_ready_event_contract_violations(&hygiene_widened)
    );
}

#[test]
fn routed_rust_main_replay_retirement_uses_the_actual_event_declaration() {
    let workflow = include_str!("../../../.github/workflows/routed-rust.yml");
    assert_eq!(
        routed_rust_event_route(workflow, "push", None, None),
        RoutedRustEventRoute::WorkflowNotTriggered
    );
    let restored = workflow.replacen("on:\n", "on:\n  push:\n    branches: [main, master]\n", 1);
    assert_ne!(restored, workflow);
    assert_eq!(
        routed_rust_event_route(&restored, "push", None, None),
        RoutedRustEventRoute::LaunchFullGate
    );
    assert!(
        routed_rust_ready_event_contract_violations(&restored)
            .iter()
            .any(|finding| finding.contains("must not replay ordinary main-push"))
    );
}

#[test]
fn routed_rust_contract_catches_deadline_bypass_with_stray_occurrences() {
    // #2230 review: stray deadline tokens cannot stand in for the Result
    // deadline, even when they keep the global count at four.
    let workflow = r#"
name: Routed Rust Small
jobs:
  detect-docs-only:
    runs-on: ubuntu-latest
    timeout-minutes: 10
  rust-github:
    runs-on: ubuntu-latest
    timeout-minutes: 90
    # timeout-minutes: 90 (stray occurrence in a comment)
  docs-gate:
    runs-on: ubuntu-latest
    timeout-minutes: 20
  result:
    runs-on: ubuntu-latest
"#;
    let violations = routed_rust_workflow_contract_violations(workflow, None, None);
    assert!(
        violations.iter().any(|violation| violation
            .contains("job `result` must set an explicit `timeout-minutes` job deadline")),
        "missing per-job deadline must fire even with 4 occurrences: {violations:?}"
    );
    assert!(
        !violations
            .iter()
            .any(|violation| violation.contains("job `detect-docs-only` must set an explicit")),
        "a job that kept its deadline must not be flagged: {violations:?}"
    );
}

const PINNED_CODECOV: &str =
    "codecov/codecov-action@84b928902c8a96b3233d9019a0c1384c2a593d32 # v7.2.0";

fn repo_workflow(name: &str) -> Result<String, String> {
    let root = crate::test_support::workspace_root()?;
    fs::read_to_string(root.join(".github/workflows").join(name)).map_err(|error| error.to_string())
}

#[test]
fn unpinned_third_party_action_is_rejected_and_the_sha_pin_passes() -> Result<(), String> {
    let pinned = repo_workflow("coverage.yml")?;
    assert!(
        pinned.contains(PINNED_CODECOV),
        "fixture must start from the SHA-pinned codecov step"
    );
    let empty = BTreeMap::new();
    assert_eq!(
        workflow_unpinned_action_violations("coverage.yml", &pinned, &empty),
        Vec::<String>::new(),
        "the checked-in SHA-pinned workflow must pass with no exception"
    );

    let unpinned = pinned.replace(PINNED_CODECOV, "codecov/codecov-action@v6");
    let violations = workflow_unpinned_action_violations("coverage.yml", &unpinned, &empty);
    assert_eq!(violations.len(), 1, "{violations:?}");
    assert!(violations[0].contains("codecov/codecov-action@v6"));
    assert!(violations[0].contains("full commit SHA"));
    Ok(())
}

#[test]
fn unpinned_action_rule_covers_first_party_and_rejects_short_or_branch_refs() {
    let text = r#"
jobs:
  build:
    steps:
      - uses: actions/checkout@v6
      - uses: actions/checkout@d23441a48e516b6c34aea4fa41551a30e30af803 # v6.1.0
      - uses: ./.github/actions/local
      - uses: peter-evans/create-pull-request@5f6978f # short sha is mutable-ambiguous
      - name: branch
        uses: Swatinem/rust-cache@main
      - run: echo "uses: evil/action@v1"
      # uses: commented/out@v1
      - uses: EffortlessMetrics/em-ci-workflows/.github/workflows/rust.yml@8ff77e5876b4a7808a58e053aa6248b1020e02d0
"#;
    let violations = workflow_unpinned_action_violations("w.yml", text, &BTreeMap::new());
    assert_eq!(violations.len(), 3, "{violations:?}");
    assert!(
        violations
            .iter()
            .any(|v| v.contains("`actions/checkout@v6`"))
    );
    assert!(
        violations
            .iter()
            .any(|v| v.contains("create-pull-request@5f6978f"))
    );
    assert!(violations.iter().any(|v| v.contains("rust-cache@main")));
}

#[test]
fn full_action_commit_sha_has_exact_lowercase_sha1_boundaries() {
    assert!(is_full_commit_sha(
        "0123456789abcdef0123456789abcdef01234567"
    ));
    for reference in [
        "0123456".to_string(),
        "a".repeat(39),
        "a".repeat(41),
        "a".repeat(64),
        "A".repeat(40),
        "g".repeat(40),
    ] {
        assert!(!is_full_commit_sha(&reference), "{reference}");
    }
}

#[test]
fn unpinned_action_allowlist_is_a_ratchet() {
    let text = "      - uses: Swatinem/rust-cache@v2\n";
    let row = |count| {
        BTreeMap::from([(
            ("w.yml".to_string(), "Swatinem/rust-cache@v2".to_string()),
            count,
        )])
    };
    assert!(workflow_unpinned_action_violations("w.yml", text, &row(1)).is_empty());
    let over = workflow_unpinned_action_violations("w.yml", &format!("{text}{text}"), &row(1));
    assert_eq!(over.len(), 1, "{over:?}");
    assert!(over[0].contains("allowed 1"));
    let stale = workflow_unpinned_action_violations("w.yml", "steps: []\n", &row(1));
    assert_eq!(stale.len(), 1, "{stale:?}");
    assert!(stale[0].contains("only 0 remain"));
    // A row for another file never excuses this file.
    assert_eq!(
        workflow_unpinned_action_violations("other.yml", text, &row(1)).len(),
        1
    );
}

#[test]
fn secret_and_write_token_workflows_have_no_unpinned_third_party_actions() -> Result<(), String> {
    let allowlist = parse_count_allowlist(
        UNPINNED_ACTION_ALLOWLIST,
        &fs::read_to_string(crate::test_support::workspace_root()?.join(UNPINNED_ACTION_ALLOWLIST))
            .map_err(|error| error.to_string())?,
    )?;
    for name in [
        "publish-extension.yml",
        "badge-endpoints.yml",
        "coverage.yml",
        "test-analytics.yml",
    ] {
        let path = format!(".github/workflows/{name}");
        assert!(
            !allowlist.keys().any(|(allowed, _)| *allowed == path),
            "{path} holds a secret or write token and must not be allowlisted"
        );
        let text = repo_workflow(name)?;
        // publish-extension.yml is the one explicit exemption from the
        // non-empty-subject check: it uses only first-party `actions/*`, which
        // the rule does not scan, so it has no third-party refs to find. It
        // still must not be allowlisted (asserted above) and must pass the rule.
        assert!(
            !third_party_action_refs(&text).is_empty() || name == "publish-extension.yml",
            "{name} must have third-party steps for the pin check to grip"
        );
        assert_eq!(
            workflow_unpinned_action_violations(&path, &text, &allowlist),
            Vec::<String>::new()
        );
    }
    Ok(())
}

#[test]
fn workflow_level_contents_write_is_rejected_but_job_level_is_allowed() -> Result<(), String> {
    let text = repo_workflow("publish-extension.yml")?;
    assert!(workflow_level_write_permission_violations("p.yml", &text).is_empty());
    let job_level = text.replacen(
        "    permissions:\n      contents: read\n",
        "    permissions:\n      contents: write\n",
        1,
    );
    assert_ne!(job_level, text, "a job-level block must exist to mutate");
    assert!(workflow_level_write_permission_violations("p.yml", &job_level).is_empty());
    let widened = text.replacen(
        "permissions:\n  contents: read\n",
        "permissions:\n  contents: write\n",
        1,
    );
    assert_ne!(
        widened, text,
        "the workflow-level block must exist to mutate"
    );
    let violations = workflow_level_write_permission_violations("p.yml", &widened);
    assert_eq!(violations.len(), 1, "{violations:?}");
    assert!(violations[0].contains("workflow-level `contents: write`"));
    Ok(())
}

#[test]
fn workflow_level_write_rejects_comment_flow_and_write_all_bypasses() {
    for (label, text) in [
        (
            "trailing comment",
            "permissions:\n  contents: write # release\n",
        ),
        (
            "tab comment",
            "permissions:\n  contents: write\t# release\n",
        ),
        ("quoted value", "permissions:\n  contents: \"write\"\n"),
        ("flow style", "permissions: { contents: write }\n"),
        (
            "flow style with others",
            "permissions: { issues: read, contents: write }  # x\n",
        ),
        ("write-all", "permissions: write-all\n"),
        ("write-all with comment", "permissions: write-all # note\n"),
        (
            "uniformly indented document",
            "  permissions:\n    contents: write\n  jobs:\n    build:\n      runs-on: x\n",
        ),
        (
            "uniformly indented flow",
            "    permissions: { contents: write }\n",
        ),
    ] {
        assert_eq!(
            workflow_level_write_permission_violations("w.yml", text).len(),
            1,
            "{label} must be rejected"
        );
    }
    for (label, text) in [
        ("read", "permissions:\n  contents: read # no write here\n"),
        ("flow read", "permissions: { contents: read }\n"),
        (
            "job level",
            "permissions:\n  contents: read\njobs:\n  build:\n    permissions:\n      contents: write\n",
        ),
        ("other scope", "permissions:\n  pull-requests: write\n"),
        (
            "indented document, job-level write only",
            "  permissions:\n    contents: read\n  jobs:\n    build:\n      permissions:\n        contents: write\n",
        ),
    ] {
        assert!(
            workflow_level_write_permission_violations("w.yml", text).is_empty(),
            "{label} must pass"
        );
    }
}

#[test]
fn unpinned_allowlist_row_for_a_missing_workflow_is_rejected() {
    let allowlist = BTreeMap::from([(
        (
            ".github/workflows/deleted.yml".to_string(),
            "Swatinem/rust-cache@v2".to_string(),
        ),
        1,
    )]);
    let existing = BTreeSet::from([".github/workflows/kept.yml".to_string()]);
    let violations = unpinned_allowlist_missing_file_violations(&allowlist, &existing);
    assert_eq!(violations.len(), 1, "{violations:?}");
    assert!(violations[0].contains("deleted.yml"));
    let present = BTreeSet::from([".github/workflows/deleted.yml".to_string()]);
    assert!(unpinned_allowlist_missing_file_violations(&allowlist, &present).is_empty());
}

fn job_block(text: &str, job: &str) -> String {
    let header = format!("  {job}:");
    let mut block = String::new();
    let mut inside = false;
    for line in text.lines() {
        let top_level_job =
            line.starts_with("  ") && !line.starts_with("   ") && line.trim_end().ends_with(':');
        if top_level_job {
            inside = line == header;
        }
        if inside {
            block.push_str(line);
            block.push('\n');
        }
    }
    block
}

/// Contract violations for one PAT-holding publish job; comment lines ignored.
fn publish_job_violations(
    text: &str,
    job: &str,
    environment: &str,
    pat: &str,
    tool_invocation: &str,
) -> Vec<String> {
    let block = job_block(text, job);
    if block.is_empty() {
        return vec![format!("missing job {job}")];
    }
    let code: Vec<&str> = block
        .lines()
        .filter(|line| !line.trim_start().starts_with('#'))
        .collect();
    let code_text = code.join("\n");
    let mut violations = Vec::new();
    if !code.contains(&format!("    environment: {environment}").as_str()) {
        violations.push(format!("{job} must declare environment {environment}"));
    }
    if !code_text.contains("\n    permissions:\n      contents: read\n") {
        violations.push(format!("{job} must declare job-level contents: read"));
    }
    let job_env = code_text
        .split("\n    env:\n")
        .nth(1)
        .map(|rest| rest.split("\n    steps:").next().unwrap_or(""))
        .unwrap_or("");
    if job_env.contains(pat) {
        violations.push(format!("{job} exposes {pat} at job level"));
    }
    if code_text.matches("secrets.").count() != 1
        || !code_text.contains(&format!("{pat}: ${{{{ secrets.{pat} }}}}"))
    {
        violations.push(format!("{job} must reference exactly the {pat} secret"));
    }
    let publish_step = code_text.find("      - name: Publish to ");
    let pat_env = code_text.find(&format!("{pat}: ${{{{ secrets."));
    if !matches!((pat_env, publish_step), (Some(env), Some(step)) if env > step) {
        violations.push(format!("{job} {pat} must be env of the publish step only"));
    }
    if !code_text.contains("npm ci --ignore-scripts") {
        violations.push(format!("{job} must install the locked graph"));
    }
    if !code_text.contains(tool_invocation) {
        violations.push(format!(
            "{job} must run the lockfile-installed {tool_invocation}"
        ));
    }
    if code_text.contains("npx -y") || code_text.contains("npx @") {
        violations.push(format!("{job} runs a registry-latest tool"));
    }
    if !code_text.contains("persist-credentials: false") {
        violations.push(format!(
            "{job} checkout must set persist-credentials: false"
        ));
    }
    violations
}

#[test]
fn publish_jobs_run_locked_tools_with_scoped_pat_and_gate() -> Result<(), String> {
    let text = repo_workflow("publish-extension.yml")?;
    let jobs = [
        (
            "publish-vs-marketplace",
            "vs-marketplace-publish",
            "VSCE_PAT",
            "editors/vscode/node_modules/.bin/vsce",
        ),
        (
            "publish-open-vsx",
            "open-vsx-publish",
            "OVSX_PAT",
            ".github/ovsx/node_modules/.bin/ovsx",
        ),
    ];
    for (job, environment, pat, tool) in jobs {
        // Positive control: the checked-in workflow satisfies the contract.
        assert_eq!(
            publish_job_violations(&text, job, environment, pat, tool),
            Vec::<String>::new()
        );
        // Negative experiments: each mutation must be caught for this job.
        let block = job_block(&text, job);
        let step_env = format!("          {pat}: ${{{{ secrets.{pat} }}}}\n");
        let job_env = format!("      {pat}: ${{{{ secrets.{pat} }}}}\n");
        assert!(block.contains(&step_env), "{job} step-level PAT must exist");
        for (label, mutated_block, expect) in [
            (
                "PAT back at job level",
                block.replace(&step_env, "").replacen(
                    "    env:\n",
                    &format!("    env:\n{job_env}"),
                    1,
                ),
                "job level",
            ),
            (
                "environment removed",
                block.replace(&format!("    environment: {environment}\n"), ""),
                "environment",
            ),
            (
                "contents: read removed",
                block.replace("    permissions:\n      contents: read\n", ""),
                "contents: read",
            ),
            (
                "credentials persisted",
                block.replace("          persist-credentials: false\n", ""),
                "persist-credentials",
            ),
            (
                "registry-latest tool",
                block.replace("npm ci --ignore-scripts", "npx -y ovsx --version"),
                "locked graph",
            ),
            (
                "tool no longer the locked binary",
                block.replace(tool, "ovsx"),
                "lockfile-installed",
            ),
        ] {
            assert_ne!(mutated_block, block, "{label} mutation must change {job}");
            let mutated = text.replace(&block, &mutated_block);
            let violations = publish_job_violations(&mutated, job, environment, pat, tool);
            assert!(
                violations.iter().any(|v| v.contains(expect)),
                "{label} on {job} must be rejected ({expect}); got {violations:?}"
            );
        }
        // A commented-out gate does not count.
        let commented = text.replace(
            &format!("    environment: {environment}\n"),
            &format!("    # environment: {environment}\n"),
        );
        assert!(!publish_job_violations(&commented, job, environment, pat, tool).is_empty());
    }
    Ok(())
}

#[test]
fn retired_major_is_rejected_when_a_sha_pin_comment_names_it() {
    let sha = "d23441a48e516b6c34aea4fa41551a30e30af803";
    let rejects = |line: &str| {
        workflow_runtime_violations(".github/workflows/ci.yml", line, &BTreeMap::new())
            .iter()
            .any(|violation| violation.contains("actions/checkout@v4"))
    };
    // A SHA pinned to a retired major still trips the gate through its comment.
    assert!(rejects(&format!(
        "      - uses: actions/checkout@{sha} # v4.2.0\n"
    )));
    assert!(rejects(&format!(
        "      - uses: actions/checkout@{sha} # v4\n"
    )));
    // The current major, a longer major that merely starts with `v4`, a
    // non-SHA ref and a different action do not.
    assert!(!rejects(&format!(
        "      - uses: actions/checkout@{sha} # v6.1.0\n"
    )));
    assert!(!rejects(&format!(
        "      - uses: actions/checkout@{sha} # v40.1.0\n"
    )));
    assert!(!rejects("      - uses: actions/checkout@main # v4.2.0\n"));
    assert!(!rejects(&format!(
        "      - uses: actions/cache@{sha} # v4.2.0\n"
    )));
}

const PUBLISHED_COMPARE_STEP: &str = "Compare any published bytes for this version";
const PROMOTE_STEP: &str = "Download the published VSIX and require the authorized bytes";
const SERVER_RUN_STEP: &str = "Require the server run to be this candidate's";
const PUBLISH_ONLY_WHEN_ABSENT: &str = "if: ${{ steps.published.outputs.state == 'absent' }}";

/// The steps of one job, each starting at its `name:`/`uses:` key.
fn job_steps(block: &str) -> Vec<&str> {
    block.split("\n      - ").skip(1).collect()
}

fn named_step<'a>(block: &'a str, name: &str) -> Option<&'a str> {
    let header = format!("name: {name}");
    job_steps(block)
        .into_iter()
        .find(|step| step.lines().next() == Some(header.as_str()))
}

/// The one `run:` script of a named step, as the runner would receive it.
fn named_step_script(text: &str, job: &str, name: &str) -> Result<String, String> {
    let block = job_block(text, job);
    let step = named_step(&block, name).ok_or_else(|| format!("{job} has no step `{name}`"))?;
    let blocks = crate::extract_workflow_run_blocks(step);
    let [run] = blocks.as_slice() else {
        return Err(format!(
            "`{name}` in {job} must have exactly one run block, found {}",
            blocks.len()
        ));
    };
    Ok(run.text.clone())
}

/// Step-level conditions and failure overrides in a job, as trimmed lines. A
/// guard step that is skipped or allowed to fail guards nothing, and a write
/// step under `always()` runs after a failed guard.
fn step_execution_overrides(code: &str) -> Vec<&str> {
    job_steps(code)
        .into_iter()
        .flat_map(str::lines)
        .filter(|line| line.starts_with("        ") && !line.starts_with("         "))
        .map(str::trim)
        .filter(|line| line.starts_with("if:") || line.starts_with("continue-on-error:"))
        .collect()
}

fn code_lines(block: &str) -> String {
    block
        .lines()
        .filter(|line| !line.trim_start().starts_with('#'))
        .collect::<Vec<_>>()
        .join("\n")
}

/// ripr#1646: a publish job may treat a version as already published only
/// after comparing the channel's bytes, and must not publish otherwise.
fn publish_duplicate_violations(text: &str, job: &str, pat: &str) -> Vec<String> {
    let block = job_block(text, job);
    let code = code_lines(&block);
    let mut violations = Vec::new();
    if code.contains("--skip-duplicate") {
        violations.push(format!("{job} passes --skip-duplicate"));
    }
    if code.contains(" show ") {
        violations.push(format!("{job} reads the published version list"));
    }
    let secret = format!("secrets.{pat}");
    let publish_steps: Vec<&str> = job_steps(&code)
        .into_iter()
        .filter(|step| step.contains(&secret))
        .collect();
    let [publish] = publish_steps.as_slice() else {
        violations.push(format!("{job} must have exactly one step holding {pat}"));
        return violations;
    };
    if publish.contains("exit 0") {
        violations.push(format!(
            "{job} publish step has a success exit before publishing"
        ));
    }
    if !publish
        .lines()
        .any(|line| line.trim() == PUBLISH_ONLY_WHEN_ABSENT)
    {
        violations.push(format!(
            "{job} publish step must run only when the compared state is absent"
        ));
    }
    // The publish gate is the only condition any step of this job may carry.
    for line in step_execution_overrides(&code) {
        if line != PUBLISH_ONLY_WHEN_ABSENT {
            violations.push(format!("{job} has a step execution override `{line}`"));
        }
    }
    let compare = named_step(&code, PUBLISHED_COMPARE_STEP);
    if !compare.is_some_and(|step| step.lines().any(|line| line.trim() == "id: published")) {
        violations.push(format!("{job} must compare published bytes as `published`"));
    }
    let compare_at = code.find(&format!("name: {PUBLISHED_COMPARE_STEP}"));
    let compared_first =
        matches!((compare_at, code.find(&secret)), (Some(compare), Some(pat)) if compare < pat);
    if !compared_first {
        violations.push(format!("{job} must compare published bytes before {pat}"));
    }
    violations
}

/// What only the release transaction may do to a GitHub Release, plus any
/// write permission or credential that would let a job do it.
fn release_write_violations(text: &str) -> Vec<String> {
    let code = code_lines(text);
    let mut violations = Vec::new();
    for line in code.lines() {
        for command in ["upload", "create", "edit", "delete", "delete-asset"] {
            if line.contains(&format!("gh release {command}")) {
                violations.push(format!("writes the GitHub Release: `{}`", line.trim()));
            }
        }
        if line.trim_end().ends_with(": write") || line.contains("write-all") {
            violations.push(format!("holds a write permission: `{}`", line.trim()));
        }
    }
    violations
}

/// ripr#1646: the marketplace workflow promotes the VSIX the release
/// transaction published. It never builds one or writes to the Release, and
/// no publish job runs before the authorized bytes were checked.
fn promoted_vsix_violations(text: &str) -> Vec<String> {
    let mut violations = release_write_violations(text);
    let code = code_lines(text);
    for builder in [
        "npm run package",
        "npm run compile",
        "release-bind-server-descriptor",
        "vsce package",
    ] {
        if code.contains(builder) {
            violations.push(format!("builds a VSIX with `{builder}`"));
        }
    }
    let package = code_lines(&job_block(text, "package"));
    if !package.contains("\n    needs: verify-server-assets") {
        violations.push("package must need verify-server-assets".to_string());
    }
    for line in step_execution_overrides(&package) {
        violations.push(format!("package has a step execution override `{line}`"));
    }
    if !package.contains("EXPECTED_VSIX_SHA256: ${{ github.event.inputs.vsix_sha256 }}") {
        violations.push("package must take the authorized VSIX digest input".to_string());
    }
    let promote = named_step(&package, PROMOTE_STEP).unwrap_or("");
    for (needle, what) in [
        ("gh release download", "the published VSIX"),
        (
            "echo \"${EXPECTED_VSIX_SHA256}  ${vsix}\" | sha256sum -c -",
            "a VSIX digest check",
        ),
        (
            "grep -Fq \"$MANIFEST_SHA256\" serverDescriptor.js",
            "an embedded manifest digest check",
        ),
    ] {
        if !promote.contains(needle) {
            violations.push(format!("package needs {what}"));
        }
    }
    for job in ["publish-vs-marketplace", "publish-open-vsx"] {
        if !job_block(text, job).contains("\n    needs: package\n") {
            violations.push(format!("{job} must need package"));
        }
    }
    violations
}

/// ripr#1646: the VSIX builder keeps an artifact and can publish nothing.
fn vsix_builder_violations(text: &str) -> Vec<String> {
    let mut violations = release_write_violations(text);
    let code = code_lines(text);
    if code.contains("secrets.") {
        violations.push("reads a secret".to_string());
    }
    for verb in ["vsce publish", "ovsx", "gh release", "cargo publish"] {
        if code.contains(verb) {
            violations.push(format!("names the publisher `{verb}`"));
        }
    }
    let block = code_lines(&job_block(text, "build-vsix"));
    for line in step_execution_overrides(&block) {
        violations.push(format!("has a step execution override `{line}`"));
    }
    // Each step guards the next one, so the order is part of the contract.
    let mut from = 0;
    for needle in [
        "[ \"$RUN_SHA\" = \"$SOURCE_SHA\" ]",
        "name: Require the server run to be this candidate's",
        "run-id: ${{ inputs.server_run_id }}",
        "--manifest-sha256 \"$MANIFEST_SHA256\"",
        "npm run package",
        "cargo xtask vscode-verify-vsix",
        "grep -Fq \"$MANIFEST_SHA256\"",
        "name: ripr-release-vsix",
    ] {
        match block[from..].find(needle) {
            Some(at) => from += at + needle.len(),
            None => {
                violations.push(format!("needs `{needle}` in order"));
            }
        }
    }
    violations
}

#[test]
fn publish_jobs_decide_duplicates_by_published_bytes_not_version() -> Result<(), String> {
    let text = repo_workflow("publish-extension.yml")?;
    let mut scripts = Vec::new();
    for (job, pat) in [
        ("publish-vs-marketplace", "VSCE_PAT"),
        ("publish-open-vsx", "OVSX_PAT"),
    ] {
        assert_eq!(
            publish_duplicate_violations(&text, job, pat),
            Vec::<String>::new()
        );
        scripts.push(named_step_script(&text, job, PUBLISHED_COMPARE_STEP)?);
        let block = job_block(&text, job);
        let gate = format!("        {PUBLISH_ONLY_WHEN_ABSENT}\n");
        let publish_line = block
            .lines()
            .find(|line| line.contains(" publish ") && !line.trim_start().starts_with('#'))
            .ok_or_else(|| format!("{job} has no publish command"))?;
        let compare_step = named_step(&block, PUBLISHED_COMPARE_STEP)
            .ok_or_else(|| format!("{job} has no compare step"))?;
        for (label, mutated_block, expect) in [
            (
                "skip-duplicate restored",
                block.replace(publish_line, &format!("{publish_line} --skip-duplicate")),
                "--skip-duplicate",
            ),
            (
                "version-only skip restored",
                block.replace(
                    publish_line,
                    &format!(
                        "          [ \"$(\"$vsce\" show EffortlessMetrics.ripr --json)\" = \"$version\" ] && exit 0\n{publish_line}"
                    ),
                ),
                "published version list",
            ),
            (
                "success exit before publishing",
                block.replace(publish_line, &format!("          exit 0\n{publish_line}")),
                "success exit",
            ),
            (
                "publish no longer gated on absent",
                block.replace(&gate, ""),
                "only when the compared state is absent",
            ),
            (
                "gate commented out",
                block.replace(&gate, &format!("        # {PUBLISH_ONLY_WHEN_ABSENT}\n")),
                "only when the compared state is absent",
            ),
            (
                "compare step removed",
                block.replace(&format!("      - {compare_step}\n"), ""),
                "compare published bytes",
            ),
            (
                "compare step disabled",
                block.replace(
                    "        id: published\n",
                    "        id: published\n        if: ${{ false }}\n",
                ),
                "step execution override",
            ),
            (
                "compare step allowed to fail",
                block.replace(
                    "        id: published\n",
                    "        id: published\n        continue-on-error: true\n",
                ),
                "step execution override",
            ),
            (
                "publish runs regardless of the comparison",
                block.replace(&gate, "        if: ${{ always() }}\n"),
                "step execution override",
            ),
        ] {
            assert_ne!(mutated_block, block, "{label} mutation must change {job}");
            let mutated = text.replace(&block, &mutated_block);
            let violations = publish_duplicate_violations(&mutated, job, pat);
            assert!(
                violations.iter().any(|v| v.contains(expect)),
                "{label} on {job} must be rejected ({expect}); got {violations:?}"
            );
        }
    }
    // One decision for both channels: the linux test below executes it.
    assert_eq!(scripts[0], scripts[1]);
    Ok(())
}

fn assert_mutations_rejected(
    text: &str,
    violations: fn(&str) -> Vec<String>,
    mutations: &[(&str, &str, &str, &str)],
) {
    assert_eq!(violations(text), Vec::<String>::new());
    for (label, from, to, expect) in mutations {
        let mutated = text.replacen(from, to, 1);
        assert_ne!(mutated, text, "{label} mutation must change the workflow");
        let found = violations(&mutated);
        assert!(
            found.iter().any(|v| v.contains(expect)),
            "{label} must be rejected ({expect}); got {found:?}"
        );
    }
}

#[test]
fn marketplace_workflow_promotes_the_released_vsix_and_never_writes_the_release()
-> Result<(), String> {
    let promote_header = format!("      - name: {PROMOTE_STEP}\n");
    let disabled = format!("{promote_header}        if: ${{{{ false }}}}\n");
    let tolerated = format!("{promote_header}        continue-on-error: true\n");
    assert_mutations_rejected(
        &repo_workflow("publish-extension.yml")?,
        promoted_vsix_violations,
        &[
            (
                "upload restored",
                "          mkdir -p dist\n",
                "          gh release upload \"v${version}\" dist/x.vsix\n",
                "writes the GitHub Release",
            ),
            (
                "write permission restored",
                "    permissions:\n      contents: read\n",
                "    permissions:\n      contents: write\n",
                "write permission",
            ),
            (
                "build restored",
                "          cargo xtask vscode-verify-vsix",
                "          npm run package\n          cargo xtask vscode-verify-vsix",
                "builds a VSIX",
            ),
            (
                "VSIX digest check dropped",
                "          echo \"${EXPECTED_VSIX_SHA256}  ${vsix}\" | sha256sum -c -\n",
                "",
                "VSIX digest check",
            ),
            (
                "manifest digest check dropped",
                "grep -Fq \"$MANIFEST_SHA256\" serverDescriptor.js",
                "true",
                "embedded manifest digest check",
            ),
            (
                "digest taken from elsewhere",
                "EXPECTED_VSIX_SHA256: ${{ github.event.inputs.vsix_sha256 }}",
                "EXPECTED_VSIX_SHA256: any",
                "authorized VSIX digest input",
            ),
            (
                "check disabled",
                &promote_header,
                &disabled,
                "step execution override",
            ),
            (
                "check allowed to fail",
                &promote_header,
                &tolerated,
                "step execution override",
            ),
            (
                "server assets not verified first",
                "    needs: verify-server-assets\n",
                "    needs: admit-dispatch\n",
                "need verify-server-assets",
            ),
            (
                "publish before the check",
                "    needs: package\n",
                "    needs: admit-dispatch\n",
                "must need package",
            ),
        ],
    );
    Ok(())
}

#[test]
fn vsix_builder_keeps_an_artifact_and_publishes_nothing() -> Result<(), String> {
    let text = repo_workflow("release-vsix.yml")?;
    let run_header = format!("      - name: {SERVER_RUN_STEP}\n");
    let disabled = format!("{run_header}        if: ${{{{ false }}}}\n");
    assert_mutations_rejected(
        &text,
        vsix_builder_violations,
        &[
            (
                "write permission added",
                "      actions: read\n",
                "      actions: write\n",
                "write permission",
            ),
            (
                "release upload added",
                "          npm run package\n",
                "          npm run package\n          gh release upload v1 dist/x.vsix\n",
                "writes the GitHub Release",
            ),
            (
                "secret added",
                "GH_TOKEN: ${{ github.token }}",
                "GH_TOKEN: ${{ secrets.VSCE_PAT }}",
                "reads a secret",
            ),
            (
                "server run check disabled",
                &run_header,
                &disabled,
                "step execution override",
            ),
            (
                "digest binding dropped",
                "--manifest-sha256 \"$MANIFEST_SHA256\"",
                "",
                "--manifest-sha256",
            ),
            (
                "commit binding dropped",
                "[ \"$RUN_SHA\" = \"$SOURCE_SHA\" ]",
                "true",
                "$RUN_SHA",
            ),
        ],
    );
    Ok(())
}

/// Executes the checked-in step scripts with stand-in `PATH` tools, so the
/// decisions are observed rather than read. Linux only: the workflow runs on
/// `ubuntu-latest` and the scripts use GNU `sha256sum`.
#[cfg(target_os = "linux")]
mod publish_extension_step_execution {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    use std::path::{Path, PathBuf};
    use std::process::Command;
    use std::time::{SystemTime, UNIX_EPOCH};

    const BODY: &str = "ripr-vsix-bytes";
    /// SHA-256 of `BODY`.
    const BODY_SHA256: &str = "6d4d8f91417d13080bbf66954b225cf6cfc36b619ed1acf1090201fb920c830e";
    const MANIFEST_SHA256: &str =
        "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

    /// Stand-in fetch tool: records the URL, writes `FAKE_BODY` to the `-o`
    /// path and prints `FAKE_STATUS`, or exits `FAKE_EXIT` like a failed fetch.
    const FAKE_FETCH: &str = r#"#!/usr/bin/env bash
out=""
url=""
while [ "$#" -gt 0 ]; do
  case "$1" in
    -o) out="$2"; shift ;;
  esac
  url="$1"
  shift
done
printf '%s' "$url" > "$FAKE_URL_LOG"
[ "${FAKE_EXIT:-0}" = 0 ] || exit "$FAKE_EXIT"
printf '%s' "$FAKE_BODY" > "$out"
printf '%s' "$FAKE_STATUS"
"#;

    /// Stand-in `unzip -p`: prints `FAKE_DESCRIPTOR` as the extracted member.
    const FAKE_UNZIP: &str = r#"#!/usr/bin/env bash
[ "${FAKE_EXIT:-0}" = 0 ] || exit "$FAKE_EXIT"
printf '%s' "$FAKE_DESCRIPTOR"
"#;

    /// Stand-in `gh`: `api` prints `FAKE_RUN`; `release download` writes
    /// `FAKE_BODY` under the requested pattern, or fails when it is unset.
    const FAKE_GH: &str = r#"#!/usr/bin/env bash
if [ "$1" = api ]; then
  printf '%s' "$FAKE_RUN"
  exit 0
fi
[ "$1 $2" = "release download" ] || exit 9
while [ "$#" -gt 0 ]; do
  case "$1" in
    --pattern) pattern="$2"; shift ;;
    --dir) dir="$2"; shift ;;
  esac
  shift
done
[ -n "${FAKE_BODY:-}" ] || exit 1
printf '%s' "$FAKE_BODY" > "$dir/$pattern"
"#;

    struct StepRun {
        success: bool,
        output: String,
        transcript: String,
        dir: PathBuf,
    }

    impl Drop for StepRun {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.dir);
        }
    }

    fn write_tool(bin: &Path, name: &str, body: &str) -> Result<(), String> {
        let path = bin.join(name);
        fs::write(&path, body).map_err(|err| format!("write {}: {err}", path.display()))?;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755))
            .map_err(|err| format!("chmod {}: {err}", path.display()))
    }

    fn run_step(
        script: &str,
        label: &str,
        files: &[(&str, &str)],
        env: &[(&str, &str)],
    ) -> Result<StepRun, String> {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|err| format!("clock before epoch: {err}"))?
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "ripr-publish-extension-{label}-{}-{stamp}",
            std::process::id()
        ));
        let bin = dir.join("bin");
        fs::create_dir_all(&bin).map_err(|err| format!("create {}: {err}", bin.display()))?;
        write_tool(&bin, crate::shell_fetch_tool_name(), FAKE_FETCH)?;
        write_tool(&bin, "unzip", FAKE_UNZIP)?;
        write_tool(&bin, "gh", FAKE_GH)?;
        fs::write(dir.join("step.sh"), script).map_err(|err| format!("write step: {err}"))?;
        for (name, body) in files {
            let path = dir.join(name);
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent).map_err(|err| format!("create dir: {err}"))?;
            }
            fs::write(&path, body).map_err(|err| format!("write {name}: {err}"))?;
        }
        let path = format!(
            "{}:{}",
            bin.display(),
            std::env::var("PATH").map_err(|err| format!("PATH: {err}"))?
        );
        // `shell: bash` semantics, the strictest the runner applies.
        let result = Command::new("bash")
            .args(["--noprofile", "--norc", "-eo", "pipefail", "step.sh"])
            .current_dir(&dir)
            .env("PATH", path)
            .env("GITHUB_OUTPUT", dir.join("output"))
            .env("GITHUB_STEP_SUMMARY", dir.join("summary"))
            .env("FAKE_URL_LOG", dir.join("url"))
            .envs(env.iter().copied())
            .output()
            .map_err(|err| format!("spawn bash: {err}"))?;
        let mut transcript = String::from_utf8_lossy(&result.stdout).into_owned();
        transcript.push_str(&String::from_utf8_lossy(&result.stderr));
        Ok(StepRun {
            success: result.status.success(),
            output: fs::read_to_string(dir.join("output")).unwrap_or_default(),
            transcript,
            dir,
        })
    }

    fn step_env_value(text: &str, job: &str, step: &str, key: &str) -> Result<String, String> {
        let block = job_block(text, job);
        let prefix = format!("{key}: ");
        named_step(&block, step)
            .and_then(|step| {
                step.lines()
                    .find_map(|line| line.trim().strip_prefix(&prefix))
            })
            .map(str::to_string)
            .ok_or_else(|| format!("{job} `{step}` has no {key}"))
    }

    #[test]
    fn published_bytes_decide_publish_skip_or_stop() -> Result<(), String> {
        let text = repo_workflow("publish-extension.yml")?;
        for (job, expected_url) in [
            (
                "publish-vs-marketplace",
                "https://marketplace.visualstudio.com/_apis/public/gallery/publishers/EffortlessMetrics/vsextensions/ripr/0.11.0/vspackage",
            ),
            (
                "publish-open-vsx",
                "https://open-vsx.org/api/EffortlessMetrics/ripr/0.11.0/file/EffortlessMetrics.ripr-0.11.0.vsix",
            ),
        ] {
            let script = named_step_script(&text, job, PUBLISHED_COMPARE_STEP)?;
            let url = step_env_value(&text, job, PUBLISHED_COMPARE_STEP, "PUBLISHED_VSIX_URL")?;
            let channel = step_env_value(&text, job, PUBLISHED_COMPARE_STEP, "CHANNEL")?;
            let run = |label: &str, status: &str, body: &str, expected: &str, exit: &str| {
                run_step(
                    &script,
                    label,
                    &[],
                    &[
                        ("RAW_VERSION", "v0.11.0"),
                        ("EXPECTED_VSIX_SHA256", expected),
                        ("PUBLISHED_VSIX_URL", &url),
                        ("CHANNEL", &channel),
                        ("FAKE_STATUS", status),
                        ("FAKE_BODY", body),
                        ("FAKE_EXIT", exit),
                    ],
                )
            };

            let absent = run("absent", "404", "Not Found", BODY_SHA256, "0")?;
            assert!(absent.success, "{job}: {}", absent.transcript);
            assert_eq!(absent.output, "state=absent\n", "{job}");
            let requested = fs::read_to_string(absent.dir.join("url"))
                .map_err(|err| format!("read requested url: {err}"))?;
            assert_eq!(requested, expected_url, "{job}");

            let identical = run("identical", "200", BODY, BODY_SHA256, "0")?;
            assert!(identical.success, "{job}: {}", identical.transcript);
            assert_eq!(identical.output, "state=identical\n", "{job}");

            // Same version, other bytes: the version-only skip called this success.
            let other = run("other-bytes", "200", "other bytes", BODY_SHA256, "0")?;
            assert!(!other.success, "{job}: {}", other.transcript);
            assert_eq!(other.output, "", "{job}");
            assert!(
                other.transcript.contains("already serves version 0.11.0"),
                "{job}: {}",
                other.transcript
            );

            for (label, status, exit, expected) in [
                ("server-error", "503", "0", BODY_SHA256),
                ("rate-limited", "429", "0", BODY_SHA256),
                ("fetch-failed", "000", "7", BODY_SHA256),
                // A 404 with no digest to compare against must not publish.
                ("no-digest", "404", "0", ""),
            ] {
                let stopped = run(label, status, BODY, expected, exit)?;
                assert!(!stopped.success, "{job} {label}: {}", stopped.transcript);
                assert_eq!(stopped.output, "", "{job} {label}");
            }
        }
        Ok(())
    }

    #[test]
    fn promotion_stops_unless_the_released_vsix_is_the_authorized_one() -> Result<(), String> {
        let text = repo_workflow("publish-extension.yml")?;
        let script = named_step_script(&text, "package", PROMOTE_STEP)?;
        let descriptor = format!("exports.manifestSha256 = \"{MANIFEST_SHA256}\";");
        let run = |label: &str, released: &str, expected: &str, descriptor: &str| {
            run_step(
                &script,
                label,
                &[],
                &[
                    ("RAW_VERSION", "v0.11.0"),
                    ("MANIFEST_SHA256", MANIFEST_SHA256),
                    ("EXPECTED_VSIX_SHA256", expected),
                    ("FAKE_BODY", released),
                    ("FAKE_DESCRIPTOR", descriptor),
                ],
            )
        };
        let admitted = run("admitted", BODY, BODY_SHA256, &descriptor)?;
        assert!(admitted.success, "{}", admitted.transcript);
        assert_eq!(admitted.output, format!("sha256={BODY_SHA256}\n"));
        for (label, released, expected, descriptor, why) in [
            (
                "not-released",
                "",
                BODY_SHA256,
                descriptor.as_str(),
                "does not hold",
            ),
            (
                "other-vsix",
                "other bytes",
                BODY_SHA256,
                descriptor.as_str(),
                "did NOT match",
            ),
            ("no-digest", BODY, "", descriptor.as_str(), "sha256sum"),
            (
                "other-manifest",
                BODY,
                BODY_SHA256,
                "exports.manifestSha256 = \"bbbb\";",
                "does not embed",
            ),
        ] {
            let stopped = run(label, released, expected, descriptor)?;
            assert!(!stopped.success, "{label}: {}", stopped.transcript);
            assert!(
                stopped.transcript.contains(why),
                "{label}: {}",
                stopped.transcript
            );
            assert_eq!(stopped.output, "", "{label}");
        }
        Ok(())
    }

    #[test]
    fn vsix_builder_takes_only_this_candidates_successful_server_run() -> Result<(), String> {
        let text = repo_workflow("release-vsix.yml")?;
        let script = named_step_script(&text, "build-vsix", SERVER_RUN_STEP)?;
        let head = "1".repeat(40);
        let path = ".github/workflows/release-server-binaries.yml";
        for (label, facts, admitted) in [
            ("exact", [path, &head, "completed", "success"], true),
            (
                "other-workflow",
                [".github/workflows/ci.yml", &head, "completed", "success"],
                false,
            ),
            (
                "other-commit",
                [path, &"2".repeat(40), "completed", "success"],
                false,
            ),
            ("running", [path, &head, "in_progress", ""], false),
            ("failed", [path, &head, "completed", "failure"], false),
        ] {
            let result = run_step(
                &script,
                label,
                &[],
                &[
                    ("SOURCE_SHA", &head),
                    ("SERVER_RUN_ID", "42"),
                    ("GITHUB_REPOSITORY", "EffortlessMetrics/ripr"),
                    ("FAKE_RUN", &facts.join("\t")),
                ],
            )?;
            assert_eq!(result.success, admitted, "{label}: {}", result.transcript);
        }
        Ok(())
    }
}

#[test]
fn goldens_rebless_refuses_a_judged_fixture_missing_at_the_head() -> Result<(), String> {
    // #17204: the bless patch is diffed against the merge ref but applied to
    // the preflight head, so both jobs must name a judged fixture the head
    // lacks instead of dying on a bare git apply error.
    let root = crate::test_support::workspace_root()?;
    let text = fs::read_to_string(root.join(".github/workflows/goldens-rebless.yml"))
        .map_err(|error| error.to_string())?;
    assert!(text.contains("name: Require judged fixtures to exist at the preflight head"));
    assert!(text.contains("git ls-tree 'HEAD^2' -- \"fixtures/$f\""));
    assert!(text.contains(
        "judged fixture(s) missing at the preflight head:$missing; the bless patch is diffed against the merge ref and cannot apply to a head that lacks them; rebase the PR onto current main and re-dispatch"
    ));
    assert!(text.contains(
        "bless patch does not apply to the preflight head: judged fixture(s) missing at the head:$missing"
    ));
    // The preserved validations stay: judged-only paths and mode refusals.
    assert!(text.contains("patch touches unjudged fixture $fixture"));
    assert!(text.contains("patch contains renames, copies, symlinks or mode changes"));
    Ok(())
}

#[test]
fn mcp_pair_receipt_uses_the_subject_build_compiler() -> Result<(), String> {
    let root = crate::test_support::workspace_root()?;
    let text = fs::read_to_string(root.join(".github/workflows/python-wheel-qualification.yml"))
        .map_err(|error| error.to_string())?;
    assert!(text.contains("(cd pair-source/baseline && rustc -vV) > pair/rustc-version.txt"));
    assert!(text.contains("(cd pair-source/baseline && cargo -vV) > pair/cargo-version.txt"));
    assert!(!text.contains("          rustc -vV > pair/rustc-version.txt"));
    Ok(())
}

/// #20606: each proof job of the reusable workflow carries its own runner
/// conversion and failure upload; the other job's copy does not cover it.
#[test]
fn routed_rust_live_contract_checks_each_reusable_proof_job() {
    let workflow = include_str!("../../../.github/workflows/routed-rust.yml");
    let reusable = include_str!("../../../.github/workflows/rust-gates.yml");
    let settings = include_str!("../../../.github/settings.yml");
    let lane = include_str!("../../../policy/ci-lane-whitelist.toml");
    let violations = |reusable: &str| {
        routed_rust_workflow_contract_violations_with_reusable(
            workflow,
            Some(reusable),
            Some(settings),
            Some(lane),
        )
    };
    assert_eq!(violations(reusable), Vec::<String>::new());
    for (job, from, to, expected) in [
        (
            "rust-gates",
            "  rust-gates:\n    name: Rust gates\n    runs-on: ${{ fromJSON(inputs.runner-config) }}\n",
            "  rust-gates:\n    name: Rust gates\n    runs-on: ubuntu-latest\n",
            "must convert the string runner-config input",
        ),
        (
            "pr-evidence",
            "  pr-evidence:\n    name: PR evidence\n    runs-on: ${{ fromJSON(inputs.runner-config) }}\n",
            "  pr-evidence:\n    name: PR evidence\n    runs-on: ubuntu-latest\n",
            "must convert the string runner-config input",
        ),
        (
            "perl-lib-tests",
            "  perl-lib-tests:\n    name: Perl library tests\n    runs-on: ${{ fromJSON(inputs.runner-config) }}\n",
            "  perl-lib-tests:\n    name: Perl library tests\n    runs-on: ubuntu-latest\n",
            "must convert the string runner-config input",
        ),
        // The gates job's cache removal carries the same condition; it must not
        // stand in for the upload either.
        (
            "rust-gates",
            "      - name: Upload RIPR reports\n        if: failure() || inputs.upload-success-artifacts\n",
            "      - name: Upload RIPR reports\n        if: inputs.upload-success-artifacts\n",
            "must retain failure artifacts",
        ),
        (
            "pr-evidence",
            "      - name: Upload PR evidence\n        if: failure() || inputs.upload-success-artifacts\n",
            "      - name: Upload PR evidence\n        if: inputs.upload-success-artifacts\n",
            "must retain failure artifacts",
        ),
    ] {
        assert_eq!(
            reusable.matches(from).count(),
            1,
            "control must engage: {from}"
        );
        let found = violations(&reusable.replace(from, to));
        assert!(
            matches!(found.as_slice(), [only] if only.contains(expected) && only.contains(&format!("job `{job}`"))),
            "{job}: {found:#?}"
        );
    }
}
