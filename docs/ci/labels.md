# CI Labels

Labels are the operator interface for the CI economics system. They modify lane
selection, budget acknowledgement, and gate behavior when the matching workflow
or planner wiring exists. The registry below mirrors the documented policy
vocabulary; the next section separates current wiring from target behavior.

## Label registry

| Label | Effect |
| --- | --- |
| `full-ci` | Read at the `merge-ready` request: selects the VS Code extension e2e, runs the advisory reports and uploads success artifacts. It does not start the coverage, Test Analytics, future-Clippy or release-proof workflows. |
| `release-check` | Target vocabulary; the label starts nothing, and a plain manual dispatch of `ci.yml` skips its release-surface steps. Run `cargo package -p ripr --list`, `cargo xtask publish-dry-run` and `cargo xtask release-readiness --version <version>` locally. |
| `ci-budget-ack` | Acknowledges an over-budget forecast at the `large` band. Budget-neutral; does not run additional lanes. |
| `vscode` | Runs the VS Code extension e2e lane under `merge-ready` on PRs that do not touch `editors/vscode/` but need it. Editor path changes select the lane without the label (#12122). |
| `coverage` | Target vocabulary; coverage runs by manual dispatch. |
| `clippy-future` | Target vocabulary; future-Clippy runs by manual dispatch. |
| `ripr-waive` | Target label for acknowledging a `ripr` soft-gate finding for this PR. Requires a written reason in the PR body. |

### Status labels (`status/*`)

The `status/*` set is the closed status vocabulary used by the status-comment
verification contract (`AGENTS.md` § "Status-comment verification contract").
A status label is the primary status signal; a status comment is secondary and
must not contradict the label. See `AGENTS.md` for the full contract — this
table only documents the label meanings.

| Label | Meaning |
| --- | --- |
| `status/done-open` | Delivered; the issue is intentionally kept open. |
| `status/blocked-upstream` | Blocked on `cargo-allow` or an external repository. |
| `status/blocked-repo` | Blocked on a tracked in-repo item (PR, issue, or code). |
| `status/needs-work` | Actionable and not started. Do **not** use it for partially landed work; that understates delivery and invites duplicate implementation. |
| `status/needs-reverify` | One or more repo-rooted paths cited in the issue changed on `main` after filing. Re-verify each `path:line` anchor against current `main` before acting; the weekly issue-staleness watchdog applies this label and never removes it. |
| `status/mis-scoped` | Re-scope, close, or supersede — the issue is the wrong scope or stale. |
| `status/partial` | A bounded portion has merged to `main` (or another authoritative repository) and the residual acceptance plus next owner are recorded. Apply only when a merged deliverable exists — never merely planned. |

These labels do not modify CI lane selection. They are consumed by agents and
reviewers as the durable campaign-record signal; the open-issue list is the
campaign record and a low-truth status comment buries substantive signal.

## When labels take effect

Current behavior: a label event runs only `routed-rust.yml`, and only the
`merge-ready` label requests work (see [merge flow](../MERGE_FLOW.md)).

- `full-ci` and `vscode` are read at that request, so apply them before
  `merge-ready`. Both select the VS Code extension e2e; `full-ci` also runs the
  advisory reports and uploads success artifacts. For an ordinary PR these jobs
  run in the merge queue, not on the `merge-ready` request. A PR that changes
  `editors/vscode/**`, `ci.yml`, `vscode-e2e.yml` or `routed-rust.yml` runs the
  e2e without a label (#12122, #12252).
- `coverage`, `clippy-future`, `windows-ci` and `macos-ci` start nothing. Run
  the matching workflow by manual dispatch (`coverage.yml`,
  `future-clippy.yml`, `windows-advisory.yml`, `macos-advisory.yml`). The
  Windows and macOS lanes also run on a schedule.
- `release-check` starts nothing, and a plain manual dispatch of `ci.yml` skips
  the package list, publish dry-run and release-readiness steps. Those run only
  from a callable selection that passes `subject_sha` with `run_release_proof`
  true; no workflow calls `ci.yml` today. See [CI](../CI.md).
- `ci-budget-ack` and `ripr-waive` remain documented policy vocabulary that is
  not yet wired to every target planner behavior; see
  [`current-state.md`](current-state.md).

Target behavior: the PR Plan step runs first and emits a `ci-plan.json` that
includes the resolved label set. Subsequent lane jobs read the plan to decide
whether to run.

## Label authorization

Any contributor may apply `ci-budget-ack` or `vscode`. Applying `full-ci`,
`release-check`, or `ripr-waive` on a PR should be visible in the PR timeline
so reviewers can verify the override is intentional.

Target behavior: `ripr-waive` must include a written reason in the PR body.
PRs without a reason string for `ripr-waive` fail the
`cargo xtask check-pr-shape` gate once that check is wired to the label
semantics.

## Relationship to budget bands

See `docs/ci/lem-budgeting.md` for band definitions and the enforcement
posture that maps bands to label requirements.

## Adding a new label

New labels require:

1. An entry in `policy/ci-budget.toml` `[[label]]` section.
2. An entry in `.github/settings.yml` so the label exists in the repo.
3. An update to this document.
4. A `cargo xtask check-pr` pass to verify `check-workflows` is still clean.
