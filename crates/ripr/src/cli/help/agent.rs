pub(super) const AGENT_HELP: &str = r#"Create a bounded repair transaction for a coding agent and inspect its evidence.

Usage: ripr agent <subcommand>

Primary workflow:
  repair    Run the before/edit/after repair transaction and its verification phase for one gap.
  status    Report existing agent-loop artifacts and the exact next command.

Advanced and compatibility workflows:
  start      Write a source-edit-free workflow manifest for one gap.
  brief      Rank the gaps in a working set so an agent starts at the strongest one.
  packet     Expand one visible gap into the existing agent gap packet JSON.
  card       Hand off one visible gap as the compact default repair card.
  stub       Write a compiling Rust test stub for one gap, ready to fill and run (Rust files only).
  verify     Compare before/after repo-exposure JSON for agent verification.
  verify-execute
             Run the one validated, bounded, read-only verify command that a packet names.
  receipt    Summarize one gap from agent verify JSON for review handoff.
  review-summary
             Join agent-loop artifacts into a compact review packet.

Repair path (start here):
  ripr repair [<item>]
  # edit one focused test
  ripr continue

The same transaction with explicit phases:
  ripr agent repair --seam-id ID --phase before
  # edit one focused test outside RIPR
  ripr agent repair --attempt ID --phase after

From a Rust `ripr check` finding, the `ripr agent stub --at FILE:LINE` command
the finding prints gives a ready-to-run test for that gap in one step. Stub
generation supports Rust files only; a Python or TypeScript path exits `3`.

`--seam-id` takes a repair ID from `ripr pilot --root .` or `ripr agent status`,
and `--phase before` also accepts a `ripr check` finding ID (`probe:...` or
`repo-probe:...`), a canonical gap ID, or a `file:line` location that names
one repair-eligible gap.

Run `ripr agent repair --help` for the primary repair workflow. Run
`ripr agent status --help` to inspect an interrupted or incomplete local loop.
The lower-level `start`, `brief`, `packet`, `verify`, `verify-execute`,
`receipt`, and `review-summary` help surfaces remain available for explicit
control, debugging, and compatibility.
"#;
pub(super) const AGENT_START_HELP: &str = r#"Start a source-edit-free workflow packet for one selected change.

Usage: ripr agent start [--root PATH] --seam-id ID [--out PATH] [--json]

Options:
  --root PATH      Workspace root. Defaults to the current directory, then
                   walks up to the enclosing workspace or package, or the git
                   top level; `--root .` pins this directory.
  --seam-id ID     Select one visible seam by ID.
  --out PATH       Workflow output directory (relative to --root; must stay
                   inside it). Defaults to target/ripr/workflow.
  --json           Emit one machine-readable JSON document instead of the
                   `Wrote <path>` / `Next: <cmd>` prose lines:
                     {"schema_version": "0.1", "workflow": {"workflow_manifest": <path>,
                      "commands_markdown": <path>, "agent_brief": <path>},
                      "next_command": <cmd or null>}
                   Field names match the workflow manifest `outputs` block.

The start command writes a source-edit-free workflow packet for one seam:
workflow.json, commands.md, and agent-brief.json. The packet contains artifact
paths and shared command templates for the before snapshot, packet, brief,
after snapshot, verify, and receipt steps. It remains advisory and static; it
does not call an LLM API, run mutation testing, generate tests, edit files,
change cache behavior, or touch LSP/MCP surfaces.

A refusal (for example, an unknown seam or an unsupported language) exits `3`
with the cause on stderr.
"#;
pub(super) const AGENT_BRIEF_HELP: &str = r#"Write a bounded brief for a coding agent over the current diff or change.

Usage: ripr agent brief [--root PATH]
                        (--diff PATH|--base REV|--files PATHS|--seam-id ID)
                        --json [--max-seams N] [--line-ranges] [--out PATH]

