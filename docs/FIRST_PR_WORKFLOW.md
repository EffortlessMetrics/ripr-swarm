# First Successful PR Workflow

Use this when a team wants to try `ripr` on one real pull request and decide
whether the recommendation is useful enough to adopt. Stable Rust gaps are the
primary path; preview Python and TypeScript gaps can use the same workflow when
an explicit gap ledger already supplies advisory repair records.

The success condition is intentionally small:

```text
run ripr
-> read one repairable stable Rust gap or preview Python/TypeScript gap
-> add one focused test or output proof outside ripr
-> verify static movement
-> keep the receipt
```

This workflow is advisory. `ripr` does not edit source, generate tests, run
mutation testing, call providers, or make merge decisions by default.

If `ripr doctor --root PATH` finds an existing or stale start-here packet, its
refresh command keeps that selected repository even when pasted from another
directory, including roots that traverse a symlink before `..`. If the selected
directory can no longer be resolved, doctor withholds the refresh command and
asks you to restore access and retry. Use the labeled PowerShell form when one
is printed. This generic
refresh uses the repository's default base and `HEAD`; add explicit `--base REF`
and `--head REF` to keep a custom comparison. If no default base resolves,
first-pr reports the missing selection and leaves the existing packet unchanged.
The rooted recommended first check also keeps the physical selected directory;
missing-root recovery remains diagnostic and does not create a repository.
An unavailable root keeps its absolute input spelling, including `..`, rather
than redirecting recovery to a different directory through lexical cleanup.
A UTF-8 alias is retained when the physical directory name is not UTF-8. If
doctor cannot render a lossless rooted command, it asks for an alias instead of
printing a lossy replacement-character path.
That recovery is also the first action when no packet has been generated.

When Git preflight needs recovery, `start-here.md` keeps the reason and shows
the executable recovery steps separately. Use the labeled PowerShell form
when it follows a step; otherwise the step runs unchanged in Bash and
PowerShell, unless its PowerShell form is explicitly unavailable. The
missing-base fetch step names the selected repository with `git -C`, so it
also works from another directory. Run that step before the rerun step.

## 1. Pick One PR

Start with a normal PR where a reviewer can understand the intended behavior
change. Avoid the first run on:

- mechanical formatting-only changes;
- broad refactors with many unrelated seams;
- generated code;
- changes that require runtime mutation calibration to interpret.

The first successful PR should answer one reviewer question:

```text
Does the changed behavior have a meaningful test discriminator or checked
output proof?
```

## 2. Run The Pilot

From the PR checkout:

```bash
ripr pilot --root .
```

Read:

```text
target/ripr/pilot/pilot-summary.md
```

The pilot summary is the first screen. It should name the top actionable gap,
why it matters, and the related test to inspect when available. When the gap is
eligible for a repair transaction, it ends with the `ripr agent repair ...
--phase before` command for that seam (step 5). A run with no Rust seam and a
Python repair card instead ends with the card's route: `ripr first-pr`, the test
edit, the card's verify command, then the receipt command `first-pr` names.
Otherwise it ends with the snapshot commands in step 7.

If the pilot reports `partial`, use the retry command it prints. Do not guess
at cache or timeout settings.

## 3. Prefer A Gap Record When Available

When a gap decision ledger already exists, use it as the repair source:

```text
target/ripr/reports/gap-decision-ledger.json
target/ripr/reports/gap-decision-ledger.md
```

Gap records are the shared vocabulary behind PR repair cards, first-action
reports, agent packets, optional gates, and repo badge targets. A useful first
PR gap record should name:

- the gap kind;
- the scope;
- the repair route;
- the anchor;
- the verification command;
- whether it is eligible for PR comments, agent packets, gates, or badges.

If you only have repo exposure evidence, derive the conservative ledger:

```bash
ripr reports gap-ledger \
  --repo-exposure target/ripr/pilot/repo-exposure.json \
  --out target/ripr/reports/gap-decision-ledger.json \
  --out-md target/ripr/reports/gap-decision-ledger.md
```

