# Implement the CI replacement

This is the code and proof entrypoint for the replacement in
[#4984](https://github.com/EffortlessMetrics/ripr-swarm/issues/4984).
[#11566](https://github.com/EffortlessMetrics/ripr-swarm/issues/11566) owns the
work graph; [#14500](https://github.com/EffortlessMetrics/ripr-swarm/issues/14500)
owns the integrated result. Keep current candidates and run receipts in those
records. This page explains where to work and how to establish the result.

## Required behavior

A reviewed explicit request receives product-independent admission. One trusted
plan selects the obligations for the actual combined candidate before product
runners allocate. Each compatible product has one preparation owner; ordinary
consumers cannot silently rebuild it. The finalizer checks every selected
obligation, then the native queue performs the protected landing. Main arrival
consumes that qualification without another product build.

Ordinary PR development events start no CI. Unknown scope widens or refuses;
missing, cancelled, stale or empty proof cannot pass. The replacement must carry
normal traffic and retire the displaced route. A first protected landing is an
implementation milestone, not completion of the replacement or its economics.

"Build once" means once per immutable source/configuration product. Default
tests, all-feature lint, Rust-only lint, native platforms and genuine package
qualification may need different products. Demonstrate that difference from
their actual inputs; different command spelling alone is insufficient.

## Start at the current missing implementation

Read [AGENTS.md](../../AGENTS.md), the applicable
[build-candidate procedure](../../.agents/skills/build-candidate/SKILL.md), and the
current opening sections of #11566/#14500. Reuse an existing candidate for the
same acceptance. Archived issue text and old measurements remain evidence, not
instructions to preserve the old execution layout.

| Change | Source owners | Acceptance owner |
| --- | --- | --- |
| Product-independent admission | `tools/repo-policy/src/main.rs`; `.github/actions/pr-candidate-admission/`; `routed-rust.yml` admission and Result jobs | #17709 / #4986 |
| Scope before allocation | `tools/repo-policy/src/product_gate_plan.rs`; `qualification_scope.rs`; `xtask/src/product_route_parity.rs` | #8197 |
| Trusted controller and exact subject | Admission action; trusted-source checkout and finalizer in `routed-rust.yml`; `tools/ci/main-qualification.py` | #4834 / #4836 |
| Shared native products and inventory | `rust-test-shards.yml`; `tools/ci/dependency-seed.py`; `xtask/src/precommit_v2.rs`; `native_libtest.rs` | #8194 / #13705 |
| Prepared CLI and cheaper test mechanics | `xtask/src/test_binary.rs`; scoreboard/pilot consumers; existing integration harness families | #14640 / #12914 |
| Selected semantic work and scheduling | `rust-gates.yml`; canonical plan consumers; policy, corpus, golden and PR-evidence owners | #4987 / #8198 |
| Complete Result | `xtask/src/verify_test_shards.rs`; `verify_test_shards/`; routed Result job | #8195 |
| Activation, refusal, retirement and cost | Native event tests; workflow roots; merge flow; existing `ci-budget` reports | #4840 / #4838 / #4842 / #4841 |

Workflow names above are under `.github/workflows/`. The
[canonical gate contract](PRODUCT_GATE_PLAN.md) identifies existing propositions
and their producers. Replace execution mechanics and their obsolete guards
together; retain discriminating tests for the propositions.

## Deliver the replacement in connected slices

1. **Keep admission product-independent.** The H source job runs
   `cargo fmt --check` before
   `cargo run --locked -p repo-policy -- preflight` for workflow and agent-skill
   policy. Default `xtask ci-policy` reaches RIPR and forces native listing;
   its complete obligations remain pending on H and required on G. Carry them
   into G's plan. Prove cold admission makes no product or product-test compiler
   invocation, and that failed source checks refuse admission.
2. **Verify the active plan.** The landed controller runs
   `cargo policy qualification-plan` and verifies its output before
   allocating product jobs. Result reads the same bytes and checks the
   native job and step records for this attempt.
   Bind the protected starting base, complete membership, actual G/tree,
   accepted controller generation and effective build domains. Runtime files,
   generated inputs, subprocess owners and absent-file dependencies participate
   in scope. Candidate policy changes receive predecessor selection plus tests
   of their new behavior.
3. **Prepare once and consume.** Both default partitions now read one
   workspace preparation with private writable state. #14501 connects the
   compatible file-policy listings. Its accepted receipt reader is staged
   first so the activating change can qualify on the same route. Remove hidden
   builders in gates and ordinary tests as well as the duplicate shard builds.
   A miss may cause one explicit charged preparation attempt, never an invisible
   build in every reader. Retain distinct package/compiler fixture obligations.
4. **Connect finalization, landing and retirement.** The same plan must drive
   allocation and Result. Demonstrate positive, refusal and recovery behavior
   on a protected native route, switch normal traffic, reconcile queued work,
   and remove displaced event/build paths. Keep complete rollback reachable.
   #4838 owns the concrete source/settings transition; ordinary implementation
   does not silently change rulesets or merge methods.

Develop the contracts, producer/test changes and finalizer concurrently where
they are independent. Readiness depends on the specific implementation needed
for the slice, not closure of every parent optimization issue. Enabling changes
may land through the installed protected route before final economics are met;
record their full cost and continue to the replacement.

The compiler boundary work in #12726/#14199, build-identity work in #19433 and
submission-topology decision in #19432 reduce remaining cost. They do not turn
the existing speculative queue layout into a permanent constraint. Explicit
integration batches and a different merge method remain design choices to
qualify, not previously approved settings.

## Run the proof for the owner being changed

These commands exist in the current source. Run from the repository root with
the pinned toolchain and the host/resource checks in
[validation](../agent-context/validation.md). This is a lookup, not an instruction
to run every command for every edit.

| Surface | Focused command | What it establishes |
| --- | --- | --- |
| Pure gate plan | `cargo test --locked -p repo-policy --lib product_gate_plan` | Typed plan/inventory controls; inspect a nonempty selected test count |
| Workflow and agent policy | `cargo policy preflight` | Product-independent workflow/agent source policy, with a bound receipt |
| H/G command and refusal wiring | `python3 .github/actions/pr-candidate-admission/test_history_sync_scope.py -q` | Real workflow Bash/Git controls with controlled command exits; no native compilation or hosted proof |
| Admission source and shell behavior, Linux | `cargo test --locked -p repo-policy --test trusted_admission_source --test rust_gates_admission --test rust_gates_admission_replay` | Existing source and replay controls, including their current limitations |
| Route and docs selection | `cargo test --locked -p repo-policy --test routing_contracts` | Routing families and their conserved native inventory |
| Executable handoff, Linux | `python3 tools/ci/test_shard_verifier_artifact.py -v` | Real ZIP/launch/refusal behavior using bounded fixtures |
| Product gate workflow | `cargo test --locked -p xtask --test rust_gate_workflow_contract` | Current command/outcome/step contracts; update obsolete shape assertions with the replacement |
| Gate-relevant candidate | `cargo xtask ci-policy` | Current full source-policy composition; this can compile product until the split is implemented |

The policy alias is `cargo run --locked -p repo-policy --`. It does not mean
the complete docs lane or xtask is product-independent. Linux-only replay tests
on another platform do not establish execution merely because Cargo exits zero.
The xtask checks can be expensive; preserve their missing dimension when local
resources cannot support them and obtain it through the authorized hosted path.

For every changed boundary, retain a positive case and a plausible wrong
implementation that fails. A matching source string, a zero-test run or an
archive's existence cannot establish behavior, selection completeness or savings.

There is no installed end-to-end replacement command in this baseline. Do not
document a proposed CLI as executable until its implementation and focused
controls land. Use [MERGE_FLOW.md](../MERGE_FLOW.md) for the installed request
and protected merge route while the replacement is being qualified.

## Acceptance at each boundary

- **Admission:** development events allocate nothing; an explicit request
  performs bounded source work; native proof remains pending; changed or
  withdrawn eligibility cannot use old acceptance.
- **Plan and products:** complete pending scope survives a docs-only tip;
  source/configuration/resource mismatches refuse reuse; ordinary readers work
  with product compilation denied; intentional compiler fixtures remain explicit.
- **Result:** all required rows and complete/disjoint selected tests reconcile;
  cancelled, skipped, missing, duplicate and zero-subject reports fail. A
  candidate workflow emitting the same Result name cannot forge trusted proof.
- **Native operation:** real protected success, rejection, correction, changed
  head, withdrawal, lost-event recovery and partial retry preserve exact subject
  identity. Deliberately bad controls use an isolated protected route.
- **Replacement:** ordinary traffic uses the new route; displaced events start
  zero workflows; main does not rebuild; backlog and rollback are accounted for.
- **Economics:** each normal qualification takes less than 1,200 seconds from
  its first allocated G job through Result, and each accepted setup submission
  or batch costs less than 20 raw runner-minutes. Include setup, transfer,
  failures, cancellations and replacements under #4841's complete intake
  cohort. The cohort's total cost per accepted setup unit must also pass, so
  abandoned work cannot disappear. Queue wait remains separate. Dividing a
  batch by its PR count does not establish its budget; local precommit timing
  does not establish a hosted result.

Retain exact source, product inventory, plan/control generation, run/attempt,
native G-to-landed-M mapping and complete costs in the existing issue/PR receipt.
Do not close #4984 because a leaf merged or the first candidate landed.