Options:
  --root PATH      Workspace root. Defaults to the current directory, then
                   walks up to the enclosing workspace or package, or the git
                   top level; `--root .` pins this directory.
  --diff PATH      Select a diff file and line-level working set. An existing
                   file typed relative to a member directory is bound to it.
                   The path must stay under --root; a diff outside it is
                   refused.
  --base REV       Derive the working set from a base revision.
  --files PATHS    Comma-separated repo-relative file paths; from a member
                   directory, existing files bind to that directory.
  --seam-id ID     Select one visible seam by ID.
  --json           Required until a human brief surface exists.
  --max-seams N    Requested seam cap. Defaults to 3 and cannot exceed 10.
  --line-ranges    JSON-only lossless grouped inclusive changed-line ranges.
                   Minifies output; requires --json. May grow for many files.
                   Does not truncate locations or change the seam cap.
  --out PATH       Write the brief to a file instead of stdout. Relative paths
                   resolve against --root, and missing directories are
                   created. A refusal writes no file.

When --files or --base produces a working set that matches no seams, the brief
falls back to all repo-actionable seams. This scope-widening is disclosed in
the warnings[] field of the JSON output — check warnings[] to confirm whether
you received a scoped result or a repo-wide fallback.

This parser is the agent-brief router's first implementation seam. The brief
router remains advisory and static; it does not run mutation testing, generate
tests, edit files, change cache behavior, or touch LSP/MCP surfaces.
"#;
pub(super) const AGENT_PACKET_HELP: &str = r#"Write a per-change handoff packet for a coding agent.

Usage: ripr agent packet [--root PATH] --seam-id ID --json [--out PATH]
       ripr agent packet [--root PATH] --gap-ledger PATH --gap-id ID --json
                         [--out PATH]

Options:
  --root PATH        Workspace root. Defaults to the current directory, then
                     walks up to the enclosing workspace or package, or the git
                     top level; `--root .` pins this directory.
  --seam-id ID       Select one visible seam by ID, or by any ID that
                     `ripr check` or `ripr pilot` prints.
  --gap-ledger PATH  Explicit gap decision ledger JSON, read as typed from
                     the current directory.
  --gap-id ID        Select a GapRecord by gap_id or canonical_gap_id.
  --json             Required until a human packet surface exists.
  --out PATH         Write the packet to a file instead of stdout. Relative
                     paths resolve against --root, and missing directories
                     are created. A refusal writes no file.

The packet command expands a seam selected by `ripr agent brief` into the
existing agent-seam-packets-json envelope with one packet. With `--gap-ledger`,
it renders one agent packet from an explicit agent-packet-eligible GapRecord
without rerunning analysis. It remains advisory and static; it does not run
mutation testing, generate tests, edit files, change cache behavior, or touch
LSP/MCP surfaces.

A refusal (for example, an unknown seam or gap) exits `3` with the cause on
stderr and, with `--json`, a refusal document on stdout (an
agent-seam-packets-json envelope with no findings and the cause in
`run_limitations`).
"#;
pub(super) const AGENT_CARD_HELP: &str = r#"Hand off one seam as the compact default repair card.

Usage: ripr agent card [--root PATH] --seam-id ID [--json]

Options:
  --root PATH      Workspace root. Defaults to the current directory, then
                   walks up to the enclosing workspace or package, or the git
                   top level; `--root .` pins this directory.
  --seam-id ID     Select one visible seam by ID, or by any ID that
                   `ripr check` or `ripr pilot` prints.
  --json           Emit the versioned repair_card.v1 JSON document. Without
                   this flag the same typed fields render as a short plain
                   brief; add the global `--verbose` for the full field list
                   (producer, subject, non-claim, detail routes).

The card command assembles the compact RepairCardV1 handoff for one seam: the
changed behavior, the exact blocker, the instruction state, the edit cage, the
done-when goals, and typed references to every omitted evidence family. The
complete canonical packet stays behind the card's explicit packet route
(`ripr agent packet --seam-id ID --json`), which remains the compatibility
path. It remains advisory and static; it does not run mutation testing,
generate tests, edit files, change cache behavior, or touch LSP/MCP surfaces.

