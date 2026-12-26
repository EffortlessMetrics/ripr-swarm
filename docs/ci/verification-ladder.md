# Verification Ladder

The verification ladder records the ordered set of checks a PR passes through
on the way from draft to merge. The ladder is designed so cheap checks run
first and expensive checks are only paid for when needed.

## Ladder steps

### Step 1 — Precommit (local, free)

```bash
cargo xtask precommit
```

Checks formatting in bounded rustfmt batches, including on native Windows, then runs
`check-static-language`, `check-no-panic-family`,
`check-allow-attributes`, `check-local-context`, `check-file-policy`,
`check-covered-by`,
`check-executable-files`, `check-workflows`, `check-spec-format`,
`check-fixture-contracts`, `check-traceability`, `check-capabilities`,
`check-workspace-shape`, `check-architecture`, `check-public-api`,
`check-output-contracts`, `check-doc-index`, `check-readme-state`,
`markdown-links`, `check-campaign`, `check-pr-shape`, `check-generated`,
`check-badge-diff-policy`, `check-generated-clean`.

Cost: ~0 LEM (local only, no CI runners).

### Step 2 — Candidate shaping (local)

Use the existing `cargo xtask pr-ready`, `cargo xtask check-fast`, and
`cargo xtask check-pr` surfaces as appropriate before requesting Ready
qualification. The automatic PR Plan placeholder is retired under #4987;
its optional [local diagnostic](pr-plan.md#local-advisory-diagnostic) lists
changed files and checks ledger presence without making a qualification decision.
The numeric changed-file → risk-pack → lane → LEM forecast, `cargo xtask ci plan`,
and `target/ci/ci-plan.json` remain planned.

For a proposed stack, freeze the destination commit and each PR head in order.
On Unix, in a clean disposable checkout, integrate and check each prefix. A changed base,
member, order, or source tree requires a fresh local result. With the frozen
destination as local `origin/main`, `cargo xtask check-fast` selects the
docs-history integration case when the accumulated diff changes
`.github/workflows/routed-rust.yml` or `xtask/tests/docs_history_fetch.rs`.
The existing Cargo target can also run directly on each integrated tree:

```bash
cargo test --locked -p xtask --no-default-features --test docs_history_fetch \
  fallback_and_event_scope_are_wired_in_the_actual_job -- --exact --format pretty --color never
```

Require the named nonignored case to pass. Retain the base, ordered heads and
trees with the local result. Check those pins again before using the result. The protected queue qualifies its actual group.

Cost: no PR Plan hosted runner. Local work is not a measured runner-minute saving.

### Step 3 — Required gates (blocking on relevant PRs)

- `cargo check --workspace --all-targets`
- `cargo clippy --workspace --all-targets -- -D warnings`
- `cargo fmt --check`
- `cargo test --workspace`
- Policy gates: `check-no-panic-family`, `check-allow-attributes`,
  `check-file-policy`, `check-covered-by`, `check-workflows`, `check-static-language`,
  `check-output-contracts`, `check-doc-index`, `check-workspace-shape`,
  `check-architecture`, `check-public-api`, `check-dependencies`,
  `check-supply-chain`.

Cost: ~8–18 LEM for a typical Rust PR.

### Step 4 — Advisory lanes (non-blocking)

- Coverage report.
- `ripr` self-dogfood (advisory output; not a gate until calibrated).
- Test Analytics baseline delta.
- SARIF upload.

Cost: variable. Target behavior captures observed cost in `ci-actuals.json`.
Current behavior: advisory lanes run, but per-lane `target/ci/ci-actuals.json`
emission is not implemented yet.

### Step 5 — On-demand / release (local or callable)

- `cargo package -p ripr --list`
- `cargo xtask publish-dry-run`
- VSIX packaging and e2e when the relevant workflow lane is wired.
- Release readiness checks when the relevant workflow lane is wired.
- Server archive checks when the relevant workflow lane is wired.

Triggered by: local commands, or a callable `ci.yml` selection with
`run_release_proof` (no workflow calls it today). A plain manual dispatch of
`ci.yml` skips the package list, publish dry-run and release-readiness steps.
The `full-ci` and `release-check` labels do not start it.

Cost: 30–80 LEM.

## Soft gate (future, after calibration)

The `ripr` soft gate sits between steps 3 and 4 once advisory data shows the
false-positive rate is acceptable. It is acknowledgeable with `ripr-waive` and
never permanently blocks a merge.

See `docs/ci/ripr-soft-gate.md` for trigger criteria and acknowledgement rules.

## VS Code lane

The VS Code e2e lane runs at step 5 posture even though it is not release
proof.

Current behavior: `routed-rust.yml` selects the e2e when the diff touches
`editors/vscode/**`, `ci.yml`, `vscode-e2e.yml` or `routed-rust.yml`, or with
the `vscode` or `full-ci` label. A manual dispatch of `ci.yml` also runs it.

Target behavior: it runs when:

- `editors/vscode/**` changed, or
- `vscode` or `full-ci` label is applied, or
- push to `main`.

In the target model, it does not run for unrelated Rust analysis changes. This
keeps the typical Rust PR away from Node setup, `xvfb`, and browser e2e
overhead.

## Reading the LEM column

Target behavior: every lane job emits a `ci-actuals.json` record so the
forecast can be compared against observed cost. Once history accumulates, the
PR Plan planner replaces static base-LEM estimates with learned p50 actuals.
Today, `ci-actuals.json` is still planned; use
[`current-state.md`](current-state.md) for the implementation status.

See `docs/ci/lem-budgeting.md` for the LEM definition and band table.
