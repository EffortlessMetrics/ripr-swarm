# RIPR-SPEC-0190: Versioned machine discovery via `ripr help --json`

Status: proposed

Owner: product / cli

Created: 2026-10-03

Linked issues:

- #4825 (command-discovery C4)
- #5066 (typed 0/2/3 exit contract on the machine document)
- #1770 (parent controller under #1613; this is the final chain slice)
- #1613 (progressive discovery theme)

Support-tier impact:

- None. This slice adds a help-only discovery route; it does not change what
  any command accepts or executes.
  [docs/status/SUPPORT_TIERS.md](../status/SUPPORT_TIERS.md)

Policy impact:

- None. No new process, network, or file-policy surface. The document is a
  pure projection of the three static catalog tables (RIPR-SPEC-0184/0187/
  0189), validated in tests; `help --json` emits one stdout line and is held
  byte-identical against the repository tree by an integration test.

## Problem

The C1 command catalog (RIPR-SPEC-0184), the C2 metadata table
(RIPR-SPEC-0187), and the C3 workflow catalog (RIPR-SPEC-0189) give a human
reader bounded, reviewed discovery surfaces. A machine consumer — an editor
plugin, an agent harness, a docs generator — has no equivalent: it must
scrape human help text, which is explicitly outside every identity surface
and free to change wording at any time. Without a versioned machine route,
each consumer invents its own parse of unstable text, and nothing enforces
that the discovery data is complete, deterministic, or honest about its
non-claims.

## Behavior

`crates/ripr/src/cli/help_json.rs` projects the three accepted typed
authorities into one strict JSON document on `ripr help --json`. The
document carries:

- `schema_version` (integer, currently `5`; bumped on any material DTO shape
  change once per landed change, not per iteration within one PR (a version
  no release has shipped is still open to shape edits), pinned by tests, and registered in `docs/OUTPUT_SCHEMA.md`),
  `product_version`, and `catalog_contract_version`;