Refusal contract: a deliberate named refusal — seam id not found,
policy-omitted seam, witness analysis unavailable, unnameable portable
workspace identity, or builder/budget refusal — exits `3`. Under `--json`
stdout carries one versioned `agent_card_refusal` envelope (`schema_version`
`0.1`) naming the typed `error.kind`, the asked-for `seam_id`, the verbatim
human prose, and one typed `remedy_route`, and stderr carries the prose
rendering; without `--json` stdout stays empty and stderr carries the prose
rendering only. Operational
failures (an unreadable config or a failed probe) stay exit `2` with human
prose only, like the sibling verify and repair commands.
"#;

pub(super) const AGENT_STUB_HELP: &str = r#"Write a compiling Rust test stub for one gap, ready to fill and run (Rust files only).

Usage: ripr agent stub [--root PATH]
                       (--seam-id ID | --at FILE:LINE [--kind FAMILY])
                       [--nearest] [--was CONDITION] [--write] [--json]

Options:
  --root PATH      Workspace root. Defaults to the current directory, then
                   walks up to the enclosing workspace or package, or the git
                   top level; `--root .` pins this directory.
  --seam-id ID     Select one visible seam by ID.
  --at FILE:LINE   Select the gap at this line, as in the command a
                   `ripr check` finding prints.
  --nearest        With --at: when no stubbable gap is at FILE:LINE, stub
                   the nearest one in the same function instead. Without it
                   that case is refused as `no_gap_at_line` (exit `3`),
                   naming the nearest gap, and nothing is written. The
                   commands `ripr check` prints never need it. It has no
                   effect with `--kind return_value`, which never
                   substitutes another line's gap.
  --kind FAMILY    With --at: the finding's probe family (`predicate`,
                   `return_value`, `error_path`, `match_arm`,
                   `call_deletion`, `field_construction`, `side_effect`).
                   Only seams of that kind are tried, so a line
                   holding several changes
                   stubs the one the finding reported; two separate seams of
                   that kind on one line are refused with their seam IDs.
                   `ripr check` prints it. Without it, --at considers only
                   the file's reported gaps; when existing tests already pin
                   the seam, the refusal says no gap ripr can stub is in
                   the function. Pass --kind FAMILY or --seam-id ID instead.
  --was CONDITION  The old condition a changed comparison replaced, such as
                   'value >= 10', so the inputs tell the two apart. Pass
                   `false` when the change added the comparison as a guard
                   or `||` operand, and `true` for an `&&` operand.
                   `ripr check` prints it when the inputs depend on it.
                   Without it they sit on the new condition's boundary,
                   which can pass on both versions.
  --write          Apply the stub: insert it into the owner file's inline
                   `#[cfg(test)]` module (or a new one), or create the
                   proposed `tests/` file. Refuses when the file changed
                   since the stub was computed or the new file exists. A
                   second --write for the same seam reports the stub already
                   written instead of suffixing a `_2` duplicate.
  --json           Emit one `rust_test_stub` JSON document (schema_version
                   `0.5`) with the placement, test name, exact text, the
                   `todo!()` fill-ins, derived inputs, run command, and
                   inventory `grip_class` plus check `classification`
                   when known. A strongly_gripped seam stays `state:
                   ready` (exit 0) and discloses the real reason in
                   `warnings` and human output: its tests already
                   discriminate it. When the seam's repair route is
                   established, the ready document also carries
                   `next_repair`: the `ripr agent repair --seam-id <id>`
                   start command, the repair packet's admitted edit
                   surface, and — when the stub's placement differs from
                   that surface — a `placement_divergence` naming both
                   files. It is absent once the stub is in its file: a
                   repair starts from the committed test file.

