pub(super) const REPORTS_HELP: &str = r#"Write reviewer-first report projections from explicit artifacts.

Usage:
  ripr reports index [--root PATH] [--reports-dir PATH] [--review-dir PATH]
                     [--receipts-dir PATH] [--workflow-dir PATH]
                     [--agent-dir PATH] [--pilot-dir PATH] [--ci-dir PATH]
                     [--out PATH] [--out-md PATH]
  ripr reports ci-packet [--root PATH] [--step NAME]... [--quiet]
                         [--suppression-policy PATH]
  ripr reports ci-summary [--full] [--root PATH] [--base-ref REF]
                          [--upload-sarif VALUE] [--gate-baseline VALUE]
                          [--comment-mode MODE]
  ripr reports gap-ledger --records PATH [--root PATH] [--out PATH]
                          [--out-md PATH]
  ripr reports gap-ledger --check-output PATH [--root PATH] [--out PATH]
                          [--out-md PATH]
  ripr reports gap-ledger --repo-exposure PATH [--root PATH] [--out PATH]
                          [--out-md PATH]
  ripr reports kani --input PATH --binding PATH [--root PATH] [--out PATH]
                    [--out-md PATH]
  ripr reports ts-limitations --check-output PATH [--root PATH] [--out PATH]
                              [--out-md PATH]
  ripr reports ts-false-actionable --corpus PATH [--root PATH] [--out PATH]
                                   [--out-md PATH]

Index options:
  --root PATH           Workspace root: names the workspace whose artifacts are
                        indexed and the base of the default artifact directories
                        and of the default and relative --out / --out-md paths.
                        Defaults to the current directory, then walks up to the
                        enclosing workspace or package, or the git top level;
                        `--root .` pins this directory. A typed *-dir flag is
                        read as typed from the current directory.
  --reports-dir PATH    Directory containing report artifacts. Defaults to
                        target/ripr/reports.
  --review-dir PATH     Directory containing PR guidance artifacts. Defaults to
                        target/ripr/review.
  --receipts-dir PATH   Directory containing receipt artifacts. Defaults to
                        target/ripr/receipts.
  --workflow-dir PATH   Directory containing workflow repair artifacts. Defaults
                        to target/ripr/workflow.
  --agent-dir PATH      Directory containing agent handoff artifacts. Defaults
                        to target/ripr/agent.
  --pilot-dir PATH      Directory containing pilot artifacts. Defaults to
                        target/ripr/pilot.
  --ci-dir PATH         Directory containing CI context artifacts. Defaults to
                        target/ci.
  --out PATH            JSON output path. Defaults to
                        target/ripr/reports/index.json.
  --out-md PATH         Markdown output path. Defaults to
                        target/ripr/reports/index.md.

CI packet options:
  --root PATH           Checkout to analyze and write target/ripr and target/ci
                        under. Defaults to current directory.
  --step NAME           Run only the named step (repeatable), still under its
                        condition, to reproduce one step locally.
  --quiet               Run every step with RIPR_QUIET=1, dropping their
                        progress and `wrote <path>` lines.
  --suppression-policy PATH
                        Suppression policy for check, review-comments and SARIF
                        steps. Overrides RIPR_SUPPRESSION_POLICY and the
                        configured [suppressions] path from ripr.toml.

CI summary options:
  --full                Preview the detailed report sections locally from the
                        same artifacts.
  --root PATH           Checkout whose target/ripr and target/ci artifacts to
                        read. Defaults to current directory.
  --base-ref REF        PR base branch named in the regeneration route. Defaults
                        to GITHUB_BASE_REF, then the event's default branch,
                        then main.
  --upload-sarif VALUE  `true` reports SARIF generation; anything else reports
                        the upload as disabled. Defaults to RIPR_UPLOAD_SARIF.
  --gate-baseline VALUE Non-empty when a gate baseline is configured. Defaults
                        to RIPR_GATE_BASELINE.
  --comment-mode MODE   Inline comment mode to report. Empty means off. Defaults
                        to RIPR_COMMENT_MODE.

