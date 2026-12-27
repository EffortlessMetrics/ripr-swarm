# RIPR-SPEC-0295: Doctor suppresses the PATH-mismatch warning for Cargo build outputs

Status: proposed

Owner: product / output

Created: 2026-10-21

Linked proposal:

- None yet

Linked ADRs:

- None yet

Linked plan:

- None yet

Linked issues:

- #9097 (PATH-mismatch warning fires for every contributor running a Cargo-built binary)
- #14539 (recognize Cargo 1.100 profile markers after the compiler upgrade)
- #18877 (a FIFO at a launch config path hangs the doctor)

Linked PRs:

- None yet

Support-tier impact:

- No tier change. `docs/status/SUPPORT_TIERS.md` remains unchanged; this
  narrows one advisory doctor warning and adds no language support,
  platform, or packaging claim.

Policy impact:

- Register this spec in `policy/doc-artifacts.toml`.
- No new dependencies, crates, binaries, workflow permissions, or
  network/process surfaces.

## Problem

Running a Cargo-built binary (`target/debug/ripr.exe doctor`) with an
installed `ripr` on PATH printed the PATH-mismatch warning on every run:

```text
- warning: `ripr` on PATH is <cargo-home>/bin/ripr.exe, not the running binary .../target/debug/ripr.exe; this report describes the running binary, and unless that PATH entry is a shim that launches it, commands that run `ripr` get a different binary
```

For contributors, the running binary being a build output is the normal,
intended state. The warning trains them to ignore doctor warnings.
`crates/ripr/src/output/doctor_binary.rs` fired the mismatch warning when
the canonical running binary differs from the PATH `ripr`; the same
function already computed `executable_is_cargo_build_output` (deps/ +
.fingerprint/ ancestry) for identity reporting, but did not use it to gate
the warning.

## Behavior

- When the running binary is a Cargo build output
  (`executable_is_cargo_build_output`, computed once in
  `evaluate_binary_identity` and reused for the JSON identity field),
  doctor does not emit the "`ripr` on PATH is ..., not the running
  binary" warning. Identity fields and JSON remain truthful about both
  paths: `executable`, `path_ripr`, and
  `path_ripr_is_running_executable` are unchanged.
- When the running binary is an installed binary that differs from PATH,
  the warning still prints (negative control:
  `different_installed_ripr_on_path_warns_without_build_output_claim`).
- The separate "PATH `ripr` is Cargo build output" warning is unchanged;
  a workspace build first on PATH is still named.
- No schema or exit-code change; doctor warnings remain advisory.
- Cargo source-build detection accepts either the legacy `deps/` plus
  `.fingerprint/` directories, or Cargo 1.100's `build/` directory plus regular
  `.cargo-artifact-lock` and `.cargo-build-lock` files beside the executable.
  All markers in the selected layout are required, including their file types.
  This is an advisory heuristic; a custom separate Cargo build directory can
  omit these markers, and the heuristic does not prove build provenance.
- #10347: when no `ripr` is on PATH and a project config (`.mcp.json`,
  `.vscode/mcp.json`, `.cursor/mcp.json`) launches it with the bare
  `"command": "ripr"` (or `ripr.exe`) in a server definition (`mcpServers` for
  `.mcp.json` and Cursor, `servers` for VS Code), doctor adds one advisory warning to `binary.warnings`
  for a local command (no URL and an omitted or `stdio` transport). Each server
  definition is evaluated separately, so a remote entry beside a by-name stdio
  entry still leaves that file dependent on PATH. Doctor prints the warning as a `~` line on the default screen (verbose keeps it, and
  repeats it in the binary section). With `ripr` on PATH, no such config, a path-qualified
  command, or malformed JSON, it stays quiet. The exit status is unchanged.
- #18877: a launch config is read only from a regular file, through the
  bounded repository-artifact reader. A FIFO, device, directory, or other
  non-regular file at a config path is refused and counts as no dependent,
  so the doctor returns instead of blocking on a read that never completes.

## Required Evidence

- Red-then-green regression coverage in `crates/ripr/src/output/doctor_binary/tests.rs` tests:
  `cargo_build_output_running_binary_suppresses_path_mismatch_warning`
  failed before the gate (warning present with
  `executable_is_cargo_build_output: true`) and passes after, asserting
  truthful identity (`path_ripr_is_running_executable == Some(false)`)
  with empty warnings.
- The pre-existing negative control
  `different_installed_ripr_on_path_warns_without_build_output_claim`
  passes unchanged.
- `cargo_1_100_build_output_preserves_identity_and_warnings` requires the
  same source-build suppression and PATH-build warning with the native 1.100
  marker shape. `cargo_1_100_build_output_requires_all_profile_markers` rejects
  every missing marker and every marker with the wrong file type. Existing
  legacy-layout and plain installed-directory controls remain required.
- #18877: `a_fifo_at_a_launch_config_path_does_not_block_the_dependents_read`
  reads the launch configs on its own thread with a deadline, so the
  pre-fix blocking read fails the test with a named reason instead of
  stalling the suite, and the FIFO is not a dependent afterwards. The
  binary journey `fifo_mcp_configs_do_not_block_doctor` plants a FIFO at
  each of the three config paths, runs the built `ripr doctor` under a
  deadline, and requires the doctor to return without a panic.

## Required guards

- The suppression keys only off the running binary being a Cargo build
  output; identity reporting never claims the PATH binary is the running
  one when it is not.
- A genuinely different installed `ripr` on PATH must still warn.

## Acceptance Examples

- Accept: `evaluate_binary_identity` with a running executable under
  `target/<profile>/` (deps/ and .fingerprint/ present) and a different
  installed `ripr` on PATH yields `executable_is_cargo_build_output ==
  true`, `path_ripr_is_running_executable == Some(false)`, and no
  warnings.
- Accept: the same shape with a non-build-output running binary yields
  exactly the "not the running binary" warning.
- Reject: any schema, exit-code, or identity-field change; suppressing
  the warning for a non-Cargo running binary.

Tests for the #10347 behavior: `missing_path_ripr_with_launching_config_warns_advisory_only`,
`launching_config_with_ripr_on_path_stays_quiet`,
`missing_path_ripr_without_launching_config_stays_quiet`,
`only_server_definitions_count_as_launching_configs` (in `doctor_binary.rs`)
and `default_screen_warns_when_config_launches_ripr_missing_from_path` (in
`cli/commands/doctor.rs`).

## Metrics

No new metric; the behavior is pinned by the unit tests above.

## Test Mapping

`crates/ripr/src/output/doctor_binary/tests.rs` tests
`cargo_build_output_running_binary_suppresses_path_mismatch_warning` and
`different_installed_ripr_on_path_warns_without_build_output_claim`.

## Non-Goals

- No change to the "PATH `ripr` is Cargo build output" warning, PATH
  search order, or shim detection.
- No schema, JSON field, or exit-code change.

## Implementation Mapping

- `crates/ripr/src/output/doctor_binary.rs` — `evaluate_binary_identity`
  computes `executable_is_cargo_build_output` once, gates the
  PATH-mismatch warning on it, and reuses it for the identity field.
