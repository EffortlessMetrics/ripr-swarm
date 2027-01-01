//! Guard the deliberately simple, one-producer-per-required-step CI surface.
//! The repository workflow gate remains responsible for general YAML policy.

const WORKFLOW: &str = include_str!("../../.github/workflows/rust-gates.yml");
const SHARDS: &str = include_str!("../../.github/workflows/rust-test-shards.yml");
const ROUTED: &str = include_str!("../../.github/workflows/routed-rust.yml");
const POLICY_SOURCE: &str = include_str!("../src/main.rs");
const COLLECT_ALL_SOURCE: &str = include_str!("../src/policy/all.rs");
const COLLECTED_POLICY_COMMANDS: &[&str] = &[
    "check-dependencies",
    "check-process-policy",
    "check-network-policy",
];
#[cfg(target_os = "linux")]
#[path = "rust_gate_workflow_contract/matcher_replay.rs"]
mod matcher_replay;
/// The only condition the required test step may carry: the hosted caller passes
/// `test-shards: 2` and runs the same tests in `rust-test-shards.yml` instead (#10507).
const SHARDED_TEST_CONDITION: &str = "        if: inputs.test-shards == 1";
const SHARDED_TEST_COMMAND: &str = r#"cargo nextest --tool-config-file "ripr-ci:$tool_config" run --workspace "${test_targets[@]}" --profile ci"#;
const SHARDED_LIST_COMMAND: &str = r#"cargo nextest --tool-config-file "ripr-ci:$tool_config" list --workspace "${test_targets[@]}" --profile ci --color never --message-format oneline | sort > target/nextest/ci/list-${{ matrix.shard }}.txt"#;
const SHARDED_PROGRAMS_COMMAND: &str = r#"cargo nextest --tool-config-file "ripr-ci:$tool_config" list --workspace "${test_targets[@]}" --profile ci --color never --list-type binaries-only --message-format json > target/nextest/ci/binaries-${{ matrix.shard }}.json"#;
const SHARDED_RECEIPT_COMMAND: &str = "printf 'profile=ci\\nshard=%s/2\\ncommand=cargo nextest run --workspace --profile ci\\ntest_targets=%s\\n' \"${{ matrix.shard }}\" \"${{ matrix.shard == 1 && 'unit-and-xtask' || 'integration-except-xtask' }}\"";
const COMBINED_PR_EVIDENCE_PRINTF: &str = "printf '| pr_evidence | %s |\\n| pr_evidence scope | %s |\\n' \"${PR_EVIDENCE_RESULT:-not_reported}\" \"${PR_EVIDENCE_SCOPE:-not_reported}\"";
const AGENT_SKILLS_COMMAND: &str =
    "cargo run --locked -p repo-policy --message-format=json-render-diagnostics -- preflight";
const CI_POLICY_COMMAND: &str = "cargo run -p xtask --message-format=json-render-diagnostics -- ci-policy ${{ inputs.test-shards != 1 && '--covered-by-in-test-shards' || '' }}";
const REQUIRED_GATES: &[(&str, &str)] = &[
    ("formatting", "cargo fmt --check"),
    ("agent_skills", AGENT_SKILLS_COMMAND),
    ("precommit", CI_POLICY_COMMAND),
    (
        "promotion_honesty",
        "cargo xtask check-evidence-promotion-honesty",
    ),
    (
        "goldens_fixtures",
        "cargo xtask goldens check-with-fixtures",
    ),
    (
        "all_features_check",
        "cargo clippy -p ripr --all-targets --all-features -- -D warnings",
    ),
    (
        "clippy",
        "cargo clippy --workspace --all-targets -- -D warnings",
    ),
    (
        "capability_producers",
        "cargo xtask check-capability-producers",
    ),
    ("capability_docs", "cargo xtask capability-docs --check"),
    ("verdict_corpus", "cargo xtask verdict-corpus check-all"),
    // After the fast gates so main-side drift fails within minutes (#10341).
    ("rust-tests", "cargo nextest run --workspace --profile ci"),
];

fn step_id(block: &str) -> Option<&str> {
    block
        .lines()
        .find_map(|line| line.strip_prefix("        id: "))
}

fn job_body<'a>(workflow: &'a str, id: &str) -> Option<&'a str> {
    let marker = format!("\n  {id}:\n");
    if workflow.matches(&marker).count() != 1 {
        return None;
    }
    let (_, tail) = workflow.split_once(&marker)?;
    let mut end = 0;
    for line in tail.split_inclusive('\n') {
        if !line.trim().is_empty() && !line.starts_with("    ") {
            break;
        }
        end += line.len();
    }
    Some(&tail[..end])
}

fn contract_violations(workflow: &str) -> Vec<String> {
    let blocks: Vec<_> = job_body(workflow, "rust-gates")
        .unwrap_or_default()
        .split("\n      - ")
        .skip(1)
        .collect();
    let mut findings = Vec::new();
    let mut previous = None;
    for &(id, command) in REQUIRED_GATES {
        let matches: Vec<_> = blocks
            .iter()
            .enumerate()
            .filter(|(_, block)| step_id(block) == Some(id))
            .collect();
        if matches.len() != 1 {
            findings.push(format!("{id}: expected one step"));
            continue;
        }
        let Some(&(index, block)) = matches.first() else {
            continue;
        };
        if !block.lines().any(|line| {
            let line = line.trim();
            line.strip_prefix("run: ").unwrap_or(line) == command
        }) {
            findings.push(format!("{id}: exact command missing"));
        }
        if block.lines().any(|line| {
            (line.starts_with("        if:")
                && !(id == "rust-tests" && line == SHARDED_TEST_CONDITION))
                || line.starts_with("        continue-on-error:")
        }) {
            findings.push(format!("{id}: required step must remain unconditional"));
        }
        let command_count = workflow
            .lines()
            .map(str::trim)
            .map(|line| line.strip_prefix("run: ").unwrap_or(line))
            .filter(|line| *line == command)
            .count();
        if command_count != 1 {
            findings.push(format!("{id}: expected one command invocation"));
        }
        if previous.is_some_and(|prior| prior >= index) {
            findings.push(format!("{id}: gate order changed"));
        }
        previous = Some(index);
    }
    // ci-policy already owns these required leaves. Reintroducing their shell
    // commands repeats the same source scans, rather than adding qualification.
    // The PR evidence job (#20606) must not repeat them either.
    let evidence_blocks: Vec<_> = job_body(workflow, "pr-evidence")
        .unwrap_or_default()
        .split("\n      - ")
        .skip(1)
        .collect();
    for command in COLLECTED_POLICY_COMMANDS {
        if blocks.iter().chain(&evidence_blocks).any(|block| {
            block.lines().any(|line| {
                let line = line.trim();
                !line.starts_with('#') && line.contains(&format!("cargo xtask {command}"))
            })
        }) {
            findings.push(format!("{command}: already executed by ci-policy"));
        }
    }
    if workflow.lines().any(|line| {
        let line = line.trim();
        matches!(
            line.strip_prefix("run: ").unwrap_or(line),
            "cargo xtask goldens check" | "cargo xtask fixtures"
        )
    }) {
        findings
            .push("goldens_fixtures: standalone producer repeats fixture evaluation".to_owned());
    }
    for (name, id) in [
        ("Prepare independent user-text base", "user_text_base"),
        (
            "Recover pinned base compiler arity if needed",
            "user_text_recovery",
        ),
        (
            "User-text goldens judged by the merge-base matcher",
            "user_text_matcher",
        ),
    ] {
        let matches: Vec<_> = blocks
            .iter()
            .filter(|block| block.lines().next() == Some(&format!("name: {name}")))
            .collect();
        if matches.len() != 1 || step_id(matches[0]) != Some(id) {
            findings.push(format!("{name}: expected unique step with id {id}"));
        }
    }
    let summaries: Vec<_> = blocks
        .iter()
        .filter(|block| step_id(block) == Some("gate_summary"))
        .collect();
    if summaries.len() != 1 {
        findings.push("summary: expected one step".to_owned());
        return findings;
    }
    let Some(summary) = summaries.first() else {
        return findings;
    };
    if !summary.lines().any(|line| line == "        if: always()") {
        findings.push("summary: must run after non-success".to_owned());
    }
    for id in REQUIRED_GATES.iter().map(|(id, _)| *id) {
        let variable = format!("{}_RESULT", id.replace('-', "_").to_ascii_uppercase());
        let binding = format!("          {variable}: ${{{{ steps.{id}.outcome }}}}");
        let row =
            format!("            printf '| {id} | %s |\\n' \"${{{variable}:-not_reported}}\"");
        if !summary.lines().any(|line| line == binding) || !summary.lines().any(|line| line == row)
        {
            findings.push(format!("summary: {id} must retain its actual outcome"));
        }
    }
    for id in ["user_text_base", "user_text_recovery", "user_text_matcher"] {
        let variable = format!("{}_RESULT", id.to_ascii_uppercase());
        let binding = format!("          {variable}: ${{{{ steps.{id}.outcome }}}}");
        if !summary.lines().any(|line| line == binding) {
            findings.push(format!("summary: {id} must bind its actual outcome"));
        }
    }
    findings.extend(pr_evidence_job_violations(workflow));
    for id in ["dependencies", "process_policy", "network_policy"] {
        if summary.contains(&format!("steps.{id}.outcome"))
            || summary.contains(&format!("| {id} |"))
        {
            findings.push(format!("summary: {id} has no separate execution outcome"));
        }
    }
    findings
}

/// The header of the PR evidence job (#20606), up to `steps:`. It names no
/// `needs`, so it runs beside the gates, and no job-level `if:`, so it cannot
/// be skipped into a success.
const PR_EVIDENCE_JOB_HEADER: &[&str] = &[
    "name: PR evidence",
    "runs-on: ${{ fromJSON(inputs.runner-config) }}",
    "timeout-minutes: ${{ inputs.job-timeout-minutes }}",
    "permissions:",
    "contents: read",
    "actions: read",
    "checks: read",
    "outputs:",
    "pr_evidence: ${{ steps.pr_evidence.outputs.evidence }}",
    "env:",
    "CARGO_BUILD_JOBS: ${{ inputs.cargo-build-jobs }}",
    "CARGO_TERM_COLOR: always",
    "steps:",
];
const PR_EVIDENCE_IF: &str =
    "if: github.event_name == 'pull_request' || github.event_name == 'merge_group'";
/// Every step in order with its only allowed `if:`. The guards, the admitted
/// binding, the producers and the sweep carry none beyond the event condition.
const PR_EVIDENCE_STEPS: &[(&str, Option<&str>)] = &[
    (
        "uses: actions/checkout@d23441a48e516b6c34aea4fa41551a30e30af803 # v6.1.0",
        None,
    ),
    (
        "name: Check native queue group before PR evidence setup",
        None,
    ),
    ("name: Verify admitted integration before proof", None),
    ("name: Isolate hosted Rust toolchain", Some(HOSTED_ONLY_IF)),
    (
        "uses: dtolnay/rust-toolchain@683b588c487a69d01f6c6ddf40f036ff682cc2c8 # v1",
        None,
    ),
    ("name: Verify hosted Rust toolchain", Some(HOSTED_ONLY_IF)),
    (
        "name: Align hosted dev and test debug settings",
        Some(HOSTED_ONLY_IF),
    ),
    ("name: Restore hosted Rust cache", Some(HOSTED_ONLY_IF)),
    (
        "name: Add swap headroom for the memory-heavy builds",
        Some(HOSTED_ONLY_IF),
    ),
    (
        "name: Fetch locked dependencies for PR evidence",
        Some(PR_EVIDENCE_IF),
    ),
    ("name: Build the PR evidence producer", Some(PR_EVIDENCE_IF)),
    ("name: Check native queue group before PR evidence", None),
    ("name: PR evidence", Some(PR_EVIDENCE_IF)),
    ("name: Schema producer sweep of PR evidence", None),
    ("name: Write PR evidence summary", Some("if: always()")),
    (
        "name: Upload PR evidence",
        Some("if: failure() || inputs.upload-success-artifacts"),
    ),
    (
        "name: Check native queue group before Perl library tests",
        Some("if: ${{ !cancelled() && (github.event_name != 'merge_group' || success()) }}"),
    ),
    (
        "name: Perl adapter library tests (lang-perl)",
        Some(
            "if: ${{ !cancelled() && (github.event_name != 'merge_group' || success()) && steps.queue-perl-current.outcome == 'success' }}",
        ),
    ),
];
const HOSTED_ONLY_IF: &str = "if: ${{ !inputs.use-scratch }}";
/// Steps the evidence job must keep identical to the gates job's own.
const SHARED_SETUP_STEPS: &[&str] = &[
    "uses: actions/checkout@d23441a48e516b6c34aea4fa41551a30e30af803 # v6.1.0",
    "name: Verify admitted integration before proof",
    "name: Isolate hosted Rust toolchain",
    "name: Verify hosted Rust toolchain",
    "name: Align hosted dev and test debug settings",
    "name: Add swap headroom for the memory-heavy builds",
];
/// The whole `run:` block, not its tail: an early `exit 0` anywhere before the
/// producers would skip them on a green step.
const PR_EVIDENCE_SCRIPT: &str = r####"          # #12437: the diff-scoped producers below do not apply to a history-sync
          # merge. The record binds tested G (this checkout) to admitted H and
          # declared S/B: G's parents are (base tip, H), B is in the base tip, S is
          # in H but not the base tip. The Result accepts it only for that H.
          if [ "$ADMISSION_REASON" = history_sync_admitted ]; then
            bind() { echo "::error::history-sync binding refused: $1"; exit 1; }
            s="${SYNC_SOURCE##*@}" g="$(git rev-parse HEAD)" rc=0
            [ "$EVENT_NAME" = pull_request ] && [[ "$HEAD_SHA" =~ ^[0-9a-f]{40}$ && "$s" =~ ^[0-9a-f]{40}$ && "$SYNC_BASE" =~ ^[0-9a-f]{40}$ ]] && [ "$ADMISSION_HEAD" = "$HEAD_SHA" ] || bind "admitted head '$ADMISSION_HEAD' / S '$s' / B '$SYNC_BASE' do not bind this $EVENT_NAME head '$HEAD_SHA'"
            [ "$(git rev-parse --verify -q "$g^2")" = "$HEAD_SHA" ] && [ -z "$(git rev-parse -q --verify "$g^3")" ] || bind "tested commit $g is not the base tip merged with H $HEAD_SHA"
            git merge-base --is-ancestor "$SYNC_BASE" "$g^1" && git merge-base --is-ancestor "$s" "$HEAD_SHA" || bind "B $SYNC_BASE is not in the tested base tip or S $s is not in H"
            git merge-base --is-ancestor "$s" "$g^1" || rc=$?
            [ "$rc" -eq 1 ] || bind "S $s is already in the tested base tip (or ancestry is unreadable)"
            mkdir -p target/ripr/pr
            jq -n --arg head "$HEAD_SHA" --arg g "$g" --arg s "$SYNC_SOURCE" --arg b "$SYNC_BASE" '{status: "not_applicable", reason: "history_sync", issue: 12437, head: $head, tested_commit: $g, source: $s, destination_base: $b, skipped: ["ripr-pr", "ripr-pr --check", "ripr-review-comments", "impacted-evidence", "ripr-pr-summary", "ripr-annotations", "schema sweep pr-evidence/review-comments rows"]}' > target/ripr/pr/not-applicable.json
            echo "::notice title=PR evidence not_applicable: history_sync::diff-scoped PR evidence is not applicable to history-sync head $HEAD_SHA (tested $g); every other gate ran (#12437)"
            { echo "### PR evidence"; echo ""; echo "- status: \`not_applicable\`"; echo "- reason: \`history_sync\`"; echo "- head: \`$HEAD_SHA\`; tested: \`$g\`; source: \`$SYNC_SOURCE\`; destination base: \`$SYNC_BASE\`"; } >> "$GITHUB_STEP_SUMMARY"
            echo "evidence=not_applicable:history_sync:$HEAD_SHA" >> "$GITHUB_OUTPUT"
            exit 0
          fi
          # #15217: a verified relocation moves inline test bodies out of line token for
          # token, so these diff-scoped producers have no changed behavior to read.
          if [ "$ADMISSION_REASON" = mechanical_relocation_admitted ]; then
            [[ "$ADMISSION_HEAD" =~ ^[0-9a-f]{40}$ ]] && { [ "$EVENT_NAME" != pull_request ] || [ "$ADMISSION_HEAD" = "$HEAD_SHA" ]; } || { echo "::error::relocation binding refused: admitted head '$ADMISSION_HEAD' does not bind this $EVENT_NAME head '$HEAD_SHA'"; exit 1; }
            mkdir -p target/ripr/pr
            jq -n --arg head "$ADMISSION_HEAD" --arg tested "$HEAD_SHA" '{status: "not_applicable", reason: "mechanical_relocation", issue: 15217, head: $head, tested_commit: $tested, skipped: ["ripr-pr", "ripr-pr --check", "ripr-review-comments", "impacted-evidence", "ripr-pr-summary", "ripr-annotations", "schema sweep pr-evidence/review-comments rows"]}' > target/ripr/pr/not-applicable.json
            echo "::notice title=PR evidence not_applicable: mechanical_relocation::diff-scoped PR evidence is not applicable to verified relocation head $ADMISSION_HEAD (tested $HEAD_SHA); every other gate ran (#15217)"
            { echo "### PR evidence"; echo ""; echo "- status: \`not_applicable\`"; echo "- reason: \`mechanical_relocation\`"; echo "- head: \`$ADMISSION_HEAD\`; tested: \`$HEAD_SHA\`"; } >> "$GITHUB_STEP_SUMMARY"
            echo "evidence=not_applicable:mechanical_relocation:$ADMISSION_HEAD" >> "$GITHUB_OUTPUT"
            exit 0
          fi
          cargo xtask ripr-pr --base "$BASE_SHA" --head "$HEAD_SHA"
          cargo xtask ripr-pr --base "$BASE_SHA" --head "$HEAD_SHA" --check
          cargo xtask ripr-review-comments --base "$BASE_SHA" --head "$HEAD_SHA" --check-output target/ripr/pr/check.json
          cargo xtask ripr-review-comments --base "$BASE_SHA" --head "$HEAD_SHA" --check --check-output target/ripr/pr/check.json
          cargo xtask impacted-evidence
          cargo xtask impacted-evidence --check
          cargo xtask ripr-pr-summary
          cargo xtask ripr-pr-summary --check
          cargo xtask ripr-annotations
          cargo xtask ripr-annotations --check
          echo "evidence=produced" >> "$GITHUB_OUTPUT"
"####;
const PR_SCHEMA_SWEEP_SCRIPT: &[&str] = &[
    "# Only the typed not_applicable records (#12437, #15217) withhold the PR rows.",
    "if { [ \"$EVENT_NAME\" = \"pull_request\" ] || [ \"$EVENT_NAME\" = \"merge_group\" ]; } && [[ \"$PR_EVIDENCE\" != not_applicable:* ]]; then",
    "cargo xtask schema-producer-sweep \\",
    "--artifact schemas/ripr/pr-evidence.schema.json=target/ripr/pr/repo-exposure.json \\",
    "--artifact schemas/ripr/review-comments.schema.json=target/ripr/review/comments.json",
    "else",
    "echo \"PR rows withheld for $EVENT_NAME: ${PR_EVIDENCE:-no PR subject}\"",
    "fi",
];

