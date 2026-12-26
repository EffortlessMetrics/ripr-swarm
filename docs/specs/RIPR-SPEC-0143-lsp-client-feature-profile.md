# RIPR-SPEC-0143: LSP Client Feature Profile

Status: accepted

Owner: product / swarm

Created: 2026-07-22

Linked issues:

- [#1987](https://github.com/EffortlessMetrics/ripr-swarm/issues/1987) - one
  typed `ClientFeatureProfile` as the initialize-capability authority.

Support-tier impact:

- No tier change. This spec centralizes how client capabilities are parsed
  and disclosed. It does not change any classification, finding set,
  ExposureClass, probe family, confidence score, `repair_packet_ready`
  authority, output schema version, or pass/fail behavior. Client capability
  may weaken projection; it never changes producer actionability, canonical
  identities, or complete evidence.
- Claim boundaries remain governed by the canonical ledger in
  [support tiers](../status/SUPPORT_TIERS.md).

Policy impact:

- No new crates, binaries, dependencies, parsers, runtime executors, or LSP
  servers introduced by this spec.

Relationship to RIPR-SPEC-0136 / 0138:

- RIPR-SPEC-0136 (configuration pull) and RIPR-SPEC-0138 (CodeLens refresh)
  each negotiated one boolean through an ad-hoc helper and deferred the
  typed profile to #1987. This spec lands that profile: both negotiations
  are now fields on `ClientFeatureProfile`, parsed once at `initialize`.
  Their behaviors are unchanged; only the parse authority moves.

## Problem

Client capabilities were inspected through scattered helper functions and ad
hoc initialization behavior. Position encoding and pull-diagnostic support
were negotiated, while code-action literal/data/disabled/resolve support,
diagnostic optional fields, hover formats, `window/showDocument`, workspace
edits, progress, cancellation, and the RIPR experimental blocks shared no
typed session authority. That made it possible for one surface to emit a
feature another surface believed unsupported, and made support disclosures
difficult to reproduce.

## Behavior

### One typed profile, parsed once

At `initialize` the server builds one immutable `ClientFeatureProfile` from
`InitializeParams` (`crates/ripr/src/lsp/client_features.rs`) and stores it
on the session. Downstream code consumes the profile (or session state
populated from it), never raw `InitializeParams` capability trees and never
client-name checks. The previous ad-hoc negotiation helpers are replaced by
profile fields.

### Captured standard fields

- `general.positionEncodings` (advertised list) and the selected session
  encoding (UTF-16 preferred, then the first advertised encoding the server
  can produce, UTF-16 default);
- `general.staleRequestSupport.cancel` (stale-request cancellation);
- push diagnostics: the `textDocument.publishDiagnostics` block presence
  plus its optional-field flags (relatedInformation, tags, version,
  codeDescription, data);
- `textDocument.diagnostic` pull support (document and workspace pull) and
  related-document support;
- `workspace.diagnostics.refreshSupport` (diagnostic refresh);
- hover content formats in client preference order;
- code-action literal support, the advertised kind value set, `data`,
  `disabled`, `isPreferred`, resolve support with resolvable properties,
  and change-annotation honoring;
- `workspaceEdit.documentChanges` (versioned edits) and change-annotation
  support;
- `window.showDocument` support;
- work-done progress support;
- workspace-folder support;
- `workspace.codeLens.refreshSupport` (RIPR-SPEC-0138);
- `workspace/didChangeWatchedFiles` dynamic registration (required for automatic `ripr.toml`/`Cargo.toml` reload; clients without it must use `ripr: Refresh Full Analysis` after config edits — #2629);
- In a Python workspace, watcher-capable clients follow the root pytest
  configuration, relevant `conftest.py` files and saved text files matching
  the configured doctest globs. Creating, changing or deleting such an input
  refreshes diagnostics on the Python owners that the examples exercise.
  An editor opening a collected text file also refreshes from persisted
  content. A configuration change updates the registered glob patterns
  (#18140, RIPR-SPEC-0238 rule 26).
- `workspace/didChangeWatchedFiles` `relativePatternSupport` (#4896): the
  root gap ledger and `.git/HEAD` watchers register as a
  `RelativePattern` anchored at the effective root when supported, otherwise
  as absolute string globs (skipped when the root path contains glob
  metacharacters), and are re-registered on every root transition. The Git
  ref stores are located through `git rev-parse --absolute-git-dir
  --git-common-dir` and registered under their own ID, each anchored at its
  own directory, because a linked worktree's common directory and the
  repository of a subdirectory root lie outside the root (#18077): in a
  reftable repository the common `reftable/tables.list` plus a linked
  worktree's own stack (#16660); otherwise the worktree's `HEAD` (except the
  root `.git/HEAD` the ordinary registration already watches), the common
  `packed-refs`, and every path below the common `refs/`. A commit on the
  current branch, a checkout in a linked worktree, and a fetch or rebase that
  moves the base each write one of these. The same registration watches the
  worktree's own Git `index` (#20490): staging a new file or untracking one
  changes which files the diff covers and writes nothing else. If the Git location probe is
  inconclusive, each ordinary analysis attempt can retry it. If the client
  rejects the ref registration, the ordinary watchers stay installed and the
  next analysis attempts the missing registration again. Root transitions
  release the registrations the client accepted. A ref-store
  event refreshes when the active HEAD name or commit or the effective analysis
  base changes, or when that identity cannot be read; a fetch of an unrelated
  ref or a `git pack-refs` does not refresh. An index event refreshes only
  when the number of tracked files in the index header changed, so a
  `git status` or a staged edit does not refresh. Other diagnostic inputs
  in the same notification retain their own refresh rules. The same
  registration carries a create and change watcher for analyzed source files and a
  delete watcher for every path under the root (#14099): an event for a file that no longer holds
  the bytes the committed snapshot consumed (deleted or renamed away, open in the editor or not; or
  rewritten outside the editor while not open) schedules one diagnostics refresh. A created or changed
  event for an open file is left to document sync. An editor keeps a vanished file's document open and
  sends no `didClose`, so a confirmed deletion also marks each open document at or below the path: its
  line-local diagnostics are withdrawn under `file_deleted_on_disk` (RIPR-SPEC-0127) until the file is
  seen on disk again or the client saves it, and a file that returns schedules one refresh even when its
  bytes equal the buffer (#20452). A source
  file created outside the editor that the analysis would read schedules one
  refresh too, because a new test can supply the discriminator a committed gap
  reports missing (#18047); a creation over a consumed path is compared like a
  change, and directories, links and files under dependency or build
  directories schedule none. The pytest configuration files the Python
  collection pass reads (`pytest.toml`, `.pytest.toml`, `pytest.ini`,
  `.pytest.ini`, `pyproject.toml`, `tox.ini`, `setup.cfg`) are watched for
  creation and change in the same registration. When Python is among the
  session's enabled languages, any event for one outside dependency and
  environment directories schedules one refresh, open in the editor or not:
  its `testpaths` or `python_files` decide which tests count (#18067). A
  Rust-only session, including a binary built without `lang-python`, refreshes
  on none of them, so a `pyproject.toml` edited for other tooling costs no
  workspace analysis. For a
  Rust source the snapshot recorded as consumed, an event for unchanged
  bytes schedules none. Python, TypeScript, JavaScript and Perl sources
  have no recorded bytes to compare, so a Changed event for one its
  language adapter reads always refreshes, whether or not it carries
  committed diagnostics: a clean file rewritten outside the editor must not
  keep its clean result. "Reads" is the analysis pipeline's own rule:
  generated names, `[languages.<lang>] excluded_file_patterns` and the
  built-in dependency, environment and build directories are left out, and
  a path declared in `[languages.<lang>] handwritten_files` is admitted
  past the directory rule. Any other path without
  recorded bytes is covered only while it carries committed diagnostics. A
  test file that a committed
  finding lists as a related test, but whose bytes the snapshot never
  recorded, has nothing to compare either: a Changed event refreshes, and a
  deletion refreshes once the file is confirmed gone. The delete watcher
  covers folders, so a folder removed as one entry refreshes when it held a
  committed source, a diagnostics file or a related test. Clients without
  dynamic registration must refresh
  manually;
- the session-configuration transport (RIPR-SPEC-0136).

### Captured RIPR experimental blocks

From `capabilities.experimental`:

- `riprEditor`: extension version, client-command list, and the
  `guardedTestEdit` opt-in (absence is `false`);
- `riprAgent`: protocol version (only supported majors parse), preferred
  profiles, and preferred delivery channels from closed vocabularies.

### Fail-closed rules

- Capability absence never implies support: every flag defaults to
  unsupported unless explicitly advertised; absent and explicitly `false`
  are indistinguishable.
- Unknown or malformed optional experimental fields fail closed to
  unsupported: the affected block becomes `None` (unsupported protocol
  major, unknown profile or delivery literal, wrong JSON type, or an
  over-bound string or list). Unknown extra keys are simply not captured.
  A malformed experimental block never breaks the standard session.

### Identity rules

The profile is immutable for the session. Profile equality is the semantic
capability identity: equivalent capability maps with different JSON key
order select equal profiles, and client name, PID, timing, initialization
options, and unrelated initialization fields are never captured, so the
identity changes only when the selected behavior changes. The profile does
not participate in snapshot, input-identity, diagnostic, action, or receipt
identities.

### Bounded status disclosure

The selected profile is exposed as a bounded projection in workspace status
(`analysis_status.client_features`) and generic-client receipts
(`receipt_status.client_features`): typed negotiated values, capped string
lists with omission counts, and `null` for absent experimental blocks. The
raw capability document is never dumped, and client name, PID, and timing
never appear.

A session that cannot store the parsed profile (a poisoned session lock)
fails closed through the blocking-failure channel: the status payload
discloses a `session_state_inconsistent` failure and analysis stays paused
rather than running on a torn negotiation where sibling session fields were
populated from a profile the session no longer holds.

### Pull-diagnostic advertisement

A client that advertises `textDocument.diagnostic` is offered the pull
provider. Workspace pull (`workspaceDiagnostics: true`) is offered only to a
client whose `riprEditor` block parsed; every other pull client is offered
document pull only (`workspaceDiagnostics: false`) (#1630). A generic client
that sees workspace pull may answer `workspace/diagnostic/refresh` with a
workspace pull alone and ignore that report for buffers it pulls by document
(Neovim 0.12), so its open files never refresh; with document pull only it
re-pulls each open document. The server still answers `workspace/diagnostic`
from any client, and sends `workspace/diagnostic/refresh` only to a client
that advertises `workspace.diagnostics.refreshSupport`.

### Editor advertisement

The VS Code extension advertises the `riprEditor` block (extension version,
registered `ripr.*` client commands, `guardedTestEdit: false`) in
`capabilities.experimental` at initialize. It does not opt into guarded
test edits.

## Required Evidence

- `ClientFeatureProfile` in `crates/ripr/src/lsp/client_features.rs` with
  the standard fields and the `riprEditor` / `riprAgent` blocks above,
  parsed exactly once by `Backend::initialize` and stored on the session.
- Table-driven fixtures: minimal standard client; full modern standard
  client; VS Code enhanced client; headless agent client; malformed or
  unknown experimental fields failing closed without breaking the standard
  session; absent versus explicitly `false` capabilities; equivalent
  capability maps with different JSON key order; capability identity
  changing only when the selected behavior changes; guarded-test-edit
  requiring explicit opt-in.
- In-process tests: workspace status and receipt status disclose the
  bounded projection, never leak the client name, and disclose malformed
  experimental blocks as absent while the standard session stays
  negotiated.
- Extension: `capabilities.experimental` advertisement in
  `editors/vscode/src/client.ts` with a controller test asserting the
  block shape.

## Non-Goals

- Implementing every negotiated feature. The profile is the authority;
  feature-specific slices consume it later (hover format selection,
  code-action resolve, workspace edits, guarded test edits).
- Changing any classification, finding set, actionability, canonical
  identity, or evidence content by client capability.
- Advertising agent requests or promoting client support tiers.
- Source edits of any kind; the session stays read-only.
- Raw capability-document dumps in status or receipts.

## Acceptance Examples

### Minimal client gets protocol defaults

```text
Given a client that advertises no capabilities,
when the session initializes,
then every optional feature is unsupported, the encoding is UTF-16,
and the configuration transport is initialization-only.
```

### Malformed experimental blocks fail closed

```text
Given a client whose riprEditor block has a non-string version,
when the session initializes,
then the riprEditor block is unsupported, standard pull-diagnostics
negotiation still applies, and the initialize result is unaffected.
```

### Identity follows behavior, not the client label

```text
Given two initialize handshakes differing only in client name, PID,
and JSON key order,
when the profiles are compared,
then they are equal; a handshake that drops work-done progress support
selects a different profile.
```

### Bounded disclosure

```text
Given any initialized session,
when workspace status or receipt status is requested,
then client_features shows the typed negotiated values with capped lists
and never the raw capability document or the client name.
```

## Test Mapping

- `crates/ripr/src/lsp/client_features/tests.rs::minimal_standard_client_gets_only_protocol_defaults`
  — minimal standard client selects only protocol defaults.
- `crates/ripr/src/lsp/client_features/tests.rs::full_modern_standard_client_enables_every_standard_feature`
  — full modern standard client enables every advertised standard feature.
- `crates/ripr/src/lsp/client_features/tests.rs::vscode_enhanced_client_parses_editor_block_and_ignores_unknown_keys`
  — VS Code enhanced client surfaces the riprEditor block; unknown keys are
  not captured.
- `crates/ripr/src/lsp/client_features/tests.rs::headless_agent_client_parses_agent_preferences`
  — headless agent client surfaces protocol, profile, and delivery
  preferences.
- `crates/ripr/src/lsp/client_features/tests.rs::malformed_or_unknown_experimental_fields_fail_closed_without_breaking_the_session`
  — malformed and unknown experimental fields fail closed; the standard
  session is unaffected.
- `crates/ripr/src/lsp/client_features/tests.rs::absent_and_explicitly_false_capabilities_are_indistinguishable`
  — absence never implies support.
- `crates/ripr/src/lsp/client_features/tests.rs::equivalent_capability_maps_with_different_key_order_select_equal_profiles`
  — JSON key order is not semantic.
- `crates/ripr/src/lsp/client_features/tests.rs::session_capability_identity_changes_only_when_selected_behavior_changes`
  — client name, PID, and initialization options are not semantic; a
  captured capability change is.
- `crates/ripr/src/lsp/client_features/tests.rs::guarded_test_edit_requires_explicit_opt_in`
  — guarded test edits require an explicit boolean opt-in.
- `crates/ripr/src/lsp/client_features/tests.rs::status_projection_is_bounded_and_never_includes_client_identity`
  — the projection caps client-advertised lists and never leaks client
  identity.
- `crates/ripr/src/lsp/client_features/tests.rs::status_projection_caps_every_projected_list`
  — every projected list is capped with a disclosed omission count; short
  lists project unchanged.
- `crates/ripr/src/lsp/client_features/tests.rs::ripr_agent_entries_fail_closed_beyond_the_string_byte_bound`
  — over-bound agent profile/delivery strings fail closed; at-bound strings
  are accepted.
- `crates/ripr/src/lsp/client_features/tests.rs::position_encoding_selection_matches_the_documented_preference`
  — encoding preference order.
- `crates/ripr/src/lsp/tests.rs::initialize_discloses_bounded_client_feature_profile_in_workspace_status`
  — initialize stores the profile; workspace status discloses the bounded
  projection without the client name.
- `crates/ripr/src/lsp/tests.rs::receipt_status_discloses_bounded_client_feature_profile`
  — receipts disclose the bounded projection including agent preferences.
- `crates/ripr/src/lsp/tests.rs::malformed_experimental_blocks_keep_the_standard_session_and_disclose_unsupported`
  — malformed blocks keep the standard session and disclose unsupported.
- `crates/ripr/src/lsp/tests.rs::initialize_surfaces_poisoned_client_features_store_as_a_session_failure`
  — a poisoned profile store surfaces a `session_state_inconsistent`
  blocking failure instead of a silently torn session.
- `crates/ripr/src/lsp/client_features/tests.rs::watched_files_relative_pattern_support_is_parsed_and_fails_closed`
  — `relativePatternSupport` is captured only when advertised.
- `crates/ripr/src/lsp/backend/workspace_input_tests.rs::dynamic_watchers_anchor_diagnostics_inputs_at_the_root`
  — diagnostics-input watchers are root-anchored `RelativePattern`s or
  absolute string globs, never bare relative strings.
- `crates/ripr/src/lsp/backend/workspace_input_tests.rs::dynamic_watchers_skip_absolute_diagnostics_globs_for_metacharacter_roots`
  — a root with glob metacharacters registers no string glob.
- `crates/ripr/src/lsp/tests.rs::watched_diagnostics_inputs_register_root_anchored_and_refresh_over_the_wire`
  — the separate diagnostics-input registration is root-anchored and its
  events refresh diagnostics over the wire.
- `crates/ripr/src/lsp/watched_source_drift/tests.rs`
  — a rewritten or deleted committed source drifts, while unchanged bytes,
  created or changed open documents and paths outside the root do not; a
  deleted open document drifts like a closed one (#20452); a created source the
  analysis reads drifts, a created directory or build-output file does not
  (#18047); a related
  test with no captured bytes and a deleted folder covering committed files
  drift too (#14099). A rewritten Python, TypeScript, JavaScript or Perl
  source drifts without carrying diagnostics, except under dependency and
  build directories.
- `crates/ripr/tests/lsp_lifecycle/incremental_differential.rs::external_rewrite_of_a_clean_source_refreshes_in_every_language`
  — the real server refreshes on the watched-file event alone for a clean
  Rust, Python and TypeScript source and then serves the findings a fresh
  server serves.
- `crates/ripr/src/lsp/watched_source_drift/tests.rs::declared_handwritten_and_excluded_script_paths_follow_configuration`
  — a declared-handwritten script source in an excluded directory drifts
  and one matched by a configured exclusion glob does not; undeclared
  neighbors keep the built-in answer.
- `crates/ripr/src/lsp/watched_source_drift.rs::tests::pytest_config_files_drift_on_any_event_outside_excluded_directories`
  — with Python enabled, every pytest configuration file drifts on change,
  creation and a confirmed deletion, open or not; one under `.venv`,
  `node_modules` or `target`, and an unread name, do not; in a Rust-only
  session none of them drifts (#18067).
- `crates/ripr/src/analysis/language/python/collection_config_tests.rs::editor_watcher_names_every_pytest_config_file_this_pass_reads`
  — the watcher list and the collection pass name the same files.
- `crates/ripr/tests/lsp_lifecycle/incremental_differential.rs::external_pytest_config_edit_refreshes`
  — the real server refreshes on a `pyproject.toml` `testpaths` edit alone
  and then serves the findings a fresh server serves (#18067).
- `crates/ripr/tests/lsp_lifecycle/incremental_differential.rs::external_creation_of_a_discriminating_test_refreshes`
  — the real server refreshes on a creation event alone for a new boundary
  test and then serves the findings a fresh server serves (#18047).
- `crates/ripr/tests/lsp_lifecycle/incremental_differential.rs::external_rewrite_of_a_declared_handwritten_source_refreshes`
  — the real server refreshes a declared-handwritten TypeScript source
  under `dist/` on the watched-file event alone and then serves the
  findings a fresh server serves.
- `crates/ripr/tests/lsp_lifecycle.rs::deleting_an_unopened_file_outside_the_editor_retracts_its_diagnostics`
  — the real server retracts a deleted file's diagnostics from the
  watched-file event alone.
- `crates/ripr/tests/lsp_lifecycle.rs::deleting_and_restoring_an_open_file_retracts_and_restores_its_findings`
  — for a document that stays open, the real server retracts the findings on
  the deletion event and serves them again when the same bytes return, with no
  save or manual refresh (#20452).
- `crates/ripr/src/lsp/state/tests.rs::a_document_is_paused_while_its_file_is_missing`
  — only a confirmed absence marks an open document, a folder event reaches the
  documents below it, and the file returning or a client save lifts the mark.
- `crates/ripr/src/lsp/backend/list_actionable_items_tests.rs::watched_event_for_an_uncaptured_related_test_refreshes_from_the_committed_snapshot`
  — the related-test set that routes a watched-file event comes from the
  committed snapshot's findings: a listed test refreshes, an unlisted one does
  not.
- `crates/ripr/tests/lsp_lifecycle.rs::deleting_a_folder_outside_the_editor_retracts_the_diagnostics_below_it`
  — the real server retracts the diagnostics of a file below a folder that
  was deleted as one entry, from the folder's watched-file event alone, and
  not before the folder is gone.
- `crates/ripr/src/lsp/tests.rs::workspace_folder_transitions_root_switch_reanchors_diagnostics_input_watchers`
  — a root switch unregisters the old-root watchers and registers the new
  root.
- `crates/ripr/src/lsp/backend/git_ref_watch_tests.rs`
  — the Git ref watch (#18077): a commit with base `HEAD` refreshes through
  the loose ref and `packed-refs` while `git pack-refs` does not; staging a
  new file or untracking one refreshes through the index, while `git status`,
  a staged edit and a commit do not (#20490);
  a linked worktree watches its own `HEAD` and the common refs outside the
  root; a subdirectory root watches the repository's ref stores; a symlinked
  root is not read as a linked worktree; a root Git refuses has nothing to
  watch (an empty answer is kept until the next root transition, so a later
  `git init` needs a root change or restart); an inconclusive probe is
  retried by the next analysis; a real reftable linked worktree watches its
  own and the common stack, and only a switch in the linked worktree
  refreshes (#18031; required on hosted Linux, skipped where Git cannot
  create reftable repositories).
- `crates/ripr/src/lsp/tests/git_ref_registration_tests.rs::a_files_checkout_registers_its_loose_and_packed_refs`
  — a files-format checkout registers `index`, `packed-refs` and `refs/**` anchored at
  the Git directory, without repeating the root `.git/HEAD`.
- `crates/ripr/tests/lsp_lifecycle/incremental_differential.rs::a_commit_on_the_current_branch_refreshes_through_the_ref_watch`
  — the real server, with base `HEAD`, refreshes on the loose-ref event of a
  commit alone and then serves the findings a fresh server serves.
- `crates/ripr/tests/lsp_lifecycle/incremental_differential.rs::untracking_a_changed_file_refreshes_through_the_index_watch`
  — the same for the index event of `git rm --cached` alone.
- `crates/ripr/src/lsp/capabilities/tests.rs::generic_pull_client_gets_document_pull_without_workspace_pull`
  — a generic pull client is offered document pull only; the `riprEditor`
  client keeps workspace pull.
- `crates/ripr/src/lsp/tests.rs::push_and_pull_delivery_yield_identical_code_action_availability`
  — the real `initialize` result per profile carries the expected
  `workspaceDiagnostics` value.
- `crates/ripr/src/lsp/tests.rs::framed_generic_pull_client_repulls_its_open_document_after_a_save_refresh`
  — over the wire, a generic pull client receives `workspace/diagnostic/refresh`
  after a save and its document re-pull carries the new finding.
- `editors/vscode/test/suite/extension.test.ts::initialize advertises the RIPR experimental capability block`
  — the extension advertises the riprEditor block.

## Implementation Mapping

- `crates/ripr/src/lsp/client_features.rs` — `ClientFeatureProfile`,
  `RiprEditorClientCapabilities`, `RiprAgentClientPreferences`, the
  fail-closed experimental parsers, and the bounded `status_projection`.
- `crates/ripr/src/lsp/capabilities.rs` — the ad-hoc negotiation helpers
  removed; `initialize_result_for_client` unchanged.
- `crates/ripr/src/lsp/backend.rs` — `client_features` session field,
  single parse at `initialize`, session fields populated from the profile,
  and `client_features` disclosure in analysis status and receipt status.
- `crates/ripr/src/lsp/config.rs` — `LspAnalysisConfig` reads the selected
  encoding from the profile instead of re-negotiating.
- `crates/ripr/src/lsp/agent_protocol.rs` — protocol-version parsing
  shared with the profile.
- `editors/vscode/src/client.ts` — `riprExperimentalClientCapabilities`
  and the initialize-params merge.

## Metrics

- Unit and integration tests listed above pass under `cargo test -p ripr`.
- `cargo xtask goldens check` remains clean: the change is LSP-only and
  touches no CLI goldens.
- `cargo xtask check-static-language` clean: disclosure strings use
  conservative language only.
