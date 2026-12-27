# RIPR-SPEC-0100: LSP Related-Test CodeLens

Status: accepted

Owner: product / swarm

Created: 2026-06-14

Linked issues:

- [#4357](https://github.com/EffortlessMetrics/ripr-swarm/issues/4357)

Linked PRs:

- None yet

Support-tier impact:

- Adds an advisory LSP codeLens above each changed symbol with explicit saved-workspace
  refresh and the static related-test count from the cached analysis snapshot.
  No new diagnostic, no gate, no tier change.
  Claim boundaries and tier labels remain governed by the canonical ledger in
  [support tiers](../status/SUPPORT_TIERS.md).

Policy impact:

- No new crates, binaries, dependencies, parsers, or LSP servers.
- New source module `crates/ripr/src/lsp/lens.rs` (pure helpers, no I/O).
- Adds `CodeLensOptions { resolve_provider: Some(false) }` to
  `initialize_result()`; no resolve round-trip.
- No JSON output schema change; no schema version bump.
- Register this spec in `policy/doc-artifacts.toml`.

## Problem

The LSP cockpit surfaces diagnostics, hover, code actions, and commands but
gives no inline summary of how many related tests ripr found for a changed
symbol. Developers must open the repair-packet or read the JSON output to
learn the count. A standard LSP codeLens is a low-friction way to
surface that count directly above the symbol without adding a diagnostic or
changing the gate posture.

## Behavior

### Advisory-only contract

The codeLens contains a cached informational advisory and an explicit refresh action:

- It is **never** a diagnostic. Clients MUST NOT treat absence of a lens as an
  error or gate failure.
- The lens count comes exclusively from the cached analysis snapshot; there is
  no live re-analysis triggered by the codeLens request.
- When no snapshot is available (`snapshot == None`) the handler returns an
  empty list — never a fabricated zero-count lens.
- When the requested document is quarantined (its buffer diverges from the
  analyzed saved content, or it has none), the handler returns an empty list:
  lens lines come from the saved file, so a lens would sit on the wrong line.
  The lens returns once the buffer matches the analyzed content again. The same
  fail-closed rule hover and diagnostics apply.
- When `N == 0` and the class is not `no_static_path`, the title reads
  `"ripr: no related tests found (CLASS)"`.
  The word "no related tests found" is the correct static phrase; the
  runtime-mutation-testing synonym is never used.
- A `no_static_path` finding reads `"ripr: no static test path found (no path)"`
  whatever its related-test count. It names what static analysis did not find;
  it never claims that no test reaches the change, because a path the analysis
  cannot follow (for example through a transitive helper) does not establish a
  missing test.

### Honesty rules

A row's full title is the cached advisory followed by a command suffix
(`· refresh saved workspace`, or `· open TEST_NAME` on a row with a navigable
related test; see Click action). The cached advisory MUST comply with the
static-language vocabulary:

| Condition | Required phrasing |
|---|---|
| `snapshot == None` | Return empty `Vec` (no lens at all) |
| class is `no_static_path` | `"ripr: no static test path found (no path) · static"` |
| `N == 0`, class is not `no_static_path` | `"ripr: no related tests found (CLASS)"` |
| `N >= 1`, class is `exposed` | `"ripr: N related tests (exposed) · static"` |
| `N >= 1`, class is not `exposed` | `"ripr: N related tests, no static check of this change (CLASS) · static"` |
| any | No snapshot age: an editor keeps a rendered title until it asks again, so an age in it goes wrong at once. The hover states the age |
| Any TS/Python finding (preview) | Prefix with `"preview: "`; the class in parentheses does not repeat "preview" (#14462) |

After a refresh that ends without a result (it failed, was cancelled, or a
broken `ripr.toml` paused analysis), lenses still come from the retained
snapshot. Their titles then start with `stale · `, and the client is asked to
fetch them again once (#20781). The marker belongs to that snapshot: the next
committed snapshot clears it, and a refresh that is only queued or running
never adds or removes it.

Forbidden words in any codeLens title (enforced by `check-static-language`):
`killed`, `survived`, `proven`, `adequate`, `covered`, `passing`, and the
runtime-mutation-testing synonym for "no related tests found".

A producer-typed file parse failure overrides the related-test title: one lens
at row zero says that related tests are unknown and asks to fix syntax and save
(#13374). Findings on multiple lines collapse to this single file marker; its
semantic refresh identity also collapses, and removing the parse limitation
restores ordinary finding lenses. Other per-file limitations keep ordinary titles.

### Click action

A lens click does something useful for its own row (#13389):

- When the finding has a related test that is an existing file inside the
  workspace root, is not `no_static_path`, and its file did not fail to parse,
  the lens command opens that test. Routing has one owner shared with the
  `quickfix.ripr.navigate` code action (`related_test_navigation_route`,
  RIPR-SPEC-0129): client-side `ripr.openRelatedTest` with
  `{uri, line, test_name}` when the client advertised it, else server-side
  `ripr.showRelatedTest` (also carrying the snapshot `input_identity`) for a
  `window/showDocument` client. A client with neither route, or a snapshot with
  no input identity for the server route, keeps refresh.
- The target is the witness fix site (`DiagnosticWitness::selected_related_test`),
  chosen from the finding's own `related_tests`, the same list the title count
  comes from, so the lens opens the test hover and related information name.
  Python and Perl findings whose producer declares a suggested test keep that
  declared target (that declaration is not proximity-filtered); an incomplete
  or ambiguous declaration selects nothing and the lens keeps refresh. For
  other findings a test linked only by proximity (same test file, same module,
  a token substring) is never the target: a call-bearing test matching the
  finding's suggested test name and file wins first; otherwise a test whose
  relation runs the owner (a direct call, a helper chain, a followed
  re-export, or no recorded relation) ranks before one linked only by a name,
  import or fixture affinity, then the strongest oracle, then the lowest
  relation-confidence rank, ties to the earliest listed. With only
  proximity-linked tests the lens keeps refresh, and the title count may then
  exceed the tests it can open (#5354). The seam code action ranks the seam's
  related tests with the same proximity exclusion and the same reach-first
  grouping, but within a group takes a strong oracle first, else the lowest
  relation-confidence rank. Preview-tier (TypeScript, Python) findings navigate the same way and
  keep their `preview:` title.
- The title ends `· open TEST_NAME`. The name has whitespace and control
  characters collapsed to single spaces and is cut at 48 characters with an
  ellipsis. A name containing any forbidden title word (see Honesty rules, for
  example `test_passing_case`) is replaced by the neutral `· open related test`;
  the target keeps the real name.
- Every other row keeps `ripr.refresh` with no arguments and the
  `· refresh saved workspace` suffix, including `no_static_path` rows, rows
  with no related test, parse-failed files, tests outside the workspace or
  deleted from disk.
- Collapse: lenses on one row collapse only when range, title, command and
  arguments are all equal. Two findings on one row whose related tests share a
  name but live in different files keep two lenses with different targets; two
  findings that resolve to the same test collapse to one.
- Collapse within one function: a lens whose title, command and arguments equal
  an earlier lens from a finding with the same probe owner is dropped, and the
  surviving lens moves to the topmost of those rows. Neighbouring changed lines
  of one function therefore show one lens instead of a copy above each line.
  Findings with no recorded owner are not merged across rows. The row-level
  collapse above still applies after a lens moves, and lenses are returned in
  row order. Diagnostics and line hover still cover each finding on its own row
  (#14362).
- The navigation target is part of the lens-view identity, so a changed target
  triggers `workspace/codeLens/refresh`.
- Navigation opens a file only. It adds no actionability, repair data or
  edit, and no runtime result is claimed. Existence and containment are
  checked once per rendered lens, for the single selected test, at request time.

### Server capabilities

`initialize_result()` in `lsp/capabilities.rs` advertises:

```json
"codeLensProvider": { "resolveProvider": false }
```

No `workDoneProgress` support is needed. `resolve_provider: Some(false)` is
the only field in `CodeLensOptions` (tower-lsp-server 0.23.0 / ls-types 0.0.6).

### Data source

Count = `finding.related_tests.len()` on the cached `AnalysisSnapshot`.
No projection, no inference, no diagnostic count — strictly the populated
`Vec<RelatedTest>` from the last `check_workspace` run.

### URI matching

`code_lens_response(uri, snapshot)` filters the snapshot's `findings` list
to those whose `probe.location.file` resolves (relative to `snapshot.root`)
to the same URI as `params.text_document.uri`, using the existing
`file_uri_for_path` + `file_uris_match` helpers from `lsp/uri.rs`.

### Range

The lens row is chosen by one owner (`lens_line`) shared by lens placement, the
semantic lens-view identity (`workspace/codeLens/refresh`) and unpublished
line-hover lookup (#10609):

- A finding with a captured Rust diagnostic origin uses that origin's zero-based
  editor row. The origin map is retained on the cached `AnalysisSnapshot` from
  the same analysis pass, so the row matches published diagnostics in files
  with standalone-CR line endings and never depends on whether a diagnostic was
  published. It is read from the snapshot, not the disk, so a later save cannot
  move a cached lens.
- A finding without an origin (non-Rust language, or a producer that captured
  none) falls back to `finding.probe.location.line` (1-indexed analyzer row,
  converted to 0-indexed). The fallback performs no text search and claims no
  exact span; for LF and CRLF files both rows are identical.
- Coarse (refused) origins still carry their editor row; the lens uses only that
  row, never an inferred span.

Character range is 0..0 (start of line) — the standard VS Code position for a
codeLens. Base-deleted findings emit no lens.

### Command object

A resolved lens without a navigable related test (see Click action) carries the existing
advertised server command `ripr.refresh` with no arguments. Its title is
`{cached advisory} · refresh saved workspace`. Explicit
invocation uses the existing full saved-workspace refresh owner; requesting lenses never
triggers analysis. No client extension or client-local command handler is required.
`data: None` (resolve is disabled).

## Architecture

```
lsp/backend.rs          <- thin handler (mutex + quarantine guard + delegate)
lsp/lens.rs             <- pure helpers: code_lens_response, finding_to_code_lens,
                           finding_matches_uri, related_test_lens_title
lsp/capabilities.rs     <- CodeLensOptions advertisement
lsp/uri.rs              <- reused unchanged
```

`lsp/lens.rs` imports only from `domain/` (via `super::` through `lsp/`)
and from `lsp/uri.rs` (same module). It does not import from `analysis/`,
`output/`, or `app.rs`. This is consistent with the LSP module boundary
enforced by `cargo xtask check-architecture`.

## Required Evidence

Unit tests in `crates/ripr/src/lsp/lens.rs` (pure helpers):

1. `code_lens_response_no_snapshot_emits_nothing` — when `snapshot == None` the
   handler must return empty `Vec`, not a fabricated 0-count lens.

2. `code_lens_response_filters_to_requested_file` — snapshot has findings for two
   different files; request for file A must return only file A's lens.

3. `code_lens_response_zero_related_tests_is_honest` — `N == 0`,
   class `no_static_path`. Title must contain "no static test path found" and the
   class label; must NOT contain the runtime-mutation-testing synonym for absence
   of related tests.

4. `code_lens_response_reports_real_related_test_count` — `N == 3`,
   class `exposed`. Title must contain "3" and "exposed". Lens placed at
   0-indexed line 9 (probe at line 10).

5. `code_lens_response_preview_finding_softens` — `N == 1`, class `exposed`,
   `language_status == Preview` (TypeScript). Title must contain "preview".

6. `code_lens_response_uncertain_class_does_not_claim_grip` — `N == 2`,
   class `reachable_unrevealed`. Title must contain "no static check of this change"
   and "reachable_unrevealed".

7. `code_lens_response_static_language_clean` — iterates all seven `ExposureClass`
   variants plus preview, checks every generated title against
   `lens_title_is_static_language_clean`.

Unit tests in `crates/ripr/src/lsp/tests.rs` (capability + wiring):

8. `capabilities_advertise_code_lens_provider` — `initialize_result()` must
   return `code_lens_provider == Some(CodeLensOptions { resolve_provider: Some(false) })`.

9. `backend_code_lens_handler_delegates_to_lens_helper` — builds a real
   `AnalysisSnapshot` with one finding, calls `code_lens_response` directly
   (the pure helper that the async handler delegates to), verifies at least one
   lens is returned and its title cites "1" and passes the static-language check.

No new golden fixture files are required (the lens is LSP-only; `check --json`
output is unchanged).

## Non-Goals

- No resolve round-trip: `resolve_provider` is `false`; no `code_lens_resolve` handler.
- No VS Code extension changes for MVP; the lens appears automatically once the
  server advertises the capability.
- No live re-analysis on `textDocument/codeLens`; the handler reads the cached
  snapshot only.
- No per-finding navigation, edits, test execution, or repair. Clicking offers the
  existing global saved-workspace refresh.
- No lens invalidation on file save beyond the quarantine rule above; the existing
  snapshot-refresh model covers saved content transparently, and no
  `workspace/codeLens/refresh` is sent on quarantine transitions (clients re-request
  lenses on document change).
- No aggregation lens beyond collapsing: one lens per finding, except that
  findings on one line whose lens range and title are identical share one lens
  (hover still lists every finding on the line), and identical lenses of one
  function share the topmost row. Aggregation into a single
  per-file count is a separate UI concern.
- No Python-specific label differentiation beyond the preview prefix; the same
  softening logic covers both TS and Python for now.
- No JSON output schema changes; codeLens is LSP-only.

## Acceptance Examples

### Snapshot absent — no fabricated lens

```
request:  textDocument/codeLens for any URI
state:    latest_analysis == None (no refresh has run)
result:   [] (empty array, not a 0-count lens)
```

### Rust Exposed, 3 related tests

```
finding:  class=exposed, related_tests.len()=3, language_status=None, no navigable related test
title:    "ripr: 3 related tests (exposed) · static · refresh saved workspace"
```

### Rust NoStaticPath, 0 related tests

```
finding:  class=no_static_path, related_tests.len()=0, language_status=None
title:    "ripr: no static test path found (no path) · static · refresh saved workspace"
```

### TypeScript Preview, Exposed, 1 related test

```
finding:  class=exposed, related_tests.len()=1, language_status=Some(Preview), no navigable related test
title:    "preview: 1 related test (exposed) · static · refresh saved workspace"
```

### URI mismatch — filter works

```
snapshot: one finding for src/a.rs, one for src/b.rs
request:  textDocument/codeLens for src/a.rs
result:   [lens for a.rs only]
```

## Test Mapping

- `crates/ripr/src/lsp/lens/tests.rs::code_lens_response_no_snapshot_emits_nothing`
- `crates/ripr/src/lsp/lens/tests.rs::code_lens_response_filters_to_requested_file`
- `crates/ripr/src/lsp/lens/tests.rs::code_lens_response_zero_related_tests_is_honest`
- `crates/ripr/src/lsp/lens/tests.rs::related_test_lens_title_no_static_path_names_the_static_limit`
- `crates/ripr/src/lsp/lens/tests.rs::code_lens_response_reports_real_related_test_count`
- `crates/ripr/src/lsp/lens/tests.rs::code_lens_response_collapses_identical_lenses_on_one_line`
- `crates/ripr/src/lsp/lens/tests.rs::code_lens_response_collapses_identical_lenses_within_one_function`
- `crates/ripr/src/lsp/lens/tests.rs::lens_click_never_opens_a_proximity_only_test_over_a_calling_one`
- `crates/ripr/src/domain/diagnostic_witness/tests.rs::fix_site_prefers_a_call_bearing_test_over_a_proximity_only_oracle`
- `crates/ripr/src/domain/diagnostic_witness/tests.rs::fix_site_prefers_a_calling_test_over_a_stronger_name_only_test`
- `crates/ripr/src/domain/diagnostic_witness/tests.rs::a_suggested_proximity_only_test_is_not_the_fix_site`
- `crates/ripr/src/domain/diagnostic_witness/tests.rs::proximity_only_related_tests_never_become_the_fix_site`
- `crates/ripr/src/lsp/tests.rs::seam_code_actions_skip_proximity_only_related_tests`
- `crates/ripr/src/lsp/lens/tests.rs::code_lens_response_preview_finding_softens`
- `crates/ripr/src/lsp/lens/tests.rs::code_lens_response_uncertain_class_does_not_claim_grip`
- `crates/ripr/src/lsp/lens/tests.rs::code_lens_response_static_language_clean`
- `crates/ripr/src/lsp/tests/bare_cr_origin_tests.rs::analysis_snapshot_lens_rows_use_captured_editor_row`
- `crates/ripr/src/lsp/tests/bare_cr_origin_tests.rs::analysis_snapshot_published_hover_matches_captured_row`
- `crates/ripr/src/lsp/tests/bare_cr_origin_tests.rs::analysis_snapshot_unpublished_line_lookup_uses_captured_row`
- `crates/ripr/src/lsp/tests/bare_cr_origin_tests.rs::analysis_snapshot_lens_excludes_deleted_findings_with_captured_origins`
- `crates/ripr/src/lsp/tests.rs::capabilities_advertise_code_lens_provider`
- `crates/ripr/src/lsp/tests.rs::backend_code_lens_handler_delegates_to_lens_helper`
- `crates/ripr/src/lsp/tests.rs::code_lens_is_withdrawn_for_an_unsaved_buffer_and_restored_when_buffer_matches_analyzed_content`

- `crates/ripr/src/lsp/lens/tests.rs::code_lens_wire_advertises_an_honest_registered_refresh` — actual serialized nonempty lens has advertised refresh command and honest label.
- `crates/ripr/src/lsp/tests.rs::framed_code_lens_refresh_follows_semantic_lens_view_changes` — executes the command returned by the real lens response; unchanged input coalesces, changed saved source refreshes the view.

## Implementation Mapping

- `crates/ripr/src/lsp/lens.rs` — `code_lens_response`, `finding_to_code_lens`, `finding_matches_uri`, `related_test_lens_title`, `lens_title_is_static_language_clean` (cfg(test))
- `crates/ripr/src/lsp/capabilities.rs` — `CodeLensOptions { resolve_provider: Some(false) }` in `initialize_result()`
- `crates/ripr/src/lsp/backend.rs` — `code_lens` handler delegating to `code_lens_response`
- `crates/ripr/src/lsp.rs` — `mod lens;` module declaration

## Metrics

- `lsp_code_lens_advisory_count_per_document` — advisory count of lenses returned per codeLens request