/// A job's steps, without the blank and comment lines that introduce the next.
fn job_steps(body: &str) -> Vec<String> {
    body.split("\n      - ")
        .skip(1)
        .map(|block| {
            let mut lines: Vec<_> = block.lines().collect();
            while lines
                .last()
                .is_some_and(|line| line.trim().is_empty() || line.trim_start().starts_with('#'))
            {
                lines.pop();
            }
            lines.join("\n")
        })
        .collect()
}

fn step_titled<'a>(steps: &'a [String], title: &str) -> Option<&'a str> {
    let mut matches = steps
        .iter()
        .filter(|step| step.lines().next() == Some(title));
    let found = matches.next()?;
    matches.next().is_none().then_some(found.as_str())
}

/// Trimmed nonblank lines of a step's `run: |` block.
fn run_lines(step: &str) -> Vec<&str> {
    step.split_once("        run: |\n")
        .map(|(_, script)| script.lines().map(str::trim).collect::<Vec<_>>())
        .unwrap_or_default()
        .into_iter()
        .filter(|line| !line.is_empty())
        .collect()
}

/// #20606: PR evidence runs in its own job. Everything the step needed in the
/// gates job (queue guards, admitted binding, setup) and everything that read
/// its files must be in that job, and the workflow output must come from it.
fn pr_evidence_job_violations(workflow: &str) -> Vec<String> {
    let mut findings = Vec::new();
    let (Some(gates), Some(job)) = (
        job_body(workflow, "rust-gates"),
        job_body(workflow, "pr-evidence"),
    ) else {
        return vec!["pr-evidence: expected one gates job and one evidence job".to_owned()];
    };
    if gates.contains("steps.pr_evidence")
        || gates.contains("cargo xtask ripr-pr")
        || gates.contains("target/ripr/pr/")
    {
        findings.push("pr-evidence: the gates job must not run or read PR evidence".to_owned());
    }
    // The upload action roots an artifact at the common ancestor of its paths, so
    // one path outside target/ripr/ keeps the published `ripr/reports/` layout.
    if !step_titled(&job_steps(gates), "name: Upload RIPR reports").is_some_and(|upload| {
        upload.contains(
            "          path: |\n            target/ripr/reports/\n            target/ripr/receipts/\n            target/nextest/ci/run-context.txt\n          if-no-files-found: ignore\n",
        )
    }) {
        findings.push("pr-evidence: the gates artifact must keep its target/ root".to_owned());
    }
    let wiring = "        value: ${{ jobs.pr-evidence.outputs.pr_evidence }}";
    if workflow.lines().filter(|line| *line == wiring).count() != 1
        || workflow.contains("jobs.rust-gates.outputs.pr_evidence")
    {
        findings
            .push("pr-evidence: the workflow output must come from the evidence job".to_owned());
    }
    let header: Vec<_> = job
        .lines()
        .take_while(|line| !line.starts_with("      - "))
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .collect();
    if header != PR_EVIDENCE_JOB_HEADER {
        findings.push(format!("pr-evidence: job header changed: {header:?}"));
    }
    for forbidden in ["continue-on-error", "/mnt/ci-scratch", "needs:"] {
        if job
            .lines()
            .any(|line| !line.trim_start().starts_with('#') && line.contains(forbidden))
        {
            findings.push(format!("pr-evidence: must not contain `{forbidden}`"));
        }
    }
    let steps = job_steps(job);
    let gate_steps = job_steps(gates);
    let layout: Vec<_> = steps
        .iter()
        .map(|step| {
            let conditions: Vec<_> = step
                .lines()
                .filter(|line| line.starts_with("        if:"))
                .map(str::trim)
                .collect();
            (step.lines().next().unwrap_or_default(), conditions)
        })
        .collect();
    let expected: Vec<_> = PR_EVIDENCE_STEPS
        .iter()
        .map(|(title, condition)| (*title, condition.iter().copied().collect::<Vec<_>>()))
        .collect();
    if layout != expected {
        findings.push("pr-evidence: step order or step conditions changed".to_owned());
    }
    // Only the guard before the producers reads the groups ahead (#17438), as in
    // the gates job, whose setup guard does not either.
    for (title, inputs) in [
        (
            "name: Check native queue group before PR evidence setup",
            "",
        ),
        (
            "name: Check native queue group before PR evidence",
            "\n        with:\n          predecessors: 'true'",
        ),
    ] {
        let guard = format!("{title}\n        uses: ./.github/actions/queue-group-current{inputs}");
        if step_titled(&steps, title) != Some(guard.as_str()) {
            findings.push(format!("pr-evidence: `{title}` must be the native guard"));
        }
    }
    for title in SHARED_SETUP_STEPS {
        let own = step_titled(&steps, title);
        if own.is_none() || own != step_titled(&gate_steps, title) {
            findings.push(format!(
                "pr-evidence: `{title}` must equal the gates job's step"
            ));
        }
    }
    let evidence = step_titled(&steps, "name: PR evidence").unwrap_or_default();
    let script = evidence.split_once("        run: |\n").map(|(_, run)| run);
    if step_id(evidence) != Some("pr_evidence") || script != Some(PR_EVIDENCE_SCRIPT.trim_end()) {
        findings.push("pr-evidence: producer commands changed".to_owned());
    }
    for binding in [
        "          BASE_SHA: ${{ steps.admitted.outputs.base || github.event.pull_request.base.sha || github.event.merge_group.base_sha }}",
        "          HEAD_SHA: ${{ steps.admitted.outputs.head || github.event.pull_request.head.sha || github.event.merge_group.head_sha }}",
    ] {
        if !evidence.lines().any(|line| line == binding) {
            findings.push("pr-evidence: must prefer the admitted identities".to_owned());
        }
    }
    // Without this limit both snapshots run to their 120 s timeout on this
    // tree and give nothing (#16627).
    if !evidence
        .lines()
        .any(|line| line == "          RIPR_PILOT_MAX_COLD_FILES: \"5000\"")
    {
        findings.push("pr-evidence: must limit the cold snapshots".to_owned());
    }
    let sweep =
        step_titled(&steps, "name: Schema producer sweep of PR evidence").unwrap_or_default();
    if step_id(sweep) != Some("pr_schema_sweep")
        || run_lines(sweep) != PR_SCHEMA_SWEEP_SCRIPT
        || !sweep.contains("          EVENT_NAME: ${{ github.event_name }}\n")
        || !sweep.contains("          PR_EVIDENCE: ${{ steps.pr_evidence.outputs.evidence }}\n")
    {
        findings.push("pr-evidence: the PR schema rows must read this run's bytes".to_owned());
    }
    let build = step_titled(&steps, "name: Build the PR evidence producer").unwrap_or_default();
    if !build.ends_with("\n        run: cargo build --locked -p ripr") {
        findings.push("pr-evidence: the producer build changed".to_owned());
    }
    // The two pr_evidence rows share one printf. Pin both argument positions so
    // the compact form cannot swap or fabricate the required outcome.
    let summary = step_titled(&steps, "name: Write PR evidence summary").unwrap_or_default();
    for line in [
        "          PR_EVIDENCE_RESULT: ${{ steps.pr_evidence.outcome }}".to_owned(),
        "          PR_EVIDENCE_SCOPE: ${{ steps.pr_evidence.outputs.evidence }}".to_owned(),
        "          PR_SCHEMA_SWEEP_RESULT: ${{ steps.pr_schema_sweep.outcome }}".to_owned(),
        format!("            {COMBINED_PR_EVIDENCE_PRINTF}"),
        "            printf '| pr_schema_sweep | %s |\\n' \"${PR_SCHEMA_SWEEP_RESULT:-not_reported}\"".to_owned(),
    ] {
        if !summary.lines().any(|candidate| candidate == line) {
            findings.push(format!("summary: pr_evidence lost `{}`", line.trim()));
        }
    }
    let upload = step_titled(&steps, "name: Upload PR evidence").unwrap_or_default();
    for line in [
        "          name: ${{ inputs.artifact-name }}-pr-evidence",
        "            target/ripr/reports/",
        "            target/ripr/pr/",
        "            target/ripr/review/",
        "            target/xtask/impacted-evidence/",
    ] {
        if !upload.lines().any(|candidate| candidate == line) {
            findings.push(format!("pr-evidence: upload lost `{}`", line.trim()));
        }
    }
    findings
}

fn policy_owner_violations(source: &str, collect_all: &str) -> Vec<String> {
    let mut findings = Vec::new();
    let policy = source
        .split_once("fn precommit_policy(")
        .and_then(|(_, tail)| tail.split_once(") -> Result<(), String> {"))
        .and_then(|(_, tail)| tail.split_once("\n/// Prefix of a `precommit` failure"))
        .map(|(body, _)| body)
        .unwrap_or_default();
    if !policy.contains("if collect_all {\n        policy::check_policy_all()?;\n    } else {") {
        findings.push("ci-policy: collect-all errors must propagate".to_owned());
    }
    let remaining = source
        .split_once("fn precommit_policy_remaining(")
        .and_then(|(_, tail)| tail.split_once(") -> Result<(), String> {"))
        .and_then(|(_, tail)| tail.split_once("\n/// Output-surface diffs"))
        .map(|(body, _)| body)
        .unwrap_or_default();
    // This small owner contains no brace-bearing strings. Count the retained
    // statement at function scope, not inside local-only or optional branches.
    let mut depth = 0isize;
    let mut dependencies = 0;
    for line in remaining.lines().map(str::trim) {
        if line.starts_with("//") {
            continue;
        }
        if depth == 0 && line == "check_dependencies()?;" {
            dependencies += 1;
        }
        depth += line.matches('{').count() as isize - line.matches('}').count() as isize;
    }
    if dependencies != 1 {
        findings.push("ci-policy: dependencies must execute once and propagate errors".to_owned());
    }
    let outcomes = collect_all
        .split_once("let outcomes = [")
        .and_then(|(_, tail)| tail.split_once("];"))
        .map(|(body, _)| body)
        .unwrap_or_default();
    for (command, call) in [
        ("check-process-policy", "check_process_policy"),
        ("check-network-policy", "check_network_policy"),
    ] {
        let expected = format!("(\"{command}\", {call}()),");
        if outcomes
            .lines()
            .map(str::trim)
            .filter(|line| *line == expected.as_str())
            .count()
            != 1
        {
            findings.push(format!(
                "ci-policy: {command} must execute once in collect-all"
            ));
        }
    }
    findings
}

#[test]
fn rust_gate_workflow_preserves_complete_ordered_command_inventory() {
    let findings = contract_violations(WORKFLOW);
    assert!(findings.is_empty(), "{findings:?}");
}

#[test]
fn shared_golden_fixture_producer_cannot_drop_either_obligation_or_run_twice() {
    let joint = "cargo xtask goldens check-with-fixtures";
    for command in ["cargo xtask goldens check", "cargo xtask fixtures"] {
        let changed = WORKFLOW.replace(joint, command);
        assert_ne!(changed, WORKFLOW);
        assert!(
            contract_violations(&changed)
                .contains(&"goldens_fixtures: exact command missing".to_owned())
        );
    }
    for changed in [
        WORKFLOW.replace(joint, &format!("{joint} || true")),
        format!("{WORKFLOW}\n          {joint}\n"),
        format!("{WORKFLOW}\n        run: cargo xtask goldens check\n"),
        format!("{WORKFLOW}\n        run: cargo xtask fixtures\n"),
        WORKFLOW.replace(
            "        id: goldens_fixtures",
            "        id: goldens_fixtures\n        if: false",
        ),
    ] {
        assert_ne!(changed, WORKFLOW);
        assert!(!contract_violations(&changed).is_empty());
    }
}

#[test]
fn shared_golden_fixture_summary_must_report_its_actual_combined_outcome() {
    for replacement in [
        "success",
        "steps.precommit.outcome",
        "steps.fixtures.outcome",
    ] {
        let changed = WORKFLOW.replace("steps.goldens_fixtures.outcome", replacement);
        assert_ne!(changed, WORKFLOW);
        assert!(
            contract_violations(&changed)
                .contains(&"summary: goldens_fixtures must retain its actual outcome".to_owned())
        );
    }
}

#[test]
fn user_text_summary_rejects_missing_or_swapped_outcome_bindings() {
    for id in ["user_text_base", "user_text_recovery", "user_text_matcher"] {
        let binding = format!("steps.{id}.outcome");
        for replacement in ["success", "steps.precommit.outcome"] {
            let changed = WORKFLOW.replace(&binding, replacement);
            assert_ne!(changed, WORKFLOW);
            assert!(
                contract_violations(&changed)
                    .contains(&format!("summary: {id} must bind its actual outcome"))
            );
        }
        let step = format!("        id: {id}");
        let changed = WORKFLOW.replace(&step, "        id: wrong_step");
        assert_ne!(changed, WORKFLOW);
        assert!(
            contract_violations(&changed)
                .iter()
                .any(|finding| finding.contains(id))
        );
    }
}

#[cfg(unix)]
struct SummaryScratch(std::path::PathBuf);

#[cfg(unix)]
impl SummaryScratch {
    fn new(case: &str) -> std::io::Result<Self> {
        let path = std::env::temp_dir().join(format!(
            "ripr-user-text-summary-{}-{case}",
            std::process::id()
        ));
        std::fs::File::create_new(&path)?;
        Ok(Self(path))
    }
}

#[cfg(unix)]
impl Drop for SummaryScratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

#[cfg(unix)]
#[test]
fn user_text_summary_reports_each_actual_outcome_and_missing_value()
-> Result<(), Box<dyn std::error::Error>> {
    use std::fs;
    use std::process::Command;

    let summary = WORKFLOW
        .split("\n      - ")
        .find(|block| step_id(block) == Some("gate_summary"))
        .ok_or("gate summary missing")?;
    let script = summary
        .split_once("        run: |\n")
        .ok_or("summary shell missing")?
        .1
        .lines()
        .map(|line| line.strip_prefix("          ").unwrap_or(line))
        .collect::<Vec<_>>()
        .join("\n");
    let variables = [
        "USER_TEXT_BASE_RESULT",
        "USER_TEXT_RECOVERY_RESULT",
        "USER_TEXT_MATCHER_RESULT",
    ];
    let labels = ["user_text_base", "user_text_recovery", "user_text_matcher"];
    let scratch = SummaryScratch::new("outcomes")?;
    let path = &scratch.0;
    for target in 0..3 {
        for outcome in ["success", "failure", "skipped", "cancelled", ""] {
            let mut command = Command::new("bash");
            command
                .arg("-eo")
                .arg("pipefail")
                .arg("-c")
                .arg(&script)
                .env_clear()
                .env("GITHUB_STEP_SUMMARY", path)
                .env("GITHUB_SHA", "workflow-sha")
                .env("SUBJECT_HEAD", "subject-head")
                .env("INTEGRATION_SUBJECT", "integration-sha")
                .env("INTEGRATION_TREE", "integration-tree")
                .env("GITHUB_RUN_ID", "run-id")
                .env("GITHUB_RUN_ATTEMPT", "attempt-id")
                .env("EXECUTION_ROUTE", "route")
                .env("PRECOMMIT_RESULT", "skipped");
            for (index, variable) in variables.iter().enumerate() {
                if index != target || !outcome.is_empty() {
                    command.env(variable, if index == target { outcome } else { "success" });
                }
            }
            fs::write(path, "")?;
            assert!(command.status()?.success());
            let rendered = fs::read_to_string(path)?;
            for (index, label) in labels.iter().enumerate() {
                let expected = if index == target {
                    if outcome.is_empty() {
                        "not_reported"
                    } else {
                        outcome
                    }
                } else {
                    "success"
                };
                assert!(
                    rendered.contains(&format!("| {label} | {expected} |")),
                    "missing or wrong row: {rendered}"
                );
            }
            for expected in [
                "workflow-sha",
                "subject-head",
                "integration-sha",
                "integration-tree",
                "run-id",
                "attempt-id",
                "route",
                "| precommit | skipped |",
            ] {
                assert!(
                    rendered.contains(expected),
                    "missing identity or downstream result {expected}: {rendered}"
                );
            }
        }
    }
    fs::remove_file(path)?;
    Ok(())
}

#[cfg(unix)]
#[test]
fn user_text_summary_scratch_cleans_up_on_success_error_and_unwind()
-> Result<(), Box<dyn std::error::Error>> {
    let scratch = SummaryScratch::new("normal")?;
    let normal_path = scratch.0.clone();
    drop(scratch);
    assert!(!normal_path.exists());

    let error_path = std::env::temp_dir().join(format!(
        "ripr-user-text-summary-{}-error",
        std::process::id()
    ));
    let error = (|| -> std::io::Result<()> {
        let scratch = SummaryScratch::new("error")?;
        // Pin the exact scratch path so a naming-scheme change cannot let the
        // error and unwind arms inspect an unrelated path.
        assert_eq!(scratch.0, error_path);
        assert!(error_path.exists());
        Err(std::io::Error::other("injected error"))
    })();
    assert!(matches!(error, Err(ref error) if error.to_string() == "injected error"));
    assert!(!error_path.exists());

    let unwind_path = std::env::temp_dir().join(format!(
        "ripr-user-text-summary-{}-unwind",
        std::process::id()
    ));
    let unwind = std::panic::catch_unwind(|| -> std::io::Result<()> {
        let scratch = SummaryScratch::new("unwind")?;
        assert_eq!(scratch.0, unwind_path);
        assert!(unwind_path.exists());
        std::panic::resume_unwind(Box::new("injected unwind"));
    });
    // `assert!(x.is_err())` trips clippy::assertions_on_result_states and
    // `unwrap_err` trips clippy::unwrap_used; `matches!` keeps the intent and
    // pins the injected payload so an unrelated panic cannot pass as it.
    assert!(matches!(unwind, Err(ref payload)
        if payload.downcast_ref::<&str>() == Some(&"injected unwind")));
    assert!(!unwind_path.exists());
    Ok(())
}

#[cfg(unix)]
#[test]
fn user_text_summary_scratch_preserves_replacement_directory()
-> Result<(), Box<dyn std::error::Error>> {
    use std::fs;

    let scratch = SummaryScratch::new("replacement")?;
    let replacement = scratch.0.clone();
    fs::remove_file(&replacement)?;
    fs::create_dir(&replacement)?;
    let sentinel = replacement.join("summary.md");
    fs::write(&sentinel, "must survive")?;
    drop(scratch);
    assert_eq!(fs::read_to_string(&sentinel)?, "must survive");
    fs::remove_file(sentinel)?;
    fs::remove_dir(replacement)?;
    Ok(())
}

#[test]
fn verdict_corpus_gate_cannot_be_replaced_by_check_affected() {
    let changed = WORKFLOW.replace(
        "cargo xtask verdict-corpus check-all",
        "cargo xtask verdict-corpus check-affected",
    );
    assert_ne!(changed, WORKFLOW);
    let findings = contract_violations(&changed);
    assert!(
        findings.contains(&"verdict_corpus: exact command missing".to_owned()),
        "{findings:?}"
    );
}

#[test]
fn rust_gate_workflow_rejects_missing_required_command() {
    let changed = WORKFLOW.replace(CI_POLICY_COMMAND, "echo policy omitted");
    let findings = contract_violations(&changed);
    assert!(findings.contains(&"precommit: exact command missing".to_owned()));
}