Stub generation supports Rust `.rs` paths only. Other --at paths receive
`unsupported_language` (exit `3`), including with --write. For a reported
gap, use the `ripr check` finding's test file/node and verify command when
available: edit the test by hand, run the native test command, then refresh
with `ripr check`. No stub is written for an unsupported language.

The stub calls the changed function with its real receiver and parameters,
fills a boundary input when the changed comparison names one (for a `&str`
length boundary such as `s.len() > 3`, a string of that length), copies
the other inputs from the first call with all-literal arguments in an existing
test of its inline test module (a free function, or a method or associated
function of an inherent impl whose receiver is provably that type) or, for a
crate-root free function, of the `tests/` file it is appended to, when the copied
values do not steer it away from the changed comparison, fills the input
a changed match arm's own pattern names (`Event::Fail`, `2`), builds a method's
receiver from a constructor when the impl has one (the first literal-argument
call an existing test in that module makes, else a no-argument `new`, `empty`
or `default`, else a derived `Default`), and stops at a labelled `todo!()` for the value
the behavior should produce. It compiles and
fails until that value is written. When the written inputs decide a plain
`if`/`match` path to a constant, the `todo!()` label names what the changed
code returns there and, for a changed `>`, `>=`, `<` or `<=`
comparison, what it returns with the other bound (`>` and `>=` swap, as do
`<` and `<=`), so you keep the intended one; ripr never writes the expected
value itself.
`--at --kind` still selects from that one file's seams without using
classification to pick the seam; after successful selection it reuses the
matching classified entry for placement, repair-route guards and disclosure
when available. A strongly_gripped seam is still a
scaffold (`state: ready`, exit 0): nothing is "configured off" — the seam is
exposed because existing tests already discriminate it, so the disclosure
says the stub is an optional scaffold, not evidence of a missing discriminator (only a class a user severity actually
disables is described as "configured off"). Side-effect and call-presence
gaps, async, unsafe, and generic owners are refused with a named reason
(exit `3`); under `--json` stdout
carries the `rust_test_stub` document with `state: refused` and stderr carries
the prose; without `--json` stdout stays empty on a refusal.
"#;

pub(super) const AGENT_VERIFY_HELP: &str = r#"Verify static-evidence movement between a before and after snapshot.

Usage: ripr agent verify [--root PATH] --before PATH --after PATH [--gap-id ID]
                         --json [--out PATH]

Options:
  --root PATH      Workspace root. Defaults to the current directory, then
                   walks up to the enclosing workspace or package, or the git
                   top level; `--root .` pins this directory.
  --before PATH    Before `repo-exposure-json` or `check-findings-json`
                   snapshot.
  --after PATH     After snapshot of the same format.
  --gap-id ID      Bind the result to one canonical gap id (for example
                   `gap:typescript:typescript_preview:1a2b3c4d`) in two
                   `check-findings-json` snapshots. The gap must read open in
                   the before snapshot and `exposed` in the after snapshot;
                   absence from the after snapshot is never closure. Any other
                   outcome is a named refusal (exit `3`, empty stdout).
  --json           Required until a human verify surface exists.
  --out PATH       Write the comparison to a file instead of stdout. Relative
                   paths resolve against --root, and missing directories are
                   created. A refusal writes no file, and a path that names
                   --before or --after is refused.

The verify command compares two saved static artifacts (`repo-exposure-json`,
or `check-findings-json` for a diff-scoped TypeScript gap) and emits
an agent-focused before/after summary. Snapshot paths must resolve under
`--root`. The command remains advisory and static; it does not run analysis,
mutation testing, generate tests, edit files, change cache behavior, or touch
LSP/MCP surfaces.

Refusal contract: a typed verify refusal — drifted analysis inputs
(`analysis input identities differ`) or no repository movement between the
artifacts — names the cause on stderr, exits `3`, and leaves stdout empty.
Other rejections (unreadable or invalid artifacts, lineage or metadata
mismatches) exit `2`.

