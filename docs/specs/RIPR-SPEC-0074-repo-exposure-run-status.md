# RIPR-SPEC-0074: Repo Exposure Run Status

Status: proposed

Owner: product / swarm

Created: 2026-06-11

Linked proposal:

- None yet

Linked ADRs:

- None yet

Linked plan:

- None yet

Linked issues:

- #1031

Linked PRs:

- None yet

Support-tier impact:

- None. This spec adds `run_status` and `limitations[]` to the
  `repo-exposure-json` output as additive fields within schema
  version `0.3`. No language, surface, or evidence class is promoted
  to a stronger support tier.
- Claim boundaries for this surface are governed by the canonical
  ledger in [support tiers](../status/SUPPORT_TIERS.md); nothing here
  promotes a tier.

Policy impact:

- Register this spec in `policy/doc-artifacts.toml`.
- No new crates, binaries, dependencies, parsers, runtime executors,
  or LSP servers.

## Problem

When `RIPR_REPO_EXPOSURE_SEAM_LIMIT` truncates the seam inventory
before classification, the `repo-exposure-json` output currently
looks identical to a complete run. A downstream consumer — CI badge,
scorecard, planning dashboard — reads the report and counts findings
without any signal that the run analyzed a bounded subset of seams.
This is a silent completeness failure: a truncated run looks complete.

The fix is fail-closed honesty: the report must always declare whether
the run was complete or bounded.

## Behavior

### Slice A (Honest run-status field)

`repo-exposure-json` carries `run_status` at all times:

- **Complete run** (`RIPR_REPO_EXPOSURE_SEAM_LIMIT` unset, or set but
  `total <= limit`): `"run_status": "complete"`. No `limitations` key.
- **Bounded run** (`RIPR_REPO_EXPOSURE_SEAM_LIMIT` truncated the
  inventory): `"run_status": "seam_limit_applied"` plus a
  `limitations[]` block.

The default behavior — env var unset — was unchanged by Slice A and
emits `run_status: "complete"`.

### Slice B (Default seam cap + cache honesty)

Full-repo `repo-exposure-json` runs with the env var unset now apply
a built-in default cap of `DEFAULT_REPO_EXPOSURE_SEAM_LIMIT = 10_000`
seams. This bounds the pathological 41-minute full-repo run.

