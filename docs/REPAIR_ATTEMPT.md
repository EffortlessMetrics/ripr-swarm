# Repair attempt identity

`ripr agent repair` has three phases: `before`, `after`, and `verify`. The before phase prepares bounded evidence; a human or external coding agent makes one focused test edit; the after phase checks the exact prepared transaction and writes its static review receipt. For a trust-bound Python attempt, the separately authorized verify phase executes the retained packet's bounded verification route and records execution and static movement separately. The ordinary unbound before/edit/after path remains available; it does not authorize execution.

The durable object is a **repair attempt**, not a seam lookup and not the repository-global workflow directory.

## Ordinary sequence

```text
ripr agent repair --root . --seam-id <seam-id> --phase before
# make the focused test edit outside RIPR
ripr agent repair --root . --attempt <repair-attempt-id> --phase after
```

The before phase prints the exact `--attempt` command to run next: `ripr continue --root <root> --attempt <repair-attempt-id>` in the plain summary, which runs the same after phase as the `ripr agent repair ... --attempt <repair-attempt-id> --phase after` form above. With `--json` the `repair_attempt` block carries that `--phase after` form and the attempt manifest path; `ripr agent status` reaches the manifest either way. Preserve that command across agent sessions, process restarts, and concurrent work. When the captured edit-cage baseline is ambiguous — the capture could not prove the exact worktree state it measured, which stale `target/` state on Windows correlates with (#7204) — the before phase replaces the edit instruction with the disclosure on stderr ("`ambiguous: true`", the artifact that records it, and the Incomparable consequence) and records a `limitations` entry on the manifest: that attempt can only end in an `Incomparable` refusal, so resolve the workspace condition and run the same `--phase before` command again from a clean state if a scorable attempt is wanted.

The repair packet is written to `target/ripr/workflow/agent-packet.json`. By default stdout is a short summary, in a terminal and in a pipe alike: the seam, the changed behavior, the missing discriminator, the one test file to edit, an assertion shape, the packet path, the command that runs the suggested test, and a `Next, after the test edit:` line with the exact `ripr continue --root <root> --attempt <repair-attempt-id>` command. With `--json` stdout is exactly one JSON document, like every other agent command: the packet envelope (`schema_version` `0.5`, see [Output Schema](OUTPUT_SCHEMA.md) § "Agent Seam Packets") with an additive `repair_attempt` block naming the attempt id, the attempt manifest path, the packet path, and the exact `--attempt ... --phase after` command to run after the edit. A driver that captures only stdout can therefore complete before → edit → after without reading stderr; when the captured baseline is ambiguous (#7204) that same stdout carries the disclosure instead — the `repair_attempt` block gains `baseline_ambiguous: true`, and the plain summary replaces the bare after-edit directive with the warning and the clean-state restart route — the packet content itself stays unchanged from the file, and the stdout document is not part of the attempt's digest bindings — the packet file is. Both the document and the stderr narration print only after the attempt is durably published, so a refused preparation never emits a success document. The packet file is the machine artifact either way.

`--seam-id <id> --phase after` remains a compatibility route. It succeeds only when exactly one awaiting attempt has that seam. Zero or multiple matches fail closed; RIPR does not guess which attempt is newest or intended.

The after phase's `--test-result` option accepts a caller-run `cargo test` result for Rust test files only. A Python or TypeScript attempt that passes it is refused up front; finish those attempts without the flag. Once a compliant finish records the result, the finish summary, `ripr status` and `ripr agent status` report it as `Test run: reported by the caller, not run by ripr: N test(s) ran in <file> (P passed, F failed)` and name a reported failure; without one they say `Test run: none recorded`. The static movement is unaffected: a reported failure still reads `improved` when the static grip improved.

To hand the seam to an external coding agent without the full packet,
`ripr agent card --root . --seam-id <seam-id> --json` projects the compact
default repair card (`RepairCardV1`, RIPR-SPEC-0194, #4667); the complete
canonical packet stays behind the card's explicit detail route and
`ripr agent packet` remains the compatibility path. See the
[Output Schema](OUTPUT_SCHEMA.md) § "Repair card" for the card fields.

## Governed Python sequence

Start with an accepted repair-trust selection manifest and its selected row ID
([RIPR-SPEC-0176](specs/RIPR-SPEC-0176-python-repair-trust-attempts.md)).
The selection row must match the current repository HEAD and the packet's exact
test-only target. This command consumes the selection; it does not create or
approve a cohort. The manifest must be inside the selected repository root;
relative paths resolve from that root. Keep its bytes unchanged throughout the
attempt. Finish verification before applying another trust-bound attempt in the
same repository: the compatibility apply record is repository-global, and a
later apply prevents verification of the earlier attempt.

```text
ripr agent repair --root . --seam-id <seam-id> --phase before --python-repair-trust-manifest <selection.json> --python-repair-trust-attempt <selection-attempt-id> --edit-authorized --edit-authority <operator-id>
# preserve the printed repair-attempt ID; make the focused test edit outside RIPR
ripr agent repair --root . --attempt <repair-attempt-id> --phase after --edit-authorized --edit-authority <operator-id>
ripr agent repair --root . --attempt <repair-attempt-id> --phase verify --verify-authorized --verify-authority <operator-id>
```

The selection-attempt ID identifies a manifest row; the repair-attempt ID is the
new durable transaction printed by `before`. They are not interchangeable.

- Pass both `--python-repair-trust-manifest` and
  `--python-repair-trust-attempt` on `before` only. Later phases consume and
  revalidate the retained binding, not a replacement manifest argument.
- Pass `--edit-authorized` and `--edit-authority` together on the trust-bound
  `before` and `after` phases. Use the same operator or agent identity.
- `verify` accepts only `--attempt`, never `--seam-id`. It requires an applied,
  trust-bound attempt and the separate `--verify-authorized` /
  `--verify-authority` pair, reaffirming the identity that authorized the edit.
  The edit flags cannot substitute for verification authorization.
- Keep HEAD, the applied patch, configuration, and retained artifacts unchanged
  between `after` and `verify`. Identity drift refuses execution; do not repair
  a stale attempt by rewriting its retained evidence.

### Verification, rollback, and receipt

The verify phase revalidates the retained identities before execution. It runs
only the packet's producer-owned typed verification route through bounded
execution controls, then reruns analysis and compares the intended native Python
behavior by identity. A missing canonical route records execution as
`unavailable`; it does not authorize a guessed command.

To request restoration of the applied test edit after the observations, append
`--verify-rollback` to the authorized verify command. This is optional and valid
only on `verify`. The rollback touches only the allowed changed edit surface,
not the workflow artifacts. It refuses a restore that cannot recover the
baseline bytes (including pre-attempt dirty content or a moved index), and
checks the pinned HEAD and remaining edit residue. Inspect the receipt's
`rollback` disposition: `proved`, `blocked`, or `not_run`. A request is not a
guarantee of restoration, and an error before the rollback step does not undo
the edit automatically.

The candidate receipt is written to
`target/ripr/workflow/python-repair-driver-verification.json`; the bounded
execution record is
`target/ripr/workflow/python-repair-driver-verification-execution.json`, and the
fresh analysis is
`target/ripr/workflow/after-verification.repo-exposure.json`. Preserve these
artifacts with the attempt's evidence. The receipt path is repository-global:
verification refuses to overwrite an existing receipt, even for another attempt.
Archive that evidence before explicitly removing the receipt for a new run.

**Execution and static movement are independent observations.** A passed command
does not imply improved static exposure, and improved exposure does not imply a
passed command. Inspect both axes and their limitations, not just the command's
exit status. The candidate receipt grants no lifecycle, acceptance, closure,
repair-correctness, support-tier, gate, badge, or promotion claim. Cohort review
and acceptance remain separate work.

## Durable location

Each before phase reserves an immutable directory:

```text
target/ripr/repair-attempts/<repair-attempt-id>/
├── attempt.json
├── before-commitment.sha256
└── artifacts/
    ├── workflow.json
    ├── commands.md
    ├── agent-brief.json
    ├── before.repo-exposure.json
    ├── agent-packet.json
    ├── attempt-baseline.json
    ├── agent-receipt.json   # retained at finish; authoritative for this attempt
    └── agent-verify.json    # verify document that produced that receipt
```

`--store PATH` selects a different repository-contained directory with the
same layout. Relative paths resolve against `--root`, never process CWD
independently of that root. An explicit store does not fall back to the
default if it is missing. Before, after, verify, and `ripr agent status`
consume the same resolver. An attempt ID from one store cannot resolve
through another. Equivalent supported spellings of the default locator stay
one identity; traversal, symlink/junction escape, a missing child under an
escaping or in-tree alias parent, UNC, and drive-relative paths fail closed.
Nested `store.schema_version` must be `0.1`. Recovery and status follow-up
commands for an explicit store repeat `--store` so the attempt ID cannot
resolve through the default directory. An explicit store outside
`target/ripr` is an expected operational write; stores already under
`target/ripr` stay covered by that subtree.

The exact filenames follow the command-owned source artifacts. `attempt.json` identifies them by semantic role and binds each retained file by path, byte count, and SHA-256 digest. After-phase `agent_receipt` / `agent_verify` (and, when the caller passed `--test-result` to a compliant finish, `focused_test_result`) files are recorded in `terminal_artifacts` and are excluded from the before commitment. Attempt identity alone does not bind the verdict: every read that can report `finished` (CLI status, `--attempt` status, and the MCP receipt/attempt documents) re-validates the receipt against its verify document — schema, verify digest linkage, the retained before content commitment, and the seam movement, lifecycle state, and guidance kind the verify document records. A pair that fails any of those checks reads `unconfirmed`/`unavailable` with the reason, never `finished`. Pending retention additionally requires the verify document to pass the same canonical receipt-issuance validation the after phase applies before it promotes the pair.

Repository-global files under `target/ripr/workflow/` and `target/ripr/reports/agent-receipt.json` remain compatibility projections for existing cockpit and review consumers. They are not repair-attempt identity, and they are not the sole surviving copy of a finished attempt's result. A newly finished gap-bound attempt also retains the raw `after_check_findings` snapshot. Its retained receipt, verify and snapshot are cross-bound to the attempt and recorded after head. If exact producer projections are later absent, currentness may reconstruct their identities in memory only when that retained evidence and the complete bound delta agree. Present drift, tracked or authored files, unrelated neighbors, and missing or invalid evidence are not excused. Legacy two-role retention does not establish this snapshot custody. Snapshot validation requires Git access and a matching RIPR producer version; when either is unavailable, cleanup currentness stays unconfirmed rather than being inferred, even if the historical receipt remains readable.

The trust-bound Python verify route still writes repository-global
`python-repair-driver-verification.json` (and related execution/analysis files)
with overwrite-refusal. This retention covers the shared static after-phase
receipt only; Python execution-receipt persistence remains #3557.

## Manifest contract

The manifest schema is `schemas/ripr/repair-attempt.schema.json` (`schema_version: "0.1"`). A prepared manifest records:

- the closed-form `repair_attempt_id`;
- canonical repository root and concrete Git `HEAD`;
- producer version and selected seam ID;
- creation time;
- retained before artifacts and content commitments;
- the exact next command;
- limitations and explicit non-claims;
- optional portable `store` identity on explicit stores (omitted on
  default-store and legacy manifests so ordinary before → after bytes stay
  compatible).

The before commitment is derived from the prepared manifest and is written before `attempt.json` (#20775): the inventory skips a directory without a manifest, so a process terminated between the two writes leaves a reservation every reader ignores rather than a manifest without its commitment. Terminal updates may add after-phase evidence (`after`, `last_after_refusal`, `terminal_artifacts`), but they cannot silently rewrite the retained before identity or artifacts. `terminal_artifacts` is omitted from the before commitment, same as `after` and `last_after_refusal`.

When an after phase refuses after it selected the attempt (for example `agent verify` finds the pair incomparable or without movement, or the receipt is refused), the manifest gains an optional `last_after_refusal` object (`reason`, `repository_head`, `recorded_unix_ms`). The `reason` is the final error followed by the cause and recovery the after phase printed (the changed analysis inputs, or the rewritten history and its reset), bounded to 4096 bytes. It is an observation, not a state: it never changes `state` or `after`, the before commitment excludes it, and the next after phase that reaches the durable finish removes it. `ripr agent status` reports it instead of repeating the refused command unannotated. Manifests without a refusal omit the field.

Because `last_after_refusal` is a single slot that each refusal overwrites, the manifest also keeps `after_refusal_count` (every after-phase refusal recorded for the attempt, never capped) and `after_refusal_history` (the same refusal objects, oldest first, capped at 8; the oldest drop first while the count keeps the true total). Both are observations excluded from the before commitment and omitted when empty; unlike `last_after_refusal`, a later successful finish does not remove them. The no-movement recovery escalates from the second refusal, and an attempt that has recorded 5 refusals spends its retry budget: the after phase then refuses without running (a typed refusal, exit 3, not recorded as another refusal) and names starting a new attempt as the recovery. `ripr agent status` reports `refusal_count`, `retry_budget_exhausted` and `history` inside `last_after_refusal`. A manifest written before the count existed seeds count and history from its one `last_after_refusal` on the next refusal. At a spent budget `ripr agent status` reads the attempt as `retry_budget_spent` and offers a new attempt through the shared repair-start gate instead of the after command, and `ripr repair` prepares a fresh attempt instead of resuming it (RIPR-SPEC-0282).

## After-phase authority

`--attempt <id>` resolves one manifest directly. Before producing a receipt, RIPR verifies that:

1. the manifest path is bound to the selected attempt ID and repository root;
2. the manifest is still in `awaiting_edit`;
3. the retained before snapshot, packet, and edit-cage baseline still match their recorded byte counts and digests;
4. the after phase uses that attempt's retained packet rather than a repository-global or another attempt's packet;
5. repository `HEAD` is the prepared head, or a descendant reached only by commits on top of it (see [Committing between the phases](#committing-between-the-phases));
6. the observed edit delta, including every path those commits changed, is compliant with the retained packet's allowed, forbidden, and expected operational-write surfaces;
7. verify output, packet digest, delta digest, and receipt all bind to the same attempt.

A different attempt for the same seam is a different transaction. Its packet, snapshot, baseline, and terminal state cannot be substituted.

### Build output between the phases

Before preparing a Rust attempt, Git must ignore the entire `target/` directory
(for example `/target/` in `.gitignore`, or an equivalent local/global exclude
rule). The before phase checks the effective directory rule rather than counting
existing ignored files, so a fresh repository with no build output works too.
A missing rule, or a partial rule such as `target/debug/`, refuses before workflow
preparation or durable attempt publication and names the needed rule. RIPR never
adds or rewrites ignore rules itself. Add the rule, then rerun the before phase.

Run the project tests between the phases. For a Rust repair, the retained cage policy declares Cargo's default build directory `target/` as `ignored_build_output`. The Git-ignored contents of that directory are build output from `cargo test` or `cargo build`, so they are not treated as edits. The cage still observes these paths:

- tracked and untracked-but-not-ignored paths, including paths inside `target/`;
- the command-owned `target/ripr` writes;
- every other ignored path, such as an ignored `.env` or log file.

Static analysis never reads `target/` as source. A Cargo target directory in a non-default location inside the repository (`CARGO_TARGET_DIR` or `build.target-dir`) is not declared, so writes there remain violations. Python attempts keep observing every ignored path except interpreter and test-runner cache output that running the project's tests writes (#10699): untracked or ignored bytecode under `__pycache__/`, files inside `.pytest_cache/`, `.mypy_cache/`, `.ruff_cache/`, `.hypothesis/` and `htmlcov/` other than `.py`, `.pyi`, `.pyc`, `.pyo`, `.so`, `.pyd` and `.pth`, and root-level `.coverage`, `.coverage.*` and `coverage.xml` data. A tracked file, importable source or extension files, or a `.pyc`/`.pyo` outside a `__pycache__/` directory is never exempt. The one tox addition is `.tox/<env>/log/<name>.log` at the repository root, when Git ignores it, it is untracked, and it is a regular non-executable file reached without a symlink. Everything else under `.tox/` and `.nox/` stays observed, including `tmp/`, `.tox-info.json`, built distributions, environment contents and any `.tox` below the root (the caches above still apply inside these trees). A run that creates, recreates or reinstalls into an environment is still refused: nox recreates environments by default (`nox -r` reuses them), and tox reinstalls a packaged project on each run, so a tox run passes only for an environment that already exists and does not install the project (`skip_install = true`). Accepted residual: a `__pycache__` `.pyc` can be forged outside the path filter: a hash-based pyc is loaded when its source hash matches (checked-hash) or with no source check at all (unchecked-hash), so an agent could compile modified production source into `__pycache__` and leave the `.py` untouched, invisible to the cage (and an mtime/size-matching timestamp pyc has the same effect; tracked in #10801). Only observed (non-exempt) paths count toward the 10,000-path inventory cap.

If effective ignore rules change after preparation, build-output paths can still
be refused by the after phase. Recovery names the declared build directory and
the ignore rule; it does not attribute those paths to redirected RIPR output.
The failed attempt remains terminal. Restore the rule and prepare a new attempt
while the gap exists, using the recovery sequence printed by the after phase.

### Cargo.lock between the phases

A library crate often does not commit `Cargo.lock`, so the first `cargo test` between the phases creates it. That lockfile does not stop the transaction:

- The analysis input identity (`input:v4`, [RIPR-SPEC-0134](specs/RIPR-SPEC-0134-repair-artifact-provenance.md)) counts only Cargo lockfiles that Git tracks. The static seam inventory never reads lockfile content, so an untracked or ignored lockfile cannot change the evidence the before and after snapshots compare.
- For a Rust repair, the retained cage policy declares the workspace-root `Cargo.lock` as `untracked_build_lockfile`. While Git tracks it neither at the before phase nor at the after phase, creating or rewriting it is build state, not an edit.

A tracked `Cargo.lock` is an analysis input and an edit. If it changes between the phases (for example `cargo update`), or a generated one is staged or committed, the after phase refuses before it finishes the attempt. The refusal names the changed inputs and the route: restore them (for example `git checkout <before-head> -- Cargo.lock`, or `git rm --cached Cargo.lock` for a lockfile that became tracked; when a commit made after the before phase changed them, run `git reset --soft <before-head>` first) and rerun the same `--attempt` command. The same applies to Cargo manifests and `ripr.toml`. When no input file changed, the refusal says so: the analyzer build or configuration differs, and a new attempt is needed.

Why tracked lockfiles still count: a committed lockfile belongs to the reviewed change, so a dependency change between the phases must not be attributed to the focused test. Why untracked ones do not: generating the lockfile yourself in the before phase (`cargo generate-lockfile`) would write your tree, and asking every newcomer to build before the before phase was the old workaround this rule replaces.

### Committing between the phases

Committing the focused test before the after phase is accepted. The after phase admits a `HEAD` that moved only forward, by commits on top of the prepared head. The edit cage evaluates the tree diff from the prepared head together with the worktree and index, so a committed production change is refused exactly like an uncommitted one, even when the worktree was restored afterwards. The receipt records both heads (`before_head`, `after_head`), and its tracked-surface check compares the tree with the prepared head, not with the new `HEAD`.

A `HEAD` that does not descend from the prepared head (after `git commit --amend`, a rebase, a reset, or a checkout) is refused before the attempt is finished, so the attempt keeps waiting for the edit. If only your own test commit was rewritten, `git reset --soft <before-head>` restores the prepared head and keeps the edit staged; then rerun the same `--attempt` command. Otherwise, prepare a new attempt at the current head.

Trust-bound Python attempts keep the exact-head rule: their selection pins the head, and any movement records `stale`.

`ripr agent status` applies the same rule through the attempt authority (`after_phase_head_admission`): an attempt whose test was committed on top of its prepared head stays resumable with its `--attempt` command, rewritten history is reported with the reset recovery above, and a finished attempt is current while `HEAD` is the head its after phase recorded.

Why this rule rather than always refusing: a developer who commits the test has made no edit outside the cage, and the cage can check the committed range with the same rules. Rewritten history cannot be attributed that way: the prepared head is no longer part of it, so the lineage check refuses it.

## Terminal state

The after phase records one of these states in `attempt.json`:

| State | Meaning |
| --- | --- |
| `ready_to_finish` | Current, comparable, and edit-cage compliant; receipt admission may proceed. |
| `stale` | Repository `HEAD` moved after the attempt was prepared to a commit the attempt does not admit (any movement for a trust-bound attempt; a non-descendant for an ordinary one, when the move happened after the lineage check). |
| `incomparable` | The retained and current evidence cannot support a valid comparison. |
| `failed` | The edit-cage or another terminal invariant failed. |

Only `ready_to_finish` with a current, compliant after verdict can authorize the attempt-bound receipt.

A terminal attempt's after phase does not run again. Rerunning it is refused with the state (`ready_to_finish`: already finished; `stale`, `incomparable`, `failed`: ended), the receipt path, and the next step: `ripr agent status`, or a new `--phase before` while the gap is still open.

The after phase also retains the terminal static result under the attempt directory (`artifacts/agent-receipt.json` and the `agent_verify` document it was built from), bound by role, path, byte count, and SHA-256 in `attempt.json` (a compliant finish given `--test-result` also retains the validated `focused_test_result` record) as `terminal_artifacts`. Those files are the surviving authority for that attempt. `target/ripr/reports/agent-receipt.json` remains a one-slot compatibility projection of the latest finish; replacing, deleting, or corrupting it must not erase an earlier attempt's retained result. `ripr agent status` prefers the attempt-local receipt. Legacy manifests without `terminal_artifacts` still read the compatibility file: an exact matching receipt is used, and a receipt bound to another attempt stays `unconfirmed` with `receipt.superseded_by` because that earlier outcome cannot be reconstructed.

## Discovery and resume (`ripr agent status --attempt <id>`, RIPR-SPEC-0217, #4798)

`ripr agent status` is the attempt-first discovery and resume surface. Without `--attempt` it enumerates every manifest in the resolved store (RIPR-SPEC-0195), validates each row independently, and selects a next command only when that choice is unambiguous; several active attempts are never resolved by newest, first, same seam, or most recently modified. One refused row poisons the whole listing: the inventory names it in `warnings[]`, withholds every candidate, and selects no next command until the row is repaired or removed — while exact `--attempt` selection of a valid row in the same store still reads that row alone. With `--attempt <id>` a fresh process selects exactly one attempt and reads one typed state from repository artifacts alone: the manifest's operational state, the status class (`awaiting_edit`, `prepared`, `finished_current`, `finished_historical`, `stale`, `incomparable`, `failed`, `limited`, `corrupt_or_unavailable`, `legacy_compatibility_only`), a `current`/`historical`/`unknown` currentness posture derived from `HEAD`, and one exact next or recovery action.

The class is never stronger than the receipt the attempt retained. `finished_current` requires a digest-bound attempt-local receipt whose reading shows the gap closed at the current `HEAD`; a moved `HEAD` downgrades the same retained result to `finished_historical`, which stays readable but is never presented as current proof. Missing, tampered, or unbound attempt-local terminal evidence reads `corrupt_or_unavailable` and never falls back to another attempt's compatibility receipt. Legacy manifests without `terminal_artifacts` read `legacy_compatibility_only`: the one-slot compatibility projection is exactly the strength they earned. A missing or malformed selected manifest is also typed `corrupt_or_unavailable` naming the refused artifact, so one bad row cannot hide or strengthen the store's other rows.

An already issued gap receipt remains readable when live `HEAD` is unavailable
or the reader uses a newer RIPR version. Its retained snapshot must still match
the attempt's recorded producer version, root, after head, immutable base,
verify and receipt commitments, and the same structural/completeness rules,
including the supported v5 run-owned findings identity. Earlier findings
identity versions remain refused; historical readability is not a migration.
This historical reading carries no live currentness authority: promotion,
receipt reissue and reconstruction of missing workflow projections still use
the full current executable and Git-provenance validation.

Retained before-baseline readiness is read from the attempt's digest-bound `edit_cage_baseline`, never from limitation prose or the compatibility workflow file (#13216). Selected status and inventory expose nullable `baseline_ambiguous` and `baseline_unavailable_reason`: `false` means the retained capture did not record ambiguity, `true` means it did, and `null` means the fact could not be established. Missing legacy baseline artifacts are not treated as clean. An ambiguous or unavailable live baseline keeps its operational state and identity but reads `limited`, with inventory disposition `baseline_ambiguous` or `baseline_unavailable`. No edit/after continuation is offered. A fresh before recovery is named only while the shared repair-start gate admits it; otherwise the status preserves the limitation and the gate's by-hand or already-checked guidance. Corrupt artifact bindings still trigger the existing whole-inventory refusal and exact selected `corrupt_or_unavailable` result.

Repeated `ripr repair` does not reuse these limited baselines. Ordinary `ripr continue --attempt <id>` explicitly selecting such a live attempt refuses without running after (`attempt_baseline_blocked`, exit 3, `not_started`) and displays the shared status. Implicit continue retains the existing trust-binding and retry-budget exclusions, chooses a clean eligible ordinary attempt when one exists, and otherwise reports remaining baseline-limited candidates with that refusal. It reconstructs at most eight detailed blocked reports, preserves the full total, and names the omitted records and exact inspection routes; eligibility enumeration is complete. VS Code Start/Continue follows the same inventory disposition; its status includes the baseline limitation and current recovery reason. Durable MCP attempt/receipt reads preserve the limitation, withhold retained after command routes, and expose `limited` receipt state. The explicit advanced after route retains its authority to record the actual Incomparable verdict; reading status never changes that state.

Status is read-only on both surfaces: inspecting an attempt cannot finish, restart, rewrite, or delete it, and a resumed attempt receives no stronger state than its receipt shows. Human Markdown and normalized JSON derive from one DTO, so both surfaces agree and reordered directory traversal produces byte-stable output. See `docs/OUTPUT_SCHEMA.md` ("Exact attempt selection") for the field contract.

## Compatibility outputs

The composed after command still writes the established projections:

```text
target/ripr/workflow/after.repo-exposure.json
target/ripr/workflow/analysis-outcome.json
target/ripr/workflow/agent-verify.json
target/ripr/reports/agent-receipt.json
target/ripr/workflow/            # status input
```

Those paths keep existing review and cockpit integrations working. Their evidence is admitted only after the exact attempt's retained before snapshot and packet have been resolved and validated.

By default the after phase's stdout is a short summary: the movement line (for example `Result for gap <id>: weak -> exposed (weakly_gripped -> strongly_gripped, improved).`), whether a test run was recorded, the next step, and the receipt and verify paths. On a refusal stdout stays empty and stderr names the cause and recovery. With `--json`, stdout is exactly one JSON document, like every other agent command: the versioned `repair_after_result` envelope (`schema_version` `0.1`), which carries the agent verify 0.3 document — every existing field, including its own top-level `status` — unchanged under `verify`, with the status report embedded beside it under `agent_status`, so a caller can parse stdout once and every stdout document's shape is identifiable from its `schema_version`. Narration stays on stderr. When the after phase refuses after the verify render with the attempt still receipt-eligible (for example a failed receipt publication), stdout is the bare verify 0.3 document alone — a pure verify document, still one document, honestly labeled. When the edit cage instead finished the attempt as not receipt-ready (verdict `violated` or `incomparable`, or the attempt is `stale`), stdout is the typed `repair_after_failure` document (`schema_version` `0.4`), which names the terminal `attempt_state` and the `edit_cage_verdict` instead of a success-shaped movement summary (#6033); the refused phase also withdraws the fresh shared workflow artifacts it wrote and restores the previous projections' bytes (a pre-attempt artifact is renamed aside when the phase begins), so `ripr agent status` does not show them as current loop artifacts beside the terminal attempt. When it refuses with a named cause before any verify document exists (a diverged HEAD, drifted analysis inputs, or a no-movement verify refusal; exit code `3`), stdout is the typed `repair_after_refusal` document (`schema_version` `0.2`): `attempt_id`, the terse `error`, and the `narration` lines naming the cause and recovery that stderr also carries.

### Rerunning the receipt

`ripr agent receipt` can be rerun after the after phase, with or without `--out target/ripr/reports/agent-receipt.json`, and `ripr agent status` can be run in between. When several attempts exist for one seam, pass the attempt's id with `--attempt <id>` (#4332): the receipt then binds against that attempt's retained packet instead of the repository-global compatibility packet a later attempt replaces. Without the flag the seam must have exactly one repair attempt across all states; the refusal names the working next action — no attempt means the `--phase before` start command, several attempts name the ids so `--attempt <id>` can pick one. Each rerun recomputes the edit-cage delta and requires it, and the verdict it yields, to equal what the after phase bound. The receipt the after phase wrote, and any other file a later `ripr` command writes under `target/ripr`, appears only after that binding. A change is left out of the recomputation only when all three of these hold:

- its path matches an expected operational write;
- the path is not the selected target, an authored edit surface, or a forbidden path;
- the bound verdict did not list the path.

Such a path cannot satisfy or violate the cage. Any other movement after the after phase still refuses the rerun with `after verdict binding is tampered or stale`. That includes a new or edited source, test, or root file, a changed kind for a bound path, and a bound change that disappeared. Redirecting a `ripr` command's own stdout or stderr into a repository file while it runs, including a file under `target/ripr`, has been observed to cause this refusal (#11337); write that output outside the repository. The refusal names its possible causes (output redirected into a repository file during the run, or a later edit) and the route per caller: an `agent receipt` retry removes the stray file or the later edit (keeping a copy first) and reruns; the after phase has already recorded its verdict, so only a new attempt recovers it. That new attempt's `--phase before` restart refuses while the repair edit is present (the edit already reads the gap as exposed), so (1) copy the edited test file(s) outside the repository and check the copy is complete before overwriting anything; (2) restore each file's pre-edit content yourself (a newly created test file has none: move it aside or remove it; restoring bytes can leave the repair staged, so unstage it with `git restore --staged <file>` if needed); (3) run the printed restart, and if it fails put your copy back; (4) re-apply the edit and run the new `--attempt` command it prints. Leaving out every operational write would also hide the disappearance of a bound change, so that alternative was rejected. Recording a second digest in the manifest would change the published manifest schema and the Python binding's `patch_sha256`, so that alternative was rejected too.

## Failure behavior

Repair attempts fail closed:

- a packet whose selected edit target is not a test surface (a `tests` or
  `test` path component, a `*_test.rs`, `*_tests.rs`, `test_*.py`,
  `*_test.py`, or `*_tests.py` file name, or, in a build with the default
  `lang-typescript` feature, a TypeScript/JavaScript test path such as
  `*.test.ts`, `*.spec.*`, `*.cy.*`, or `__tests__`) is refused before any attempt is
  created, and before the phase writes any workflow artifact or prints a
  completion line. The one exception is a production Rust file whose only
  role in the repair is its inline test module: the attempt is created only
  when that file has exactly one governed inline `#[cfg(test)]` module (no
  second candidate, no out-of-line `mod tests;`), and the after phase is
  compliant only when the edit inserts at least one new function with a
  recognised test attribute (plus optional helper `fn` and `use` items,
  comments, and blank lines) into that module's body, with production code,
  the module declaration, every existing body byte (tests, comments, blank
  lines), and every staged or committed copy of the file unchanged or equal
  to the validated bytes. A generated file (built-in naming or
  `languages.rust.generated_file_patterns`) is refused at the before phase. Any other change to that file
  fails the attempt as `outside_inline_test_region` (#5210);
- malformed or unknown attempt IDs are rejected;
- missing, moved, modified, or digest-mismatched retained artifacts are rejected;
- a cross-attempt packet is rejected;
- ambiguous seam-selected after phases are rejected with an instruction to pass `--attempt`; several matches name the ids, and zero matches name the `--phase before` start command instead of advising an id that cannot exist (#4332);
- stale `HEAD`, incomparable evidence, and edit-cage violations do not produce a receipt-ready state;
- tracked differences from the prepared head outside the trusted edit surface block receipt admission, committed or not, and so do untracked paths the attempt wrote outside it; an untracked file that already existed at the before phase and is byte-identical afterwards was not written by the attempt and does not block admission;
- only a receipt whose `status` is `advisory` recommends including it in review. For an `incomplete` or `invalid` receipt, the receipt's own `summary.next_action.recommended_action` and `summary.next_recommendation` state the status and reason, say the receipt is not review evidence, and name the recovery; the after phase prints that same field as its `next:` line.

Three refusals happen before the attempt is finished, so the attempt stays `awaiting_edit` and can be rerun after resolving the cause: no repository movement, changed analysis inputs ([Cargo.lock between the phases](#cargolock-between-the-phases)), and a `HEAD` that no longer descends from the prepared head ([Committing between the phases](#committing-between-the-phases)).

On no movement, `ripr continue` and the advanced after phase name the selected
attempt and its focused test surface from the retained validated packet, then
explain edit followed by retry and name a root/attempt-bound `ripr agent status`
command. An inline target keeps its existing `#[cfg(test)]` module restriction;
production code, the module declaration, and existing tests stay unchanged.
The original typed error stays intact. Recovery lines appear on stderr, in
`last_after_refusal.reason`, and in the advanced `--json` refusal's `narration`.
The façade keeps stdout empty on refusal, the attempt stays `awaiting_edit`, and
no receipt is issued. A successful focused-edit retry clears the refusal.

A failed, incomparable, or stale attempt is terminal: re-running its after phase or `ripr agent receipt` refuses. The recovery narration follows the verdict (#7204). When the cage refused paths, the after phase lists each refused path and the undo route: if you committed the test edit or a refused change, uncommit it first (for example `git reset --soft HEAD~1` when it is the last commit; the changes stay in the worktree); undo the refused changes and set the test edit aside, for example with `git stash`; while the gap still exists, run `ripr agent repair --root . --seam-id <seam-id> --phase before` to prepare a new attempt; restore the test edit, then run the new `--attempt` command. When the refusal is the inline test region reporting the selected file unparseable after the attempt's edit (the whole file is parsed, so the error may be in the new test or in production code beside it), the narration leads with the plain statement "`<file>` does not parse after this attempt's edit — fix the syntax error and start the attempt again." before that recovery detail (#8991). When the verdict is `Incomparable` with an empty violations list, nothing was refused and no undo is narrated: the narration names the incomparability cause — a before-phase baseline recorded `ambiguous: true` when the attempt's baseline artifact carries it — and routes to a fresh attempt from a clean state: set the test edit aside, run the `--phase before` command from the clean state, restore the test edit, then run the new `--attempt` command. Because an incomparable delta is never judged against the edit surface, an empty violations list is not a compliance finding: the narration also names the changed paths the cage did not evaluate and warns that a plain `git stash` leaves untracked files in place, so an outside-surface change is not silently carried into the next baseline.

RIPR does not select “the latest” attempt, reconstruct an attempt from mutable global files, or continue on partial evidence.

## Boundary

A repair attempt prepares and verifies evidence. RIPR does not author or apply the focused test edit, call an external model provider, run mutation testing, prove test adequacy or correctness, authorize merge, or turn static evidence into runtime proof.

### Inline test modules a repair cannot target (#5210)

Bounded repair authorizes whole test-surface files (`tests`/`test`
components, `*_test` and `*_tests` Rust/Python names, `test_*.py`,
TypeScript test files) and one narrower case: a production Rust file with
exactly one governed inline `#[cfg(test)]` module, where the edit is
confined to inserting new tests inside that module (see the exception
above and RIPR-SPEC-0181). A production file whose inline tests do not
meet that bar cannot start a bounded repair: no candidate module, more
than one candidate module, or an out-of-line `mod tests;`. Refusals stay
loud and typed on every surface:

- CLI: `ripr agent repair --phase before` refuses with `has no test file
  ripr can route a repair to` and names the packet field below;
- MCP: `ripr_prepare_repair` takes the same admission as the CLI: when the
  shared seam validator admits a seam whose one governed inline module is
  the fix site, the packet is ready with `allowed_edit_surface` the
  production file, an `inline_test_module` block naming the module, and a
  `must_not_change` statement confining the edit to new test functions in
  that module (#5516). Every case the CLI refuses (no candidate module, more
  than one, out-of-line `mod tests;`) stays `fix_site_not_test_surface` and
  creates nothing; earlier gates keep their own refusal reasons;
- pilot: the summary ranks seams for inspection by hand with no repair
  start, and the focused-test line names the missing test target;
- packet: `recommended_test.file` is `"not_applicable"` when no target
  was proposed; an ineligible inline-module proposal names the production
  file with target kind `NewInlineTestModule` and a demoted
  inspection-only task. Both states carry an empty
  `allowed_edit_surface` with the seam's production file under
  `forbidden_files`.

To gain a repair target for such a seam, keep exactly one inline
`#[cfg(test)]` module in the file, or add the focused test as a separate
test-surface file (a `tests/` path or `*_test.rs` name) in the crate that
owns the seam, then rerun pilot. Until then, inspect the ranked seams by
hand: they are still worth reading, just not repairable through RIPR.

### Line-ending-only changes

A file whose only change is its line endings is not counted as an edit when
Git itself normalizes that path (`core.autocrlf`, or a `text` attribute). A
checkout or `git stash pop` can rewrite CRLF bytes that way while `git status`
stays clean. The after phase lists such files in
`after.line_ending_only_paths`, beside the verdict rather than inside it, and
names them in one line that starts `not counted as edits:`. The list leaves the
bound delta digest and the receipt binding unchanged. A line-ending flip on a
path Git does not normalize is still an edit, and so is any real content change
to the same file.

### Replacing an issued compatibility receipt

An after phase can replace a previous attempt's issued compatibility receipt
at `target/ripr/reports/agent-receipt.json`. When that exact slot was already
bound by the finishing delta, `after.receipt_projection_predecessor` records
the validated predecessor in the same attempt store, the path kind, and its
executable state. Currentness recognizes only the producer's exact retained
replacement bytes, validates both terminal receipt/verify pairs, and requires
the original whole-delta commitment after reconstructing that one slot.
Missing or modified retained evidence, user-authored bytes at the same path,
tracked/authored/forbidden paths, and neighboring files do not gain an
exception. The predecessor can remain historical; no currentness recursion or
cross-store lookup occurs. No witness is added for an unowned projection.

For gap-bound attempts, exact receipt replacement and absent workflow
projections can coexist. Currentness checks both identities in the same
reconstructed whole delta, accepts only one matching projection candidate,
and validates declared retained gap evidence on every accepting route.