#[test]
fn rust_gate_workflow_rejects_repeated_collected_policy_commands() {
    for command in COLLECTED_POLICY_COMMANDS {
        let step = format!("      - run: cargo xtask {command}\n");
        for changed in [
            // The last job of the file, PR evidence, then the gates job.
            format!("{WORKFLOW}\n{step}"),
            WORKFLOW.replacen(
                "      - name: Required Rust doctests\n",
                &format!("{step}\n      - name: Required Rust doctests\n"),
                1,
            ),
        ] {
            assert_ne!(changed, WORKFLOW);
            assert!(
                contract_violations(&changed)
                    .contains(&format!("{command}: already executed by ci-policy"))
            );
        }
    }
}

#[test]
fn rust_gate_policy_owner_accepts_compatible_signature_changes() -> Result<(), String> {
    let (_, tail) = POLICY_SOURCE
        .split_once("fn precommit_policy(")
        .ok_or("precommit_policy function is missing")?;
    let (parameters, _) = tail
        .split_once(") -> Result<(), String> {")
        .ok_or("precommit_policy body is missing")?;
    let original = format!("fn precommit_policy({parameters}) -> Result<(), String> {{");
    assert_eq!(POLICY_SOURCE.matches(&original).count(), 1);
    for signature in [
        "fn precommit_policy(collect_all: bool) -> Result<(), String> {",
        "fn precommit_policy(\n    collect_all: bool,\n    coverage: policy::CoverageEnumeration,\n) -> Result<(), String> {",
    ] {
        let changed = POLICY_SOURCE.replacen(&original, signature, 1);
        assert!(policy_owner_violations(&changed, COLLECT_ALL_SOURCE).is_empty());
        for replacement in [
            "let _ = policy::check_policy_all();",
            "Ok::<(), String>(())?;",
        ] {
            let omitted = changed.replacen("policy::check_policy_all()?;", replacement, 1);
            assert_ne!(omitted, changed);
            assert!(!policy_owner_violations(&omitted, COLLECT_ALL_SOURCE).is_empty());
        }
    }
    Ok(())
}

#[test]
fn rust_gate_workflow_keeps_collected_policy_owners_required() {
    assert!(policy_owner_violations(POLICY_SOURCE, COLLECT_ALL_SOURCE).is_empty());
    for replacement in [
        "",
        "let _ = check_dependencies();",
        "if !collect_all { check_dependencies()?; }",
        "check_dependencies()?;\n    check_dependencies()?;",
    ] {
        let changed = POLICY_SOURCE.replacen("    check_dependencies()?;", replacement, 1);
        assert_ne!(changed, POLICY_SOURCE);
        assert!(!policy_owner_violations(&changed, COLLECT_ALL_SOURCE).is_empty());
    }
    for replacement in [
        "let _ = policy::check_policy_all();",
        "Ok::<(), String>(())?;",
    ] {
        let changed = POLICY_SOURCE.replacen("policy::check_policy_all()?;", replacement, 1);
        assert_ne!(changed, POLICY_SOURCE);
        assert!(!policy_owner_violations(&changed, COLLECT_ALL_SOURCE).is_empty());
    }
    for (command, call) in [
        ("check-process-policy", "check_process_policy"),
        ("check-network-policy", "check_network_policy"),
    ] {
        let original = format!("(\"{command}\", {call}()),");
        for replacement in [
            String::new(),
            format!("(\"{command}\", Ok(())),"),
            format!("{original}\n        {original}"),
        ] {
            let changed = COLLECT_ALL_SOURCE.replace(&original, &replacement);
            assert_ne!(changed, COLLECT_ALL_SOURCE);
            assert!(!policy_owner_violations(POLICY_SOURCE, &changed).is_empty());
        }
    }
}

#[test]
fn rust_gate_workflow_rejects_optional_ci_policy_and_invented_leaf_outcomes() {
    for extra in ["        if: false", "        continue-on-error: true"] {
        let changed = WORKFLOW.replace(
            "        id: precommit",
            &format!("        id: precommit\n{extra}"),
        );
        assert!(
            contract_violations(&changed)
                .contains(&"precommit: required step must remain unconditional".to_owned())
        );
    }
    let summary_header = "            printf '| Gate | Outcome |\\n| --- | --- |\\n'";
    // The gates job's own table comes first; the PR evidence job has another.
    let gates = job_body(WORKFLOW, "rust-gates").unwrap_or_default();
    assert_eq!(gates.matches(summary_header).count(), 1);
    for id in ["dependencies", "process_policy", "network_policy"] {
        let changed = WORKFLOW.replacen(
            summary_header,
            &format!("{summary_header}\n            printf '| {id} | success |\\n'"),
            1,
        );
        assert_ne!(changed, WORKFLOW);
        assert!(
            contract_violations(&changed)
                .contains(&format!("summary: {id} has no separate execution outcome"))
        );
    }
}

#[test]
fn rust_gate_workflow_rejects_duplicate_required_command() {
    let changed = format!(
        "{WORKFLOW}\n      - name: Duplicate tests\n        run: cargo nextest run --workspace --profile ci\n"
    );
    let findings = contract_violations(&changed);
    assert!(findings.contains(&"rust-tests: expected one command invocation".to_owned()));
}

#[test]
fn hosted_formatting_cannot_disappear_when_ci_policy_omits_its_duplicate() {
    for changed in [
        WORKFLOW.replace("            cargo fmt --check", "            true"),
        WORKFLOW.replace(
            "        id: formatting",
            "        id: formatting\n        if: false",
        ),
        WORKFLOW.replace(
            "        id: formatting",
            "        id: formatting\n        continue-on-error: true",
        ),
        WORKFLOW.replace("cargo fmt --check", "cargo fmt --check || true"),
        format!("{WORKFLOW}\n      - name: Duplicate formatter\n        run: cargo fmt --check\n"),
        WORKFLOW.replace(
            "FORMATTING_RESULT: ${{ steps.formatting.outcome }}",
            "FORMATTING_RESULT: success",
        ),
    ] {
        assert_ne!(changed, WORKFLOW, "negative must change the real workflow");
        let findings = contract_violations(&changed);
        assert!(
            findings
                .iter()
                .any(|finding| finding.contains("formatting")),
            "missing, softened, duplicate or fabricated formatting accepted: {findings:?}"
        );
    }
}

#[test]
fn rust_gate_workflow_rejects_suppressed_or_optional_required_command() {
    for replacement in [
        "        id: rust-tests\n        continue-on-error: true",
        "        id: rust-tests\n        if: false",
    ] {
        let changed = WORKFLOW.replace("        id: rust-tests", replacement);
        let findings = contract_violations(&changed);
        assert!(
            findings.contains(&"rust-tests: required step must remain unconditional".to_owned())
        );
    }
    let changed = WORKFLOW.replace(
        "          cargo nextest run --workspace --profile ci",
        "          cargo nextest run --workspace --profile ci || true",
    );
    let findings = contract_violations(&changed);
    assert!(findings.contains(&"rust-tests: exact command missing".to_owned()));
}

#[test]
fn rust_gate_workflow_rejects_policy_after_workspace_tests() {
    let changed = WORKFLOW
        .replace("        id: precommit", "        id: swap")
        .replace("        id: rust-tests", "        id: precommit")
        .replace("        id: swap", "        id: rust-tests");
    let findings = contract_violations(&changed);
    assert!(
        findings
            .iter()
            .any(|finding| finding.ends_with("gate order changed"))
    );
}

#[test]
fn rust_gate_workflow_pins_fast_gates_before_workspace_tests() {
    for id in [
        "goldens_fixtures",
        "capability_producers",
        "capability_docs",
        "verdict_corpus",
    ] {
        let changed = WORKFLOW
            .replace(&format!("        id: {id}"), "        id: swap")
            .replace("        id: rust-tests", &format!("        id: {id}"))
            .replace("        id: swap", "        id: rust-tests");
        let findings = contract_violations(&changed);
        assert!(
            findings
                .iter()
                .any(|finding| finding.ends_with("gate order changed")),
            "{id} placed after the workspace tests was not rejected: {findings:?}"
        );
    }
}

#[test]
fn rust_gate_workflow_rejects_failure_only_summary() {
    let changed = WORKFLOW.replace(
        "        id: gate_summary\n        if: always()",
        "        id: gate_summary\n        if: failure()",
    );
    let findings = contract_violations(&changed);
    assert!(findings.contains(&"summary: must run after non-success".to_owned()));
}

#[test]
fn rust_gate_workflow_rejects_fabricated_success_or_missing_outcome() {
    for changed in [
        WORKFLOW.replace(
            "RUST_TESTS_RESULT: ${{ steps.rust-tests.outcome }}",
            "RUST_TESTS_RESULT: success",
        ),
        WORKFLOW.replace("${RUST_TESTS_RESULT:-not_reported}", "success"),
        WORKFLOW.replace(
            "${RUST_TESTS_RESULT:-not_reported}",
            "${RUST_TESTS_RESULT:-success}",
        ),
    ] {
        let findings = contract_violations(&changed);
        assert!(
            findings.contains(&"summary: rust-tests must retain its actual outcome".to_owned())
        );
    }
}

#[test]
fn combined_pr_evidence_summary_cannot_swap_or_fabricate_its_outcome() {
    for changed in [
        WORKFLOW.replace(
            COMBINED_PR_EVIDENCE_PRINTF,
            "printf '| pr_evidence | %s |\\n| pr_evidence scope | %s |\\n' \"success\" \"${PR_EVIDENCE_SCOPE:-not_reported}\"",
        ),
        WORKFLOW.replace(
            COMBINED_PR_EVIDENCE_PRINTF,
            "printf '| pr_evidence | %s |\\n| pr_evidence scope | %s |\\n' \"${PR_EVIDENCE_SCOPE:-not_reported}\" \"${PR_EVIDENCE_RESULT:-not_reported}\"",
        ),
        WORKFLOW.replace(
            "PR_EVIDENCE_SCOPE: ${{ steps.pr_evidence.outputs.evidence }}",
            "PR_EVIDENCE_SCOPE: fabricated",
        ),
    ] {
        assert_ne!(changed, WORKFLOW, "negative must mutate the current summary");
        let findings = contract_violations(&changed);
        assert!(
            findings.iter().any(|finding| finding.starts_with("summary: pr_evidence")),
            "fabricated summary was accepted: {findings:?}"
        );
    }
}

#[test]
fn pr_evidence_job_keeps_every_binding_of_the_former_gates_step() {
    assert_eq!(pr_evidence_job_violations(WORKFLOW), Vec::<String>::new());
}

/// Edits only the evidence job, so a control cannot pass by breaking the gates
/// job's copy of a shared line.
fn edit_evidence_job(from: &str, to: &str) -> Result<String, String> {
    let job = job_body(WORKFLOW, "pr-evidence").ok_or("missing evidence job")?;
    if !job.contains(from) {
        return Err(format!("control must engage: {from}"));
    }
    Ok(WORKFLOW.replacen(job, &job.replacen(from, to, 1), 1))
}

#[test]
fn pr_evidence_job_rejects_lost_guards_bindings_and_consumers() -> Result<(), String> {
    let guard = "        uses: ./.github/actions/queue-group-current\n";
    for (from, to, expected) in [
        // The two queue guards, removed, replaced or made skippable.
        (
            "      - name: Check native queue group before PR evidence setup\n        uses: ./.github/actions/queue-group-current\n",
            "",
            "step order",
        ),
        (
            "      - name: Check native queue group before PR evidence\n        uses: ./.github/actions/queue-group-current\n        with:\n          predecessors: 'true'\n",
            "",
            "step order",
        ),
        // #17438: evidence behind an entry already known to have failed.
        (
            "        with:\n          predecessors: 'true'\n",
            "",
            "`name: Check native queue group before PR evidence` must be the native guard",
        ),
        (
            "          predecessors: 'true'\n",
            "          predecessors: 'false'\n",
            "`name: Check native queue group before PR evidence` must be the native guard",
        ),
        (guard, "        run: 'true'\n", "must be the native guard"),
        (
            guard,
            "        if: false\n        uses: ./.github/actions/queue-group-current\n",
            "step order",
        ),
        // The admitted binding: renamed id, weakened body, dropped preference.
        (
            "        id: admitted\n",
            "        id: other\n",
            "must equal the gates job's step",
        ),
        (
            "              [[ \"$(git rev-parse 'HEAD^{tree}')\" == \"$ADMITTED_TREE\" ]]\n",
            "",
            "must equal the gates job's step",
        ),
        (
            "HEAD_SHA: ${{ steps.admitted.outputs.head || github.event.pull_request.head.sha || github.event.merge_group.head_sha }}",
            "HEAD_SHA: ${{ github.event.pull_request.head.sha || github.event.merge_group.head_sha }}",
            "must prefer the admitted identities",
        ),
        (
            "          RIPR_PILOT_MAX_COLD_FILES: \"5000\"\n",
            "",
            "must limit the cold snapshots",
        ),
        (
            "          fetch-depth: 0\n",
            "          fetch-depth: 2\n",
            "must equal the gates job's step",
        ),
        // A job or step that stops failing or running.
        (
            "    timeout-minutes: ${{ inputs.job-timeout-minutes }}\n",
            "    timeout-minutes: ${{ inputs.job-timeout-minutes }}\n    if: github.event_name == 'pull_request'\n",
            "job header changed",
        ),
        (
            "        id: pr_evidence\n        if: github.event_name == 'pull_request' || github.event_name == 'merge_group'\n",
            "        id: pr_evidence\n        if: github.event_name == 'pull_request'\n",
            "step order",
        ),
        (
            "    timeout-minutes: ${{ inputs.job-timeout-minutes }}\n",
            "    timeout-minutes: ${{ inputs.job-timeout-minutes }}\n    continue-on-error: true\n",
            "must not contain `continue-on-error`",
        ),
        (
            "    timeout-minutes: ${{ inputs.job-timeout-minutes }}\n",
            "    timeout-minutes: ${{ inputs.job-timeout-minutes }}\n    needs: [rust-gates]\n",
            "must not contain `needs:`",
        ),
        (
            "          cargo xtask impacted-evidence --check\n",
            "",
            "producer commands changed",
        ),
        (
            "          cargo xtask ripr-annotations --check\n",
            "          cargo xtask ripr-annotations --check || true\n",
            "producer commands changed",
        ),
        // An early success: before the branches, between them and the producers,
        // and inside the producer list.
        (
            "          if [ \"$ADMISSION_REASON\" = history_sync_admitted ]; then\n",
            "          exit 0\n          if [ \"$ADMISSION_REASON\" = history_sync_admitted ]; then\n",
            "producer commands changed",
        ),
        (
            "          cargo xtask ripr-pr --base \"$BASE_SHA\" --head \"$HEAD_SHA\"\n",
            "          exit 0\n          cargo xtask ripr-pr --base \"$BASE_SHA\" --head \"$HEAD_SHA\"\n",
            "producer commands changed",
        ),
        (
            "          cargo xtask impacted-evidence\n",
            "          exit 0\n          cargo xtask impacted-evidence\n",
            "producer commands changed",
        ),
        (
            "\"$ADMISSION_REASON\" = mechanical_relocation_admitted",
            "\"$ADMISSION_REASON\" != mechanical_relocation_admitted",
            "producer commands changed",
        ),
        // The consumers that moved with the files.
        (
            "              --artifact schemas/ripr/pr-evidence.schema.json=target/ripr/pr/repo-exposure.json \\\n",
            "",
            "PR schema rows",
        ),
        (
            "\"$PR_EVIDENCE\" != not_applicable:*",
            "\"$PR_EVIDENCE\" == produced",
            "PR schema rows",
        ),
        (
            "            target/ripr/review/\n",
            "",
            "upload lost `target/ripr/review/`",
        ),
        (
            "          name: ${{ inputs.artifact-name }}-pr-evidence\n",
            "          name: ${{ inputs.artifact-name }}\n",
            "upload lost `name:",
        ),
        // The run-keyed scratch trees belong to the gates job.
        (
            "      CARGO_TERM_COLOR: always\n",
            "      CARGO_TERM_COLOR: always\n      CARGO_TARGET_DIR: /mnt/ci-scratch/target/x\n",
            "must not contain `/mnt/ci-scratch`",
        ),
    ] {
        let changed = edit_evidence_job(from, to)?;
        let findings = pr_evidence_job_violations(&changed);
        if !findings.iter().any(|finding| finding.contains(expected)) {
            return Err(format!("{to:?} was accepted: {findings:?}"));
        }
        if contract_violations(&changed).is_empty() {
            return Err(format!("{to:?} did not reach the gate contract"));
        }
    }
    Ok(())
}

#[test]
fn pr_evidence_output_cannot_come_from_the_gates_job_or_a_dropped_job() -> Result<(), String> {
    let wiring = "${{ jobs.pr-evidence.outputs.pr_evidence }}";
    for (from, to, expected) in [
        (
            wiring,
            "${{ jobs.rust-gates.outputs.pr_evidence }}",
            "workflow output must come from the evidence job",
        ),
        (
            wiring,
            "produced",
            "workflow output must come from the evidence job",
        ),
        (
            "      pr_evidence: ${{ steps.pr_evidence.outputs.evidence }}\n",
            "      pr_evidence: produced\n",
            "job header changed",
        ),
        (
            "            target/ripr/receipts/\n            target/nextest/ci/run-context.txt\n",
            "            target/ripr/receipts/\n",
            "gates artifact must keep its target/ root",
        ),
        (
            "\n  pr-evidence:\n",
            "\n  pr-evidence-renamed:\n",
            "expected one gates job and one evidence job",
        ),
    ] {
        let changed = WORKFLOW.replacen(from, to, 1);
        assert_ne!(changed, WORKFLOW, "control must engage: {from}");
        let findings = pr_evidence_job_violations(&changed);
        if !findings.iter().any(|finding| finding.contains(expected)) {
            return Err(format!("{to:?} was accepted: {findings:?}"));
        }
    }
    Ok(())
}

/// The caller reads one result for the whole reusable workflow, so a failed
/// evidence job fails the required Result, and its failed steps count as a
/// product failure in the supersession report.
#[test]
fn routed_result_reads_the_evidence_job_through_the_reusable_result() {
    for required in [
        "          GITHUB_PR_EVIDENCE: ${{ needs.rust-github.outputs.pr_evidence }}\n",
        "          GITHUB_RESULT: ${{ needs.rust-github.result }}\n",
        "elif [ \"$GITHUB_RESULT\" != \"success\" ]; then status=fail",
        "                    (.name | test(\"^Ripr Rust Small on GitHub Hosted / (Rust gates|PR evidence)$\")) or\n",
    ] {
        assert_eq!(ROUTED.matches(required).count(), 1, "{required}");
    }
}

#[test]
fn rust_gate_workflow_rejects_local_convenience_clippy_composition() {
    let changed = WORKFLOW.replace(CI_POLICY_COMMAND, "cargo xtask precommit");
    assert!(contract_violations(&changed).contains(&"precommit: exact command missing".to_owned()));
}

#[test]
fn rust_gate_workflow_rejects_losing_optional_feature_lint_coverage() {
    for command in [
        "cargo check -p ripr --all-targets --all-features",
        "cargo clippy -p ripr --all-targets -- -D warnings",
        "cargo clippy -p ripr --all-features -- -D warnings",
        "cargo clippy -p ripr --all-targets --all-features",
        "cargo clippy -p ripr --all-targets -- -D warnings --all-features",
    ] {
        let changed = WORKFLOW.replace(
            "cargo clippy -p ripr --all-targets --all-features -- -D warnings",
            command,
        );
        assert_ne!(changed, WORKFLOW, "negative must change the live command");
        assert!(
            contract_violations(&changed)
                .contains(&"all_features_check: exact command missing".to_owned())
        );
    }
}