`ripr pilot` scopes the built-in default to its pilot artifact budget
(`min(DEFAULT_PILOT_SEAM_BUDGET, DEFAULT_REPO_EXPOSURE_SEAM_LIMIT)`, #10726)
because it ranks and writes no more than that budget; classifying the rest
only to discard it cost 3x the wall time on a mid-size repo. The source stays
`"default"`, an explicit env var still wins, and a cut by that lower default is
disclosed as the pilot budget (`pilot_seam_budget_applied`, `RIPR_PILOT_SEAM_BUDGET`)
with the inventory's real total, and carries no comparable artifact identity.

- **Default-capped run** (env var unset, `total > 10_000`): emits
  `"run_status": "seam_limit_applied"` with `"limit_source": "default"`.
  The repair route advises setting `RIPR_REPO_EXPOSURE_SEAM_LIMIT=0`
  to remove the cap.
- **Configured-capped run** (env var set, `total > limit`): emits
  `"run_status": "seam_limit_applied"` with `"limit_source": "configured"`.
  The repair route advises removing or raising the env var.
- **Complete run** (env var unset, `total <= 10_000`; or env var set,
  `total <= limit`; or env var set to `0` for unlimited): emits
  `"run_status": "complete"`. No `limitations` key.

#### Cache honesty contract

A truncated cached result must never later report `run_status: "complete"`.
This is enforced by:

1. **Seam-limit key in the cache key**: `RepoSeamCacheKey` includes a
   `seam_limit_key` field (`"limit_10000"` or `"limit_N"` for the
   built-in default, `"limit_N_configured"` for an explicit
   `RIPR_REPO_EXPOSURE_SEAM_LIMIT`, or `"unlimited"`). Capped and
   unbounded runs write to separate cache files and never share a hit,
   and an explicit limit never reuses a default-limit entry of the same
   count, whose cut repair may widen (#1887).
2. **`seam_limit_info` stored in the cache envelope**: `CacheEnvelope`
   and `ShardedCacheManifest` carry `seam_limit_info:
   Option<CachedSeamLimitInfo>`. On a warm hit, the stored
   `limit_info` is returned alongside the seams so the renderer
   reproduces the original `run_status`.
3. **`#[serde(default)]` backward compat**: Old cache entries without
   `seam_limit_info` deserialize as `None` — correct because pre-Slice-B
   entries were always complete runs (no default cap existed).

### JSON shape (additive within schema version `0.3`)

Complete run:

```json
{
  "schema_version": "0.3",
  "scope": "repo",
  "run_status": "complete",
  "metrics": { ... }
}
```

Bounded run (default cap, `limit_source: "default"`):

```json
{
  "schema_version": "0.3",
  "scope": "repo",
  "run_status": "seam_limit_applied",
  "limitations": [
    {
      "category": "repo_seam_limit_applied",
      "seams_analyzed": 10000,
      "seams_total": 42000,
      "limit_source": "default",
      "control": "RIPR_REPO_EXPOSURE_SEAM_LIMIT",
      "repair_route": "Set RIPR_REPO_EXPOSURE_SEAM_LIMIT=0 to analyze all seams, or scope the run to a change with `ripr check --base <REV>` (or `ripr check --diff <PATH>`)."
    }
  ],
  "metrics": { ... }
}
```

Bounded run (env-configured cap, `limit_source: "configured"`):

```json
{
  "schema_version": "0.3",
  "scope": "repo",
  "run_status": "seam_limit_applied",
  "limitations": [
    {
      "category": "repo_seam_limit_applied",
      "seams_analyzed": 1,
      "seams_total": 42,
      "limit_source": "configured",
      "control": "RIPR_REPO_EXPOSURE_SEAM_LIMIT",
      "repair_route": "Remove or raise RIPR_REPO_EXPOSURE_SEAM_LIMIT to analyze more seams, or scope the run to a change with `ripr check --base <REV>` (or `ripr check --diff <PATH>`)."
    }
  ],
  "metrics": { ... }
}
```

`run_status` is inserted after `scope` and before `metrics`.
`limitations[]` appears after `run_status` when a named limitation or
guidance disclosure applies. A seam-limit truncation is the original
bounded case. Additive guidance and skip entries may appear while
`run_status` stays `"complete"`: `typescript_diff_first`,
`python_diff_first`, and `generated_rust_source_skipped`.
A Rust file a typed parse limit declined (`rust_nesting_budget`, or a source
that is not UTF-8) is not additive: it was read lexically and its seams are
under-credited, so the run reports `"run_status": "limited_declined_files"` with
a `category: "rust_files_declined"` entry (#9308). A seam cap keeps
`seam_limit_applied` and still lists that entry.
`limit_source` is added by Slice B as an additive field within `0.3`.

Generated Rust that `ripr check` already skips is disclosed as
`category: "generated_rust_source_skipped"`. That skip is intentional
scope, not `seam_limit_applied`. Header-generated files that only a
later generated-source predicate will skip remain inventoried until
that predicate exists on this trunk.

### Slice C (Failed seam-evidence pass, #13340)

When the shared evidence warm of the classified seam walk fails (a panic is
contained, and every seam carries the opaque stand-in evidence), the walk
reports one pass-wide `producer_failure` limitation and is never cached.
`repo-exposure-json` then reports `"run_status": "limited_seam_evidence"` with
one `limitations[]` entry `{"category": "producer_failure", "producer_stage",
"scope": "pass_wide", "detail", "repair_route"}`. The entry names no file,
because no single file is the cause. This status outranks `seam_limit_applied`
and `limited_declined_files` (their entries still appear): the seams left are
stand-ins, so no count read from them is an inventory result. A healthy run is
byte-identical to before: `complete`, no `producer_failure` entry. The change is
additive within schema version `0.3`. The python after snapshot
carries the same `limited_seam_evidence` status as its receipt (verification
accepts it since #13507). The `repo-exposure-md` report (and the pilot
`repo-exposure.md` artifact) discloses the same failure in its `## Limitations`
section as one `> Seam evidence unavailable (producer_failure; ...)` note that
says the counts are not a complete inventory result; a healthy report is
byte-identical (#13340).

`repo-sarif` and `repo-sarif-compact` carry the same disclosure in the SARIF
run (#13340), additively and without a schema bump or a new result/rule class:
`runs[0].properties.run_status` is `limited_seam_evidence` (outranking
`seam_limit_applied`, as in JSON), `runs[0].properties.limitations[]` carries
the same `producer_failure` entry shape, and `runs[0].invocations[0]` carries
`executionSuccessful: true` with one warning-level
`toolExecutionNotifications` entry per limitation, declared once as
`tool.driver.notifications[].id = "seam_evidence_limited"`. Rationale: the
tool ran to completion, so this is a notification, not a refusal
(`executionSuccessful: false`) and not a finding (code scanning would open an
alert with no source location). A healthy run emits no `invocations` and is
byte-identical to before.

A file the pass read that changes before the pass finishes is the same
incomplete result (#20747). Every seam's evidence is withdrawn, and the same
`producer_failure` entry says so in its `detail` and names the first changed
file. The repo badge refuses it as it refuses a failed warm. Creating, renaming
or deleting a file the pass did not read withdraws nothing: when only directory
metadata moved, each source is compared again by content, resolved location and
package.

A seam cut alone is disclosed the same way in standard SARIF fields (#17411):
`tool.driver.notifications[]` declares `repo_seam_limit_applied`, and
`runs[0].invocations[0]` (`executionSuccessful: true`) carries one
warning-level entry naming `seams_analyzed` of `seams_total` and the shared
repo-exposure repair route. When the evidence pass also failed, its
`seam_evidence_limited` entries follow in the same invocation. Warning, not
error: the run executed and its results are valid, matching the diff-scoped
incomplete-analysis notification (#17337).

The diff-first language entries (`typescript_diff_first`, `python_diff_first`)
reach SARIF too (#20511): the same categories in
`runs[0].properties.limitations[]`, and one warning-level entry per language
under `tool.driver.notifications[].id = "language_diff_first"`. `run_status`
stays `complete`, as in JSON. Without them a Python root uploads a run that
code scanning shows as clean. A root that holds Rust source carries neither
entry.

`ripr agent status` (the pilot withheld-every-seam stop) reads the retained
pilot `repo-exposure.json` by `limitations[]` category as well as `run_status`.
A pass-wide `producer_failure` (or `limited_seam_evidence`) replaces the
settled opaque-evidence message with a transient-failure message: rerun
`ripr pilot` after the producer recovers. It never says a rerun withholds
the seams again or that no repair applies. A seam-cap or declined-files entry
that coexists with the failure still adds its own repair step. A per-file
`producer_failure` without `"scope": "pass_wide"` is not this fact, and a
healthy report keeps its message unchanged.

The scoped (diff-scoped) inventory consumers that have no limitation channel
refuse a failed warm through `ScopedClassifiedSeamInventory::
require_complete_evidence`, which shares its `producer_failure` refusal text
(pass-wide scope, bounded detail, repair route) with
`ClassifiedSeamsReport::require_complete_evidence` (#13340): the canonical-gap
`ripr rerun --gap` selection, the `--at` test stub and `ripr review-comments`.
The stub's inventory class disclosure is omitted rather than read from a
stand-in. `review-comments` records a `failed` run receipt at
`canonical_analysis` with the pass-wide repair route and writes no review
artifact; `BoundedAgentBrief` is only the streaming sink for that walk and its
sole production caller is `review-comments`, so the gate sits at the caller
that owns the result. A healthy run is byte-identical.

The repo badge (`repo-badge-json`, `repo-badge-shields` and the repo arm of
badge-plus) reads the full `ClassifiedSeamsReport` rather than the scoped
inventory, and refuses the same failed warm through
`ClassifiedSeamsReport::require_complete_evidence("repo badge")` instead of
projecting a clean-looking zero (#13340).

### Static-language boundary

`run_status` and `category` values use static vocabulary only:
`complete`, `seam_limit_applied`, `limited_declined_files`,
`limited_seam_evidence`, `repo_seam_limit_applied`,
`generated_rust_source_skipped`, `rust_files_declined`, `producer_failure`.
The forbidden runtime-mutation words
(`killed`, `survived`, `untested`, `proven`, `adequate`) are not used.

### Internal representation

**Slice A**: `SeamLimitInfo { analyzed: usize, total: usize }` is
returned from `apply_repo_exposure_seam_limit` (previously `void`)
and threaded through `inventory_classified_seams_from_state_with_config`
and `inventory_classified_seams_at_with_config` as
`Option<SeamLimitInfo>`.

**Slice B extensions**:
- `SeamLimitInfo` gains a `source: SeamLimitSource` field.
- `SeamLimitSource` is an enum with variants `Default` and `Configured`
  and an `as_str()` method returning `"default"` / `"configured"`.
- `DEFAULT_REPO_EXPOSURE_SEAM_LIMIT = 10_000` constant (always-on).
- `repo_exposure_seam_limit()` always returns `Some(...)` (default cap)
  unless the env var is set to `"0"` for opt-out unlimited mode.
- `RepoSeamCacheKey` gains `seam_limit_key: String` so capped/unbounded
  runs never share a cache file.
- `CacheEnvelope` and `ShardedCacheManifest` gain
  `seam_limit_info: Option<CachedSeamLimitInfo>` with `#[serde(default)]`
  for backward compat. Warm cache hits return the stored limit_info so
  the renderer reproduces the original `run_status` faithfully.

All callers that do not route to `repo-exposure-json` ignore the
second tuple element via `let (classified, _) = ...`.

## Required Evidence

**Slice A**:

- Unit tests in `crates/ripr/src/output/repo_exposure.rs`:
  `json_carries_run_status_complete_when_no_limit_applied` and
  `json_carries_run_status_and_limitations_when_limit_applied`.
- Smoke test in `crates/ripr/tests/cli_smoke.rs`:
  `check_repo_exposure_json_run_status_seam_limit_applied_and_complete`
  — sets `RIPR_REPO_EXPOSURE_SEAM_LIMIT=1` against a two-seam
  workspace, asserts bounded output; runs without env var, asserts
  complete output.

**Slice B**:

- The unit test `apply_repo_exposure_seam_limit_default_does_not_truncate_when_at_or_below_cap` in
  `crates/ripr/src/analysis/seam_inventory/tests.rs` checks the retained seams and optional
  limit metadata below, at and above a small default-source cap.
- The three inventory tests in `crates/ripr/src/analysis/seam_inventory/default_cap_tests.rs`
  exercise the documented default with the override unset. On a confirmed
  cold computation and cache hit, the inventory retains all 9,999 or 10,000
  seams and returns no limit metadata. At 10,001, both paths retain 10,000
  and return the exact total and default source used by the JSON renderer.
- Unit tests in `crates/ripr/src/analysis/seam_inventory.rs`:
  - `apply_repo_exposure_seam_limit_above_cap_returns_some_with_default_source`
  - `apply_repo_exposure_seam_limit_above_cap_returns_some_with_configured_source`
  - `apply_repo_exposure_seam_limit_opt_out_none_returns_none_for_any_size`
- Unit tests in `crates/ripr/src/analysis/seam_cache.rs`:
  - `cache_envelope_with_limit_info_round_trips`
  - `cache_envelope_missing_limit_info_field_deserializes_as_none`
  - `complete_run_stores_none_limit_info_in_envelope`
- Unit test in `crates/ripr/src/analysis/seam_inventory/tests.rs`:
  - `capped_cold_run_stores_limit_info_and_warm_run_returns_seam_limit_applied`
    checks the analyzed count, total and source returned by a cache hit.
- Smoke tests in `crates/ripr/tests/cli_smoke.rs`:
  - `check_repo_exposure_json_limit_source_configured_when_env_set`
    — asserts `limit_source="configured"` when env var is set.
  - `check_repo_exposure_json_cache_roundtrip_preserves_seam_limit_applied`
    — runs twice with env=1; asserts both runs report
    `seam_limit_applied` (critical cache-honesty test).

**Slice C (pilot summary, #13340)**:

- `failed_inventory_evidence_warm_is_disclosed_in_every_pilot_rendering` in
  `crates/ripr/src/output/pilot/tests.rs`: unarmed control on a separate root
  (no field, no `producer_failure`), then `WarmPanicGuard::arm(1)` and `arm(2)`
  on fresh roots disclose `inventory_evidence_limitations` in the summary JSON,
  Markdown and terminal.
- `agent_status_names_declined_files_when_pilot_ranks_and_withholds_nothing`
  in `crates/ripr/src/app/agent_status.rs`: the declined-files-only stop names
  a failed evidence pass read from the summary or the repo exposure report, and
  keeps its plain message otherwise.

- `review_comments_refuses_a_failed_seam_evidence_warm` in
  `crates/ripr/src/cli/commands/review_comments.rs`: unarmed control on a
  separate root publishes the artifacts; `WarmPanicGuard::arm(1)` and `arm(2)`
  on fresh roots refuse with `producer_failure`, record a failed receipt and
  publish no artifact.

**Both slices**:

- `cargo xtask check-output-contracts` green.
- `cargo xtask goldens check` — no golden drift (goldens loop does
  not exercise `repo-exposure-json` output).

## Non-Goals

- No schema version bump; `0.3` additive additions are explicitly
  allowed per `docs/OUTPUT_SCHEMA.md`.
- `run_status` is not added to `repo-exposure-summary-json`,
  `agent-seam-packets-json`, or any other format. Slice C adds a value to the
  existing `repo-exposure-json` field and discloses the same status in the
  `repo-sarif` run properties (which already carried `run_status`); the
  agent-packet disclosure of a failed evidence pass is a separate consumer. The
  Markdown report carries the failed-evidence note only; it has no `run_status`
  line.
- The md renderer (`render_repo_exposure_md`) carries `limit_info` as the
  existing partial-scan note and the failed-evidence limitations as one
  additive note per limitation.
- No mutation-testing integration.
- No new flags or configuration surface.
- Slice B does not add a CLI flag to override the default cap; the env
  var `RIPR_REPO_EXPOSURE_SEAM_LIMIT=0` is the opt-out path.
- No full mutation engine, coverage dashboard, proof system, or generic
  test generator.

## Acceptance Examples

**Example 1** — env-configured bounded run (Slice A + B):

```
RIPR_REPO_EXPOSURE_SEAM_LIMIT=1 ripr check --root . --format repo-exposure-json
```

Output contains `"run_status": "seam_limit_applied"`, `"limit_source": "configured"`,
and `"limitations": [{"category": "repo_seam_limit_applied", ...}]`.

**Example 2** — complete run (small repo, within default cap):

```
ripr check --root . --format repo-exposure-json
```

Output contains `"run_status": "complete"` and no `"limitations"` key.

**Example 3** — default-capped run (large repo, Slice B):

```
ripr check --root . --format repo-exposure-json
# (repo has > 10,000 seams; env var is unset)
```

Output contains `"run_status": "seam_limit_applied"`, `"limit_source": "default"`,
and repair_route instructing `RIPR_REPO_EXPOSURE_SEAM_LIMIT=0`.

**Example 4** — opt-out unlimited run (Slice B):

```
RIPR_REPO_EXPOSURE_SEAM_LIMIT=0 ripr check --root . --format repo-exposure-json
```

Output contains `"run_status": "complete"` — the default cap is disabled.

**Example 5** — generated Rust skipped, scan otherwise complete:

```
ripr check --root . --format repo-exposure-json
# (workspace contains src/bindings.rs plus hand-written production Rust)
```

Output contains `"run_status": "complete"` and a `limitations[]` entry
with `"category": "generated_rust_source_skipped"`. The skip is not a
truncated scan.

## Test Mapping

**Slice C**:

- `crates/ripr/src/output/render/tests.rs::repo_sarif_discloses_a_failed_evidence_warm`
- `crates/ripr/src/output/render/tests.rs::repo_exposure_json_discloses_a_failed_evidence_warm`
- `crates/ripr/src/output/render/tests.rs::repo_exposure_md_discloses_a_failed_evidence_warm`
- `crates/ripr/src/app/python_repair_verification/python_repair_verification_semantics_tests.rs::failed_evidence_warm_snapshot_and_receipt_status_agree`

**Slice A**:

- `crates/ripr/src/output/repo_exposure/tests.rs::json_carries_run_status_complete_when_no_limit_applied`
- `crates/ripr/src/output/repo_exposure/tests.rs::json_carries_run_status_and_limitations_when_limit_applied`
- `crates/ripr/src/output/repo_exposure/tests.rs::json_carries_schema_version_scope_and_metrics`
- `crates/ripr/tests/cli_smoke.rs::check_repo_exposure_json_run_status_seam_limit_applied_and_complete`

**Slice B**:

- `crates/ripr/src/analysis/seam_inventory/tests.rs::apply_repo_exposure_seam_limit_above_cap_returns_some_with_default_source`
- `crates/ripr/src/analysis/seam_inventory/tests.rs::apply_repo_exposure_seam_limit_default_does_not_truncate_when_at_or_below_cap`
- `crates/ripr/src/analysis/seam_inventory/tests.rs::apply_repo_exposure_seam_limit_above_cap_returns_some_with_configured_source`
- `crates/ripr/src/analysis/seam_inventory/tests.rs::apply_repo_exposure_seam_limit_opt_out_none_returns_none_for_any_size`
- `crates/ripr/src/analysis/seam_inventory/default_cap_tests.rs::below_default_cap_is_complete_cold_and_warm`
- `crates/ripr/src/analysis/seam_inventory/default_cap_tests.rs::at_default_cap_is_complete_cold_and_warm`
- `crates/ripr/src/analysis/seam_inventory/default_cap_tests.rs::above_default_cap_is_bounded_cold_and_warm`
- `crates/ripr/src/analysis/seam_cache/tests.rs::cache_envelope_with_limit_info_round_trips`
- `crates/ripr/src/analysis/seam_cache/tests.rs::cache_envelope_missing_limit_info_field_deserializes_as_none`
- `crates/ripr/src/analysis/seam_cache/tests.rs::complete_run_stores_none_limit_info_in_envelope`
- `crates/ripr/src/analysis/seam_inventory/tests.rs::capped_cold_run_stores_limit_info_and_warm_run_returns_seam_limit_applied`
- `crates/ripr/tests/cli_smoke.rs::check_repo_exposure_json_limit_source_configured_when_env_set`
- `crates/ripr/tests/cli_smoke.rs::check_repo_exposure_json_cache_roundtrip_preserves_seam_limit_applied`
- `crates/ripr/src/output/repo_exposure/tests.rs::json_discloses_generated_rust_skip_without_changing_run_status`

## Implementation Mapping

**Slice A**:

- `crates/ripr/src/analysis/seam_inventory.rs` — `SeamLimitInfo` struct,
  `apply_repo_exposure_seam_limit` returns `Option<SeamLimitInfo>`,
  `inventory_classified_seams_from_state_with_config` and
  `inventory_classified_seams_at_with_config` return
  `Result<(Vec<ClassifiedSeam>, Option<SeamLimitInfo>), String>`.
- `crates/ripr/src/output/repo_exposure.rs` — `render_repo_exposure_json`
  and `write_repo_exposure_json` accept `limit_info: Option<&SeamLimitInfo>`.
- `crates/ripr/src/output/render.rs` — `RepoExposureJson` path
  destructures and passes `limit_info`; other paths ignore it.
- `crates/ripr/src/cli/commands.rs` — fast-path `RepoExposureJson`
  destructures and passes `limit_info`.
- `crates/ripr/src/cli/commands/pilot.rs` — ignores `limit_info`.
- `crates/ripr/src/lsp/diagnostics.rs` — ignores `limit_info`.

**Slice B**:

- `crates/ripr/src/analysis/seam_inventory.rs` — `SeamLimitSource` enum,
  `DEFAULT_REPO_EXPOSURE_SEAM_LIMIT` const, `SeamLimitInfo.source` field,
  `repo_exposure_seam_limit()` always returns `Some(...)` (default cap),
  `apply_repo_exposure_seam_limit_inner` inner fn,
  `apply_repo_exposure_seam_limit_for_test` cfg(test) helper.
- `crates/ripr/src/analysis/seam_cache.rs` — `CachedSeamLimitInfo` struct,
  `seam_limit_key` field on `RepoSeamCacheKey`, `seam_limit_info` field on
  `CacheEnvelope` and `ShardedCacheManifest` (both `#[serde(default)]`),
  updated load/store signatures to pass limit_info.
- `crates/ripr/src/analysis/mod.rs` — re-exports `DEFAULT_REPO_EXPOSURE_SEAM_LIMIT`
  and `SeamLimitSource`.
- `crates/ripr/src/output/repo_exposure.rs` — renders `limit_source` field,
  source-aware `repair_route`.
- `crates/ripr/src/cli/commands.rs` — doctor updated to name the default cap const.
- `docs/OUTPUT_SCHEMA.md` — `limit_source` field documented in limitations[].
- `docs/specs/RIPR-SPEC-0074-repo-exposure-run-status.md` — this file.

## Metrics

- `run_status_complete_rate` — proportion of repo-exposure runs
  carrying `run_status=complete` (tracked informally via operator
  CI logs; no automated metric in this slice).
- `unit_test_pass_rate` for `output::repo_exposure` (existing CI gate).