Movement vocabulary: the JSON output uses two related fields:
  - `change` (per-item): improved | changed | regressed | unchanged | new | resolved
  - `gap_movement` (per-item): closed | opened | improved | regressed |
    changed | unchanged
Precedence: `change: improved` means the grip class moved up; `gap_movement:
closed` means the item no longer needs attention. A gap can stay open
(`gap_movement: improved`) even when grip improves.

The document is the artifact `ripr agent receipt --verify-json` reads; save it
in the verify loop, for example:
  ripr agent verify --before before.repo-exposure.json --after after.repo-exposure.json --json --out agent-verify.json
"#;
pub(super) const AGENT_VERIFY_EXECUTE_HELP: &str = r#"Execute one validated producer-owned verification route.

Usage: ripr agent verify-execute [--root PATH] --packet PATH --result-json PATH
                                 --authorize --json [--cancel-after-ms N]

Options:
  --root PATH          Workspace root. Defaults to the current directory, then
                       walks up to the enclosing workspace or package, or the
                       git top level; `--root .` pins this directory.
  --packet PATH        One producer-emitted agent packet JSON under --root. An
                       existing file typed relative to a member directory is
                       bound to it.
  --result-json PATH   New result path under --root; existing files are
                       refused. A relative path resolves against the resolved
                       root, not the current directory.
  --authorize          Required explicit authorization for process execution.
  --cancel-after-ms N  Optional operator deadline: kill the verify process N
                       milliseconds after it starts, before the packet's own
                       timeout. A hit is a bounded observation, not an error:
                       the result records the `cancelled` disposition and the
                       exit status stays 0.
  --json               Required machine-readable output.

Only the exact direct, no-network, no-write `ripr agent verify` route is
executable. Authority is layered: the packet's typed `command_specs.verify` must
be reproducible from its own `verification_commands`, so the route you read is
the route that runs; and both `--before` and `--after` must pass repo-exposure
provenance validation, after which the canonical route is recomputed from those
validated artifacts and must match the packet. The packet chooses which
producer artifacts to compare; it never authors the command.

The command uses the current ripr binary, a bounded timeout, output caps, and
repository currentness checks. The child environment is reduced to a disclosed
platform floor (PATH plus platform essentials); ambient credentials are dropped,
though HOME is passed through so host Git configuration still applies. Only the
owned child is terminated.

Every parsed attempt, including refusals, emits typed JSON on stdout; usage
errors stay on stderr. Exit status is 0 when a bounded observation was committed
-- including an observed command failure -- 3 when ripr declined the request, and 2 when
the result could not be written. It
records process evidence only; it does not issue receipts, run mutation testing,
prove adequacy, or grant gate or merge authority.
"#;
pub(super) const AGENT_RECEIPT_HELP: &str = r#"Write a provenance receipt with bounded next-action guidance for one change.

Usage: ripr agent receipt [--root PATH] --verify-json PATH --seam-id ID
                          [--attempt ID] --json [--test NAME] [--command CMD]
                          [--out PATH]

Options:
  --root PATH         Workspace root. Defaults to the current directory, then
                      walks up to the enclosing workspace or package, or the
                      git top level; `--root .` pins this directory.
  --verify-json PATH  JSON emitted by `ripr agent verify`. An existing file
                      typed relative to a member directory is bound to it.
  --seam-id ID        Select one seam from the verify JSON.
  --attempt ID        Bind the receipt to one repair attempt by id. Without
                      it the seam must have exactly one repair attempt; the
                      refusal names the ids found. A repository with neither
                      a repair packet nor an attempt store (a manual verify
                      pair only) gets a receipt with no attempt binding.
  --json              Required until a human receipt surface exists.
  --test NAME         Optional focused test added or changed by the agent.
  --command CMD       Optional verification command that was run. Repeatable.
  --out PATH          Write the workflow receipt to a file instead of stdout.
                      Relative paths resolve against --root. To include it in
                      `ripr agent review-summary`, use
                      --out target/ripr/reports/agent-receipt.json.

