# Canonical product-gate plan

Issue #3330 establishes the typed authority for ordinary product gates before
any workflow migration. The implementation lives in
`tools/repo-policy/src/product_gate_plan.rs` and is intentionally pure: it describes gate
meaning and applicability without selecting a runner, invoking a provider, or
changing required-check routing.

For the implementation sequence, source owners and acceptance boundaries, see
[Implement the CI replacement](CI_REPLACEMENT.md). The current pure plan is a
starting point for that work; it is not yet the operational allocation or Result
authority described there.

The shared authority can be compiled independently of the RIPR product.
`xtask/src/product_gate_plan.rs` re-exports it for the existing parity and
workflow consumers. Pure plan tests live in `repo-policy`; workflow, nextest,
and documentation checks remain in xtask. This extraction is a prefix of
#13514 under #8197 and does not activate a workflow or change the gate inventory.

## Hosted qualification plan

The `qualification-plan` command stages the allocation contract for #8197.
Run it in a clean checkout of the accepted controller at protected main.
Supply a separate complete Git history containing that commit, the native
event base and the exact integration. A bare, blobless history suffices.
The command reads committed objects offline and never executes the candidate.

```bash
cargo run --locked -q -p repo-policy -- qualification-plan \
  --source "$HISTORY" --protected-main "$PROTECTED_MAIN" \
  --event-base "$EVENT_BASE" --head "$GITHUB_SHA" \
  --constituents "$CONSTITUENTS" --labels "$LABELS" \
  --reason "$ADMISSION_REASON" --out "$RUNNER_TEMP/plan.json" >> "$GITHUB_OUTPUT"
```

Use the admitted event's reason, comma-separated labels and ordered members.
Admission authenticates the live PR heads and queue entry IDs for the event.
The planner checks their count and order against the squash commits. Earlier
pending groups contribute each commit, PR number and changed path through
the event base. They still need their own live eligibility and required
results. The protected checkout supplies policy even when the event base is
an unmerged predecessor. PR previews use their admitted first parent and
also retain the source-head delta. Manual qualification uses the requested
main commit as its own event base. Both non-queue events pass `[]` as members.

The compact `plan-v1` JSON includes repository, controller source and compiler,
event, run, attempt, exact commit and tree, configuration blobs, ordered
history and the complete obligation list. Each row names its producer,
build domain, dependencies, result key and reason to execute or omit it.
No previous result can satisfy an execute row. Application of the plan
requires an independently trusted caller and finalizer. A digest only binds
the bytes.

The projected `rust`, `docs_only`, `docs_markdown`, `docs_capability` and
`vscode` outputs and the `expected_results` job map come from those same
rows. `plan_identity` binds the repository, controller commit, integration
commit and tree, run, attempt and SHA-256 of the entire file. The planner
requires a new destination and emits no selections on refusal. Substitute
`--verify` for `--out` to recompute and compare every byte before projecting
the same outputs again. A new attempt requires a new plan.

An empty or opaque scope selects general Rust proof. A documentation tip
cannot hide a pending Rust or editor change, even if another pending
commit reverts it. A history import always selects Rust proof. A verified
mechanical relocation requires an isolated composition. An unreadable
history, missing build configuration or contradictory membership refuses
allocation. Workflow activation and native verification remain with #14500.

## Current producer inventory

The hosted route in `routed-rust.yml` calls `.github/workflows/rust-gates.yml`
and `.github/workflows/rust-test-shards.yml`. The required
predicates are shared across routes. `ci-policy` owns dependency, process and
network policy once; standalone leaves remain available for local reruns.
Runner identity and matrix shape do not change product obligations.

| Canonical gate | Canonical command | Role | Surface |
| --- | --- | --- | --- |
| `product.rust.formatting` | `cargo fmt --check` | required | Rust |
| `product.rust.all_features_check` | `cargo clippy -p ripr --all-targets --all-features -- -D warnings` | required | Rust |
| `product.rust.clippy` | `cargo clippy --workspace --all-targets -- -D warnings` | required | Rust |
| `product.rust.workspace_tests` | `cargo nextest run --workspace --profile ci` | required | Rust |
| `product.rust.workspace_doc_tests` | `cargo test --workspace --doc` | required | Rust |
| `product.repository.precommit` | `cargo xtask ci-policy` | required | repository policy |
| `product.evidence.promotion_honesty` | `cargo xtask check-evidence-promotion-honesty` | required | evidence |
| `product.repository.agent_skills` | `cargo policy preflight` | required | repository policy |
| `product.repository.dependencies` | `cargo xtask check-dependencies` | required | repository policy |
| `product.repository.process_policy` | `cargo xtask check-process-policy` | required | repository policy |
| `product.repository.network_policy` | `cargo xtask check-network-policy` | required | repository policy |
| `product.evidence.goldens` | `cargo xtask goldens check` | required | evidence |
| `product.evidence.fixtures` | `cargo xtask fixtures` | required | evidence |