#[test]
fn rust_gate_workflow_rejects_narrowing_explicit_clippy_coverage() {
    for command in [
        "cargo clippy -p xtask --all-targets -- -D warnings",
        "cargo clippy --workspace -- -D warnings",
        "cargo clippy --workspace --all-targets",
        // Enabling everything here drops cfg(not(feature = ...)) branches.
        "cargo clippy --workspace --all-targets --all-features -- -D warnings",
    ] {
        let changed = WORKFLOW.replace(
            "cargo clippy --workspace --all-targets -- -D warnings",
            command,
        );
        assert_ne!(changed, WORKFLOW, "negative must change the live command");
        assert!(
            contract_violations(&changed).contains(&"clippy: exact command missing".to_owned())
        );
    }
}

const FIXTURE_PREPARATION_NAME: &str = "name: Prepare locked owner-return fixture dependencies";
const FALLIBLE_FETCH: &str = "cargo fetch --locked --manifest-path fixtures/owner_return_pin_fallible_literal/input/Cargo.toml";
const JSON_FETCH: &str = "cargo fetch --locked --manifest-path fixtures/owner_return_pin_json_real_literal/input/Cargo.toml";
const PROPTEST_FETCH: &str = "cargo fetch --locked --manifest-path crates/ripr/tests/fixtures/proptest_singleton/input/Cargo.toml";

fn prepares_locked_owner_return_fixtures(workflow: &str) -> bool {
    let blocks: Vec<_> = workflow.split("\n      - ").skip(1).collect();
    let preparations: Vec<_> = blocks
        .iter()
        .enumerate()
        .filter(|(_, block)| block.lines().next() == Some(FIXTURE_PREPARATION_NAME))
        .collect();
    let [(index, block)] = preparations.as_slice() else {
        return false;
    };
    // Exact bare commands retain lock enforcement and failure propagation;
    // no condition, alternate Cargo home, or suppressed failure is accepted.
    let lines: Vec<_> = block
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();
    lines
        == [
            FIXTURE_PREPARATION_NAME,
            "run: |",
            FALLIBLE_FETCH,
            JSON_FETCH,
            PROPTEST_FETCH,
        ]
        && blocks[..*index]
            .iter()
            .any(|block| block.starts_with("uses: dtolnay/rust-toolchain@"))
        && ["precommit", "rust-tests"].iter().all(|id| {
            blocks[*index + 1..]
                .iter()
                .any(|block| step_id(block) == Some(id))
        })
        && [FALLIBLE_FETCH, JSON_FETCH, PROPTEST_FETCH]
            .iter()
            .all(|command| {
                workflow
                    .lines()
                    .filter(|line| line.trim() == *command)
                    .count()
                    == 1
            })
}

#[test]
fn rust_gate_workflow_prepares_both_locked_owner_return_fixtures_before_policy() {
    assert!(prepares_locked_owner_return_fixtures(WORKFLOW));
}

#[test]
fn rust_gate_workflow_rejects_missing_unlocked_late_or_suppressed_fixture_preparation() {
    let preparation = format!(
        "      - {FIXTURE_PREPARATION_NAME}\n        run: |\n          {FALLIBLE_FETCH}\n          {JSON_FETCH}\n          {PROPTEST_FETCH}\n"
    );
    for changed in [
        WORKFLOW.replace(&preparation, ""),
        WORKFLOW.replace(
            JSON_FETCH,
            "cargo fetch --locked --manifest-path Cargo.toml",
        ),
        WORKFLOW.replace(JSON_FETCH, &JSON_FETCH.replace(" --locked", "")),
        WORKFLOW.replace(FALLIBLE_FETCH, ""),
        WORKFLOW.replace(JSON_FETCH, &format!("{JSON_FETCH} || true")),
        WORKFLOW.replace(
            FIXTURE_PREPARATION_NAME,
            &format!("{FIXTURE_PREPARATION_NAME}\n        if: false"),
        ),
        WORKFLOW.replace(
            FIXTURE_PREPARATION_NAME,
            &format!("{FIXTURE_PREPARATION_NAME}\n        continue-on-error: true"),
        ),
        WORKFLOW.replace(
            FIXTURE_PREPARATION_NAME,
            &format!("{FIXTURE_PREPARATION_NAME}\n        env:\n          CARGO_HOME: other"),
        ),
        format!("{}\n{preparation}", WORKFLOW.replace(&preparation, "")),
        format!("{WORKFLOW}\n{preparation}"),
    ] {
        assert_ne!(
            changed, WORKFLOW,
            "negative fixture must change the workflow"
        );
        assert!(!prepares_locked_owner_return_fixtures(&changed));
    }
}

#[test]
fn rust_gate_workflow_rejects_missing_unlocked_suppressed_or_duplicate_property_preparation() {
    for changed in [
        WORKFLOW.replace(PROPTEST_FETCH, ""),
        WORKFLOW.replace(PROPTEST_FETCH, &PROPTEST_FETCH.replace(" --locked", "")),
        WORKFLOW.replace(PROPTEST_FETCH, &format!("{PROPTEST_FETCH} || true")),
        WORKFLOW.replace(
            PROPTEST_FETCH,
            &format!("{PROPTEST_FETCH}\n          {PROPTEST_FETCH}"),
        ),
        // This leaves the closed preparation block intact and challenges
        // the independent whole-workflow uniqueness requirement.
        format!(
            "{WORKFLOW}\n      - name: Duplicate property fetch\n        run: |\n          {PROPTEST_FETCH}\n"
        ),
    ] {
        assert_ne!(
            changed, WORKFLOW,
            "negative fixture must change the workflow"
        );
        assert!(!prepares_locked_owner_return_fixtures(&changed));
    }
}

// Only these complete transport/observation steps may fail softly. Native
// compilation, tests, verifier handoff and job-level failures remain required.
const OPTIONAL_GATE_DEPENDENCY_SEED_STEPS: &[&str] = &[
    r#"name: Restore gate dependency seed
        id: gate-dependency-seed
        if: ${{ !inputs.use-scratch }}
        continue-on-error: true
        timeout-minutes: 2
        env:
          GH_TOKEN: ${{ github.token }}
        run: >-
          python3 -I tools/ci/dependency-seed.py restore
          --receipt "$RUNNER_TEMP/ripr-gate-deps-read.json""#,
    r#"name: Retain gate dependency seed observations
        if: ${{ !cancelled() && !inputs.use-scratch }}
        continue-on-error: true
        timeout-minutes: 1
        env:
          CAPTURE_POLICY: ${{ steps.agent_skills.outputs.capture }}
          CAPTURE_XTASK: ${{ steps.precommit.outputs.capture }}
        run: |
          python3 -I tools/ci/dependency-seed.py report --receipt "$RUNNER_TEMP/ripr-gate-deps-cargo.json" --messages "$CAPTURE_POLICY" "$CAPTURE_XTASK"
          mkdir -p target/ripr/reports/dependency-seed/
          for receipt in "$RUNNER_TEMP"/ripr-gate-deps-*.json "$RUNNER_TEMP"/ripr-gate-*.artifacts.jsonl; do
            if [ -f "$receipt" ]; then cp -- "$receipt" target/ripr/reports/dependency-seed/; fi
          done"#,
];

fn gate_dependency_seed_scope_is_closed(workflow: &str) -> bool {
    let Some(job) = job_body(workflow, "rust-gates") else {
        return false;
    };
    let mut seen = vec![0usize; OPTIONAL_GATE_DEPENDENCY_SEED_STEPS.len()];
    for block in job.split("\n      - ").skip(1) {
        let mut lines: Vec<_> = block.lines().collect();
        while lines
            .last()
            .is_some_and(|line| line.trim().is_empty() || line.trim_start().starts_with('#'))
        {
            lines.pop();
        }
        let body = lines.join("\n");
        if let Some(index) = OPTIONAL_GATE_DEPENDENCY_SEED_STEPS
            .iter()
            .position(|expected| *expected == body)
        {
            seen[index] += 1;
        } else if block.contains("continue-on-error") && step_id(block) != Some("group_receipt") {
            // Preserve the pre-existing optional group observer. This leaf
            // adds no other authority to soften implementation proof.
            return false;
        }
    }
    seen.iter().all(|count| *count == 1)
        && count(workflow, "continue-on-error") == OPTIONAL_GATE_DEPENDENCY_SEED_STEPS.len() + 1
}

fn measured_gate_exits_are_native(workflow: &str) -> bool {
    let Some(job) = job_body(workflow, "rust-gates") else {
        return false;
    };
    for (id, phase, command) in [
        ("agent_skills", "agent-skills", AGENT_SKILLS_COMMAND),
        ("precommit", "ci-policy", CI_POLICY_COMMAND),
    ] {
        let steps: Vec<_> = job
            .split("\n      - ")
            .filter(|block| step_id(block) == Some(id))
            .collect();
        let [step] = steps.as_slice() else {
            return false;
        };
        let Some((_, script)) = step.split_once("        run: |\n") else {
            return false;
        };
        let lines: Vec<_> = script
            .lines()
            .take_while(|line| line.is_empty() || line.starts_with("          "))
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .collect();
        if lines
            != [
                "set +e",
                "{",
                command,
                &format!(
                    "}} | python3 -I tools/ci/dependency-seed.py capture --capture-output \"$RUNNER_TEMP/ripr-gate-{phase}.artifacts.jsonl\""
                ),
                "outcomes=(\"${PIPESTATUS[@]}\")",
                "native_exit=${outcomes[0]}",
                "set -e",
                &format!(
                    "if [ \"$native_exit:${{outcomes[1]}}\" = 0:0 ]; then printf 'capture=%s\\n' \"$RUNNER_TEMP/ripr-gate-{phase}.artifacts.jsonl\" >> \"$GITHUB_OUTPUT\" || echo \"::warning::completed Cargo capture could not be published\"; fi"
                ),
                "exit \"$native_exit\"",
            ]
        {
            return false;
        }
    }
    true
}

#[test]
fn gate_dependency_reader_and_observation_have_closed_optional_scope() {
    assert!(gate_dependency_seed_scope_is_closed(WORKFLOW));
    assert!(measured_gate_exits_are_native(WORKFLOW));
    for &step in OPTIONAL_GATE_DEPENDENCY_SEED_STEPS {
        for changed in [
            WORKFLOW.replace(step, ""),
            WORKFLOW.replace(step, &step.replace("continue-on-error: true", "")),
            WORKFLOW.replace(step, &format!("{step}\n          {CI_POLICY_COMMAND}")),
            format!("{WORKFLOW}\n      - {step}\n"),
            format!(
                "{}\n  wrong-job:\n    runs-on: ubuntu-latest\n    steps:\n      - {step}\n",
                WORKFLOW.replace(&format!("      - {step}"), "")
            ),
        ] {
            assert_ne!(changed, WORKFLOW);
            assert!(!gate_dependency_seed_scope_is_closed(&changed));
        }
    }
    for command in [AGENT_SKILLS_COMMAND, CI_POLICY_COMMAND] {
        let changed = WORKFLOW.replace(command, "true");
        assert!(!measured_gate_exits_are_native(&changed));
        assert!(!contract_violations(&changed).is_empty());
    }
    for (before, after) in [
        ("native_exit=${outcomes[0]}", "native_exit=${outcomes[1]}"),
        ("native_exit=${outcomes[0]}", "native_exit=0"),
        ("exit \"$native_exit\"", "exit 0"),
        (
            "\"$native_exit:${outcomes[1]}\" = 0:0",
            "\"$native_exit\" = 0",
        ),
        ("outcomes=(\"${PIPESTATUS[@]}\")", "outcomes=(0 0)"),
    ] {
        let changed = WORKFLOW.replace(before, after);
        assert_ne!(changed, WORKFLOW);
        assert!(!measured_gate_exits_are_native(&changed));
    }
}

const OPTIONAL_DEPENDENCY_SEED_STEPS: &[&str] = &[
    r#"name: Restore landed dependency seed
        id: dependency-seed
        continue-on-error: true
        timeout-minutes: 2
        env:
          GH_TOKEN: ${{ github.token }}
          CARGO_BUILD_JOBS: "3"
        run: >-
          python3 -I tools/ci/dependency-seed.py restore
          --receipt "$RUNNER_TEMP/ripr-deps-read.json""#,
    r#"name: Freeze registry dependency seed
        id: dependency-snapshot
        if: github.event_name == 'merge_group' && matrix.shard == 1 && github.run_attempt == 1
        continue-on-error: true
        timeout-minutes: 2
        env:
          GH_TOKEN: ${{ github.token }}
          CARGO_BUILD_JOBS: "3"
          RIPR_SEED_SHARD: ${{ matrix.shard }}
          CAPTURE_WITHOUT_XTASK: ${{ steps.dependency-build.outputs.capture_without_xtask }}
          CAPTURE_WORKSPACE: ${{ steps.dependency-build.outputs.capture_workspace }}
        run: >-
          python3 -I tools/ci/dependency-seed.py snapshot
          --read-receipt "$RUNNER_TEMP/ripr-deps-read.json"
          --receipt "$RUNNER_TEMP/ripr-deps-snapshot.json"
          --messages "$CAPTURE_WITHOUT_XTASK" "$CAPTURE_WORKSPACE""#,
    r#"name: Retain dependency seed observations
        if: ${{ !cancelled() }}
        continue-on-error: true
        timeout-minutes: 1
        env:
          CAPTURE_LIBRARY_TESTS: ${{ steps.dependency-build.outputs.capture_library_tests }}
          CAPTURE_WITHOUT_XTASK: ${{ steps.dependency-build.outputs.capture_without_xtask }}
          CAPTURE_WORKSPACE: ${{ steps.dependency-build.outputs.capture_workspace }}
        run: |
          python3 -I tools/ci/dependency-seed.py report --receipt "$RUNNER_TEMP/ripr-deps-cargo.json" --messages ${CAPTURE_LIBRARY_TESTS:+"$CAPTURE_LIBRARY_TESTS"} "$CAPTURE_WITHOUT_XTASK" "$CAPTURE_WORKSPACE"
          mkdir -p target/nextest/ci/build-metrics
          for receipt in "$RUNNER_TEMP"/ripr-deps-*.json; do
            if [ -f "$receipt" ]; then cp -- "$receipt" target/nextest/ci/build-metrics/; fi
          done"#,
    r#"name: Upload dependency seed candidate
        if: success() && github.event_name == 'merge_group' && matrix.shard == 1 && github.run_attempt == 1 && steps.dependency-snapshot.outcome == 'success' && steps.dependency-snapshot.outputs.directory != ''
        continue-on-error: true
        timeout-minutes: 1
        uses: actions/upload-artifact@cf430e030ddbb5b0abf93d22962f4752f3646cd9 # v7.0.2
        with:
          name: ${{ steps.dependency-snapshot.outputs.artifact-name }}
          path: ${{ steps.dependency-snapshot.outputs.directory }}
          compression-level: 0
          retention-days: 1
          if-no-files-found: error"#,
];

fn count(text: &str, needle: &str) -> usize {
    text.lines()
        .map(str::trim)
        .filter(|line| line.contains(needle))
        .count()
}

fn dependency_seed_error_scope_is_closed(shards: &str) -> bool {
    let Ok(documents) = yaml_rust2::YamlLoader::load_from_str(shards) else {
        return false;
    };
    let [document] = documents.as_slice() else {
        return false;
    };
    let Some(jobs) = document["jobs"].as_hash() else {
        return false;
    };
    let mut expected = Vec::new();
    for body in OPTIONAL_DEPENDENCY_SEED_STEPS {
        let source = format!("- {}\n", body.replace("\n        ", "\n  "));
        let Ok(parsed) = yaml_rust2::YamlLoader::load_from_str(&source) else {
            return false;
        };
        let [document] = parsed.as_slice() else {
            return false;
        };
        let Some(steps) = document.as_vec() else {
            return false;
        };
        let [step] = steps.as_slice() else {
            return false;
        };
        expected.push(step.clone());
    }
    let mut seen = vec![0usize; expected.len()];
    for (name, job) in jobs {
        if job.as_hash().is_none() || job["continue-on-error"] != yaml_rust2::Yaml::BadValue {
            return false;
        }
        let Some(steps) = job["steps"].as_vec() else {
            return false;
        };
        for step in steps {
            if step.as_hash().is_none() {
                return false;
            }
            if step["continue-on-error"] != yaml_rust2::Yaml::BadValue {
                if name.as_str() != Some("rust-test-shard") {
                    return false;
                }
                let Some(index) = expected.iter().position(|allowed| allowed == step) else {
                    return false;
                };
                seen[index] += 1;
            }
        }
    }
    if !seen.iter().all(|count| *count == 1) || count(shards, "continue-on-error") != expected.len()
    {
        return false;
    }
    let Some(steps) = document["jobs"]["rust-test-shard"]["steps"].as_vec() else {
        return false;
    };
    let mut previous = None;
    for name in [
        "Restore landed dependency seed",
        "Build the test binaries one memory-heavy crate at a time",
        "Freeze registry dependency seed",
        "Retain dependency seed observations",
        "Required Rust tests (shard ${{ matrix.shard }} of 2)",
        "Upload dependency seed candidate",
    ] {
        let positions: Vec<_> = steps
            .iter()
            .enumerate()
            .filter_map(|(index, step)| (step["name"].as_str() == Some(name)).then_some(index))
            .collect();
        let [position] = positions.as_slice() else {
            return false;
        };
        if previous.is_some_and(|prior| prior >= *position) {
            return false;
        }
        previous = Some(*position);
    }
    true
}

const GUIDE_HELP_STEPS: &[&str] = &[
    r#"name: Bind source inputs for optional guide help
        run: python3 -I tools/ci/guide-help.py prepare || echo "::notice::optional guide help preparation unavailable""#,
    r#"name: Prepare the existing CLI for guide help
        env:
          CAPTURE_WITHOUT_XTASK: ${{ steps.dependency-build.outputs.capture_without_xtask }}
          CAPTURE_WORKSPACE: ${{ steps.dependency-build.outputs.capture_workspace }}
        run: python3 -I tools/ci/guide-help.py freeze --captures "$CAPTURE_WITHOUT_XTASK" "$CAPTURE_WORKSPACE" || echo "::notice::optional guide help handoff unavailable""#,
];

fn guide_help_handoff_is_closed(shards: &str) -> bool {
    let Ok(documents) = yaml_rust2::YamlLoader::load_from_str(shards) else {
        return false;
    };
    let [document] = documents.as_slice() else {
        return false;
    };
    let job = &document["jobs"]["rust-test-shard"];
    if job["env"]["RIPR_GUIDE_PREPARED_HELP"].as_str() != Some("1")
        || count(shards, "tools/ci/guide-help.py") != 2
    {
        return false;
    }
    let Some(steps) = job["steps"].as_vec() else {
        return false;
    };
    let mut positions = Vec::new();
    for expected in GUIDE_HELP_STEPS {
        let source = format!("- {}\n", expected.replace("\n        ", "\n  "));
        let Ok(parsed) = yaml_rust2::YamlLoader::load_from_str(&source) else {
            return false;
        };
        let matching: Vec<_> = steps
            .iter()
            .enumerate()
            .filter_map(|(index, step)| (step == &parsed[0][0]).then_some(index))
            .collect();
        let [position] = matching.as_slice() else {
            return false;
        };
        positions.push(*position);
    }
    let location = |name| {
        let found: Vec<_> = steps
            .iter()
            .enumerate()
            .filter_map(|(index, step)| (step["name"].as_str() == Some(name)).then_some(index))
            .collect();
        match found.as_slice() {
            [position] => Some(*position),
            _ => None,
        }
    };
    matches!(
        (
            location("Build the test binaries one memory-heavy crate at a time"),
            location("Required Rust tests (shard ${{ matrix.shard }} of 2)")
        ),
        (Some(build), Some(tests))
            if positions[0] < build && build < positions[1] && positions[1] < tests
    )
}