The receipt command narrows a saved agent verify artifact to one seam and adds
handoff metadata for review. The verify JSON path and the before/after snapshot
paths named inside it must resolve under `--root`; receipt provenance hashes
those three artifacts without rerunning analysis. With `--attempt`, the receipt
binds against that attempt's retained packet instead of the repository-global
compatibility packet a later attempt replaces. It remains advisory and
static; it does not run analysis, mutation testing, generate tests, edit files,
change cache behavior, or touch LSP/MCP surfaces.
"#;
pub(super) const AGENT_STATUS_HELP: &str = r#"Report local agent-loop artifact state and the next command to run.

Usage: ripr agent status [--root PATH] [--store PATH] [--attempt ID] [--json]
                         [--out PATH]

Options:
  --root PATH      Workspace root. Defaults to the current directory, then
                   walks up to the enclosing workspace or package, or the git
                   top level; `--root .` pins this directory.
  --store PATH     Explicit repair-attempt store, resolved against --root.
                   Defaults to `target/ripr/repair-attempts`. Missing explicit
                   stores do not fall back to the default.
  --attempt ID     Select exactly one repair attempt by ID and report its
                   typed state, currentness posture, and one exact next or
                   recovery action. Without it, status lists every attempt in
                   the store and selects a next command only when that choice
                   is unambiguous; several active attempts are never resolved
                   by newest, first, same seam, or most recently modified. A
                   malformed or unbound attempt is reported as the typed
                   corrupt_or_unavailable result, never as another attempt's
                   state.
  --json           Emit the machine-readable status report. Human Markdown is
                   the default.
  --out DIR        Must resolve to the default workflow directory
                   (target/ripr/workflow); any other path fails closed
                   because agent status reads only that directory.

Shell quoting: human Markdown states the host shell boundary in one line
before the emitted command; add the global `-v`/`--verbose` flag to restore
the full shell-quoting disclosure. Repeat polls in an agent loop therefore
stay small, and `--json` is unchanged (typed states, no prose).

The status command reads existing agent-loop artifacts under target/ripr only
and reports which before snapshot, after snapshot, brief, packet, verify, and
receipt files are present or missing. It may recover a seam_id from those
artifacts and emits the next command to run for missing inputs. It remains
advisory, static, and read-only; it does not run analysis, mutation testing,
generate tests, edit files, finish or restart repair attempts, change cache
behavior, or touch LSP/MCP surfaces.
"#;
pub(super) const AGENT_REVIEW_SUMMARY_HELP: &str = r#"Summarize agent-loop artifacts into a compact review packet.

Usage: ripr agent review-summary [--root PATH] [--json]

Options:
  --root PATH      Workspace root. Defaults to the current directory, then
                   walks up to the enclosing workspace or package, or the git
                   top level; `--root .` pins this directory.
  --json           Emit the machine-readable review summary. Human Markdown is
                   the default.

The review-summary command reads existing agent-loop artifacts and joins agent
status, receipt, workflow, operator cockpit, repo exposure, LSP cockpit when
present, and local CI artifact state into a compact review packet. It remains
advisory and static; it does not run analysis, mutation testing, generate
tests, edit files, change cache behavior, or touch LSP/MCP surfaces.
"#;
pub(super) const AGENT_REPAIR_HELP: &str = r#"Run the before/edit/after repair transaction and its verification phase for one named gap.

Usage: ripr agent repair [--root PATH] [--store PATH] --seam-id ID
                         --phase before [--json]
       ripr agent repair [--root PATH] [--store PATH] --gap-id ID [--base REF]
                         --phase before [--json]
       ripr agent repair [--root PATH] [--store PATH]
                         (--attempt ID|--seam-id ID) --phase after [--json]
           [--test-result FILE]
       ripr agent repair [--root PATH] [--store PATH] --attempt ID
                         --phase verify [--json]
           [--verify-authorized --verify-authority ID] [--verify-rollback]

