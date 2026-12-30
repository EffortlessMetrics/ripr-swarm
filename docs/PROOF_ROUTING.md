# Proof Routing

This document defines the proof-aware validation operating model: how a
change selects the proof it requires, instead of every change paying for
every proof. It is the repo-side mirror of the product's own routing rule.

```text
right proof
right surface
right cost
right time
```

The product routes repairs: one canonical gap, one bounded edit surface, one
verify command, one receipt. The repo routes proof the same way: one changed
surface, one proof pack, one focused preflight, one CI lane, one receipt.

## Why this exists

Measured on 2026-06-07, during the use-case spec spine merge wave:

- Five docs-only PRs each ran the full heavy Rust lane (workspace
  fmt/check/clippy/test plus the complete xtask gate suite) because the
  only required merge check, `Ripr Rust Small Result`, runs unconditionally
  on every PR with no path awareness.
- Concurrent heavy lanes collided on self-hosted scratch disks
  (issue #1058), tempfailing each other and forcing GC-window re-runs;
  docs-only changes spent roughly an hour of wall clock per merge on proof
  that could not fail for their changed surface.
- Of the gate commands those lanes ran, nineteen need no workspace build at
  all (`fmt --check`, the static-language/spec/policy/file/workflow check
  family, `cargo deny`); only four are build-heavy (`check`, `clippy`,
  `test`, coverage).

CI was acting as first discovery and as an undifferentiated bonfire. Both
are forbidden by this model.

## The operating rules

1. **PR proof is not release proof.** A PR runs the proof packs matched by
   its changed surfaces. Release-surface PRs and release branches always
   run the full release proof; proof routing must never skip release proof.
2. **Proof packs are the routing unit.** A proof pack names the paths it
   covers, the required commands, the advisory commands, the CI lane that
   runs them, what passing demonstrates, and what passing does not
   demonstrate. The pack manifest lives in `policy/proof-packs.toml`, and its
   structural validity is checked before routing evidence is consumed.
3. **Unknown surfaces route conservatively.** A changed file that matches
   no pack routes to the full proof, not to the cheapest lane. Routing can
   only narrow proof for surfaces it explicitly understands.
4. **Local preflight before CI.** Run `cargo xtask proof preflight` or the matched packs' required commands
   locally before push. CI confirms proof; it does not discover failures
   first. Using CI as the first execution of a gate you could run locally is
   an anti-pattern.
5. **Advisory stays visible, blocking stays earned.** Routed-away lanes are
   recorded as skipped-with-reason in the proof route report, never
   silently dropped. A lane becomes blocking for a surface only with
   evidence; it stops running for a surface only with evidence.
6. **Receipts over vibes.** Preflight and CI lanes write proof receipts.
   The dry-run artifact phase compares routed proof against actually-run
   proof before any lane is skipped for real.

Before running the routed commands, `cargo xtask proof preflight` checks
the evidence reports on the clean Git composition of the selected base and
the committed local head. A base written as `REMOTE/BRANCH`, including the default `origin/main`,
selects the branch tip advertised by that remote and fetches the commit if
needed. For an offline snapshot, pass a full commit ID or a fully qualified
local ref such as `refs/remotes/origin/main` with `--base`.

The command prints the base, head and composed tree. A conflict, unavailable
remote target or stale unpinned report stops preflight before a proof pack
runs. Recapture a named report on the current generation and commit it before
trying again. A successful scan covers every committed report and historical
pin in that composition. The routed receipt records the checked tree. The
published-PR check and the full queue gate still verify their own subjects.

## What CI must not be used for

```text
first discovery of failures a local gate would have caught
hypothesis testing by repeated push
retry roulette against infrastructure flakes
undifferentiated full proof for surfaces it cannot fail
```

Infrastructure tempfails (for example a disk-guard exit 75) are routed
limitations, not proof failures; they are re-run on infrastructure terms
(issue #1058), and they must not be paid at all by changes whose proof
never needed the heavy lane.

`routed-rust.yml` consumes self-hosted disk-guard tempfails only as a
routing signal. A selected CX43, CPX42, or CX53 implementation job that exits
75 from `ci-disk-guard` records `scratch_status=tempfail`; the hosted fallback
then runs the same Rust command surface. The normalized
`Ripr Rust Small Result` passes only when the selected implementation job
succeeds or when the tempfail fallback succeeds; docs-only PRs still
short-circuit the hosted fallback through `detect-docs-only`. Compile, lint,
test, policy, and product failures remain hard failures.

## The delivery sequence

This model landed in slices, each with its own evidence:

```text
1. this operating model            (docs)
2. policy/proof-packs.toml         (manifest + validity check)
3. cargo xtask proof route         (read-only report: changed files ->
                                    packs -> required/advisory/skipped
                                    lanes with reasons and cost)
4. cargo xtask proof preflight     (runs matched required commands,
                                    writes a proof receipt)
5. PR summary integration          (route visible to reviewers)
6. CI dry-run artifact             (routed-vs-actual evidence)
7. low-risk routing                (P17: docs/spec/markdown-only PRs
                                    use the docs gate)
8. report/schema proof             (P18: required routed result is stricter,
                                    not a broad skip gate)
9. release-proof protection        (release surfaces remain pinned to full
                                    proof in the manifest and workflow
                                    contract checks)
```

The route is now enforced only where the evidence supports it. P17 landed
the lowest-risk real skip: a pull request whose changed files are all
docs/spec/markdown and that touches no release surface skips the heavy Rust
implementation jobs and runs the docs gate instead. The required
`Ripr Rust Small Result` context remains the single merge check and is
green only when the selected path passes. Mixed, unknown, and release
surfaces remain on the full path.

P18 landed as a stricter required gate, not as report/schema lane skipping.
The four routed Rust jobs now run the six additional contract, golden,
fixture, traceability, and capability commands. `docs/OUTPUT_SCHEMA.md`
is explicitly a release-like surface, so changing it cannot take the
docs-only path. The route artifact remains advisory evidence; it does not
itself change job selection or branch protection.

The landed routing decisions are bounded by the same fail-closed rules:
unknown surfaces route to full proof, release proof is never routed away,
and detector or route failures cannot silently produce a green result.
The historical commit receipts are P17 `05fd3ef0` and P18
`73b58f50`.

### Retained preflight evidence in PR summaries

`pr-summary` reads the local preflight receipt and keeps recorded head, base and
command outcomes visible even when reuse is unavailable. Schema `0.2` receipts
bind reuse to executed source tree, base/merge-base, routed plan, and observed
local environment; when that binding no longer matches, the summary labels the
receipt **recorded but not reusable** and still renders the original execution
identity and validated command outcomes. Schema `0.1` receipts without a supported
binding contract remain visible as stale head mismatches only. For the same head
with a compatible binding, it compares command arguments with the current route's
deduplicated required commands. A missing command is unproven; a recorded
`not_run` is distinct from a command failure. An empty-range receipt cannot
supply a passing result for a nonempty current route. Malformed, duplicate or
inconsistent command records cannot supply current command coverage.

Changing the route does not erase earlier command results. The summary names
newly missing obligations and retains the original aggregate, even when a
failure belongs to a command the current route no longer selects. A different
head retains the original outcomes with current applicability unestablished:
assess material changes before carrying evidence forward or refreshing affected
proof. The reader neither executes commands nor requires a full replay.

This is a comparison of recorded command coverage, not authentication of the
executed checkout, tool or configuration, and not qualification of a composed
merge candidate. The producer's identity and retention limits remain unchanged;
the existing receipt has no run/attempt identity to infer or manufacture.

## Initial proof-pack shape

The landed manifest covers these packs. Paths and commands are pinned in
`policy/proof-packs.toml`; this table states the routing intent.

| Pack | Covers | Required proof core | Build-heavy? |
| --- | --- | --- | --- |
| `docs-spec` | `docs/specs/`, `docs/handoffs/`, markdown-only changes | spec-format, spec-numbering, doc-index, static-language, local-context | no |
| `static-language` | output renderers, user-facing strings | static-language, output contracts | partial |
| `output-contracts` | `crates/ripr/src/output/`, schema docs | output contracts, goldens, fixtures | yes |
| `traceability-capabilities` | `.ripr/traceability.toml`, capability docs | traceability, capabilities | no |
| `xtask-report` | `xtask/src/` report producers | focused xtask tests, report checks | partial |
| `analysis-fixture` | `crates/ripr/src/analysis/`, `crates/ripr-contract/src/analysis/`, `fixtures/` | workspace tests, fixtures, goldens, fixture contracts | yes |
| `editor-lsp` | `editors/vscode/`, `crates/ripr/src/lsp/` | extension compile/package, LSP smoke | yes |
| `release-package` | versions, changelogs, release workflows | full release proof, never routed away | yes |

A surface in more than one pack runs the union. A surface in no pack runs
the full proof. The router counts both the removed path and the new path
of a move so an unknown source still triggers full proof.

The advisory `rust_product` risk pack in `policy/ci-risk-packs.toml` covers
both crates' source trees and Cargo manifests. It does not choose proof packs.
For example, `src/bounded_input.rs` in either crate still selects full proof
because it falls outside the analysis directory and matches no other pack.

## Claim boundary

Proof routing changes which proof runs where. It does not change what any
gate enforces, does not relax branch protection, does not make advisory
lanes blocking or blocking lanes advisory by itself, and does not apply to
release proof at all. Routing decisions are recorded artifacts
(`target/ripr/reports/proof-route.{json,md}`), reviewable like any other
evidence.

## Local receipt compatibility

Preflight receipt generation `0.2` retains the execution's original base/head,
commands, durations and outcomes. Its optional `reuse_binding` records the
executed clean Git tree, pinned base and merge-base, routed plan, and an observed
local environment digest. The producer pins revisions before routing, refuses a
selected head that differs from executing HEAD, and retains a binding only when
its before/after observations match. Capture failures leave the execution report
available with `reuse_unavailable_reason`.

The summary can carry results across distinct local or published commit subjects
whose trees and captured contexts match. It labels them **carried forward** and
names both the original execution SHA and current subject SHA; it never rewrites
the receipt or claims another execution occurred. Failure and not-run results
retain their original meanings. Even an unchanged SHA cannot reuse evidence when
source, base, environment or required command identity changes. Legacy `0.1`,
missing bindings and malformed command outcomes are unavailable for reuse.
Reuse also requires an explicit null `reuse_unavailable_reason` and each
command's recorded exit code. A pass requires code zero; a not-run command
requires null. Failure may retain any integer code or null, including code zero
when a timeout made the execution fail. Contradictory or missing execution
evidence is unavailable even when source and context match.

Environment capture hashes all process variables, root, observed Cargo/rustc
versions, ancestor toolchain/Cargo configs and explicit Cargo-home config bytes,
without rendering variable contents. Unset Cargo home, compiler overrides or
wrappers, dirty/staged/untracked source, hidden index entries and submodules
conservatively refuse a binding. Incidental environment changes can also refuse
reuse. This remains advisory observed-context compatibility: it does not
authenticate SDK/dependency/external-service bytes, bind ignored/generated
inputs, rule out transient edits reverted between observations, or replace
protected qualification. An empty route remains zero commands executed.