Only `cargo xtask goldens check-with-fixtures` satisfies both rows in one run.
It writes both reports, fails if either obligation fails, and reports one
`goldens_fixtures` outcome. Standalone commands remain available locally.

`product.rust.clippy` also carries the plain workspace type-check. `cargo clippy
--workspace --all-targets` and `cargo check --workspace --all-targets` build the
identical 523-unit set (same targets, features and profile; verified with
`cargo ... -Zunstable-options --unit-graph`), so a separate `product.rust.workspace_check`
step only repeated the compile of the workspace crates (about 2.2 minutes of a
hosted run) and was removed in #10341. A type error fails Clippy.

The Rust test contract is `canonical_nextest_plus_cargo_doc` (#3825,
`TEST_RUNNER_CONTRACT` in `tools/repo-policy/src/product_gate_plan.rs`). It is
intentionally dual:

| Subject | Required owner | Features | Evidence retained |
| --- | --- | --- | --- |
| lib, bin, integration, and example test binaries | `cargo nextest run --workspace --profile ci` | default | fresh `junit.xml` naming at least one test, plus `run-context.txt` with checkout SHA, tool versions, and blob identities of `Cargo.lock`, `.config/nextest.toml`, and `rust-gates.yml` |
| Rust doctests | `cargo test --workspace --doc` | default | job log only |
| Perl adapter library tests | `cargo test -p ripr --lib --locked --features lang-perl -- perl` | default plus lang-perl | required job log |
| Feature-specific lint | `cargo clippy -p ripr --all-targets --all-features -- -D warnings` and `cargo clippy -p ripr --lib --locked --no-default-features --features lang-rust -- -D warnings` | all / Rust-only | required job logs |