Options:
  --root PATH          Workspace root. Defaults to the current directory, then
                       walks up to the enclosing workspace or package, or the
                       git top level; `--root .` pins this directory. A member-
                       relative `file:line` --seam-id is refused when a
                       workspace-root file with the same path suffix exists,
                       even without a root finding there; use `--root .` or a
                       seam or gap ID.
  --store PATH         Explicit repair-attempt store, resolved against --root.
                       Defaults to `target/ripr/repair-attempts`. Missing
                       explicit stores do not fall back to the default.
  --json               Print the phase's JSON document on stdout (the repair
                       packet, the after-phase result, or the verification
                       receipt). Without it stdout is a short summary and the
                       documents stay in their files under target/ripr/.
  --quiet              Drop the phase's progress narration and `wrote <path>`
                       lines from stderr, like `ripr repair --quiet` and
                       `RIPR_QUIET`. Results, refusal prose and the warning
                       to write output outside the repo always print.
  --seam-id ID         Select one visible seam; required for `before` and the
                       compatibility selector for `after`. For `--phase before`,
                       a seam ID, a `ripr check` finding ID (`probe:` /
                       `repo-probe:`), a canonical gap ID, or a `file:line`
                       location naming exactly one repair-eligible seam
                       resolves to that seam. `--phase after` keeps exact seam
                       IDs. An unmapped ID refuses with the `ripr pilot`
                       recovery route.
  --gap-id ID          Start a repair for one canonical gap printed by
                       `ripr check`; exclusive with `--seam-id`. A Rust gap
                       id is the same canonical identity `--seam-id` already
                       resolves, so it starts the existing Rust seam repair
                       transaction and does not require `--base`. A Python or
                       TypeScript preview gap requires `--base`: the before
                       phase re-runs the diff-scoped check, refuses unless the
                       finding's repair packet is ready, and records the
                       check-findings snapshot. Run
                       `--attempt ID --phase after` after committing the
                       focused test: a Python or TypeScript attempt re-runs
                       the check against the recorded base commit and reports
                       the gap closed only when it reads exposed (otherwise it
                       refuses and the attempt stays retryable), then enforces
                       the edit cage. It records advisory static movement and
                       an attempt receipt without running the focused test.
                       Run the suggested test command and keep the repair only
                       if that test passes.
  --base REF           The Git base the diff-scoped check compares against;
                       valid only with `--gap-id`, and required for a Python
                       or TypeScript gap. For a Rust gap it is optional and
                       feeds the seam admission check for the same comparison;
                       an unresolvable ref refuses before an attempt starts.
  --attempt ID         Select one durable repair attempt; valid for `after`
                       and `verify` (verify accepts only `--attempt`).
  --phase before|after|verify
                       Which phase of the repair loop to run. Defaults to
                       `before` (start a new attempt); `after` and `verify`
                       require an existing repair attempt.
  --python-repair-trust-manifest PATH
                       Bind this attempt to an accepted Python repair-trust
                       selection manifest; `before` only.
  --python-repair-trust-attempt ID
                       The selection attempt identity to bind; requires the
                       manifest flag.
  --edit-authorized    Explicitly authorize the bounded test-only edit for
                       this attempt; requires an authority.
  --edit-authority ID  The operator or agent identity the authorization is
                       recorded under; requires --edit-authorized.
  --verify-authorized  Explicitly authorize the bounded verification run for
                       this attempt; `verify` only; requires an authority.
  --verify-authority ID
                       The operator or agent identity the verification is
                       re-affirmed under (the same authority that authorized
                       the edit); requires --verify-authorized.
  --verify-rollback    After the observation, restore the applied edit and
                       record the rollback proof; `verify` only; requires the
                       verification authorization.
  --test-result FILE   A focused `cargo test` result you ran yourself, as a JSON
                       file with schema_version "0.1", kind
                       "focused_test_result", attempt_id, head, test_file and
                       libtest_events. `after` only. ripr does not run tests: it
                       checks that the result is bound to this attempt and the
                       current HEAD, names the selected test file, and has at
                       least one test that ran in that file or module, and that
                       no failure falls outside it and that the events it
                       reports close (every started test ends, every announced
                       suite finishes), then records the normalized result with
                       the attempt as a caller-reported claim. Required to
                       finish an attempt that follows a new-test proposal (it
                       must count a test and fail none; for an inline proposal,
                       a passing test must be one the file did not define when
                       the attempt began); optional otherwise. Anything else is
                       refused and the attempt keeps waiting. Rust test files
                       only; save the file outside the checkout. A finish that
                       stops after the receipt evaluation began shows as limited
                       in status; start a new attempt.