#[test]
fn prepared_guide_help_cannot_cover_native_commands_or_change_owner_and_order() {
    assert!(guide_help_handoff_is_closed(SHARDS));
    for step in GUIDE_HELP_STEPS {
        for changed in [
            SHARDS.replacen(step, "name: missing optional guide help", 1),
            SHARDS.replacen(step, &format!("{step}\n        continue-on-error: true"), 1),
            SHARDS.replacen(step, &step.replace("guide-help.py", "other.py"), 1),
        ] {
            assert_ne!(changed, SHARDS, "control must change the guide step");
            assert!(!guide_help_handoff_is_closed(&changed));
        }
    }
    let prepare = format!("      - {}\n", GUIDE_HELP_STEPS[0]);
    let freeze = format!("      - {}\n", GUIDE_HELP_STEPS[1]);
    let removed = SHARDS.replacen(&freeze, "", 1);
    let early = removed.replacen(&prepare, &format!("{freeze}{prepare}"), 1);
    assert_ne!(early, SHARDS);
    assert!(!guide_help_handoff_is_closed(&early));
    let other_owner = format!("{removed}\n{freeze}");
    assert!(!guide_help_handoff_is_closed(&other_owner));
    let changed = SHARDS.replacen(
        "steps.dependency-build.outputs.capture_workspace",
        "github.event.head_commit.message",
        1,
    );
    assert_ne!(changed, SHARDS);
    assert!(!guide_help_handoff_is_closed(&changed));
    let changed = SHARDS.replacen(
        "RIPR_GUIDE_PREPARED_HELP: \"1\"",
        "RIPR_GUIDE_PREPARED_HELP: \"0\"",
        1,
    );
    assert!(!guide_help_handoff_is_closed(&changed));
}

const DISK_REMOVAL_STEP: &str = "Free runner disk beside the test build";
const DISK_REMOVAL_CONFIRM_STEP: &str = "Confirm the runner disk removal finished";

/// The unused-SDK removal (#19809) runs in the background so the build does not
/// wait for it. That is only sound while one later step waits for it and
/// reports it before the tests start, whatever the build's outcome.
fn background_disk_removal_is_confirmed_before_tests(shards: &str) -> bool {
    let Ok(documents) = yaml_rust2::YamlLoader::load_from_str(shards) else {
        return false;
    };
    let [document] = documents.as_slice() else {
        return false;
    };
    let Some(steps) = document["jobs"]["rust-test-shard"]["steps"].as_vec() else {
        return false;
    };
    let location = |name| {
        let found: Vec<_> = steps
            .iter()
            .enumerate()
            .filter_map(|(index, step)| (step["name"].as_str() == Some(name)).then_some(index))
            .collect();
        match found.as_slice() {
            [position] => Some(*position),
            _ => None,
        }
    };
    let (Some(removal), Some(build), Some(confirm), Some(tests)) = (
        location(DISK_REMOVAL_STEP),
        location("Build the test binaries one memory-heavy crate at a time"),
        location(DISK_REMOVAL_CONFIRM_STEP),
        location("Required Rust tests (shard ${{ matrix.shard }} of 2)"),
    ) else {
        return false;
    };
    if !(removal < build && build < confirm && confirm < tests) {
        return false;
    }
    let removal = &steps[removal];
    let confirm = &steps[confirm];
    let (Some(removal_run), Some(confirm_run)) = (removal["run"].as_str(), confirm["run"].as_str())
    else {
        return false;
    };
    let status = "\"$state/status\"";
    removal["if"] == yaml_rust2::Yaml::BadValue
        && removal_run.contains("state=\"$RUNNER_TEMP/ripr-free-disk\"")
        && removal_run.contains("sudo rm -rf /usr/local/lib/android ")
        && removal_run.contains("mv -- \"$state/status.new\" \"$state/status\"")
        && removal_run.trim_end().ends_with("< /dev/null &")
        && confirm["if"].as_str() == Some("${{ !cancelled() }}")
        && confirm["continue-on-error"] == yaml_rust2::Yaml::BadValue
        && confirm_run.contains("state=\"$RUNNER_TEMP/ripr-free-disk\"")
        && confirm_run.contains("if [ ! -d \"$state\" ]; then")
        && confirm_run.contains(&format!("while [ ! -f {status} ]"))
        && confirm_run.contains("::warning::")
        && confirm_run.contains("df -h /")
}

#[test]
fn background_disk_removal_keeps_its_wait_and_report_before_the_tests() -> Result<(), String> {
    assert!(background_disk_removal_is_confirmed_before_tests(SHARDS));
    let confirm = format!("      - name: {DISK_REMOVAL_CONFIRM_STEP}\n");
    let (before, rest) = SHARDS
        .split_once(&confirm)
        .ok_or("the confirm step is missing")?;
    let (body, after) = rest
        .split_once("\n\n")
        .ok_or("the confirm step has no end")?;
    let step = format!("{confirm}{body}\n\n");
    // No confirm step: the tests would race the removal.
    let removed = format!("{before}{after}");
    assert!(!background_disk_removal_is_confirmed_before_tests(&removed));
    // Confirmed before the build: the wait would be back on the critical path.
    let build = "      - name: Build the test binaries one memory-heavy crate at a time\n";
    let early = removed.replacen(build, &format!("{step}{build}"), 1);
    assert_ne!(early, removed, "control must move the confirm step");
    assert!(!background_disk_removal_is_confirmed_before_tests(&early));
    // Confirmed only after the tests.
    let upload = "      - name: Upload shard results\n";
    let late = removed.replacen(upload, &format!("{step}{upload}"), 1);
    assert_ne!(late, removed, "control must move the confirm step");
    assert!(!background_disk_removal_is_confirmed_before_tests(&late));
    for (from, to) in [
        ("< /dev/null &\n", "< /dev/null\n"),
        (
            "if: ${{ !cancelled() }}\n        timeout-minutes: 6",
            "timeout-minutes: 6",
        ),
        ("while [ ! -f \"$state/status\" ]", "while false"),
        ("if [ ! -d \"$state\" ]; then", "if false; then"),
        (
            "name: Confirm the runner disk removal finished\n",
            "name: Confirm the runner disk removal finished\n        continue-on-error: true\n",
        ),
    ] {
        let changed = SHARDS.replacen(from, to, 1);
        assert_ne!(changed, SHARDS, "control must change the workflow: {from}");
        assert!(
            !background_disk_removal_is_confirmed_before_tests(&changed),
            "{from}"
        );
    }
    Ok(())
}

const NATIVE_LIST_TOOL_CONFIG: &str = r#"[scripts.wrapper."@tool:ripr-ci:list-deadline"]
command = { command-line = ["target/debug/xtask", "native-libtest", "nextest-list", "--"], relative-to = "workspace-root" }
target-runner = "within-wrapper"

[[profile.ci.scripts]]
platform = { host = 'cfg(target_os = "linux")', target = 'cfg(target_os = "linux")' }
filter = 'all()'
list-wrapper = "@tool:ripr-ci:list-deadline"
"#;

fn discovery_hook_is_closed(shards: &str) -> bool {
    let Ok(documents) = yaml_rust2::YamlLoader::load_from_str(shards) else {
        return false;
    };
    let [document] = documents.as_slice() else {
        return false;
    };
    let Some(steps) = document["jobs"]["rust-test-shard"]["steps"].as_vec() else {
        return false;
    };
    let selected: Vec<_> = steps
        .iter()
        .filter(|step| step["id"].as_str() == Some("rust-test-shard"))
        .collect();
    let [step] = selected.as_slice() else {
        return false;
    };
    let Some(run) = step["run"].as_str() else {
        return false;
    };
    let Some((_, config)) = run.split_once("<<'NEXTEST_LIST_CONFIG'\n") else {
        return false;
    };
    let Some((config, _)) = config.split_once("NEXTEST_LIST_CONFIG\n") else {
        return false;
    };
    if config != NATIVE_LIST_TOOL_CONFIG || !run.starts_with("set -o pipefail\n") {
        return false;
    }

    let Some(verify_steps) = document["jobs"]["rust-test-shards-verify"]["steps"].as_vec() else {
        return false;
    };
    let verify_calls: Vec<_> = verify_steps
        .iter()
        .filter_map(|step| step["run"].as_str())
        .filter(|run| run.contains("-- verify-test-shards"))
        .collect();
    let [verify_run] = verify_calls.as_slice() else {
        return false;
    };
    if !verify_run.contains(
        "-- verify-test-shards \\\n  --require-native-list-supervision \\\n  --by-target-kind \\\n  --check-covered-by \\\n",
    ) {
        return false;
    }
    for command in [
        SHARDED_LIST_COMMAND,
        SHARDED_PROGRAMS_COMMAND,
        SHARDED_TEST_COMMAND,
    ] {
        if run.lines().filter(|line| line.trim() == command).count() != 1 {
            return false;
        }
    }
    let actual_calls = run
        .lines()
        .filter(|line| line.trim_start().starts_with("cargo nextest "))
        .filter(|line| !line.trim().ends_with("--version"))
        .count();
    actual_calls == 3
        && run.contains("tool_config=\"$(mktemp \"$RUNNER_TEMP/ripr-nextest-list.XXXXXX\")\"")
        && run.contains("cp -- \"$tool_config\" target/nextest/ci/nextest-list-tool-config.toml")
        && run.contains("command_semantics=normalized-test-selection")
        && run.contains("native_list_supervision=native-list-v1")
        && run.contains("rm -rf -- target/nextest/ci/discovery")
        && run
            .find("native-argv-run.bin\n")
            .zip(run.find("set +e\n"))
            .is_some_and(|(receipt, relaxed)| receipt < relaxed)
        && ["binaries", "tests", "run"]
            .iter()
            .all(|phase| run.contains(&format!("native-argv-{phase}.bin")))
}

fn replace_command_line(workflow: &str, command: &str, replacement: &str) -> String {
    let matching_lines = workflow.lines().filter(|line| line.trim() == command);
    assert_eq!(
        matching_lines.count(),
        1,
        "control must select exactly one complete command line"
    );
    workflow
        .split_inclusive('\n')
        .map(|line| {
            if line.trim() == command {
                line.replacen(command, replacement, 1)
            } else {
                line.to_owned()
            }
        })
        .collect()
}

#[test]
fn native_discovery_hook_preserves_calls_and_scope() {
    assert!(discovery_hook_is_closed(SHARDS));
    let recorded_argv: Vec<_> = SHARDS
        .lines()
        .filter(|line| {
            line.trim_start()
                .starts_with("printf '%s\\0' cargo nextest ")
        })
        .collect();
    assert_eq!(recorded_argv.len(), 3);
    for command in [
        SHARDED_LIST_COMMAND,
        SHARDED_PROGRAMS_COMMAND,
        SHARDED_TEST_COMMAND,
    ] {
        let changed = replace_command_line(
            SHARDS,
            command,
            &command.replace(" --tool-config-file \"ripr-ci:$tool_config\"", ""),
        );
        assert_ne!(changed, SHARDS);
        for record in &recorded_argv {
            assert!(changed.lines().any(|line| line == *record));
        }
        assert!(!discovery_hook_is_closed(&changed));
    }
    for (before, after) in [
        ("list-wrapper =", "run-wrapper ="),
        (
            " --message-format oneline | sort",
            " --message-format oneline 2> /dev/null | sort",
        ),
        ("filter = 'all()'", "filter = 'package(ripr)'"),
        ("target_os = \"linux\"", "target_os = \"windows\""),
        (
            "command-line = [\"target/debug/xtask\"",
            "command-line = [\"target/debug/other\"",
        ),
        ("set -o pipefail", "set +o pipefail"),
        ("$RUNNER_TEMP/ripr-nextest-list.", "target/nextest-list."),
        (
            "native_list_supervision=native-list-v1",
            "native_list_supervision=other",
        ),
        ("            --require-native-list-supervision \\\n", ""),
        ("            --by-target-kind \\\n", ""),
        ("            --check-covered-by \\\n", ""),
        ("rm -rf -- target/nextest/ci/discovery", ":"),
    ] {
        let changed = SHARDS.replacen(before, after, 1);
        assert_ne!(changed, SHARDS);
        assert!(!discovery_hook_is_closed(&changed), "{before}");
    }
    let allowance = include_str!("../../policy/workflow_allowlist.txt");
    let bound = allowance
        .lines()
        .find_map(|line| line.strip_prefix(".github/workflows/rust-test-shards.yml|"))
        .and_then(|value| value.split_once('|'))
        .map(|(limit, _)| limit);
    assert_eq!(bound, Some("55"));
    let largest = repo_policy::extract_workflow_run_blocks(SHARDS)
        .iter()
        .map(|block| block.non_empty_lines)
        .max();
    assert_eq!(largest, Some(55));
    let global = include_str!("../../.config/nextest.toml");
    assert!(global.contains("experimental = [\"wrapper-scripts\"]"));
    assert!(!global.contains("list-wrapper"));
    assert!(!global.contains("run-wrapper"));
}

fn shard_contract_violations(shards: &str, routed: &str) -> Vec<String> {
    let mut findings = Vec::new();
    for (label, command) in [
        ("test", SHARDED_TEST_COMMAND),
        ("list", SHARDED_LIST_COMMAND),
        ("program", SHARDED_PROGRAMS_COMMAND),
        ("receipt", SHARDED_RECEIPT_COMMAND),
    ] {
        if shards.lines().filter(|line| line.trim() == command).count() != 1 {
            findings.push(format!(
                "shards: expected exactly one {label} command for its test targets"
            ));
        }
    }
    // The test lists come from the prepared binaries before the run. Taken after
    // it, one shard spent four to six minutes in the listing on every run (#12915).
    let line_of = |needle: &str| shards.lines().position(|line| line.trim() == needle);
    match (line_of(SHARDED_LIST_COMMAND), line_of(SHARDED_TEST_COMMAND)) {
        (Some(list), Some(test)) if list < test => {}
        _ => findings.push("shards: the test list must precede the test run".to_string()),
    }
    if shards
        .lines()
        .filter(|line| line.trim() == "tool: nextest@0.9.149")
        .count()
        != 1
    {
        findings.push("shards: nextest must remain pinned to 0.9.149".to_owned());
    }
    // The pinned prebuilt archive or nothing: install-action otherwise falls
    // back to cargo-binstall for a version it cannot serve (#17611 review).
    let install = shards
        .split("\n      - ")
        .filter(|step| step.contains("\n          tool: nextest@0.9.149\n"))
        .collect::<Vec<_>>();
    if install.len() != 1 || !install[0].contains("\n          fallback: none\n") {
        findings.push("shards: the nextest install must not fall back (fallback: none)".to_owned());
    }
    if !dependency_seed_error_scope_is_closed(shards) {
        findings.push("shards: only exact dependency seed steps may continue on error".to_owned());
    }
    if !discovery_hook_is_closed(shards) {
        findings.push("shards: native listing supervision must retain its exact scope".into());
    }
    if !guide_help_handoff_is_closed(shards) {
        findings
            .push("shards: guide help must remain optional and bound to native preparation".into());
    }
    // A queue group with a failed shard is already red; stopping the sibling at
    // once lets the hosted stop job cancel the gates and eject the entry.
    if !shards.contains("      fail-fast: ${{ github.event_name == 'merge_group' }}\n") {
        findings.push("shards: queue runs must stop the sibling shard on failure".to_owned());
    }
    if !shards.contains("        shard: [1, 2]\n") {
        findings.push("shards: the matrix must stay shards 1 to 2".to_owned());
    }
    // `verify` is what makes two partitions equal the one command: a missing,
    // cancelled or red shard and a non-disjoint or incomplete cover must all fail.
    for required in [
        "    needs: rust-test-shard\n    if: ${{ !cancelled() }}\n",
        "python3 tools/ci/shard-verifier-artifact.py launch \\\n",
        "            --prefix \"$ARTIFACT_PREFIX\" --runner-temp \"$RUNNER_TEMP\" \\\n",
        "            --provenance target/nextest/ci/verifier-artifact.json \\\n",
        "            -- verify-test-shards \\\n",
        "            --require-native-list-supervision \\\n",
        "name: ${{ inputs.artifact-name }}-xtask-${{ github.run_attempt }}\n          path: ${{ steps.xtask-artifact.outputs.path }}\n",
        "        id: xtask-artifact\n        if: matrix.shard == 1\n        run: |\n          staging=\"$(mktemp -d \"$RUNNER_TEMP/ripr-xtask-upload.XXXXXX\")\"\n",
        "          strip --strip-debug -o \"$stripped\" target/debug/xtask\n",
        "          python3 tools/ci/shard-verifier-artifact.py retain \\\n            --binary \"$stripped\" --destination \"$staging/payload\" \\\n",
        "          printf 'path=%s\\n' \"$staging/payload\" >> \"$GITHUB_OUTPUT\"\n",
        "if-no-files-found: error\n          retention-days: 1\n",
        "            --shards 2 \\\n",
        "            --sha \"$(git rev-parse HEAD)\" \\\n",
        "            --run-id \"$GITHUB_RUN_ID\" \\\n",
        "name: ${{ inputs.artifact-name }}-nextest-${{ github.run_attempt }}\n          path: |\n            target/nextest/ci/junit.xml\n            target/nextest/ci/run-context.txt\n",
        "name: Classify shards never started after queue supersession\n        id: shards-never-started\n",
        "if: ${{ steps.shards-never-started.outputs.state != 'never_started' }}\n",
        "missing shard artifacts are not a shard-cover failure",
    ] {
        if !shards.contains(required) {
            findings.push(format!("shards: verify lost `{required}`"));
        }
    }
    for forbidden in [
        "find xtask-binary",
        "pattern: ${{ inputs.artifact-name }}-xtask-*",
    ] {
        if shards.contains(forbidden) {
            findings.push(format!(
                "shards: obsolete executable selection `{forbidden}`"
            ));
        }
    }
    // The hosted route must start the shards on the hosted gates job's own
    // condition (alongside it, so the required context fits the merge queue's
    // status-check timeout, #4838) and may not report the required result green
    // without them.
    for required in [
        "      test-shards: 2\n",
        "  rust-github-tests:\n    name: Ripr Rust Small tests on GitHub Hosted\n    needs: [admission, detect-docs-only]\n    if: >-\n      github.repository == 'EffortlessMetrics/ripr-swarm' && (\n      !cancelled() &&\n      needs.admission.result == 'success' &&\n      needs.admission.outputs.proof_phase == 'qualification' &&\n      (github.event_name != 'merge_group' || needs.admission.outputs.request == format('{0}-{1}', github.run_id, github.run_attempt)) &&\n      needs.detect-docs-only.result == 'success' &&\n      needs.admission.outputs.docs_only != 'true'\n      )\n    uses: ./.github/workflows/rust-test-shards.yml\n",
        "rust-github, rust-github-tests, docs-gate,",
        "GITHUB_TESTS_RESULT: ${{ needs.rust-github-tests.result }}",
        "elif [ \"$GITHUB_TESTS_RESULT\" != \"success\" ]; then status=fail",
        "actions/runs/$GITHUB_RUN_ID/jobs?per_page=100",
        "merge-group composition superseded",
        "queue supersession:$queue_supersession",
    ] {
        if !routed.contains(required) {
            findings.push(format!("routed: lost `{required}`"));
        }
    }
    for retired in ["needs.route", "rust-cx43", "rust-cpx42", "rust-cx53"] {
        if routed.contains(retired) {
            findings.push(format!(
                "routed: retired inventory route `{retired}` returned"
            ));
        }
    }
    findings
}