Nextest cannot execute doctests, so a green nextest row never stands in for the
doctest row, and neither row claims non-default-feature subjects. The `ci`
profile pins `retries = 0` and may not declare a `default-filter` (one closed
exclusion, below, moves a test to its own required job) or per-test execution
overrides, so every test selected by default is required. Its
one output-only exception retains successful JUnit output for the exact
`xtask::rust_activation` test
`installed_rustup_activation_keeps_the_exact_fixture_compiler` (#13123).
The parsed row must contain only the exact package/binary/test filter and
`junit.store-success-output = true`; changed scope, duplicate rows, extra fields,
and false or non-boolean retention refuse. Test selection, retries, deadlines
and concurrency are unchanged. The
`framed_lsp_`/`editor_agent_loop_` skip in `.config/nextest.toml` is a local
iteration hint and is never applied in CI. Nextest exit 0 without a fresh JUnit
report naming at least one test fails the step, so an empty selection cannot
render green. A change to the nextest config, the workflow, or `Cargo.lock`
changes the blob identities recorded in `run-context.txt`, so an older receipt
cannot be read as evidence for the new inputs.

The `ci` profile's only `default-filter` is the exact closed exclusion of the
public source-promotion production control
`xtask::source_promotion_workflow_contract`
`green_historical_diagnostics_are_rejected_by_the_real_final_gate` (#17352). It
compiles every covered_by test target cold in a materialized tree and cannot fit
the shards' hang window, so `rust-test-shards.yml` runs exactly that test in its
own required `source-promotion-control` job. Any other filter value or profile
refuses.

Hosted sharded form (#10507, hash layout #12777). On the GitHub-hosted route the same row runs as
two `cargo nextest run --workspace --profile ci --partition hash:N/2` jobs in
`rust-test-shards.yml`, started by `routed-rust.yml` in parallel with the hosted
`rust-gates.yml` job (every other gate, doctests and PR evidence). The gates
job is called with `test-shards: 2`, so its own `rust-tests` step is skipped, the
single `if: inputs.test-shards == 1` condition `xtask/src/product_gate_plan.rs` allows on
that row. The self-hosted routes keep the unpartitioned step in their gates job.
A partitioned run selects exactly the tests of the unpartitioned command because
`rust-test-shards-verify` runs `xtask verify-test-shards` (the binary shard 1 built), which fails the
hosted result unless each shard retained status 0, a run context naming this
repository, checkout, run, attempt, profile, partition and command with
`nextest_exit=0`, and a complete JUnit report with no failure whose testcases
are exactly that shard's partition list, and the partition lists are pairwise
disjoint and equal to the full workspace list; and `routed-rust.yml`'s
`result` job fails unless that job passed (also after a self-hosted tempfail
fallback). A missing, cancelled or red shard is a failure, never a pass. After
a partial "re-run failed jobs", each shard's evidence is its latest artifact
for this run at or below the verifying attempt (#10605), and the combined
context discloses `verified_attempts` whenever any accepted shard's evidence
comes from an attempt other than the verifying attempt, so reused results are
never presented as fresh. Each
shard retains its own `junit.xml` and `run-context.txt` (the context names the
partition and the blob identities of this workflow too), and the verifier writes
the combined `junit.xml` and `run-context.txt` plus `shards-summary.txt` under
the unsharded `<artifact>-nextest-<attempt>` name, so consumers of that
evidence, including the Contabo product contract, read the same files. The
Contabo importer accepts the one `if: inputs.test-shards == 1` condition on the
nextest row (it rehearses the unpartitioned form) and refuses any other. The
required Result waits for both the gates and the verified shards; neither
parallel producer can substitute for the other.

Focused tests in `xtask/src/product_gate_plan.rs` read the real workflow, nextest
config, and this table. Each of these fails `cargo nextest run`:

- removing, filtering, or respelling a required runner row, or adding any
  other single logical line (backslash continuations joined) that invokes
  `cargo test`/`cargo t`/`cargo nextest run`/`r`, including behind wrappers,
  leading flags, or a `+toolchain`;
- an `if:`, `continue-on-error:`, or `shell:` key (bare or quoted) on a runner
  step; an `if:` or `continue-on-error:` on any job; a `defaults:` block; or a
  doctest step that is anything other than exactly
  `run: cargo test --workspace --doc`;
- any `NEXTEST_*`, `RUSTDOCFLAGS`, or `CARGO_TARGET_*_RUNNER` variable in the
  workflow;
- a `default-filter` other than the closed source-promotion control exclusion,
  any override outside the closed native-activation output row, non-zero or table `retries`, or a different JUnit path in the parsed
  nextest config, quoted or inline;
- restating a different command in this table.

The `Required Rust tests` step body itself is executed under
`bash -eo pipefail` with the runners stubbed: a zero-test, leading-zero, junk,
missing, or stale-only report fails a green run, and a failing run keeps its
exit code in the step result and in `run-context.txt`.

These are text- and step-level controls over one workflow file, not a YAML or
shell interpreter. They do not resolve repository-defined Cargo aliases, read
runner-host or caller environment, catch control flow added to the nextest
step beyond the executed scenarios, assert the blob identities that
`run-context.txt` records, or guard a doctest run that selects zero doctests.
The all-feature
Test Analytics replay remains advisory telemetry and does not substitute for
either required gate.

The following current workflow producers are deliberately not ordinary
product-gate rows: advisory reports, uploaded artifacts, PR summaries,
coverage telemetry, release readiness, package listing, publish dry-runs, and
scheduled or release-only qualification. They remain operational or
release-specific evidence until a separate contract promotes them.

## Execution order and diagnostics

Formatting remains before CI-tool installation and hosted-cache restoration.
After setup, preflight, `ci-policy` and promotion honesty run first in gates.
Policy predicates run once and propagate failures before later gate steps.
The first xtask call compiles the driver; hosted shards run independently.

The required nextest step retains #3852's `rust-tests` ID, explicit `ci` profile,
fresh JUnit/context generation, original exit status, and two-file upload
unchanged. This companion does not replace that evidence implementation or
schedule another test suite.

Each named step exposes its own timing and outcome in the Actions job view and
workflow-jobs API. `Write gate summary` runs with `always()` and records the
workflow commit, subject head, run/attempt, route, and the actual outcomes for
the executed producers plus PR evidence. Dependency, process and network share
`precommit`'s outcome; leaf reports retain diagnostics. Non-PR evidence skips.
Skipped, cancelled and missing outcomes never count as success. A lost runner
can prevent a summary; the summary is not independent execution proof.

`Ripr Rust Small Result` remains the required check. Runner routing,
scratch-tempfail fallback, advisory reporting, artifact selection, and job
budgets are unchanged. The summary does not decide release readiness, establish
cargo-test/nextest equivalence (#3825), or claim a measured speedup.

`xtask/tests/rust_gate_workflow_contract.rs` guards the command inventory,
required-step shape, execution order, and outcome bindings. It includes
negative controls for omitted or duplicated commands, optional or suppressed
tests, late policy checks, failure-only summaries, and fabricated success.
Run it with `cargo test -p xtask --test rust_gate_workflow_contract`.

## Selection boundary

`ProductGatePlan::for_subject` selects applicable rows when selector authority
is present. A missing selector authority or an external-tree trust class
selects the complete route with an explicit reason. It never returns an empty
green plan for an unknown subject. A selected gate claims only the proposition
listed in its definition; its non-claim is explicit and remains separate from
the command that happens to produce it.

This is observational groundwork. Existing workflows remain authoritative, and
future migration must compare their selected rows with this plan before any
required check is rerouted.

## Product-independent policy bootstrap (#7158)

`cargo policy preflight` compiles only the unpublished `repo-policy` package and
its small JSON/hash dependency graph. It runs the existing workflow policy
(including composite actions, assistant-loop corpus, routed workflow and scratch
lease contracts) and agent-skill policy. Both the reusable Rust lane and docs lane
run it before the shared policy composition (`cargo xtask ci-policy` in Rust CI,
`cargo xtask precommit` in the docs lane). Both consume
`RIPR_POLICY_PREFLIGHT_RECEIPT` only after checking its exact input, implementation
and compiler identities. Missing, unreadable or stale receipts fail closed.
Without that environment variable, local precommit retains its workflow check.

The existing `cargo xtask check-workflows` and `check-agent-skills` commands
delegate to the same implementation. `cargo policy check-workflows` and
`cargo policy check-agent-skills` offer individual lightweight commands. Always
use Cargo to rebuild against current source; direct retained executables also
reject a source or compiler identity mismatch. Writable target directories remain
private to their execution owner. This extraction does not make the remaining
precommit table or the full docs lane product-independent. Workspace nextest and
Cargo doctests include the new package in the existing required test lane.

The policy executable anchors identity and policy reads to the nearest repository
workspace when started in a repository or member subdirectory. Cargo selects a
manifest before starting the executable: a separate or malformed nested fixture
package can therefore reject both `cargo policy` and the existing `cargo xtask`
alias before either binary runs. Invoke from the repository root, or use
`cargo run --locked --manifest-path /path/to/repository/Cargo.toml -p repo-policy -- preflight`
with the actual repository manifest when working inside such a fixture. The alias
does not promise to override nested Cargo package selection.


## Hosted policy composition (#7826)

`product.repository.precommit` retains `cargo xtask ci-policy` as its canonical
policy command. The packed route maps `ci-policy-native gate` to that identity
and requires the complementary `ci-policy-native ripr` inventory. All 41 predicates in
`PRECOMMIT_GATE_COMMANDS` are retained. The existing nine-check collect-all
producer runs once, before compilation-bearing file-policy enumeration; its
individual reports and errors remain authoritative. Remaining predicates run in
the shared aggregate. Ordinary local precommit retains its original fail-fast
policy order and selected Clippy.

Both compositions validate repository/HEAD/base identity, committed/staged/worktree
NUL change records and rename pairs, untracked inputs, completeness and applicable
Cargo metadata. Both run committed, staged and worktree `git diff --check`.
Rust CI consumes its source/toolchain/input-bound workflow/agent-skill receipt;
wrong, missing, stale or partial proof returns failure before file-policy work.
Standalone `ci_policy` writes `ci-policy.{json,md}`. The packed gate writes
`ci-policy-native-gate.{json,md}` with status `full_proof_pending`. Only Result
can join the gate and prepared RIPR inventories for the exact transaction.
Both routes preserve local `precommit-v2` and `precommit.md` reports. CI still
runs its required Clippy checks.

| Predicate/result | Producer | Consumer |
| --- | --- | --- |
| Workflow and agent skills | `cargo policy preflight` | shared policy receipt verifier; `agent_skills` outcome |
| 41 policy predicates and three whitespace checks | shared aggregate plus existing nine-scan producer | `precommit` step outcome; existing leaf reports and CI composition report |
| Evidence promotion honesty | standalone existing command (absent from the table) | `promotion_honesty` outcome |
| Dependencies, process and network | existing aggregate only; original leaf predicates and reports | `precommit` outcome and leaf diagnostics, not separate step outcomes |
| Formatting | existing aggregate and retained standalone step | existing step outcome and summary |
| Full default-feature workspace/all-target strict Clippy | explicit unchanged `cargo clippy --workspace --all-targets -- -D warnings` | `clippy` outcome |

#8198 removes #7826's repeated dependency/process/network launches, retaining
their mandatory predicates, diagnostics and failure propagation. Formatting
deduplication and local impact-selected Clippy remain outside this change.
Tests, doctests, all-features checks, platform routes, event admission, stable
required-check identity, runner configuration, diagnostics and owned process
draining are unchanged. A bounded trace can establish argv/count composition;
only matched native complete-lane measurements can establish runtime savings.