For presentation/output-text changes or scoped Python/TypeScript repair-card findings,
derive the PR-local route from the checked JSON output (this route projects
presentation/output and Python/TypeScript/Perl findings only; a Rust-only
finding produces no record; for Rust findings read `ripr check` and start
`ripr repair` instead):

```bash
mkdir -p target/ripr/reports
ripr check --root . --format json > target/ripr/reports/check.json
ripr reports gap-ledger \
  --check-output target/ripr/reports/check.json \
  --out target/ripr/reports/gap-decision-ledger.json \
  --out-md target/ripr/reports/gap-decision-ledger.md
```

For scoped Python or TypeScript repair-routing cards, the public first-PR front
door can take the same saved check JSON directly and materialize the derived
ledger before it selects the top repair. Set `<base-ref>` to the repository's
actual PR base; `origin/main` is common but not universal:

```bash
ripr first-pr \
  --root . \
  --base <base-ref> \
  --head HEAD \
  --check-output target/ripr/reports/check.json
```

That path should produce `MissingOutputContract` with an `AddOutputGolden`
repair route when user-facing output changed without checked output evidence,
or a preview Python/TypeScript repair record with a verify command and
check-output receipt command when the saved card is actionable. It should not
turn generic `static_unknown` into an interruption.

## 4. Pick One Repairable Gap

Choose one actionable item. Prefer a gap that names a concrete repair:

- missing equality-boundary assertion;
- missing exact error variant assertion;
- missing exact return value assertion;
- missing field, object, side-effect, or mock expectation;
- missing checked output or golden fixture.