/// The gates job may leave the `covered_by` test selectors to the shards only
/// when shards run, and the shard verifier must then check them (#20418).
#[test]
fn covered_by_selectors_are_left_only_to_a_verifier_that_checks_them() {
    let left = "${{ inputs.test-shards != 1 && '--covered-by-in-test-shards' || '' }}";
    assert!(CI_POLICY_COMMAND.ends_with(left));
    assert_eq!(WORKFLOW.matches("covered-by-in-test-shards").count(), 1);
    assert!(measured_gate_exits_are_native(WORKFLOW));
    for changed in [
        "--covered-by-in-test-shards",
        "${{ inputs.test-shards == 1 && '--covered-by-in-test-shards' || '' }}",
        "",
    ] {
        let changed = WORKFLOW.replace(left, changed);
        assert!(!measured_gate_exits_are_native(&changed));
    }
    assert!(discovery_hook_is_closed(SHARDS));
    assert!(SHARDS.contains("\n            /policy/non-rust-allowlist.toml\n"));
    let unchecked = SHARDS.replace("            --check-covered-by \\\n", "");
    assert_ne!(unchecked, SHARDS);
    assert!(!discovery_hook_is_closed(&unchecked));
}

#[test]
fn dependency_seed_optional_errors_cannot_cover_native_proof_or_changed_transport() {
    assert!(dependency_seed_error_scope_is_closed(SHARDS));
    for &step in OPTIONAL_DEPENDENCY_SEED_STEPS {
        for changed in [
            SHARDS.replacen(step, &step.replace("continue-on-error: true", ""), 1),
            SHARDS.replacen(step, &format!("{step}\n        run: true"), 1),
            format!("{SHARDS}\n      - {step}\n"),
        ] {
            assert_ne!(changed, SHARDS, "control must change the optional step");
            assert!(!dependency_seed_error_scope_is_closed(&changed));
        }
    }
    for step in [
        "name: Build the test binaries one memory-heavy crate at a time",
        "name: Required Rust tests (shard ${{ matrix.shard }} of 2)",
        "name: Check the shards are a complete, disjoint, green cover",
    ] {
        let changed = SHARDS.replacen(step, &format!("{step}\n        continue-on-error: true"), 1);
        assert_ne!(changed, SHARDS, "control must soften a native proof step");
        assert!(!dependency_seed_error_scope_is_closed(&changed));
    }
    let observer = OPTIONAL_DEPENDENCY_SEED_STEPS[2];
    let without_test = replace_command_line(SHARDS, SHARDED_TEST_COMMAND, "true");
    assert!(
        !without_test
            .lines()
            .any(|line| line.trim() == SHARDED_TEST_COMMAND),
        "control must remove the required command before relocating it"
    );
    let moved = without_test.replacen(
        observer,
        &format!("{observer}\n          {SHARDED_TEST_COMMAND}"),
        1,
    );
    assert_eq!(
        moved
            .lines()
            .filter(|line| line.trim() == SHARDED_TEST_COMMAND)
            .count(),
        1,
        "the moved command must remain present exactly once"
    );
    let recorded_run =
        format!("printf '%s\\0' {SHARDED_TEST_COMMAND} > target/nextest/ci/native-argv-run.bin");
    let run_records = moved.lines().filter(|line| line.trim() == recorded_run);
    assert_eq!(
        run_records.count(),
        1,
        "moving the native command must preserve its argv receipt"
    );
    assert!(!dependency_seed_error_scope_is_closed(&moved));
    for step in OPTIONAL_DEPENDENCY_SEED_STEPS {
        let original = format!("      - {step}\n");
        assert_eq!(SHARDS.matches(&original).count(), 1);
        let removed = SHARDS.replacen(&original, "", 1);
        let moved_to_verifier = format!("{removed}\n{original}");
        assert!(!dependency_seed_error_scope_is_closed(&moved_to_verifier));
    }
    let original = format!("      - {observer}\n");
    let removed = SHARDS.replacen(&original, "", 1);
    let upload = format!("      - {}\n", OPTIONAL_DEPENDENCY_SEED_STEPS[3]);
    let late_observer = removed.replacen(&upload, &format!("{original}{upload}"), 1);
    assert!(!dependency_seed_error_scope_is_closed(&late_observer));
    let soft_job = SHARDS.replacen(
        "  rust-test-shards-verify:\n",
        "  rust-test-shards-verify:\n    continue-on-error: true\n",
        1,
    );
    assert!(!dependency_seed_error_scope_is_closed(&soft_job));
}

#[test]
fn sharded_hosted_tests_keep_the_one_command_selection() {
    let findings = shard_contract_violations(SHARDS, ROUTED);
    assert!(findings.is_empty(), "{findings:?}");
}

/// #17207: one required job runs the `lang-perl` library tests, last, after its
/// own evidence is uploaded. #20418 moved them from shard 1 to the evidence job.
fn perl_step_violations(gates: &str, shards: &str) -> Result<Vec<String>, String> {
    use yaml_rust2::{Yaml, YamlLoader};

    const COMMAND: &str = "cargo test -p ripr --lib --locked --features lang-perl -- perl";
    let mut findings = Vec::new();
    let documents = YamlLoader::load_from_str(gates).map_err(|error| error.to_string())?;
    let workflow = documents.first().ok_or("gates workflow is empty")?;
    let job = &workflow["jobs"]["pr-evidence"];
    let steps = job["steps"].as_vec().ok_or("evidence job has no steps")?;
    let [.., upload, current, perl] = steps.as_slice() else {
        return Err("evidence job has too few steps".to_owned());
    };
    if upload["name"].as_str() != Some("Upload PR evidence")
        || current["id"].as_str() != Some("queue-perl-current")
        || current["uses"].as_str() != Some("./.github/actions/queue-group-current")
        || perl["id"].as_str() != Some("perl-lib-tests")
    {
        findings.push("the queue guard and the Perl tests must follow the upload".to_owned());
    }
    let guard = "!cancelled() && (github.event_name != 'merge_group' || success())";
    for (step, suffix) in [
        (current, ""),
        (perl, " && steps.queue-perl-current.outcome == 'success'"),
    ] {
        if step["if"].as_str() != Some(format!("${{{{ {guard}{suffix} }}}}").as_str()) {
            findings.push("a Perl step condition changed".to_owned());
        }
    }
    if perl["run"].as_str() != Some(COMMAND) {
        findings.push("the Perl command changed".to_owned());
    }
    // Inherit the Linux runner shell: a syntax-only override accepts a failing
    // Perl command without ever running it.
    for unset in [
        &workflow["defaults"]["run"]["shell"],
        &job["defaults"]["run"]["shell"],
        &perl["shell"],
        &perl["continue-on-error"],
    ] {
        if unset != &Yaml::BadValue {
            findings.push("the Perl tests must run and fail like any other step".to_owned());
        }
    }
    let runs = |text: &str| text.lines().filter(|line| line.contains(COMMAND)).count();
    if (runs(gates), runs(shards)) != (1, 0) {
        findings.push("the Perl tests must run once per qualification".to_owned());
    }
    Ok(findings)
}

#[test]
fn perl_library_tests_end_the_evidence_job() -> Result<(), String> {
    assert_eq!(
        perl_step_violations(WORKFLOW, SHARDS)?,
        Vec::<String>::new()
    );
    assert!(ROUTED.contains("elif [ \"$GITHUB_RESULT\" != \"success\" ]; then status=fail"));
    let run = "        run: cargo test -p ripr --lib --locked --features lang-perl -- perl\n";
    for (from, to, expected) in [
        (run, "        run: 'true'\n", "command changed"),
        (
            run,
            "        run: cargo test -p ripr --lib --locked --features lang-perl -- perl || true\n",
            "command changed",
        ),
        (
            "        id: perl-lib-tests\n",
            "        id: perl-lib-tests\n        shell: bash -n {0}\n",
            "must run and fail",
        ),
        (
            "        id: perl-lib-tests\n",
            "        id: perl-lib-tests\n        continue-on-error: true\n",
            "must run and fail",
        ),
        (
            "(github.event_name != 'merge_group' || success()) && steps",
            "github.event_name == 'pull_request' && steps",
            "condition changed",
        ),
        (
            " && steps.queue-perl-current.outcome == 'success' }}",
            " }}",
            "condition changed",
        ),
    ] {
        let findings = perl_step_violations(&edit_evidence_job(from, to)?, SHARDS)?;
        if !findings.iter().any(|finding| finding.contains(expected)) {
            return Err(format!("{to:?} was accepted: {findings:?}"));
        }
    }
    // Dropping the step or running it in both places is not one execution.
    let twice = perl_step_violations(WORKFLOW, &format!("{SHARDS}{run}"))?;
    assert!(
        twice.iter().any(|finding| finding.contains("once per")),
        "{twice:?}"
    );
    Ok(())
}

#[test]
fn sharded_hosted_tests_reject_partitioned_or_unselected_commands() {
    // A hash partition would drop tests inside a program, and a command without
    // the selection would build the whole workspace again; `verify` accepts neither.
    for (from, to) in [
        ("--profile ci", "--profile ci --partition hash:1/2"),
        (" \"${test_targets[@]}\"", ""),
    ] {
        for (label, command) in [
            ("test", SHARDED_TEST_COMMAND),
            ("list", SHARDED_LIST_COMMAND),
            ("program", SHARDED_PROGRAMS_COMMAND),
        ] {
            let changed = replace_command_line(SHARDS, command, &command.replace(from, to));
            assert_ne!(changed, SHARDS, "{label} did not change the workflow");
            let expected =
                format!("shards: expected exactly one {label} command for its test targets");
            assert!(
                shard_contract_violations(&changed, ROUTED).contains(&expected),
                "{label}/{to} was not rejected"
            );
            let decoy = format!("{changed}\n# {command}\n");
            assert!(
                shard_contract_violations(&decoy, ROUTED).contains(&expected),
                "a comment hid the {label}/{to} drift"
            );
        }
    }
    let changed = SHARDS.replace(
        "'unit-and-xtask' || 'integration-except-xtask'",
        "'integration-except-xtask' || 'unit-and-xtask'",
    );
    assert_ne!(changed, SHARDS);
    assert!(
        shard_contract_violations(&changed, ROUTED).contains(
            &"shards: expected exactly one receipt command for its test targets".to_owned()
        )
    );
}

#[test]
fn sharded_hosted_tests_list_the_partition_before_the_run() {
    let expected = "shards: the test list must precede the test run".to_string();
    assert!(!shard_contract_violations(SHARDS, ROUTED).contains(&expected));
    // Swap the two commands: the run then precedes the listing again.
    let swapped = SHARDS
        .replace(SHARDED_LIST_COMMAND, "\u{0}")
        .replace(SHARDED_TEST_COMMAND, SHARDED_LIST_COMMAND)
        .replace('\u{0}', SHARDED_TEST_COMMAND);
    assert_ne!(swapped, SHARDS);
    assert!(
        shard_contract_violations(&swapped, ROUTED).contains(&expected),
        "a listing after the run was not rejected"
    );
}

#[test]
fn sharded_hosted_tests_reject_a_changed_nextest_version() {
    for replacement in ["tool: nextest", "tool: nextest@0.9.148"] {
        let changed = SHARDS.replace("tool: nextest@0.9.149", replacement);
        assert_ne!(changed, SHARDS);
        assert!(
            shard_contract_violations(&changed, ROUTED)
                .contains(&"shards: nextest must remain pinned to 0.9.149".to_owned())
        );
        let decoy = format!("{changed}\n# tool: nextest@0.9.149\n");
        assert!(
            shard_contract_violations(&decoy, ROUTED)
                .contains(&"shards: nextest must remain pinned to 0.9.149".to_owned())
        );
    }
}

#[test]
fn rust_gate_workflow_allows_only_the_shard_condition_on_the_test_step() {
    assert!(WORKFLOW.contains(SHARDED_TEST_CONDITION));
    for other in [
        "        if: inputs.test-shards != 4",
        "        if: always() && inputs.test-shards == 1",
        "        if: false",
    ] {
        let changed = WORKFLOW.replace(SHARDED_TEST_CONDITION, other);
        assert!(
            contract_violations(&changed)
                .contains(&"rust-tests: required step must remain unconditional".to_owned()),
            "{other}"
        );
    }
    // The shard condition does not excuse any other required gate.
    let changed = WORKFLOW.replace(
        "        id: clippy",
        &format!("        id: clippy\n{SHARDED_TEST_CONDITION}"),
    );
    assert!(
        contract_violations(&changed)
            .contains(&"clippy: required step must remain unconditional".to_owned())
    );
}

#[test]
fn sharded_hosted_tests_reject_a_dropped_or_softened_shard_check() {
    for (from, to) in [
        (
            SHARDED_TEST_COMMAND,
            "cargo nextest run --workspace --profile ci",
        ),
        (
            "fail-fast: ${{ github.event_name == 'merge_group' }}",
            "continue-on-error: true",
        ),
        (
            "fail-fast: ${{ github.event_name == 'merge_group' }}",
            "fail-fast: false",
        ),
        ("shard: [1, 2]", "shard: [1]"),
        ("-- verify-test-shards", "-- other-command"),
        ("            --require-native-list-supervision \\\n", ""),
        ("            --by-target-kind \\\n", ""),
        ("            --check-covered-by \\\n", ""),
        (
            "python3 tools/ci/shard-verifier-artifact.py launch",
            "target/xtask-binary/xtask verify-test-shards",
        ),
        ("--runner-temp \"$RUNNER_TEMP\"", "--runner-temp \"$PWD\""),
        (
            "--provenance target/nextest/ci/verifier-artifact.json",
            "--provenance discarded.json",
        ),
        (
            "path: ${{ steps.xtask-artifact.outputs.path }}",
            "path: target/xtask-binary/",
        ),
        (
            "staging=\"$(mktemp -d \"$RUNNER_TEMP/ripr-xtask-upload.XXXXXX\")\"",
            "staging=target/xtask-binary",
        ),
        (
            "--destination \"$staging/payload\"",
            "--destination target/xtask-binary",
        ),
        (
            "printf 'path=%s\\n' \"$staging/payload\" >> \"$GITHUB_OUTPUT\"",
            "printf 'path=target/xtask-binary\\n' >> \"$GITHUB_OUTPUT\"",
        ),
        (
            "if-no-files-found: error\n          retention-days: 1",
            "if-no-files-found: warn\n          retention-days: 1",
        ),
        (
            "-xtask-${{ github.run_attempt }}\n          path:",
            "-xtask-0\n          path:",
        ),
        ("            --shards 2 \\\n", "            --shards 3 \\\n"),
        ("            --sha \"$(git rev-parse HEAD)\" \\\n", ""),
        (
            "    if: ${{ !cancelled() }}\n    runs-on",
            "    if: success()\n    runs-on",
        ),
    ] {
        let changed = SHARDS.replace(from, to);
        assert_ne!(
            changed, SHARDS,
            "fixture must change the shard workflow: {from}"
        );
        assert!(
            !shard_contract_violations(&changed, ROUTED).is_empty(),
            "softening `{from}` was not rejected"
        );
    }
}

#[test]
fn sharded_verifier_rejects_obsolete_download_or_selector_beside_bound_handoff() {
    for obsolete in [
        "find xtask-binary -type f -name xtask | sort -V | tail -n 1",
        "pattern: ${{ inputs.artifact-name }}-xtask-*",
    ] {
        let changed = format!("{SHARDS}\n{obsolete}\n");
        assert!(
            shard_contract_violations(&changed, ROUTED)
                .iter()
                .any(|finding| finding.contains("obsolete executable selection")),
            "obsolete executable selection was not rejected: {obsolete}"
        );
    }
}

#[test]
fn routed_result_cannot_pass_without_the_hosted_shards() {
    for (from, to) in [
        ("test-shards: 2\n", "test-shards: 1\n"),
        (
            "elif [ \"$GITHUB_TESTS_RESULT\" != \"success\" ]; then status=fail",
            "elif false; then status=fail",
        ),
        (
            "rust-github, rust-github-tests, docs-gate,",
            "rust-github, docs-gate,",
        ),
        (
            "needs.admission.outputs.docs_only != 'true'\n      )\n    uses: ./.github/workflows/rust-test-shards.yml",
            "needs.admission.outputs.docs_only != 'true' || always()\n      )\n    uses: ./.github/workflows/rust-test-shards.yml",
        ),
    ] {
        let changed = ROUTED.replace(from, to);
        assert_ne!(changed, ROUTED, "fixture must change the caller: {from}");
        assert!(
            !shard_contract_violations(SHARDS, &changed).is_empty(),
            "weakening `{from}` was not rejected"
        );
    }
}

fn test_build_script(workflow: &str) -> Result<String, String> {
    let step = workflow
        .split_once("      - name: Build the test binaries one memory-heavy crate at a time\n")
        .ok_or_else(|| "missing serialized test-build step".to_owned())?
        .1
        .split("\n      - ")
        .next()
        .ok_or_else(|| "missing test-build step body".to_owned())?;
    let body = step
        .split_once("        run: |\n")
        .ok_or_else(|| "test-build step must keep a literal run block".to_owned())?
        .1;
    Ok(body
        .lines()
        .map(|line| line.strip_prefix("          ").unwrap_or(line))
        .collect::<Vec<_>>()
        .join("\n"))
}

fn checks_with_prepared_xtask(workflow: &str) -> bool {
    let commands = [
        "          build_phase workspace cargo test --no-run --locked --workspace \"${workspace[@]}\" --message-format=json-render-diagnostics",
        "        run: target/debug/xtask check-covered-by",
        "          strip --strip-debug -o \"$stripped\" target/debug/xtask",
        "      - name: Required Rust tests (shard ${{ matrix.shard }} of 2)",
    ];
    let mut previous = None;
    for command in commands {
        let positions: Vec<_> = workflow
            .lines()
            .enumerate()
            .filter_map(|(index, line)| (line == command).then_some(index))
            .collect();
        let [position] = positions.as_slice() else {
            return false;
        };
        if previous.is_some_and(|before| before >= *position) {
            return false;
        }
        previous = Some(*position);
    }
    let Some(check) = workflow.split("\n      - ").find(|block| {
        block.starts_with("name: Check covered-by with the prepared workspace binary\n")
    }) else {
        return false;
    };
    check
        .lines()
        .filter(|line| !line.trim().is_empty() && !line.trim_start().starts_with('#'))
        .collect::<Vec<_>>()
        .join("\n")
        == "name: Check covered-by with the prepared workspace binary\n        timeout-minutes: 20\n        run: target/debug/xtask check-covered-by"
        && !workflow.contains("cargo xtask check-covered-by")
}

#[test]
fn shards_check_covered_by_after_preparation_without_another_cargo_build() {
    assert!(checks_with_prepared_xtask(SHARDS));
}