Gap ledger options:
  --records PATH        Explicit GapRecord JSON, gap_records JSON, or fixture
                        corpus JSON.
  --repo-exposure PATH  Derive repo-scoped Rust GapRecords from
                        seams[].evidence_record.
  --check-output PATH   Derive PR-local presentation/output and Python repair
                        gaps from check JSON.
  --root PATH           Workspace root: the base of the default and relative
                        --out / --out-md paths. Defaults to the current
                        directory, then walks up to the enclosing workspace or
                        package, or the git top level; `--root .` pins this
                        directory. The source path is read as typed from the
                        current directory.
  --out PATH            JSON output path. Defaults to
                        target/ripr/reports/gap-decision-ledger.json.
  --out-md PATH         Markdown output path. Defaults to
                        target/ripr/reports/gap-decision-ledger.md.

Kani result options:
  --input PATH          Existing Kani native result JSON (schema 0.1.0).
                        Required.
  --binding PATH        Source, configuration and native-artifact binding JSON.
                        Required.
  --root PATH           Root for the bound source files. Defaults to current
                        directory.
  --out PATH            JSON report. Defaults to
                        target/ripr/reports/kani-import.json under --root.
  --out-md PATH         Markdown report. Defaults to
                        target/ripr/reports/kani-import.md under --root.

TypeScript limitation options:
  --check-output PATH   Existing `ripr check --json` output to aggregate.
  --root PATH           Workspace root label. Defaults to current directory.
  --out PATH            JSON output path. Defaults to
                        target/ripr/reports/typescript-limitations.json.
  --out-md PATH         Markdown output path. Defaults to
                        target/ripr/reports/typescript-limitations.md.

TypeScript false-actionable audit options:
  --corpus PATH         Existing TypeScript preview false-actionable audit
                        corpus JSON.
  --root PATH           Workspace root label. Defaults to current directory.
  --out PATH            JSON output path. Defaults to
                        target/ripr/reports/typescript-false-actionable-audit.json.
  --out-md PATH         Markdown output path. Defaults to
                        target/ripr/reports/typescript-false-actionable-audit.md.

The report-packet index is a read-only advisory map over explicit existing
RIPR artifacts. It groups reports by reviewer use, names the start-here
artifact, preserves gate-decision as the configured pass/fail authority,
lists missing expected surfaces with regeneration commands when known, and
does not rerun analysis, edit source, generate tests, call providers, run
mutation testing, publish inline comments, or make CI blocking by default.

The CI packet runs the RIPR steps of the `ripr init --ci github` workflow:
pilot, the agent-loop start, the PR diff capture and guidance, the inline
comment plan, SARIF and badge renders, the gate when RIPR_GATE_MODE is set,
the policy and PR ledgers, start-here, the report index, and the PR guidance
annotations. It reads the workflow settings (RIPR_GATE_MODE,
RIPR_GATE_BASELINE, RIPR_COMMENT_MODE, RIPR_UPLOAD_SARIF) and the GitHub
Actions run (GITHUB_EVENT_NAME, GITHUB_BASE_REF, GITHUB_EVENT_PATH,
GITHUB_REPOSITORY, GITHUB_ACTOR) from its environment. RIPR_PILOT_TIMEOUT_MS
(positive milliseconds) sets the pilot step's deadline as an explicit
`ripr pilot --timeout-ms` hard limit; unset keeps pilot's default deadline
and automatic extension, and an invalid value is refused. Each step prints as
a log group; an advisory step's failure is logged and the packet continues,
while a failed diff capture, gate evaluation, or (in a blocking gate mode)
PR guidance or SARIF render makes the command exit 2 after the rest of the
packet is written. A gate that blocked, with no other required failure, exits
3 instead, as `ripr gate evaluate` does. It reads no token and posts no PR
comments.

