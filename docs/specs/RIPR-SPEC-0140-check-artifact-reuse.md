# RIPR-SPEC-0140: Check-Artifact Reuse for explain/context

Status: accepted

Owner: product / app

Created: 2026-07-22

Linked issues:

- [#2107](https://github.com/EffortlessMetrics/ripr-swarm/issues/2107) —
  `ripr explain` / `ripr context` re-run the full pipeline per invocation.
- [#5112](https://github.com/EffortlessMetrics/ripr-swarm/issues/5112) —
  stdin findings must not bind to an unrelated literal `-` file.

Linked proposals:

- [RIPR-PROP-0020](../proposals/RIPR-PROP-0020-check-artifact-reuse.md) —
  accepted design contract for this spec.

Support-tier impact:

- No tier change. A reused artifact is the same analysis result the
  producing `check` run computed; reuse changes wall time, not evidence.
  The artifact is a local, disposable derivative and must never feed a
  support-tier row, gate, badge, or proof route.
- Claim boundaries remain governed by the canonical ledger in
  [support tiers](../status/SUPPORT_TIERS.md).

Policy impact:

- No new crates, binaries, dependencies, process spawns, network access,
  workflow, or hook changes. The artifact is a local file the user names
  explicitly.

## Problem

The documented three-step flow — `check`, then `explain`, then `context`,
each with the same `--diff` — re-parses the diff and re-runs the entire
pipeline on every invocation (`explain_finding_with_config` and
`collect_context_with_config` each call `check_workspace_with_config` and
then select one finding). On a real diff in a large workspace this doubles
or triples wall time versus reusing the prior result, and the user must
re-supply identical scope flags three times.

`check --json` cannot be the reuse source: it is a one-way, lossy render
projection (related tests capped at 8, probe owner conditionally omitted,
severity baked at render time, no diff identity, no `Finding` serde
round-trip). Explaining from it would silently explain less than the
analysis knew.

## Behavior

`context --format json-compact` is a presentation of the same live or
artifact-backed packet and structured refusal. It removes only insignificant
JSON whitespace; default bytes, source verification, exit codes and prose-only
selector misses remain unchanged.

### Explicit artifact pair, no implicit cache

`ripr check` gains `--write-artifact <path>`; `ripr explain` and
`ripr context` gain `--from <path>`. Both directions are explicit user
intent. There is no implicit cross-invocation cache and no background
write.

Python integer-dunder truthiness credit (RIPR-SPEC-0238 rule 29) depends on a
fresh physical source audit beyond the v1 diff/config identity. Artifacts may
retain that recorded finding, but `explain/context --from` refuses it with
`check_artifact_unusable` and directs live analysis without `--from`. This
producer-specific refusal leaves other artifact findings and identity checks
unchanged; it does not claim to extend v1 identity to the whole workspace.

`--write-artifact` records a diff-scoped findings run. It fails closed
with a named limitation when combined with `--gap-ledger`, a repo-scoped
format, or managed `[perl] producer` packet generation without an explicit
`--perl-facts` packet (the generated packet is produced inside the
analysis run, after the CLI-level input is captured, so it cannot join the
recorded identity; resolving it at reuse time would re-run the producer
and defeat reuse). An explicit `--perl-facts <path>` packet is recorded
(path plus content hash) and remains supported. A failed artifact write
fails the command: the user explicitly requested the artifact.

If the producer outcome is `unsupported_input`, `check` exits `2` after
rendering its ordinary incomplete report but neither creates nor replaces
the reusable artifact. Report navigation retains the original input route,
not `--from` the unwritten destination. This uses the existing outcome exit
contract; valid and advisory `partial_with_limitations` writes and reuse are
unchanged. The v1 schema has no outcome field, so earlier artifacts written
from unsupported input cannot be identified retrospectively; regenerate
such artifacts from a supported input. Other identity checks stay unchanged.

`--diff -` (stdin) is not supported with `--write-artifact`: the consumed
stdin bytes are not retained as a re-resolvable artifact input. The CLI
refuses this combination before analysis or any artifact write, whether
an unrelated literal `-` file is absent, empty, or contains another patch.
An existing destination artifact stays byte-identical. Save stdin to a
named diff file and pass `--diff <path> --write-artifact <artifact>` to
create a reusable result. Ordinary `--diff -` analysis remains supported;
an explicit path such as `./-` remains a named-file input.

For reuse, `explain` and `context` also refuse `--from` with the exact
`--diff -` sentinel: it cannot assert the identity of a recorded diff file.
Use the named diff path when creating and reusing the artifact. Earlier v1
artifacts that incorrectly bound stdin findings to a literal `-` file do
not record that provenance and cannot be distinguished from legitimate
named-file artifacts; regenerate them from a named diff file. The v1
schema and other reuse identity checks are unchanged.

A `--worktree` producing run is supported: its diff source is recorded as
`worktree` (the requested base, or none for dynamic default-base
resolution), and reuse re-resolves the base-to-live-working-tree diff
through git and re-hashes it. Worktree drift between write and reuse
changes the diff bytes and fails closed on `diff_bytes_hash`.

### `CheckArtifactV2` envelope, full-fidelity findings

The artifact is a schema-versioned JSON envelope
(`schema_version = "ripr-check-artifact-v2"`) with `tool`, `analyzer_version`,
an `identity` block, and the complete `Finding` set — serde derives on the
domain probe types, including the uncapped related-tests list and the
probe owner. The existing `check --json` render is unchanged.

Writes are atomic: a uniquely named temp file in the destination directory
(same filesystem, so the rename is atomic), flushed and fsynced before the
rename, and unlinked on any failure. A repeated `--write-artifact` to the
same path replaces it via rename (last writer wins); concurrent writers
use distinct temp names (pid + clock + process-local sequence) so one
writer's failure cannot tear another's artifact.

Version 2 records the post-policy `owner_opt_outs` entries alongside the findings.
Replay reads the saved decision for the selected finding. Regenerate v1
artifacts because they cannot distinguish a withheld finding from a live one.

The original envelope stayed at `ripr-check-artifact-v1` for the `worktree` diff
source: adding an enum variant is additive — artifacts written before the
variant existed still parse under v1, and an older binary reading a new
`worktree` artifact fails closed on serde's unknown-variant error instead
of misreading it.

A `worktree` recording with no explicit base re-resolves the default base
at load time; if the default base advanced between write and reuse the
diff bytes differ and reuse fails closed on `diff_bytes_hash` — the same
accepted hazard as a `base_head` recording with dynamic default-base
resolution.

`--from` load follows the receipt read-path precedent: parse, validate
structure and `schema_version`, fail closed with a named error on any
deviation (missing or unreadable file, invalid JSON, missing or
unsupported `schema_version`, unknown or missing fields, wrong `tool`).

### Identity gate, fail closed

The artifact embeds an input identity computed at check time:

- `diff_source` — `diff_file` (canonicalized `--diff` path), `base_head`
  (requested base plus `HEAD`), or `worktree` (requested base for the
  base-to-live-working-tree diff), plus `diff_bytes_hash`, the hash of the
  exact diff bytes the analysis consumed;
- `root` (canonicalized), `mode` (resolved analysis effort profile), and
  `enabled_languages` (resolved, sorted, including the explicit
  `--perl-facts` opt-in);
- `uncompiled_configured_languages` — languages the binary was built
  without that an inherited `ripr.toml` lists, or that project detection
  finds under a `ripr.toml` without a language list (#17502) (sorted;
  omitted when empty).
  The run discloses their changed files as a `language_adapter_unavailable`
  limitation, so two configs with the same `enabled_languages` but different
  omitted sets must not share an artifact (#16130);
- `analysis_options` — the complete `CheckInput` option surface that flows
  into `analysis_options_from_input_and_config` and is not already
  recorded elsewhere: today `include_unchanged_tests` and
  `perl_facts_path` with the packet's content hash (the Perl adapter reads
  findings-changing facts from that file). The extraction destructures
  `AnalysisOptions` without a `..` rest pattern, so a future analysis
  input option fails compilation until it is explicitly classified;
- `config_identity_version` and `config_identity_hash` — a closed,
  versioned allowlist contract over `ripr.toml`: the finding-affecting
  fields (`oracles.*`, `overrides.oracles`, production-like targets and test harnesses,
  Rust generated patterns and `handwritten_files`,
  `typescript.resolve_tsconfig_paths`, `perl.*`),
  canonically serialized with defaults materialized, sorted, and hashed.
  The classifier (`RiprConfig::check_artifact_identity_fields`)
  destructures every config struct without a `..` rest pattern, so an
  unclassified new field fails compilation; a unit test pins the role of
  every field. Any PR that adds a finding-affecting config field must
  classify it and bump `config_identity_version` in the same PR.
  The `perl.executable` field preserves the case of the configured spelling.
  It treats backslashes as separators on Windows and as filename characters on Unix.
  Render-only knobs (severity display, `reports.max_related_tests`),
  LSP-only fields, fields not consumed by the diff-check pipeline
  (`profiles.bun_ub`, `suppressions.path`), and loader container metadata
  are excluded; fields already recorded elsewhere in the identity
  (`analysis.mode`, `analysis.include_unchanged_tests`,
  `analysis.base_ref` (via the diff source base), `languages.enabled`)
  are marked as captured, not hashed twice;
- `analyzer_version` and the envelope `schema_version`. The writer records the
  package version and clean commit, or a source digest for dirty or commit-less
  builds. Without a digest these builds use a process-specific identity.
  The identity also binds the writer's compiled language features and the
  availability reported by the linked `ripr-contract`. A change to either or
  an older artifact missing the linked component requires a fresh check.

The CLI has no diagnostic-profile surface today (that concept is LSP-only,
`lsp/input_identity.rs`); `mode` is the analysis-effort profile the CLI
identity records. If a CLI diagnostic profile lands, it must join the
identity under an envelope schema-version bump.

`explain --from` / `context --from` do not require re-supplying scope
flags: the recorded diff source is re-resolved and re-hashed (a recorded
`--diff` path is re-read; a recorded base/head pair or base-to-worktree
diff is re-resolved through git), and the root, mode, languages, analysis
options, config identity, and analyzer version are recomputed from the
invocation's working directory and config files. Scope flags passed alongside `--from`
(`--diff`, `--base`) are assertions verified against the recording, never
overrides. `explain` and `context` also accept `--mode` and
`--no-unchanged-tests`: both feed the identity recomputation (and the
fresh analysis when `--from` is absent), so an artifact recorded with a
non-default mode or with unchanged tests excluded is consumable when the
same value resolves on the reuse side (flag or `ripr.toml`) — a mismatch
is a typed error naming `mode` or
`analysis_options.include_unchanged_tests`. On any mismatch — or when the
recorded diff source no longer exists or cannot be re-resolved — the
command fails with a typed error naming every mismatched identity field.
There is no silent fallback to recompute and no "close enough" matching.

The identity gate commits to the diff bytes, config, and option surface —
not to full repository content. A source or test file edited between the
write and the reuse does not trip the gate. This is an accepted,
documented limitation: the artifact is an explicit, local, disposable
derivative under user control, and the gate exists to prevent reusing an
artifact across *invocation* changes (different diff, mode, languages, or
analysis-relevant config), not to fingerprint the repository.

### Finding selection and replay output

`--from` selects a recorded finding with the same selector as fresh analysis.
For an ordinary finding, the same render options produce the same finding
body. When the producer withheld a finding because its owner carries
`#[mutants::skip]`, human replay prints only the withholding statement with
the owner and `owner_mutants_skip`. Fresh human explain also prints the
finding body. Fresh and replayed agent explain both emit the owner stop
with empty repair fields (#14133).

Navigation records the source of the finding. The sibling commands
`explain` prints and the context packet's
`witness.explain_command` replay the source that produced the finding,
`--diff`/`--base` on a fresh run and `--from <artifact>` on a reused one
(#3952). An explicit mode remains in the sibling command even when it is
`draft`: omitting `--mode draft` over a repository `mode = "ready"` would
reload Ready and refuse the Draft artifact (#7873). Unoverridden Draft
retains its existing omission. Render-time knobs
(`--max-related-tests`, severity display, output format) are not part of
the identity and are honored fresh at render time — including
`--max-related-tests` beyond the `check --json` render cap, because the
artifact stores the uncapped related-tests list.

## Required Evidence

- `CheckArtifactV2` envelope and atomic write in
  `crates/ripr/src/app/check_artifact.rs`.
- Serde round-trip derives on the domain probe types in
  `crates/ripr-contract/src/domain/probe.rs`, `classification.rs`, `language.rs`.
- Closed config-identity allowlist in `crates/ripr/src/config/model.rs`
  with the hash in `crates/ripr/src/config.rs`; the field-enumeration
  contract test in `crates/ripr/src/config/tests.rs`.
- CLI wiring in `crates/ripr/src/cli/commands.rs` (`--write-artifact`,
  `--from`, fail-closed run-shape rejections) and help text in
  `crates/ripr/src/cli/help/core.rs`.
- Unit tests in `crates/ripr/src/app/check_artifact/tests.rs` and
  end-to-end CLI tests in `crates/ripr/tests/cli_smoke.rs` (Test Mapping).

## Non-Goals

- The per-file fact cache (#1912 / #1967) — in-process, orthogonal layer.
- LSP warm refresh (#1908) — the LSP has its own input-identity model.
- Any change to the `check --json` output contract.
- Content-addressed automatic caching or cache eviction policy.
- Managed `[perl] producer` packet generation as an artifact input: the
  generated packet cannot join the recorded identity (it is produced
  inside the analysis run) and resolving it at reuse time would re-run
  the producer, defeating reuse; the combination fails closed with a
  named limitation. An explicit `--perl-facts <path>` packet is fully
  supported.
- Full-repository content fingerprinting in the identity gate (see the
  documented limitation above).
- Sharing artifacts between machines or committing them; the artifact is
  a local, disposable derivative and must never feed a support-tier row,
  gate, badge, or proof route.

## Acceptance Examples

### Unsupported input preserves destinations and the incomplete report

```text
Given nonempty garbage, a truncated declared hunk, or mixed valid/malformed input,
when `ripr check --diff bad.patch --json --write-artifact a.json` runs,
then it exits 2 with the same incomplete report and direct-input navigation
as the invocation without --write-artifact, retaining advisory findings.
It does not create a.json or its absent parent, or replace existing bytes.
`context --from` an absent destination refuses with check_artifact_unusable.
An existing valid artifact stays reusable with its original context bytes.
Valid and advisory partial input still write v1 artifacts and permit reuse.
```

### Stdin artifact capture refuses before analysis or replacement

```text
Given stdin contains a changed Python or JavaScript diff,
when `ripr check --diff - --write-artifact a.json` runs,
then it exits 2 with a named-file recovery instruction and no analysis output,
and it neither creates nor changes a.json, regardless of a literal '-' file.
Saving those stdin bytes to d.patch and using `--diff d.patch` succeeds,
and ordinary `ripr check --diff -` still analyzes those same bytes.
When `explain` or `context` uses `--from a.json --diff -`,
then it refuses the stdin assertion rather than resolving a literal '-' file.
```

### Write then reuse without scope flags

```text
Given `ripr check --diff X --write-artifact a.json` succeeded,
when `ripr explain --from a.json probe:<id>` runs with no scope flags,
then it re-reads and re-hashes the recorded diff file,
and renders the ordinary finding body as fresh `ripr explain --diff X probe:<id>`
would, with navigation back to a.json. For a recorded owner opt-out, human
replay prints only the withholding statement. Neither path re-runs analysis.
```

### Identity mismatch fails closed naming the field

```text
Given the artifact above,
when the recorded diff file changes on disk,
then `ripr explain --from a.json probe:<id>` fails closed with
"cannot be reused: identity mismatch on diff_bytes_hash",
and never silently recomputes.
```

### Scope flags alongside --from are assertions

```text
Given the artifact above recorded `--diff X`,
when `ripr explain --from a.json --diff Y probe:<id>` runs,
then it fails closed naming diff_source,
and `ripr explain --from a.json --diff X probe:<id>` succeeds.
```

### Worktree write then reuse fails closed on drift

```text
Given `ripr check --worktree --base HEAD --write-artifact a.json` succeeded,
when `ripr explain --from a.json probe:<id>` runs with the worktree unchanged,
then it re-resolves and re-hashes the base-to-worktree diff and renders the
recorded finding,
and when a tracked file is edited between write and reuse,
then it fails closed with "cannot be reused: identity mismatch on diff_bytes_hash".
```

### Render knobs are honored fresh

```text
Given an artifact whose finding has 12 related tests,
when `ripr context --from a.json --at probe:<id> --max-related-tests 12`
runs,
then the packet lists all 12 related tests,
even though the `check --json` render caps related tests at 8.
```

## Test Mapping

- `crates/ripr/src/config/perl_executable_tests.rs::perl_executable_identity_uses_native_separators`
  checks Unix literal backslashes, Windows separator equivalence, and case preservation in the config hash.

- `crates/ripr/tests/cli_smoke/unsupported_artifact.rs::unsupported_artifact_preserves_destinations_and_incomplete_report`
  — unsupported-input report parity, new and sentinel destinations, absent
  parent preservation, and downstream refusal of the absent artifact.
- `crates/ripr/tests/cli_smoke/unsupported_artifact.rs::unsupported_artifact_preserves_valid_artifact_and_its_context`
  — valid write/reuse and byte-identical preservation after a refused replacement.
- `crates/ripr/tests/cli_smoke/unsupported_artifact.rs::unsupported_artifact_keeps_advisory_partial_write_and_reuse`
  — incomplete advisory input remains writable and reusable.

- `crates/ripr/tests/cli_smoke/check_artifact_stdin.rs::python_stdin_artifact_refusal_preserves_named_recovery`
  and `javascript_stdin_artifact_refusal_preserves_named_recovery` — real
  CLI admission refusal before analysis and artifact replacement, ordinary
  stdin parity, nonempty named-file recovery, and explicit literal-dash
  file support; both reuse commands reject stdin assertions and accept
  the recorded named-file assertion.
- `crates/ripr/src/app/check_artifact/tests.rs::artifact_round_trip_preserves_full_fidelity_findings`
  — loaded findings equal the computed set exactly, including the fields
  the lossy JSON projection drops.
- `crates/ripr/src/app/check_artifact/tests.rs::explain_from_artifact_preserves_detail_and_source_navigation`
  checks that the explanation retains detail and navigation.
- `crates/ripr/src/app/check_artifact/tests.rs::context_from_artifact_is_byte_identical_to_fresh_context`
  compares the context output byte for byte.
- `crates/ripr/src/app/check_artifact/tests.rs::context_from_artifact_honors_max_related_tests_beyond_json_render_cap`
  — uncapped related tests round-trip; render knob honored fresh.
- `crates/ripr/src/app/check_artifact/tests.rs::load_fails_closed_on_mode_mismatch`,
  `load_fails_closed_on_root_mismatch`,
  `load_fails_closed_on_include_unchanged_tests_mismatch`,
  `load_fails_closed_on_diff_bytes_change`,
  `load_fails_closed_when_recorded_diff_source_is_missing`,
  `load_fails_closed_on_config_identity_mismatch`,
  `load_fails_closed_on_analyzer_version_mismatch`,
  `load_fails_closed_on_enabled_languages_mismatch`,
  `load_fails_closed_when_uncompiled_inherited_languages_differ`,
  `load_fails_closed_on_wrong_schema_version_and_malformed_input` — every
  mismatch class fails closed with its named field.
- `crates/ripr/src/app/check_artifact/tests.rs::scope_flags_passed_alongside_from_are_assertions`
  — assertion semantics for `--diff` / `--base`.
- `crates/ripr/src/app/check_artifact/tests.rs::perl_facts_packet_content_is_part_of_the_identity`
  — the fact packet's content hash participates.
- `crates/ripr/src/app/check_artifact/tests.rs::worktree_diff_source_wire_form_is_documented_worktree`
  — the `worktree` variant serializes in the documented snake_case wire
  vocabulary.
- `crates/ripr/src/app/check_artifact/tests.rs::worktree_artifact_round_trip_reuses_recorded_findings`
  — a matching worktree reuses the recorded finding set exactly.
- `crates/ripr/src/app/check_artifact/tests.rs::worktree_artifact_fails_closed_when_worktree_drifts`
  — worktree drift between write and reuse fails closed naming
  `diff_bytes_hash`.
- `crates/ripr/src/app/check_artifact/tests.rs::worktree_artifact_scope_flags_alongside_from_are_assertions`
  — `--base` assertion semantics against a worktree recording; a `--diff`
  assertion fails closed naming `diff_source`.
- `crates/ripr/src/app/check_artifact/tests.rs::repeated_write_replaces_artifact_atomically`
  and `concurrent_writers_never_leave_a_torn_artifact` — atomic-write
  discipline.
- `crates/ripr/src/config/tests.rs::check_artifact_identity_fields_classify_every_config_field`
  — the closed field-enumeration contract.
- `crates/ripr/src/config/tests.rs::check_artifact_config_identity_hash_tracks_finding_affecting_fields_only`
  — finding-affecting changes invalidate; render-only changes do not.
- `crates/ripr/tests/cli_smoke.rs::check_write_artifact_then_explain_and_context_reuse_preserves_detail_and_source_navigation`
  — end-to-end three-step flow: finding detail matches fresh runs while
  navigation names the source identity used for each invocation (#2681).
- `crates/ripr/tests/cli_smoke.rs::explain_from_fails_closed_on_tampered_identity`
  and `check_write_artifact_rejects_unsupported_run_shapes` — CLI-level
  fail-closed paths.
- `crates/ripr/tests/cli_smoke.rs::explain_from_consumes_artifact_written_with_non_default_mode`
  — an artifact written with `--mode ready` is consumable with the same
  flag (byte-identical) and fails closed naming `mode` without it.
- `crates/ripr/tests/cli_smoke.rs::context_from_consumes_artifact_written_with_no_unchanged_tests`
  — an artifact written with `--no-unchanged-tests` is consumable with the
  same flag and fails closed naming
  `analysis_options.include_unchanged_tests` without it.
- `crates/ripr/tests/cli_smoke/artifact_mode_precedence.rs::context_artifact_navigation_preserves_mode_precedence`
  — literal mode precedence through artifact-backed navigation and actual
  nested-cwd replay, with a removed-mode refusal, default-mode omission,
  unrelated render-cap, unchanged-test and cache-relocation controls.
- `crates/ripr/tests/cli_smoke.rs::check_write_artifact_rejects_managed_perl_producer`
  — managed `[perl] producer` packet generation fails closed with the
  named limitation.
- `crates/ripr/tests/cli_smoke.rs::check_worktree_write_artifact_then_explain_reuse_and_drift_fails_closed`
  — end-to-end `--worktree --write-artifact` then `explain --from` reuse,
  matching and mismatched `--base` assertions, and the drift fail-closed
  path.

## Implementation Mapping

- `crates/ripr/src/app/check_artifact.rs` — envelope, atomic write,
  fail-closed load, identity build/verify, scope assertions.
- `crates/ripr/src/analysis/mod.rs` — `load_worktree_diff` re-export so the
  app layer can re-resolve a recorded `worktree` diff source.
- `crates/ripr/src/app/explain.rs` — `explain_finding_from_artifact`.
- `crates/ripr/src/app/context.rs` — `collect_context_from_artifact`.
- `crates/ripr/src/cli/commands.rs` — flag parsing, run-shape rejection,
  dispatch.
- `crates/ripr/src/cli/commands/check.rs` — stdin-artifact admission before
  analysis or writing.
- `crates/ripr/src/config/model.rs` + `crates/ripr/src/config.rs` —
  config-identity allowlist, version, and hash.
- `crates/ripr-contract/src/domain/probe.rs`, `classification.rs`, `language.rs` —
  serde derives enabling the full-fidelity `Finding` round-trip.

## Metrics

- Unit and integration tests listed above pass under `cargo test -p ripr`.
- `cargo xtask goldens check` remains clean: `check --json` output bytes
  are unchanged; the new flags add no output to existing flows.
- `cargo xtask check-static-language` clean: artifact and error strings
  use conservative static vocabulary only.