Skip report-only static limitations for the first PR unless the task is to
inspect an opaque helper, fixture, macro, or dynamic boundary. In particular,
an `opaque` seam is not a missing test: ripr saw a candidate path to it
that it does not trace, so read the test or function its limitation names, and
check whether a test really runs the seam, before writing anything. An `activation_unknown` seam is usually a tracing limit: check whether the
related test reaches the owner through its public path before adding any call
or test, and read the input it passes. Both readings are explained in
[Static Limits](STATIC_LIMITS.md#seam-readings-opaque-and-activation_unknown).

## 5. Copy The Work Packet

For a Rust seam, `ripr agent repair` runs steps 5 through 8 as one
transaction:

```bash
ripr agent repair --root . --seam-id <seam_id> --phase before
# add one focused test outside RIPR
ripr agent repair --root . --attempt <repair-attempt-id> --phase after
```

The before phase prints the after-phase command for that attempt as
`ripr continue --root <root> --attempt <repair-attempt-id>`, which runs the
same after phase as the `--phase after` line above; see
[Repair attempt identity](REPAIR_ATTEMPT.md). The lower-level packet, verify,
and receipt commands below remain available for gap-ledger records and explicit
control.

When the gap ledger selects no top gap, `ripr first-pr` reads the review cards
(`--review-comments`, default `target/ripr/review/comments.json`) and selects
the first card that carries `llm_guidance.repair_command`. `start-here.md`
then shows a `Start repair` line followed by the after-phase step (run the
`ripr continue ... --attempt` command the before phase prints; it verifies
movement and writes the receipt). The lower-level verify and receipt commands
follow as `Manual verify without a repair attempt (needs before and after snapshots taken around the test edit)` and `Manual receipt without a repair attempt (after the manual verify)`, not as peer steps: the manual verify
compares a before snapshot taken before the test edit with an after snapshot
taken after it, so it fails as printed on a checkout without them. Without a repair start, they read
`Verify after the test edit` and `Receipt after verify`, because neither can
run before the test edit. A `ripr receipt write` command printed there records
`--status not_run`, which is true when it runs as printed; a `Receipt status`
line follows it and says to pass `--status passed` when the verify command
exited 0 and `--status failed` when it did not, since only the reader knows
that outcome. That receipt records the verify status it is given and
re-checks nothing. On the Python and TypeScript preview route, when the check
report the gap came from is on disk, a `Static re-check after verify` line
follows: `ripr check ... --worktree --json > .../check.after.json && ripr
outcome --before .../check.json --after .../check.after.json`. It reads the
test edit even before it is committed and shows the gap under `Moved` or
`Removed` when its static evidence changed, under `Unchanged` when it did not;
a `Receipt boundary` line says so. That movement is static evidence, not a
runtime or mutation result. Rerunning `ripr first-pr` after the edit reports
the evidence as stale and prints a refresh that also passes `--worktree`, so
the next run selects the next open gap rather than the one just closed.
When a check-output ledger has no repairable row, first-pr does not turn that
absence into a current no-action claim: the preview/mixed corpus identity is
not yet available. It reports `source_currentness_unavailable`, retains
the input root separately from the selected root, and offers a fresh
selected-workspace check to inspect. If that fresh check still has no repairable
row, the limitation remains; a fresh check alone does not establish whole-corpus
currentness. A known distinct producer root instead reports `wrong_root`.
A check output that records a relative root such as `.` (a `ripr check`
run without `--root`) cannot be bound to the selected root, so first-pr
reports `check_output_relative_root`. When the selected head is the live
`HEAD`, it prints one command that writes a fresh `ripr check --json` with an
absolute root into its output directory and reruns first-pr on it. That
command never writes to the supplied file.

A JavaScript-flavoured TypeScript root can be the selected root. First-pr
accepts a root that no-config detection selects: a TypeScript project marker
at the root that the running RIPR binary supports, detectable TypeScript
source below `src` or `tests`, a qualifying package one level down, or a
`package.json` with JavaScript or TypeScript files at the root or under
`src/`, `lib/`, `test/`, `tests/`, `__tests__/` or `resources/` (the rule is in the
[language adapter contract](specs/RIPR-SPEC-0026-language-adapter-contract.md);
a `package.json` alone is not enough). When `ripr doctor` still detects
TypeScript or JavaScript and none of those selects the root, for example a
`package.json` whose TypeScript files are only under `app/`, first-pr reports
`typescript_project_marker_missing` and names the markers it accepts:
`tsconfig.json`, `jsconfig.json`, `deno.json`, or `deno.jsonc` (#10713,
#15649). A root that also looks
like a Python project keeps `wrong_root`. When
the producer root is missing, relative, or cannot be resolved, its identity is
unknown: first-pr must not offer a regeneration command that can overwrite the
supplied check output. This applies even when the ledger projects zero records;
only a verified same-root input can use its existing regeneration route. One
exception names no foreign file: a `--check-output` supplied as a plain
root-relative path is the selected root's own artifact, so its present artifact
keeps the anchored regeneration command, and a zero-record projection miss on
it keeps the blocked repo-exposure recovery; neither promotes its evidence.
When
the selected head is the live HEAD, the suggested command is a fresh default
worktree analysis for inspection, not a replay of the original mode or policy;
it does not redirect over the supplied input. Otherwise no live-worktree check
is offered: use a checkout at the selected head and the intended configuration.
`ripr pr-summary` carries the same start command as
its first local reproduction command, and its Markdown, like
`gate-decision.md`, follows the start with the after-phase step and the same
manual labels. The generated CI job summary leads its `First-run status` block
with it, and its `Agent review packet` block says no receipt is expected before
a repair and leads with the same start. Only cards past the fail-closed repair-packet flip carry the command;
first-pr copies it and never builds one from a seam id.

On a Rust root, first-pr does not report "no actionable gap" from cards it
could not use. When the cards are missing it stops with `missing_artifact`;
when they are unreadable, incomplete, or were built for another root, base, or
head it stops with the matching blocked state. Either way the next command is
the seam-level
`ripr review-comments --root . --base <base-ref> --head HEAD --out target/ripr/review/comments.json`.
On a fresh checkout that makes three regeneration steps before the start:
repo exposure, gap ledger, then review cards. The first run prints one command
(`Missing artifact`) and a `Later steps` line naming the rest in dependency
order, with the review-cards step marked as needed only when the gap ledger
names no repair start; rerun first-pr after each command to get the next one
(#11298). The packet JSON `selected.also_missing` keeps every later step with its
literal command. By default first-pr reads artifact presence only and runs none
of these commands itself. `ripr first-pr --run-chain` (#11720) is the opt-in that
runs the missing ones for you, in that order (the review cards only when the
gap ledger names no repair start), each exactly as printed with the resolved
`--base` and `--head`, then composes the packet. It runs analysis and
writes the missing artifacts under `target/ripr/`; it stops at the first failing
step, or a step that exits 0 without a non-empty parseable JSON artifact (exit 2,
no packet), and never regenerates an artifact that already exists. Each step is
bounded to 2 hours by default (`RIPR_FIRST_PR_RUN_CHAIN_STEP_TIMEOUT_SECS`, whole
seconds; `0` removes the bound; any other value that is not a whole number is
refused with exit 2 rather than read as unbounded): a step still running at its
bound is terminated, the failure names the step and `timed out after <N> second(s)`,
the files it newly created are removed, and the run exits 2 with no packet.
Only current cards that carry no repair start, or cards rendered from the gap
ledger, end in no-action; the reason says which.

A Rust root can also hold Python or TypeScript code. When `ripr.toml` enables
that language and the pull request changes such code (not only its tests) and no
`.rs` file or `Cargo.toml`, first-pr takes the gap ledger from `ripr check
--json`, as it does at a root without a Cargo package. When the pull request
changes Rust as well, the report reads the Rust files, and a no-action result
says that `ripr check` lists the other languages.

For a gap-ledger-backed task, create the focused agent packet:

```bash
mkdir -p target/ripr/agent
ripr agent packet \
  --root . \
  --gap-ledger target/ripr/reports/gap-decision-ledger.json \
  --gap-id <gap_id> \
  --json > target/ripr/agent/gap-packet.json
```

For older seam-backed flows, use the pilot packet or start a seam workflow:

```bash
ripr agent start --root . --seam-id <seam_id> --out target/ripr/workflow
```

Give a coding agent the bounded packet, not a broad instruction. It should know
the owner, changed behavior, related test, missing discriminator or output
proof, repair route, stop conditions, and verification command.
When the packet comes from the gap ledger, `llm_guidance.copyable_packet`
contains a pasteable Markdown work order with Task, Context, Repair,
Verification, Stop Conditions, and Do Not Do sections.

## 6. Add One Focused Proof

Write the test or output fixture outside `ripr`. Keep the change narrow:

- imitate the best related test when supplied;
- exercise the missing value, branch, variant, field, object, side effect, or
  output text;
- assert the behavior that would fail if the changed code were wrong;
- add or update the output/golden fixture when the repair route is
  `AddOutputGolden`;
- avoid unrelated refactors and production changes;
- avoid smoke-only assertions when `ripr` asked for a stronger discriminator.

Run the project tests or golden checks that normally validate the PR. Static
movement is not a replacement for the test suite.

## 7. Verify Movement

If you started a repair attempt in step 5, run the `ripr continue ... --attempt`
command its before phase printed. It captures the after snapshot, compares it,
and writes the verify and receipt artifacts; steps 7 and 8 need nothing else.

Without a repair attempt, capture the after snapshot with the command from the
pilot, first-action report, or agent packet. The common shape is:

```bash
ripr check --root . --mode draft --format repo-exposure-json > target/ripr/pilot/after.repo-exposure.json
```

Then compare before and after:

```bash
ripr outcome \
  --before target/ripr/pilot/repo-exposure.json \
  --after target/ripr/pilot/after.repo-exposure.json
```

Read the result conservatively:

| Movement | Meaning |
| --- | --- |
| `improved` | Static evidence got stronger for the selected behavior. |
| `resolved` | The visible gap no longer appears under current evidence. |
| `unchanged` | The test may be misplaced, too broad, stale, or beyond current static limits. |
| `regressed` | Static evidence got weaker; inspect before continuing. |
| `unknown` | Required before or after evidence is missing or not comparable. |

`ripr outcome` names these buckets `moved`, `unchanged`, `regressed`, `new`,
and `removed`, with gap movement `closed`, `opened`, `strengthened`, and
`weakened`; `ripr agent verify` reports `improved` and `resolved` counts. The
table above is the conservative reading of each.

For output-contract repairs, run the verification command from the gap record,
usually:

```bash
cargo xtask goldens check
```

## 8. Keep A Receipt

Keep the evidence for the route you actually ran:

| Route | What to retain |
| --- | --- |
| Repair attempt prepared before the test edit | The attempt ID, its retained before/after evidence and terminal artifacts, the after-phase result, and the actual project test result. |
| Manual snapshot comparison | The original before snapshot, the after snapshot, the `ripr outcome` Markdown or JSON, and the actual project test result. Optional agent verification follows the manual recipe below. |
| Preview gap or output-contract route | The gap's printed verification command and its observed result, plus the receipt command that the first-PR packet names. A supplied `--status` records your observation; it does not execute the test. |

For a prepared repair attempt, step 7 already writes the verify and receipt
artifacts. Inspect the exact attempt:

```bash
ripr agent status --root . --attempt <repair-attempt-id> --json
```

Use the ID and store printed by the before phase. Retain the whole attempt
directory; a later attempt can replace shared workflow files and
`target/ripr/reports/agent-receipt.json`. Follow the named recovery when the
after phase or status refuses. Do not overwrite retained artifacts with a
manually assembled pair or start a new before phase after the edit to claim
the original baseline. [Repair attempt identity](REPAIR_ATTEMPT.md) owns the
retained evidence and recovery contract.

For a manual comparison, attach the `ripr outcome` result to the PR or upload
it with the CI artifact packet. If an agent needs JSON, use the
[manual verification and receipt recipe](TARGETED_TEST_WORKFLOW.md#manual-agent-verification-and-receipts).
Use this workflow's before and after paths from step 7 in that recipe. The
default pilot and step 7 use `--mode draft`; keep that mode for the sibling
check instead of the targeted workflow's `ready` example. If you selected a
different mode, retain the mode of your original snapshots.
That recipe creates both the verification JSON and its required sibling
`analysis-outcome.json` through RIPR's real producers. A pair of snapshots
alone does not create a durable repair attempt. If the original before
snapshot is missing or incompatible, keep that limitation visible; capturing
a new snapshot after the edit cannot reconstruct it.

An agent receipt's process exit and JSON `status` have different meanings.
`status: advisory` records a complete validated static analysis outcome;
it does not say the project test ran, that the selected scope was nonempty,
or that the repair improved it. `incomplete` and `invalid` receipts are not
review evidence. Read `analysis_outcome_status`, `analysis_outcome_error`
and the recommended recovery, along with the actual movement and subject.
Missing directories, a missing sibling outcome, a limited or stale document,
and an ineligible attempt require different recoveries; the linked recipe
names them.

If you are working from VS Code, run `ripr: Show Status` after the receipt and
refresh. The editor can point to the validated first-pr packet, open the
Markdown packet, and copy the bounded summary or repair packet when the packet
matches the current workspace and diagnostic identity.

## 9. Add Advisory CI After One Manual Win

After one PR has a useful before/after receipt, add generated advisory CI:

```bash
ripr init --ci github
```

The generated workflow is advisory by default. It uploads pilot, agent, report,
workflow, and review artifacts; writes a PR summary; and keeps gate authority
separate. Do not make it blocking until the repository has reviewed its first
advisory baseline and explicitly opted into policy gates.

## What Success Looks Like

A successful first PR leaves this trail:

```text
pilot-summary.md
gap-decision-ledger.md, when available
one focused test or output fixture
after.repo-exposure.json
ripr outcome Markdown
optional agent-verify.json
optional agent-receipt.json with its sibling analysis-outcome.json
```

The reviewer should be able to say:

```text
ripr found one repairable stable Rust gap or preview Python/TypeScript gap.
We added one focused proof for that behavior.
The static evidence improved or resolved, or the checked output proof now exists.
The result is advisory, and runtime mutation testing remains optional follow-up.
```

## Surface Ownership

The first-run loop composes existing surfaces. Do not add a new artifact when
one of these already owns the job:

| Surface | Opens with | Owns | Does not own |
| --- | --- | --- | --- |
| First-run packet | `target/ripr/reports/start-here.md` | Top repairable stable Rust gap, preview Python/TypeScript gap, or no-action state, repair route, verify command, artifact links, advisory boundary. | Analyzer truth, gate authority, PR comments, source edits, generated tests. |
| First successful PR workflow | This document | Manual adoption path from one PR to one repair receipt. | Output schema contracts or editor behavior. |
| Quickstart | [Quickstart](QUICKSTART.md) | First-hour path selection across CLI, PR, editor, and agent use. | Full report topology. |
| Generated CI | [CI strategy](CI.md) | Advisory PR summary, artifact upload, start-here projection, optional gate artifact links. | Pass/fail authority unless an explicit gate-decision artifact owns it. |
| PR repair comments | [PR review guidance](PR_REVIEW_GUIDANCE.md) and [PR inline comment publisher workflow](PR_INLINE_COMMENT_PUBLISHER_WORKFLOW.md) | Bounded repair cards from existing review-comment artifacts when explicitly configured. | Free-form review, branch protection, default blocking. |
| Editor handoff | [Editor first-pr bridge workflow](EDITOR_FIRST_PR_BRIDGE_WORKFLOW.md) | Read-only projection of existing first-pr packets into saved-workspace editor status and actions. | Producing first-pr packets or PR/CI artifacts. |
| Agent packet | [LLM operator guide](LLM_OPERATOR_GUIDE.md) | Bounded work order with task, context, repair, verification, stop conditions, and non-goals. | Provider calls, generated tests, or source edits. |
| Badge endpoints | [Badge policy](BADGE_POLICY.md) and [verification contracts](verification/) | Repo-scoped public trust markers. | PR-local test adequacy or runtime mutation proof. |
| Gate decision | [Calibrated gate policy](CALIBRATED_GATE_POLICY.md) and [blocking readiness](BLOCKING_READINESS.md) | Explicit pass/fail authority when a repository opts into a gate mode. | Start-here summaries, comments, or badges. |

Implementation and cleanup follow-up lives in
[`plans/adoption-integration-cleanup/`](../plans/adoption-integration-cleanup/).

## Related Docs

- [Quickstart](QUICKSTART.md) covers first-hour paths for CLI, CI, editor, and
  agent users.
- [First successful PR demo](demo/first-successful-pr.md) shows the checked
  boundary-gap, output-contract, preview Python, preview TypeScript, no-action,
  and blocked fixture cases.
- [Editor first-pr bridge workflow](EDITOR_FIRST_PR_BRIDGE_WORKFLOW.md)
  explains the VS Code handoff from local receipt to `start-here` packet.
- [First useful action workflow](FIRST_USEFUL_ACTION_WORKFLOW.md) explains the
  artifact router that can pick the next bounded action.
- [Targeted test workflow](TARGETED_TEST_WORKFLOW.md) is the deeper
  before/after evidence loop.
- [PR review guidance](PR_REVIEW_GUIDANCE.md) explains repair-card comments and
  summary-only fallback.
- [Support tiers](status/SUPPORT_TIERS.md) explains current maturity,
  preview, blocked, and advisory boundaries.