#[test]
fn shards_reject_missing_early_conditional_or_suppressed_prepared_checks() {
    let command = "        run: target/debug/xtask check-covered-by";
    let step = format!(
        "      - name: Check covered-by with the prepared workspace binary\n        timeout-minutes: 20\n{command}\n"
    );
    for changed in [
        SHARDS.replace(command, ""),
        SHARDS.replace(command, &format!("{command} || true")),
        SHARDS.replace(
            command,
            &format!("        if: matrix.shard == 1\n{command}"),
        ),
        SHARDS.replace(command, "        run: cargo xtask check-covered-by"),
        SHARDS.replace(command, &format!("{command}\n{command}")),
        format!("{step}{}", SHARDS.replace(&step, "")),
        SHARDS.replace(
            "          build_phase workspace cargo test --no-run --locked --workspace \"${workspace[@]}\" --message-format=json-render-diagnostics",
            "",
        ),
    ] {
        assert!(!checks_with_prepared_xtask(&changed));
    }
}

#[test]
fn hosted_build_metrics_keep_commands_and_the_existing_artifact_root() -> Result<(), String> {
    let script = test_build_script(SHARDS)?;
    let commands: Vec<_> = script
        .lines()
        .map(str::trim_start)
        .filter(|line| line.starts_with("build_phase "))
        .collect();
    assert_eq!(
        commands,
        [
            "build_phase library-tests cargo test --no-run --locked --workspace --exclude xtask --lib --message-format=json-render-diagnostics",
            "build_phase without-xtask cargo test --no-run --locked --workspace --exclude xtask \"${without_xtask[@]}\" --message-format=json-render-diagnostics",
            "build_phase workspace cargo test --no-run --locked --workspace \"${workspace[@]}\" --message-format=json-render-diagnostics",
        ]
    );
    for required in [
        "metrics=target/nextest/ci/build-metrics",
        "time_tool=/usr/bin/time",
        "elapsed_seconds=%e\\nlargest_process_max_rss_kib=%M",
        "rss_scope=largest_command_or_waited_descendant_process_not_aggregate",
        "sample_period_seconds=5",
        "system-memory.tsv",
        "sampled_min_available_mb=",
        "sampled_max_swap_used_mb=",
        "measurement=unavailable",
        "python3 -I tools/ci/dependency-seed.py capture --capture-output",
        "outcomes=(\"${PIPESTATUS[@]}\")",
        "native_exit=\"${outcomes[0]}\"",
        "\"$native_exit:${outcomes[1]}\" = 0:0",
    ] {
        assert!(
            script.contains(required),
            "missing metric contract: {required}"
        );
    }
    assert!(
        !script.contains("%x"),
        "GNU time's exit field is not native status"
    );
    assert!(!script.contains("$RUNNER_TEMP"));
    assert!(SHARDS.contains("            target/nextest/ci/build-metrics/\n"));
    assert!(SHARDS.contains("            target/nextest/ci/junit.xml\n"));
    assert!(SHARDS.contains("            target/nextest/ci/run-context.txt\n"));
    Ok(())
}

/// Execute the literal workflow Bash with bounded stand-ins. This proves command
/// selection, status and evidence handling, not GNU time or a hosted Rust build.
#[cfg(target_os = "linux")]
mod hosted_build_metrics {
    use super::{SHARDS, test_build_script};
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;
    use std::process::Command;

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    struct Scratch(PathBuf);

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    const CARGO: &str = r#"#!/bin/bash
printf '%s\n' "$*" >> "$TRACE"
for ((i=0; i<100; i++)); do
  [ "$CASE" == no-samples ] && break
  [ -s target/nextest/ci/build-metrics/system-memory.tsv ] && break
  /bin/sleep 0.01
done
if [[ "$*" == *--lib* && "$*" != *--bins* ]]; then exit "$LIBRARY_EXIT"; fi
if [ "$CASE" == first-signal137 ]; then kill -KILL "$$"; fi
if [ "$CASE" == second-signal143 ] && [[ "$*" != *--exclude* ]]; then kill -TERM "$$"; fi
if [[ "$*" == *--exclude* ]]; then exit "$FIRST_EXIT"; else exit "$SECOND_EXIT"; fi
"#;
    const GIT: &str = r#"#!/bin/bash
[[ "$*" == 'rev-parse HEAD' ]] || exit 93
printf '%s\n' "$CHECKOUT_SHA"
"#;
    const FREE: &str = r#"#!/bin/bash
[ "$CASE" == no-samples ] && exit 0
printf '%s\n' 'Mem: 16384 11000 1000 10 4384 4200' 'Swap: 12288 375 11913'
if [ "$CASE" == multiple-samples ]; then
  printf '%s\n' 'Mem: 16384 12000 1000 10 3384 3000' 'Swap: 12288 450 11838'
  printf '%s\n' 'Mem: 16384 11500 1000 10 3884 3500' 'Swap: 12288 500 11788'
fi
"#;
    const AWK: &str = r#"#!/bin/bash
if [[ "$BROKEN_REPORTER" == 1 && ( "$*" == *sampled_min_available_mb* || "$*" == *elapsed_seconds* ) ]]; then exit 92; fi
exec /usr/bin/awk "$@"
"#;
    const TIMER: &str = r#"#!/bin/bash
[[ "$1" == -q && "$2" == -f && "$4" == -o ]] || exit 94
format="$3"; destination="$5"; shift 5
[[ "$format" == 'elapsed_seconds=%e\nlargest_process_max_rss_kib=%M' ]] || exit 95
if "$@"; then status=0; else status=$?; fi
case "$TIMER_MODE" in
  valid) printf 'elapsed_seconds=1.25\nlargest_process_max_rss_kib=12345\n' > "$destination" ;;
  malformed) printf 'elapsed_seconds=broken\nlargest_process_max_rss_kib=0\n' > "$destination" ;;
  empty) : > "$destination" ;;
esac
exit "$status"
"#;

    #[test]
    fn extracted_build_keeps_native_status_when_measurements_fail() -> TestResult {
        let script = test_build_script(SHARDS)?;
        assert_eq!(script.matches("time_tool=/usr/bin/time").count(), 1);
        // Only the instrument's path and Actions' shard expression are supplied
        // by the fixture; the production Bash, Cargo argv and reporters are real.
        let script = script
            .replace("time_tool=/usr/bin/time", "time_tool=\"$TEST_TIMER\"")
            .replace("${{ matrix.shard }}", "1");
        for (name, first, second, mode, reporter_fails) in [
            ("success", 0, 0, "valid", false),
            ("library-fails", 0, 0, "valid", false),
            ("first-fails", 17, 0, "valid", false),
            ("second-fails", 0, 17, "valid", false),
            ("first-signal137", 137, 0, "valid", false),
            ("second-signal143", 0, 143, "valid", false),
            ("missing-timer", 0, 0, "absent", false),
            ("missing-timer-fails", 17, 0, "absent", false),
            ("malformed-timer", 0, 0, "malformed", false),
            ("empty-timer", 0, 0, "empty", false),
            ("multiple-samples", 0, 0, "valid", false),
            ("no-samples", 0, 0, "valid", false),
            ("reporter-fails", 17, 0, "valid", true),
            ("reporter-fails-success", 0, 0, "valid", true),
        ] {
            let library = if name == "library-fails" { 23 } else { 0 };
            let path = std::env::temp_dir()
                .join(format!("ripr-build-metrics-{}-{name}", std::process::id()));
            fs::create_dir(&path)?;
            let scratch = Scratch(path);
            let bin = scratch.0.join("bin");
            fs::create_dir(&bin)?;
            let selection = scratch.0.join("target/nextest/ci");
            fs::create_dir_all(&selection)?;
            for scope in ["without-xtask", "workspace"] {
                fs::write(
                    selection.join(format!("test-targets-{scope}.txt")),
                    format!("--lib\n--bins\n--example\n{scope}\n"),
                )?;
            }
            let helpers = scratch.0.join("tools/ci");
            fs::create_dir_all(&helpers)?;
            for helper in ["dependency-seed.py", "main-qualification.py"] {
                fs::copy(
                    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                        .join("../tools/ci")
                        .join(helper),
                    helpers.join(helper),
                )?;
            }
            for (binary, source) in [
                ("cargo", CARGO),
                ("time", TIMER),
                ("git", GIT),
                ("free", FREE),
                // End the sampler after its first sample; no descendant outlives
                // this bounded source replay or delays its cleanup.
                ("sleep", "#!/bin/bash\nexit 1\n"),
                ("awk", AWK),
            ] {
                let file = bin.join(binary);
                fs::write(&file, source)?;
                fs::set_permissions(&file, fs::Permissions::from_mode(0o755))?;
            }
            let old_path = std::env::var_os("PATH").ok_or("PATH is unavailable")?;
            let path = std::env::join_paths(
                std::iter::once(bin.clone()).chain(std::env::split_paths(&old_path)),
            )?;
            let output = Command::new("timeout")
                .args(["--kill-after=1s", "5s", "bash", "-e", "-c", &script])
                .current_dir(&scratch.0)
                .env_remove("BASH_ENV")
                .env_remove("ENV")
                .env_remove("SHELLOPTS")
                .env_remove("BASHOPTS")
                .env("PATH", path)
                .env(
                    "TEST_TIMER",
                    bin.join(if mode == "absent" { "missing" } else { "time" }),
                )
                .env("TRACE", scratch.0.join("trace"))
                .env("CASE", name)
                .env("LIBRARY_EXIT", library.to_string())
                .env("FIRST_EXIT", first.to_string())
                .env("SECOND_EXIT", second.to_string())
                .env("TIMER_MODE", mode)
                .env("BROKEN_REPORTER", if reporter_fails { "1" } else { "0" })
                .env("CHECKOUT_SHA", "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa")
                .env("GITHUB_REPOSITORY", "fixture/repo")
                .env("GITHUB_RUN_ID", "123")
                .env("GITHUB_RUN_ATTEMPT", "4")
                .env("GITHUB_OUTPUT", scratch.0.join("step-outputs"))
                .output()?;
            let expected_exit = [library, first, second]
                .into_iter()
                .find(|&status| status != 0)
                .unwrap_or(0);
            assert_eq!(
                output.status.code(),
                Some(expected_exit),
                "{name}: {output:?}"
            );
            let trace = fs::read_to_string(scratch.0.join("trace"))?;
            let phases = [
                "test --no-run --locked --workspace --exclude xtask --lib --message-format=json-render-diagnostics\n",
                "test --no-run --locked --workspace --exclude xtask --lib --bins --example without-xtask --message-format=json-render-diagnostics\n",
                "test --no-run --locked --workspace --lib --bins --example workspace --test kani_version_probe --test wrapped_owner_pins --message-format=json-render-diagnostics\n",
            ];
            let started = if library != 0 {
                1
            } else if first != 0 {
                2
            } else {
                3
            };
            assert_eq!(
                trace,
                phases[..started].concat(),
                "{name}: Cargo count/order/argv changed"
            );
            let metrics = scratch.0.join("target/nextest/ci/build-metrics");
            let context = fs::read_to_string(metrics.join("context.txt"))?;
            for field in [
                "repository=fixture/repo",
                "checkout_sha=aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
                "run_id=123",
                "run_attempt=4",
                "shard=1/2",
                "sample_period_seconds=5",
            ] {
                assert!(context.contains(field), "{name}: missing {field}");
            }
            let samples = fs::read_to_string(metrics.join("system-memory.tsv"))?;
            assert_eq!(samples.is_empty(), name == "no-samples", "{name}");
            if reporter_fails {
                assert!(String::from_utf8_lossy(&output.stdout).contains("::warning::"));
                assert_eq!(
                    fs::read_to_string(metrics.join("system-summary.txt"))?,
                    "measurement=unavailable\n"
                );
                assert_eq!(
                    fs::read_to_string(metrics.join("without-xtask.txt"))?,
                    format!("native_exit={first}\nmeasurement=unavailable\n")
                );
                continue;
            }
            let system = fs::read_to_string(metrics.join("system-summary.txt"))?;
            let fields: &[&str] = match name {
                "multiple-samples" => &[
                    "sample_count=3",
                    "sampled_min_available_mb=3000",
                    "sampled_max_swap_used_mb=500",
                ],
                "no-samples" => &["sample_count=0", "measurement=unavailable"],
                _ => &[
                    "measurement=sampled",
                    "sampled_min_available_mb=4200",
                    "sampled_max_swap_used_mb=375",
                ],
            };
            for &field in fields {
                assert!(system.contains(field), "{name}: {system}");
            }
            if name == "no-samples" {
                assert!(!system.contains("sampled_min_available_mb="), "{system}");
                assert!(!system.contains("sampled_max_swap_used_mb="), "{system}");
            }
            for (index, (phase, status)) in [
                ("library-tests", library),
                ("without-xtask", first),
                ("workspace", second),
            ]
            .into_iter()
            .enumerate()
            {
                if index >= started {
                    assert!(!metrics.join(format!("{phase}.txt")).exists(), "{name}");
                    continue;
                }
                let result = fs::read_to_string(metrics.join(format!("{phase}.txt")))?;
                assert!(
                    result.contains(&format!("native_exit={status}\n")),
                    "{name}: {result}"
                );
                if mode == "valid" {
                    for field in [
                        "measurement=available",
                        "elapsed_seconds=1.25",
                        "largest_process_max_rss_kib=12345",
                    ] {
                        assert!(result.contains(field), "{name}: {result}");
                    }
                } else {
                    assert!(
                        result.contains("measurement=unavailable"),
                        "{name}: {result}"
                    );
                    assert!(
                        !result.contains("largest_process_max_rss_kib="),
                        "{name}: {result}"
                    );
                }
            }
        }
        Ok(())
    }
}

/// The Rust-only library lint (#14263). The supported Rust-only build decayed to
/// 38 warnings in a week because nothing failed on it; one step per workflow,
/// conditioned so exactly one of them runs for each `test-shards` route.
const RUST_ONLY_CLIPPY_COMMAND: &str =
    "cargo clippy -p ripr --lib --locked --no-default-features --features lang-rust -- -D warnings";
const RUST_ONLY_CLIPPY_GATES_CONDITION: &str = "if: inputs.test-shards == 1";
const RUST_ONLY_CLIPPY_SHARD_CONDITION: &str = "if: ${{ matrix.shard == 2 && !cancelled() && steps.queue-build-current.outcome != 'failure' && steps.queue-test-current.outcome != 'failure' && steps.queue-clippy-current.outcome == 'success' }}";

fn rust_only_clippy_violations(workflow: &str, shards: &str) -> Vec<String> {
    let mut findings = Vec::new();
    for (label, text, condition) in [
        ("rust-gates", workflow, RUST_ONLY_CLIPPY_GATES_CONDITION),
        ("shards", shards, RUST_ONLY_CLIPPY_SHARD_CONDITION),
    ] {
        // A step ends at the next step or at the next job/top-level key.
        let steps: Vec<Vec<&str>> = text
            .split("\n      - ")
            .map(|step| {
                let mut lines = step.lines();
                let head = lines.next().into_iter();
                head.chain(lines.take_while(|line| line.is_empty() || line.starts_with("      ")))
                    .collect()
            })
            .filter(|step: &Vec<&str>| {
                step.iter()
                    .any(|line| line.trim() == format!("run: {RUST_ONLY_CLIPPY_COMMAND}"))
            })
            .collect();
        let [step] = steps.as_slice() else {
            findings.push(format!(
                "{label}: expected exactly one Rust-only library Clippy step, found {}",
                steps.len()
            ));
            continue;
        };
        let conditions: Vec<&str> = step
            .iter()
            .map(|line| line.trim())
            .filter(|line| line.starts_with("if:"))
            .collect();
        if conditions != [condition] {
            findings.push(format!(
                "{label}: the Rust-only library Clippy step must carry only `{condition}`, found {conditions:?}"
            ));
        }
        if step.iter().any(|line| line.contains("continue-on-error")) {
            findings.push(format!(
                "{label}: the Rust-only library Clippy step must not continue on error"
            ));
        }
    }
    findings
}

#[test]
fn rust_only_library_lint_runs_once_on_each_test_route() {
    let findings = rust_only_clippy_violations(WORKFLOW, SHARDS);
    assert!(findings.is_empty(), "{findings:?}");
}

#[test]
fn rust_only_library_lint_rejects_removal_weakening_and_condition_drift() {
    let run_line = format!("run: {RUST_ONLY_CLIPPY_COMMAND}");
    let without_deny = RUST_ONLY_CLIPPY_COMMAND.replace(" -- -D warnings", "");
    let cases: [(&str, String, String, &str); 5] = [
        (
            "removed from rust-gates",
            WORKFLOW.replace(&run_line, "run: true"),
            SHARDS.to_owned(),
            "rust-gates: expected exactly one Rust-only library Clippy step, found 0",
        ),
        (
            "warnings allowed in shards",
            WORKFLOW.to_owned(),
            SHARDS.replace(RUST_ONLY_CLIPPY_COMMAND, &without_deny),
            "shards: expected exactly one Rust-only library Clippy step, found 0",
        ),
        (
            "rust-gates runs it on every route",
            WORKFLOW.replace(
                &format!(
                    "{RUST_ONLY_CLIPPY_GATES_CONDITION}\n        run: cargo clippy -p ripr --lib"
                ),
                "run: cargo clippy -p ripr --lib",
            ),
            SHARDS.to_owned(),
            "rust-gates: the Rust-only library Clippy step must carry only `if: inputs.test-shards == 1`, found []",
        ),
        (
            "both shards run it",
            WORKFLOW.to_owned(),
            SHARDS.replace(RUST_ONLY_CLIPPY_SHARD_CONDITION, "if: ${{ !cancelled() }}"),
            "shards: the Rust-only library Clippy step must carry only `if: ${{ matrix.shard == 2 && !cancelled() && steps.queue-build-current.outcome != 'failure' && steps.queue-test-current.outcome != 'failure' && steps.queue-clippy-current.outcome == 'success' }}`, found [\"if: ${{ !cancelled() }}\"]",
        ),
        (
            "shard step made advisory",
            WORKFLOW.to_owned(),
            SHARDS.replace(
                &format!("{RUST_ONLY_CLIPPY_SHARD_CONDITION}\n"),
                &format!("{RUST_ONLY_CLIPPY_SHARD_CONDITION}\n        continue-on-error: true\n"),
            ),
            "shards: the Rust-only library Clippy step must not continue on error",
        ),
    ];
    for (label, workflow, shards, expected) in cases {
        assert!(
            workflow != WORKFLOW || shards != SHARDS,
            "{label}: the mutation did not change either workflow"
        );
        let findings = rust_only_clippy_violations(&workflow, &shards);
        assert!(
            findings.iter().any(|finding| finding == expected),
            "{label}: expected {expected:?}, got {findings:?}"
        );
    }
    let duplicated = format!("{WORKFLOW}\n      - name: Again\n        {run_line}\n");
    assert!(rust_only_clippy_violations(&duplicated, SHARDS).contains(
        &"rust-gates: expected exactly one Rust-only library Clippy step, found 2".to_owned()
    ));
    let decoy = format!(
        "{}\n# {run_line}\n",
        WORKFLOW.replace(&run_line, "run: true")
    );
    assert!(
        !rust_only_clippy_violations(&decoy, SHARDS).is_empty(),
        "a comment hid the removal"
    );
}