- `commands`: one row per C1 catalog entry joined to its C2 metadata row on
  the catalog identity — id, path, class, discovery posture, replacement or
  retirement relation (canonical, `alias_of` with its canonical target, or
  `retired` with an optional replacement), aliases, summary, task label,
  sorted workflow IDs for required and optional steps that use the command, operation, cost, all six side-effect flags, primary inputs,
  output roles, state target, `accepts_json_flag` (the exact spelling that prints JSON on stdout, or null), `writes_json_artifacts` (the command writes JSON artifact files, independent of any flag and not exclusive of `accepts_json_flag`), a `flags` inventory parsed from the help body (name, `takes_value`, closed `values`, `required` (named outside `[...]` and outside a `(A|B)` choice in every usage form of that command), `repeatable`, `env`) with `flags_scope` (`own_help_body`; `leaf_section` for one subcommand of a shared-body family (`reports`, `policy`, `baseline`, `pr-comments`, `assistant-loop`), whose flags are only its own usage line and options section (#14314), and for each gate invocation, whose section may reference shared option definitions (bare `gate` with flags selects evaluate); `shared_help_body` where one body documents several subcommands and no per-leaf section is mapped; `no_help_body` where the command has none, so empty `flags` is not evidence of no flags), example, next routes, stop
  states, a typed `exit` object (closed `kind` plus the implemented 0/2/3
  codes, and stdout-on-refusal disclosure where a command can exit 3),
  limitations, and the not-applicable reason;
- `workflows`: one row per C3 workflow entry — identity, aliases, command
  tag, purpose, applicability, prerequisites, first command, required and
  optional steps (each projecting its command's governed side effects from
  the C2 row), result families with a tagged `next` route (`command`,
  `stop`, or `limitation`), artifacts, recovery routes, stop conditions,
  advanced alternatives, and limitations;
- `catalog_digest`: a sha256 hex digest over the scoped catalog surface —
  the sorted command rows, the sorted workflow rows, and the catalog
  contract version — never over the product version, schema version,
  document copy, rendered whitespace, human help constants, or the binary
  path; a package release therefore remints `product_version` without
  moving the catalog digest;
- `limitations` and `non_claims`: explicit identity-surface and boundary
  statements a consumer can render without inferring them.

Authority:

1. Cross-root identity: two different equivalent workspace roots produce
   byte-identical documents; no absolute path, PID, timestamp, or
   environment observation may appear in the bytes.
2. Presentation invariance: TTY detection, color settings, terminal width,
   locale, and verbosity flags cannot move the document. The grammar is
   strict — `ripr help --json` accepts exactly one flag, so `help --json
   --quiet` and every other extra-argument shape is a usage error, not a
   silently re-shaped document. The global `--verbose`/`-v` extraction
   cannot bypass this: combined with the machine route, in either position,
   it fails closed with the same usage error instead of emitting a document
   plus a stderr diagnostic.
3. Order independence: commands sort by identity key, workflows sort by
   identity key, and every embedded string list sorts its entries, so
   reordering rows in any source table normalizes to the same bytes and the
   same digest.
4. Fail-closed identity and joins: any catalog, metadata, or workflow
   violation, a duplicate identity, a missing metadata projection, or a
   zero-row command/workflow surface fails before any document bytes exist;
   stdout can never carry a plausible partial document.
5. Workflow references resolve exactly: every step command and result-family
   producer names a registered command row, and every routed command target
   is a registered public/compatibility command.
6. Row isolation for command edits: a single metadata-field change remints
   the digest and changes exactly the one projected row, leaving every
   other command row byte-identical.
7. Row isolation for workflow edits: a single workflow transition change
   remints the digest and changes exactly the one projected workflow row.
8. Human help wording is outside the identity surface: renderer headers and
   help-screen copy never enter the document or the digest.
9. Step side effects are projected from the supplied C2 metadata row of the
   step's command for the flags a workflow does not mirror, and from the
   workflow step row itself for the three narrowable flags the C3 mirror
   validator cross-checks; flags are never silently projected as false, and
   a synthetic document can never disagree with itself about one command.
10. The document is advisory discovery data. It does not execute commands or
    workflows, does not run analysis, compilation, tests, or mutation, does
    not spawn child processes or open the network, does not read git state
    or caches, and does not write product artifacts or mutate the workspace;
    an integration test snapshots the repository tree before and after and
    requires byte identity.
11. Completeness is enforced: a document with an empty `commands` or
    `workflows` section fails closed, so a partial catalog cannot present
    itself as the complete discovery surface.
12. Schema, documentation, and producer agree: the schema version constant,
    the `docs/OUTPUT_SCHEMA.md` registry row, and the emitted document carry
    the same version bytes, and the version is pinned by unit tests.
13. Typed exit contract: every command row carries a closed `exit` object
    whose numeric codes are the implemented `CommandError` mapping
    (`docs/EXIT_CODES.md`). Orchestrator-branching rows are pinned:
    `check` findings including `exposed` complete with 0; `gate evaluate`
    maps `config_error` to 2 and `blocked` to 3; `agent verify` refuses
    with 3 and empty stdout; `agent card` / `agent stub` / `agent packet`
    refuse with 3 and json-optional stdout (typed refusal document on stdout
    under `--json`, prose on stderr); `agent
    verify-execute` refuses with 3 and a stdout document; `agent repair`
    refuses with 3 and json-optional stdout; `receipt check` orphan or gap
    mismatch is 2, not 3; `doctor` completed-with-findings is 3 under the
    `doctor_findings` kind while its usage/operational failures stay 2
    (#5102). A metadata row that contradicts that mapping is a
    catalog integrity failure. `stop_states` remains free-text and is not
    the exit authority. The document does not prove a given invocation's
    status.

The startup error reporter preserves that numeric mapping when stderr is
unwritable: a previously rendered JSON refusal remains intact with exit `2`
or `3`. Panic diagnostics are also best effort, retaining the internal-error
exit `2` without recursive abort. This does not guarantee report production
when an earlier analysis-stage diagnostic fails.
The `agent card` and `agent stub` JSON refusal writers likewise retain
exit `3` after reaching their named decision, even when the stderr reader has
closed. Under `--json` the refusal document goes to stdout and the prose to
stderr; without `--json` stdout stays empty.

`help --json` serializes existing catalog authority only. It never parses
human help, executes commands, inspects a repository, or strengthens any
command or workflow claim.

## Required Evidence

Limits of the evidence: `accepts_json_flag` is checked against each own-body
help row (shared-body rows and the rows for `help`, `context` and
`calibrate cargo-mutants` are exempt and rest on the metadata table, which
was derived by probing the prior binary). For `outcome --format`, a CLI
test compares the catalog values with the help usage and exercises each
spelling through argument parsing. `writes_json_artifacts` has no
independent runtime oracle; it is a hand-maintained metadata fact.

- Production document integrity is empty of violations and the document is
  valid JSON with `schema_version` 5, non-empty `commands` and `workflows`,
  and a 64-hex-character sha256 digest.
- Determinism fixtures: reversing the source table order normalizes to the
  same digest; the rendered bytes are stable across builds of the same
  catalog.
- Contradiction fixtures reject, one at a time: a duplicate command
  identity, a zero-command surface, a zero-workflow surface, and a metadata
  row loss.
- Row-isolation fixtures: a single metadata-field edit changes exactly one
  command row and the digest; a single workflow transition edit changes
  exactly one workflow row and the digest.
- Digest-scope fixture: a product-version or document-copy-only change
  remints neither the catalog nor its digest.
- Relation fixture: the compatibility spelling `start-here` projects its
  `alias_of` relation naming `first-pr` and its compatibility discovery
  posture.
- Supplied-table fixture: an unmirrored side-effect flag changed in a
  supplied metadata table projects identically onto the command row and
  every workflow step of that command.
- Human-wording fixture: known human help headers and copy strings are
  absent from the document.
- Classification fixture: compatibility and advanced classes both project,
  and every source alias list projects exactly in sorted order.
- An isolated-repository integration run proves: byte-identical documents
  across two distinct roots, byte-identical documents across
  color/width/locale environment cases, empty stderr, a host-path-free
  document, a usage error for `help --json --quiet`, the versioned shape,
  and byte-identical tree state across all runs.
- Exit-contract fixtures: every command row carries a typed `exit` object
  whose `completed` code is 0; `check`, `gate evaluate`, `agent verify`,
  `agent verify-execute`, `agent repair`, and `receipt check` project the
  implemented mapping; a metadata row that assigns the wrong contract (gate
  evaluate as completed-or-failed, check without advisory findings, verify
  claiming a stdout document, receipt check claiming a decision exit, or
  `help` claiming gate-evaluate exits) is a catalog integrity failure.

## Non-Goals

- No command execution API, shell plan, or query engine over the catalog.
- No change to the default help screen, `help --all`, `help workflow`, or
  any golden output. Human help screens naming the exit contract remain
  #5065.
- No new command, workflow, analyzer, durable-attempt, release, publication,
  credential, or repository-setting change.
- No consumption surface is added beyond this document; agent/editor
  consumers land in their own claims.

## Acceptance Examples

1. `ripr help --json` prints one JSON line carrying `schema_version` 5,
   every catalog command row, every workflow row, and the catalog digest;
   stderr is empty and the workspace is untouched. The `cmd:check` row's
   `exit` object names findings including `exposed` and
   `partial_with_limitations` as completed (0), and `unsupported_input` as
   could-not-complete (2); the
   `cmd:gate.evaluate` row names `config_error` 2 and `blocked` 3; the
   `cmd:agent.verify` row names decision-or-refusal 3 with
   `stdout_on_refusal: empty`.
2. `ripr help --json extra`, `ripr help --json --quiet`, and `ripr help
   --json --all` exit nonzero with the same usage line.
3. The same binary run in two different fresh git repositories produces
   byte-identical stdout.
4. Removing every workflow row from the source table fails the help --json
   zero-row gate before any bytes reach stdout; removing one row fails the
   C3 governed-denominator check (RIPR-SPEC-0189), which owns the workflow
   identity surface — this slice adds no second identity authority.

## Test Mapping

- `crates/ripr/tests/cli_smoke/closed_stderr.rs` pins unknown card, unknown
  stub and resolved async-owner stub JSON refusals with a preclosed stderr
  pipe, plus ready-stub, operational-failure and human-refusal controls,
  and (Linux) a full stdout on `--version` and `help` keeping exit `2` with a
  named write failure instead of an internal-error report (#15369).
- `crates/ripr/src/cli/help_json.rs` unit tests cover production document
  validity, byte stability and explicit ordering, source-reorder
  normalization, duplicate-identity and zero-row fail-closed behavior,
  workflow reference resolution, command row isolation, workflow row
  isolation, human-wording exclusion, classification/alias projection,
  compatibility relation projection, digest scope, supplied-table step
  effect consistency, and the typed exit-contract projection against the
  implemented 0/2/3 mapping.
- `crates/ripr/src/cli/command_metadata.rs` unit tests reject a metadata row
  whose `exit` field contradicts the implemented mapping.
- `crates/ripr/src/cli/command.rs` unit tests pin the strict `help --json`
  parser grammar, including the usage-error family for extra arguments and
  the precedence of the `--json` intercept over the `help <command>`
  rewrite.
- `crates/ripr/tests/cli_smoke.rs` proves cross-root determinism,
  environment invariance, the versioned shape, the strict-grammar rejection
  (including the global verbosity flag in both positions), host-path
  freedom, and byte-identical repository state against the built binary.
- `crates/ripr/src/cli/mod.rs` rejects the global verbosity flag combined
  with the machine route before the verbose extraction can bypass the
  strict grammar.

## Implementation Mapping

| Surface | Responsibility |
| --- | --- |
| `crates/ripr/src/cli/commands_context.rs` | stdout JSON refusal writer (best-effort stderr prose) shared by card and stub |
| `crates/ripr/src/cli/commands/agent_card.rs` | typed card refusal reporting before returning its decision |
| `crates/ripr/src/cli/commands/agent_stub.rs` | selector and resolved-stub refusal reporting before returning its decision |
| `crates/ripr/src/cli/help_json.rs` | versioned DTO, catalog projection, digest, fail-closed document validation, render/print entry points, tests |
| `crates/ripr/src/cli/command.rs` | `CliCommand::HelpJson` variant and the strict `help --json` parser route |
| `crates/ripr/src/cli/execute.rs` | dispatch of `HelpJson` to the document printer |
| `crates/ripr/src/cli/mod.rs` | rejection of the global verbosity flag combined with the machine route; 0/2/3 exit constants |
| `crates/ripr/src/cli/command_catalog.rs` | `CATALOG_CONTRACT_VERSION` constant naming the catalog contract generation |
| `crates/ripr/src/cli/command_metadata.rs` | `as_str()` projections of the cost/operation enums consumed by the DTO; typed `CommandExitContract` field and mapping validator |
| `crates/ripr/src/cli/commands/gate.rs` | `gate evaluate` status-to-`CommandError` mapping consumed by the exit object |
| `crates/ripr/src/cli/workflow_catalog.rs` | unchanged C3 table consumed by the projection (RIPR-SPEC-0189) |

## Metrics

- `help_json_schema_version`
- `help_json_command_rows`
- `help_json_workflow_rows`
- `help_json_document_violations`