The CI summary prints the generated workflow's step summary as Markdown on
stdout, from the artifacts earlier steps wrote. It reads only; it never runs
analysis, edits source, or decides pass/fail, and a missing or malformed
artifact prints its regeneration route instead of failing.

The gap decision ledger command is a read-only advisory renderer for explicit
GapRecord input, existing repo-exposure evidence records, or check-output
repair findings. It normalizes supplied or derived gap records into JSON and Markdown,
summarizes projection eligibility, preserves gate-decision as the configured
pass/fail authority, and does not rerun hidden analysis, publish comments,
edit source, generate tests, call providers, run mutation testing, or change
default CI blocking.

The binding JSON requires schema_version ("ripr_kani_binding.v1"), repository,
run_id, artifact_sha256, source_files, context and selected_harnesses.
See the “Imported Kani observation” section of docs/OUTPUT_SCHEMA.md for the
field shapes, digest rules and replay command. A one-file binding example:
https://github.com/EffortlessMetrics/ripr/blob/main/docs/verification/kani-binding-v1.example.json

The Kani report imports existing native output and checks its supplied binding
against the selected source root. Explicit input and output paths are relative
to the invocation directory; only the default output paths are under --root.
Each option may appear once. Reports must have distinct paths and cannot
replace either input artifact or a checked source file. Malformed input or a
binding mismatch refuses the import before reports are written. Exit 0 means
the import completed, including when the retained native result reports
failure. Inspect both the
native outcome and its scope in the report. The supplied result remains
external_unattested: matching bytes do not authenticate verifier execution.
Import does not run Kani, grant static exposure, issue a repair receipt, or
establish specification adequacy.

The TypeScript limitation leaderboard is a read-only advisory renderer over
explicit check JSON. It aggregates TypeScript-family preview limitation evidence
by kind so operators can see the next analyzer backlog pressure. It does not
rerun analysis, execute TypeScript tests, edit source, generate tests, call
providers, run mutation testing, publish comments, change gates, or contribute
badge authority.

The TypeScript false-actionable audit report is a read-only advisory renderer
over explicit TypeScript-family preview audit corpus rows. It reports the
bounded false-actionable rate for rows that must remain non-actionable and does
not rerun analysis, execute TypeScript tests, edit source, generate tests, call
providers, run mutation testing, change gates, or contribute badge authority.
The corpus is a JSON object with `"schema_version": "0.1"`, `"kind": "typescript_preview_false_actionable_audit_corpus"`
and a `"cases"` array. Each case needs the string fields id, language,
risk_class, evidence_kind, disposition, gap_state, actionability_category,
authority_boundary, source_fixture and source_finding_id, the boolean fields
repair_packet_ready and must_remain_non_actionable, and may carry
static_limit_kind.
"#;
pub(super) const COVERAGE_GRIP_HELP: &str = r#"Report whether line coverage and behavior evidence moved together.

Usage: ripr coverage-grip frontier
           (--ledger PATH|--baseline-delta PATH|--zero-status PATH)
           [--coverage PATH] [--out PATH] [--out-md PATH]

Frontier options:
  --coverage PATH          Optional coverage summary JSON.
  --ledger PATH            Optional PR evidence ledger JSON from `ripr pr-ledger
                           record`.
  --baseline-delta PATH    Optional baseline-debt-delta JSON from `ripr baseline
                           diff`.
  --zero-status PATH       Optional RIPR Zero status JSON from `ripr zero
                           status`.
  --out PATH               JSON output path. Defaults to
                           target/ripr/reports/coverage-grip-frontier.json.
  --out-md PATH            Markdown output path. Defaults to
                           target/ripr/reports/coverage-grip-frontier.md.

The coverage/grip frontier report is read-only advisory evidence. It keeps
line execution coverage and RIPR behavioral grip movement as separate axes. It
does not treat coverage as adequacy, run mutation testing, change gate policy,
or make CI blocking by default.
"#;
pub(super) const ASSISTANT_LOOP_HELP: &str = r#"Produce or summarize advisory agent proof and proof-loop health.