The ordinary repair path is:

  ripr agent repair --seam-id ID --phase before
  # edit one focused test outside RIPR
  ripr agent repair --attempt ID --phase after

Use `--attempt ID` for the normal after phase. `--seam-id ID` remains a
compatibility route and fails closed when multiple awaiting attempts share a
seam.

The before phase writes the pre-edit repo-exposure snapshot and repair packet.
Without `--json`, stdout is a short summary ending with the exact next
command. With `--json`, it prints one JSON document: the packet envelope with
an additive `repair_attempt` block (attempt id, manifest path, packet path,
and the exact `--phase after` command), so a driver that captures only stdout
can complete the loop. The after phase writes the post-edit snapshot, persists
static verification JSON, and emits a receipt. RIPR owns the evidence
plumbing; the human or external agent owns the test edit.

With the Python repair-trust flags, the before phase verifies the selection
row by digest (manifest digest, row selection digest, current HEAD, exact
test-only target agreement with the packet) and stages the binding into the
durable attempt; the after phase re-verifies the same digests before recording
the applied edit and requires the same explicit authorization. A binding
drift, ambiguity, unsafe surface, or missing authorization fails before any
edit is recorded; repository HEAD drift between the phases is instead owned
by the durable finish, which records the typed stale state. The driver
records no verification result, no static movement, and no closure.

The verify phase (--attempt ID --phase verify --verify-authorized
--verify-authority ID) revalidates every retained identity of the applied
trust-bound attempt, executes only the packet's producer-owned typed verify
route through the bounded execution rails, reruns the analysis against the
exact post-edit state, compares the native-identity movement before/after,
optionally proves the rollback, and publishes one immutable candidate
receipt. Execution and static movement stay separate observations; the
receipt claims no lifecycle, acceptance, or closure state and no repair
correctness.

Lower-level `start`, `brief`, `packet`, `verify`, `receipt`, `status`, and
`review-summary` commands remain available for explicit control and debugging.
The repair command does not generate or apply tests, execute mutation testing,
or declare the repository safe to merge.

Repair scope: the edit target must match the test-surface path
convention (`tests`/`test` paths, `*_test`/`*_tests`, `test_*`, and
TypeScript test-file conventions). For external Rust test files, the cage
permits only insertion of new test functions and preserves existing test
bytes; an existing selected file must be committed before the start.
Other languages retain the whole-file path cage.
One exception: when a seam's only tests live in one inline `#[cfg(test)]`
module of the production file, the before phase can bind that module's
body as the edit cage instead — production code outside the module stays
untouched, and the file must be committed before the start.
Seams with no test-surface file and no such single inline module are out
of repair scope; the before phase refuses them before creating anything.

Environment variables:
  RIPR_PERSIST_LATENCY_TRACE  When present, emits diagnostic persist-phase
                                    trace lines for baseline capture, attempt
                                    publication, and after-phase state
                                    recapture. Presence enables tracing even
                                    if the value is empty or 0; it does not
                                    change any verdict.

A named refusal exits `3` with the cause on stderr; usage and operational
errors exit `2`.
"#;

#[cfg(test)]
mod tests;