/// The one-preview-language library lints (#23717). A Python file imported a
/// TypeScript-only helper and main stopped building without `lang-typescript`,
/// because no hosted job built Rust with exactly one preview language. The
/// gates job runs one step per set on every route, and each must fail the job.
const ONE_PREVIEW_LANGUAGE_CLIPPY_STEPS: [(&str, &str); 2] = [
    (
        "Strict Rust and Python ripr library Clippy",
        "cargo clippy -p ripr --lib --locked --no-default-features --features lang-rust,lang-python -- -D warnings",
    ),
    (
        "Strict Rust and TypeScript ripr library Clippy",
        "cargo clippy -p ripr --lib --locked --no-default-features --features lang-rust,lang-typescript -- -D warnings",
    ),
];

/// Every line of the step is pinned: a condition, `continue-on-error`, a
/// `shell:` override or a `run: |` wrapper would each be a line outside this list.
fn one_preview_language_clippy_violations(workflow: &str) -> Vec<String> {
    let mut findings = Vec::new();
    for (name, command) in ONE_PREVIEW_LANGUAGE_CLIPPY_STEPS {
        // A step ends at the next step or at the next job/top-level key.
        let steps: Vec<Vec<&str>> = workflow
            .split("\n      - ")
            .map(|step| {
                let mut lines = step.lines();
                let head = lines.next().into_iter();
                head.chain(lines.take_while(|line| line.is_empty() || line.starts_with("      ")))
                    .map(str::trim)
                    .filter(|line| !line.is_empty() && !line.starts_with('#'))
                    .collect()
            })
            .filter(|step: &Vec<&str>| step.iter().any(|line| line.contains(command)))
            .collect();
        let [step] = steps.as_slice() else {
            findings.push(format!(
                "expected exactly one step naming `{command}`, found {}",
                steps.len()
            ));
            continue;
        };
        let expected = [format!("name: {name}"), format!("run: {command}")];
        let unpinned: Vec<&str> = step
            .iter()
            .copied()
            .filter(|line| {
                !expected.iter().any(|want| want == line)
                    && !line.starts_with("id: ")
                    && !line.starts_with("timeout-minutes: ")
            })
            .collect();
        // The message below promises an id and a timeout; require both.
        let missing = expected
            .iter()
            .any(|want| !step.iter().any(|line| line == want))
            || ["id: ", "timeout-minutes: "]
                .iter()
                .any(|prefix| !step.iter().any(|line| line.starts_with(prefix)));
        if missing || !unpinned.is_empty() {
            findings.push(format!(
                "the `{name}` step must be its name, an id, a timeout and `run: {command}` only, found extra {unpinned:?}"
            ));
        }
        // The step's own lines can be intact while its job never fails or
        // never runs. It must sit in the gates job, whose header carries no
        // condition and no tolerance for failure.
        let before = workflow.split(command).next().unwrap_or_default();
        let job = before
            .rsplit("\njobs:\n")
            .next()
            .unwrap_or_default()
            .lines()
            .rfind(|line| {
                line.starts_with("  ")
                    && !line.starts_with("   ")
                    && !line.starts_with("  #")
                    && line.ends_with(':')
            })
            .unwrap_or_default();
        let header: Vec<&str> = before
            .rsplit(&format!("\n{job}\n"))
            .next()
            .unwrap_or_default()
            .lines()
            .take_while(|line| *line != "    steps:")
            .filter(|line| {
                line.starts_with("    if:") || line.starts_with("    continue-on-error:")
            })
            .map(str::trim)
            .collect();
        if job != "  rust-gates:" || !header.is_empty() {
            findings.push(format!(
                "the `{name}` step must run in the unconditional, failing `rust-gates` job, found job `{}` with {header:?}",
                job.trim()
            ));
        }
    }
    findings
}

#[test]
fn one_preview_language_library_lints_run_on_every_gates_route() {
    let findings = one_preview_language_clippy_violations(WORKFLOW);
    assert!(findings.is_empty(), "{findings:?}");
}

#[test]
fn one_preview_language_library_lints_reject_removal_weakening_and_conditions() {
    let [(python_name, python), (typescript_name, typescript)] = ONE_PREVIEW_LANGUAGE_CLIPPY_STEPS;
    let python_id = "        id: rust_python_clippy\n";
    let typescript_id = "        id: rust_typescript_clippy\n";
    let python_run = format!("        run: {python}\n");
    let gates_header = "  rust-gates:\n    name: Rust gates\n";
    let wrong_job = |job: &str, header: &str| {
        format!(
            "the `{python_name}` step must run in the unconditional, failing `rust-gates` job, found job `{job}` with {header}"
        )
    };
    let cases: [(&str, String, String); 11] = [
        (
            "gates job tolerates failure",
            WORKFLOW.replacen(
                gates_header,
                &format!("{gates_header}    continue-on-error: true\n"),
                1,
            ),
            wrong_job("rust-gates:", "[\"continue-on-error: true\"]"),
        ),
        (
            "gates job skipped",
            WORKFLOW.replacen(gates_header, &format!("{gates_header}    if: false\n"), 1),
            wrong_job("rust-gates:", "[\"if: false\"]"),
        ),
        (
            "moved to a job outside the gates result",
            WORKFLOW.replace(
                &format!("      - name: {python_name}\n"),
                &format!("  advisory:\n    steps:\n      - name: {python_name}\n"),
            ),
            wrong_job("advisory:", "[]"),
        ),
        (
            "timeout removed",
            WORKFLOW.replace(
                &format!("{python_id}        timeout-minutes: 15\n"),
                python_id,
            ),
            format!(
                "the `{python_name}` step must be its name, an id, a timeout and `run: {python}` only, found extra []"
            ),
        ),
        (
            "python set removed",
            WORKFLOW.replace(python, "true"),
            format!("expected exactly one step naming `{python}`, found 0"),
        ),
        (
            "typescript set allows warnings",
            WORKFLOW.replace(typescript, &typescript.replace(" -- -D warnings", "")),
            format!("expected exactly one step naming `{typescript}`, found 0"),
        ),
        (
            "typescript set hidden in a comment",
            WORKFLOW.replace(
                &format!("        run: {typescript}\n"),
                &format!("        run: true\n        # {typescript}\n"),
            ),
            format!("expected exactly one step naming `{typescript}`, found 0"),
        ),
        (
            "limited to one route",
            WORKFLOW.replace(
                python_id,
                &format!("{python_id}        if: inputs.test-shards == 1\n"),
            ),
            format!(
                "the `{python_name}` step must be its name, an id, a timeout and `run: {python}` only, found extra [\"if: inputs.test-shards == 1\"]"
            ),
        ),
        (
            "made advisory",
            WORKFLOW.replace(
                typescript_id,
                &format!("{typescript_id}        continue-on-error: true\n"),
            ),
            format!(
                "the `{typescript_name}` step must be its name, an id, a timeout and `run: {typescript}` only, found extra [\"continue-on-error: true\"]"
            ),
        ),
        (
            "failure swallowed in a block",
            WORKFLOW.replace(
                &python_run,
                &format!("        run: |\n          {python} || true\n"),
            ),
            format!(
                "the `{python_name}` step must be its name, an id, a timeout and `run: {python}` only, found extra [\"run: |\", \"{python} || true\"]"
            ),
        ),
        (
            "shell that ignores errors",
            WORKFLOW.replace(
                python_id,
                &format!("{python_id}        shell: bash {{0}}\n"),
            ),
            format!(
                "the `{python_name}` step must be its name, an id, a timeout and `run: {python}` only, found extra [\"shell: bash {{0}}\"]"
            ),
        ),
    ];
    for (label, workflow, expected) in cases {
        assert!(
            workflow != WORKFLOW,
            "{label}: the mutation did not change the workflow"
        );
        let findings = one_preview_language_clippy_violations(&workflow);
        assert!(
            findings.contains(&expected),
            "{label}: expected {expected:?}, got {findings:?}"
        );
    }
}

#[test]
fn goldens_fresh_base_merge_brackets_goldens_step() -> Result<(), String> {
    check_fresh_golden_steps(WORKFLOW)?;
    for condition in [PREPARE_GOLDENS_IF, CLEANUP_GOLDENS_IF] {
        let disabled = WORKFLOW.replace(condition, &format!("{condition} && false"));
        if check_fresh_golden_steps(&disabled).is_ok() {
            return Err(format!("disabled workflow condition passed: {condition}"));
        }
    }
    Ok(())
}

const PREPARE_GOLDENS_IF: &str =
    "if: github.event_name == 'pull_request' && inputs.subject-sha == ''";
const CLEANUP_GOLDENS_IF: &str = "if: always() && steps.goldens_fresh_merge.outputs.worktree != ''";

fn check_fresh_golden_steps(source: &str) -> Result<(), String> {
    let blocks: Vec<_> = source.split("\n      - ").skip(1).collect();
    let idx = |id: &str| -> Result<usize, String> {
        blocks
            .iter()
            .position(|block| step_id(block) == Some(id))
            .ok_or_else(|| format!("missing step id `{id}`"))
    };
    let prep_idx = idx("goldens_fresh_merge")?;
    let goldens_idx = idx("goldens_fixtures")?;
    let cleanup_idx = idx("goldens_cleanup")?;
    if !(prep_idx < goldens_idx && goldens_idx < cleanup_idx) {
        return Err("the fresh worktree must bracket the unconditional golden gate".into());
    }
    let prep = blocks
        .get(prep_idx)
        .ok_or("missing fresh merge preparation")?;
    let gate = blocks.get(goldens_idx).ok_or("missing golden gate")?;
    let cleanup = blocks
        .get(cleanup_idx)
        .ok_or("missing fresh worktree cleanup")?;
    if !prep.lines().any(|line| line.trim() == PREPARE_GOLDENS_IF)
        || !prep.contains("git merge-tree --write-tree --no-messages")
        || !gate.contains("FRESH_TREE: ${{ steps.goldens_fresh_merge.outputs.worktree }}")
        || !cleanup
            .lines()
            .any(|line| line.trim() == CLEANUP_GOLDENS_IF)
        || !cleanup.contains("FRESH_TREE: ${{ steps.goldens_fresh_merge.outputs.worktree }}")
        || !cleanup.contains("ORIG_HEAD: ${{ steps.goldens_fresh_merge.outputs.orig_head }}")
    {
        return Err("fresh merge, golden producer and cleanup must bind the admitted PR and one disposable worktree".into());
    }
    Ok(())
}

// #14500: a merge group stops once a hosted lane has actually failed, so the
// queue ejects the entry instead of waiting for the rest of a doomed group. The
// stop may only shorten a failure: it is queue-only, triggered by a concluded
// `failure`, runs no candidate code, and the always-run summary still fails on
// the cancelled lane.
fn failed_group_stop_violations(routed: &str) -> Vec<String> {
    let mut findings = Vec::new();
    for (job, lane) in [
        ("stop-group-after-gate-failure", "rust-github"),
        ("stop-group-after-test-failure", "rust-github-tests"),
    ] {
        let Some(body) = job_body(routed, job) else {
            findings.push(format!("{job}: missing or duplicated"));
            continue;
        };
        let expected_if = format!(
            "    if: github.repository == 'EffortlessMetrics/ripr-swarm' && (!cancelled() && github.event_name == 'merge_group' && needs.{lane}.result == 'failure')\n"
        );
        for required in [
            format!("    needs: [{lane}]\n"),
            expected_if,
            "    permissions:\n      actions: write\n    steps:\n".to_owned(),
            "        run: gh run cancel \"$RUN_ID\" --repo \"$REPO\"\n".to_owned(),
            "          RUN_ID: ${{ github.run_id }}\n".to_owned(),
        ] {
            if !body.contains(&required) {
                findings.push(format!("{job}: lost `{}`", required.trim()));
            }
        }
        for forbidden in ["uses:", "checkout", "cargo", "contents:", "always()"] {
            if body.contains(forbidden) {
                findings.push(format!("{job}: must not contain `{forbidden}`"));
            }
        }
    }
    let Some(result) = job_body(routed, "result") else {
        findings.push("result: missing".to_owned());
        return findings;
    };
    for required in [
        "    if: github.repository == 'EffortlessMetrics/ripr-swarm' && (always())\n",
        "      - name: Summarize routed result\n        if: always()\n",
        "elif [ \"$GITHUB_RESULT\" != \"success\" ]; then status=fail",
        "elif [ \"$GITHUB_TESTS_RESULT\" != \"success\" ]; then status=fail",
    ] {
        if !result.contains(required) {
            findings.push(format!("result: lost `{}`", required.trim()));
        }
    }
    findings
}

#[test]
fn failed_merge_group_stop_only_shortens_a_confirmed_failure() {
    assert_eq!(failed_group_stop_violations(ROUTED), Vec::<String>::new());
    let gate_if = "    if: github.repository == 'EffortlessMetrics/ripr-swarm' && (!cancelled() && github.event_name == 'merge_group' && needs.rust-github.result == 'failure')\n";
    for (from, to) in [
        // No explicit status function means GitHub implicitly checks success().
        (
            gate_if,
            "    if: github.repository == 'EffortlessMetrics/ripr-swarm' && (github.event_name == 'merge_group' && needs.rust-github.result == 'failure')\n",
        ),
        (
            "    if: github.repository == 'EffortlessMetrics/ripr-swarm' && (!cancelled() && github.event_name == 'merge_group' && needs.rust-github-tests.result == 'failure')\n",
            "    if: github.repository == 'EffortlessMetrics/ripr-swarm' && (github.event_name == 'merge_group' && needs.rust-github-tests.result == 'failure')\n",
        ),
        // Admission or manual diagnostics would lose their complete outcome.
        (
            gate_if,
            "    if: github.repository == 'EffortlessMetrics/ripr-swarm' && (!cancelled() && needs.rust-github.result == 'failure')\n",
        ),
        // A lane that has not failed must never be stopped.
        (
            gate_if,
            "    if: github.repository == 'EffortlessMetrics/ripr-swarm' && (!cancelled() && github.event_name == 'merge_group' && needs.rust-github.result != 'success')\n",
        ),
        // The stop job must not run candidate code with a write token.
        (
            "      - name: Cancel the remaining jobs of this merge group\n",
            "      - uses: actions/checkout@v6\n      - name: Cancel the remaining jobs of this merge group\n",
        ),
        // A cancelled lane must still reach the failing summary.
        (
            "      - name: Summarize routed result\n        if: always()\n",
            "      - name: Summarize routed result\n        if: success()\n",
        ),
        (
            "elif [ \"$GITHUB_TESTS_RESULT\" != \"success\" ]; then status=fail",
            "elif [ \"$GITHUB_TESTS_RESULT\" = \"failure\" ]; then status=fail",
        ),
    ] {
        let changed = ROUTED.replacen(from, to, 1);
        assert_ne!(changed, ROUTED, "control must engage: {from}");
        assert!(
            !failed_group_stop_violations(&changed).is_empty(),
            "mutation must violate the contract: {to}"
        );
    }
    let removed = ROUTED.replacen(
        "  stop-group-after-test-failure:\n",
        "  stop-group-after-test-failure-renamed:\n",
        1,
    );
    assert_ne!(removed, ROUTED);
    assert!(!failed_group_stop_violations(&removed).is_empty());
}

/// #17709/#20113: H accepts a formatted preview and product-independent
/// source policy. Every G route retains its native inventory policy.
fn h_admission_policy_contract(routed: &str) -> Result<(), String> {
    const SWITCH: &str = "RIPR_CI_POLICY_COVERAGE";
    if [routed, WORKFLOW, SHARDS]
        .iter()
        .any(|source| source.contains(SWITCH))
    {
        return Err("routed jobs must never defer native inventory".into());
    }
    let workflow = yaml_rust2::YamlLoader::load_from_str(routed).map_err(|e| e.to_string())?;
    let [document] = workflow.as_slice() else {
        return Err("expected one routed workflow".to_owned());
    };
    let admission = &document["jobs"]["admission-policy"];
    let condition = admission["if"]
        .as_str()
        .ok_or("admission-policy condition")?;
    if !condition.contains("github.event_name == 'pull_request' &&")
        || !condition.contains("needs.admission.outputs.proof_phase == 'admission'")
        || !admission["continue-on-error"].is_badvalue()
    {
        return Err("source policy is required only on H".into());
    }
    let steps = admission["steps"]
        .as_vec()
        .ok_or("admission-policy steps")?;
    let checkout = &steps.first().ok_or("missing preview checkout")?["with"];
    if checkout["fetch-depth"].as_i64() != Some(2)
        || checkout["ref"].as_str() != Some("${{ github.sha }}")
        || checkout["persist-credentials"].as_bool() != Some(false)
    {
        return Err("checkout must bind the preview and its parents without credentials".into());
    }
    if !steps.iter().any(|step| {
        step["uses"]
            .as_str()
            .is_some_and(|action| action.starts_with("dtolnay/rust-toolchain@"))
            && step["with"]["components"].as_str() == Some("rustfmt")
    }) {
        return Err("H toolchain must install rustfmt".into());
    }
    let cargo: Vec<_> = steps
        .iter()
        .filter_map(|step| {
            let run = step["run"].as_str()?.trim();
            run.contains("cargo ").then_some((run, step))
        })
        .collect();
    let expected = [
        "cargo fmt --check",
        "cargo run --locked -p repo-policy -- preflight",
    ];
    if !cargo.iter().map(|(run, _)| *run).eq(expected)
        || cargo
            .iter()
            .any(|(_, step)| !step["if"].is_badvalue() || !step["continue-on-error"].is_badvalue())
    {
        return Err("expected unconditional formatting followed by source policy only".into());
    }
    Ok(())
}

#[test]
fn h_admission_refuses_unformatted_previews_before_the_queue() -> Result<(), String> {
    h_admission_policy_contract(ROUTED)?;
    let (_, tail) = ROUTED
        .split_once("\n  admission-policy:\n")
        .ok_or("admission-policy job")?;
    let (job, _) = tail
        .split_once("\n  rust-github:\n")
        .ok_or("end of admission-policy job")?;
    let step = "      - name: Formatting preflight\n        run: cargo fmt --check\n";
    let policy = "        run: cargo run --locked -p repo-policy -- preflight\n";
    assert_eq!(job.matches(step).count(), 1);
    assert_eq!(job.matches(policy).count(), 1);
    let moved = job
        .replace(step, "")
        .replace(policy, &format!("{policy}\n{step}"));
    for (from, to) in [
        (step, ""),
        ("cargo fmt --check", "true"),
        ("cargo fmt --check", "cargo fmt --check || true"),
        (
            "run: cargo fmt --check",
            "if: false\n        run: cargo fmt --check",
        ),
        (
            "run: cargo fmt --check",
            "continue-on-error: true\n        run: cargo fmt --check",
        ),
        ("components: rustfmt", "components: llvm-tools-preview"),
        (job, moved.as_str()),
        ("fetch-depth: 2", "fetch-depth: 1"),
        (
            policy,
            "        run: cargo run --locked -p xtask -- ci-policy\n",
        ),
        (
            policy,
            "        if: false\n        run: cargo run --locked -p repo-policy -- preflight\n",
        ),
        (
            policy,
            "        run: cargo run --locked -p repo-policy -- preflight\n        env:\n          RIPR_CI_POLICY_COVERAGE: deferred-to-merge-queue\n",
        ),
    ] {
        assert_eq!(job.matches(from).count(), 1, "mutation subject {from:?}");
        let mutated = ROUTED.replacen(job, &job.replace(from, to), 1);
        assert_ne!(mutated, ROUTED, "control must engage: {from}");
        assert!(
            h_admission_policy_contract(&mutated).is_err(),
            "accepted mutation of {from} to {to}"
        );
    }
    Ok(())
}