Usage:
  ripr assistant-loop proof [--pr-guidance PATH] [--agent-packet PATH]
                            [--before PATH] [--after PATH] [--receipt PATH]
                            [--ledger PATH] [--coverage-frontier PATH]
                            [--gate-decision PATH] [--out PATH] [--out-md PATH]
  ripr assistant-loop health --proof PATH [--proof PATH ...] [--out PATH]
                             [--out-md PATH]

Proof options:
  --root PATH                 Workspace root: shown in the report and the base
                              of the default and relative --out / --out-md
                              paths. Defaults to the current directory, then
                              walks up to the enclosing workspace or package, or
                              the git top level; `--root .` pins this directory.
                              Artifact inputs are read as typed from the current
                              directory.
  --pr-guidance PATH          Optional PR guidance JSON from `ripr
                              review-comments`.
  --agent-packet PATH         Optional editor/agent handoff JSON from `ripr
                              agent brief`.
  --before PATH               Optional before repo-exposure JSON snapshot.
  --after PATH                Optional after repo-exposure JSON snapshot.
  --receipt PATH              Optional agent receipt JSON from `ripr agent
                              receipt`.
  --ledger PATH               Optional PR evidence ledger JSON from `ripr
                              pr-ledger record`.
  --coverage-frontier PATH    Optional coverage/grip frontier JSON.
  --gate-decision PATH        Optional gate-decision JSON from `ripr gate
                              evaluate`.
  --out PATH                  JSON output path. Defaults to
                              target/ripr/reports/test-oracle-assistant-proof.json.
  --out-md PATH               Markdown output path. Defaults to
                              target/ripr/reports/test-oracle-assistant-proof.md.

The assistant-loop proof report is read-only advisory evidence over explicit
Campaign 20 artifacts. It requires at least one supplied artifact input, joins
PR guidance, agent handoff packets, before and after static evidence, receipts,
and optional CI projection artifacts, and marks missing proof pieces as
incomplete or unknown. It does not rerun analysis, post comments, edit source,
generate tests, call a provider, run mutation testing, change gate policy, or
make CI blocking by default.

Health options:
  --root PATH                 Workspace root label. Defaults to current
                              directory.
  --proof PATH                Explicit test-oracle assistant proof JSON.
                              Repeatable.
  --out PATH                  JSON output path. Defaults to
                              target/ripr/reports/assistant-loop-health.json.
  --out-md PATH               Markdown output path. Defaults to
                              target/ripr/reports/assistant-loop-health.md.

The assistant-loop health report is read-only advisory evidence over explicit
test-oracle assistant proof JSON artifacts. It summarizes proof completeness,
missing inputs, static movement, recurring warnings, and bounded repair queues.
It does not rerun analysis, inspect source to infer missing data, edit source,
generate tests, call a provider, run mutation testing, change gate policy, or
make CI blocking by default.
"#;
pub(super) const FIRST_ACTION_HELP: &str = r#"Recommend the next focused test to add from existing review artifacts.

Usage: ripr first-action [--root PATH] [--pr-guidance PATH]
                         [--assistant-proof PATH] [--gap-ledger PATH]
                         [--gap-base REV] [--ledger PATH]
                         [--baseline-delta PATH] [--receipt PATH]
                         [--gate-decision PATH] [--coverage-frontier PATH]
                         [--editor-context PATH] [--out PATH] [--out-md PATH]

At least one artifact input is required. Each one below is individually
optional, but `ripr first-action` with none exits 2 rather than guessing where
artifacts live, so the paths printed in `ripr help --all` are examples of what
to pass, not defaults that are read for you.

Options:
  --root PATH                Workspace root label. Defaults to current
                             directory.
  --pr-guidance PATH         Optional PR guidance JSON from `ripr
                             review-comments`.
  --assistant-proof PATH     Optional proof JSON from `ripr assistant-loop
                             proof`.
  --gap-ledger PATH          Optional gap decision ledger JSON from `ripr
                             reports gap-ledger`.
  --gap-base REV             Require the Python preview ledger to match this
                             base and the current HEAD.
  --ledger PATH              Optional PR evidence ledger JSON from `ripr
                             pr-ledger record`.
  --baseline-delta PATH      Optional baseline-debt-delta JSON from `ripr
                             baseline diff`.
  --receipt PATH             Optional agent receipt JSON from `ripr agent
                             receipt`.
  --gate-decision PATH       Optional gate-decision JSON from `ripr gate
                             evaluate`.
  --coverage-frontier PATH   Optional coverage/grip frontier JSON.
  --editor-context PATH      Optional editor evidence context packet JSON.
  --out PATH                 JSON output path. Defaults to
                             target/ripr/reports/first-useful-action.json.
  --out-md PATH              Markdown output path. Defaults to
                             target/ripr/reports/first-useful-action.md.

The first-action report is a read-only advisory router over explicit existing
RIPR artifacts. It writes one next useful test action or one fallback reason
for developers, reviewers, or coding agents. It does not rerun analysis, post
comments, edit source, generate tests, call a provider, run mutation testing,
invent policy, or make CI blocking by default.

Start-here vocabulary:
  - safe next action means add one focused proof, refresh missing/stale/wrong-root/malformed evidence, or stop on no-action.
  - verify command, receipt command, and receipt path are static movement evidence, not runtime adequacy.
  - preview-limited evidence stays advisory and must show static limits before repair language.
"#;
pub(super) const CALIBRATE_HELP: &str = r#"Import cargo-mutants outcomes as advisory calibration over static evidence.

Usage: ripr calibrate cargo-mutants --mutants-json PATH
                                    --repo-exposure-json PATH
                                    [--format md|markdown|text|json]
                                    [--out PATH]

Options:
  --mutants-json PATH          cargo-mutants JSON file, or mutants.out directory
                               containing outcomes.json and/or mutants.json. A
                               mutants.json-only import counts unexecuted
                               candidates in matched_total.
  --repo-exposure-json PATH    RIPR repo-exposure-json snapshot to join against.
  --format FORMAT             md, markdown, text, or json. Defaults to md.
  --out PATH                  Write the rendered calibration report to a file
                              instead of stdout.

The calibration report is advisory. It imports already-produced runtime
mutation data and joins it to static seam evidence by seam_id first, then by
the unique innermost seam span that contains the mutant's span, then by
unambiguous file/line where no span decides. Equal or crossing spans stay
ambiguous. It does not run mutation testing, alter static classifications, or
configure CI policy.

Producing the input:
  Install cargo-mutants (`cargo install cargo-mutants --locked`) and run
  `cargo mutants` so it writes `mutants.out/`. Pass that directory,
  `mutants.out/outcomes.json`, or `mutants.out/mutants.json`. A
  mutants.json-only path counts unexecuted candidates in matched_total;
  those rows have no runtime observation and render as unknown /
  no_runtime_data. Pass outcomes.json, or a mutants.out directory that
  includes it, when the Summary counts should reflect observed runtime
  evidence. cargo-mutants selection flags only narrow its own run; ripr
  does not invoke it. The importer was validated against cargo-mutants
  27.1.0 `outcomes.json` and `mutants.json` shapes. A checked-in example
  ships in the ripr repository's calibration fixtures
  (runtime-mutants.json).

Limitation: the join matches by seam_id, span containment, or file/line. It
does not check that the cargo-mutants JSON and the repo-exposure snapshot
describe the same repository or commit. cargo-mutants outcomes.json does not carry a head SHA.
When the snapshot carries a head, ripr names that subject on stderr and in
the report's Provenance section (md) or provenance.disclosure field (JSON), so an
artifact saved with --out keeps the same caveat; when either artifact lacks
a head, ripr says so and asks you to ensure both artifacts are from the
same repository and adjacent commits. Matching heads still do not mean
matching working trees. A coincidental file:line from another subject can
still join, including with a high-signal confidence label.
"#;

#[cfg(test)]
mod tests;
