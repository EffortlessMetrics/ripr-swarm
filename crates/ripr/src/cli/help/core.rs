pub(super) const INIT_HELP: &str = r#"Write an optional repo policy file (ripr.toml) and, with --ci, a non-blocking advisory CI preset.

Usage: ripr init [--root PATH] [--ci github|gitlab] [--mcp]
                 [--agents claude|codex|cursor|all] [--dry-run] [--force]

`ripr init` is optional. It writes the built-in defaults to a repo-local
ripr.toml so teams can commit, review, and tune policy. Missing ripr.toml is
the normal first-run state and uses the same defaults. Running `ripr init` does
not unlock basic CLI, editor, or pilot usefulness.

Options:
  --root PATH      Workspace root where ripr.toml should be written. Defaults to
                   current directory.
  --ci PROVIDER    Also write an advisory CI preset: github writes
                   .github/workflows/ripr.yml; gitlab writes .gitlab-ci.yml with
                   a merge-request check and review-comments flow.
  --mcp            Also add the ripr MCP server to .mcp.json (Claude Code
                   project config). Other servers in an existing file are kept;
                   an existing `ripr` entry is kept unless --force; a symlink or
                   a file that is not a JSON object is refused. The file is
                   rewritten with sorted keys. Like --ci, --mcp keeps an
                   existing ripr.toml and --force does not reset it. With codex,
                   --mcp also writes .codex/config.toml, which Codex loads in a
                   trusted project; an existing file is only appended to, and an
                   existing `ripr` server is kept, even with --force.
  --agents TARGET  Also add a short ripr loop (find a gap, write a test, verify,
                   explicit done and stop rules) for your coding agent: claude
                   -> CLAUDE.md, codex -> AGENTS.md, cursor ->
                   .cursor/rules/ripr.mdc, all -> all three. Repeatable. The
                   text goes in a marked section appended to your file; your
                   other content is never touched, a rerun changes nothing,
                   and an edited section is kept unless --force refreshes it.
                   A symlink, an unreadable file or an unterminated marker is
                   refused. With cursor, --mcp also writes .cursor/mcp.json.
                   On its own (no --ci or --mcp), --agents does not create
                   ripr.toml; run plain `ripr init` for a policy file.
  --dry-run       Show the plan and the file bodies without writing anything.
                   Resolves the same preconditions as the real run, so it
                   fails the same way (existing file without --force, root
                   that is not a directory) instead of reporting success.
  --force          Replace what init would otherwise refuse or keep. Plain `ripr
                   init --force` resets an existing ripr.toml. With --ci, --mcp
                   or --agents, ripr.toml is always kept; --force then only
                   replaces the generated workflow, the `ripr` entry in
                   .mcp.json, or the marked agent section.

Generated config:
  - uses draft analysis mode and includes unchanged tests
  - shows actionable weak or missing seams with default severities
  - hides seams whose configured severity is off
  - records the built-in saved-workspace LSP seam diagnostic default
  - remains advisory and does not configure CI blocking or mutation execution

Generated GitHub workflow (--ci github):
  - installs ripr and runs `ripr reports ci-packet` for the PR evidence packet
  - uploads report artifacts and writes a reviewer-oriented advisory summary
  - optionally renders inline review comments (RIPR_COMMENT_MODE=inline)
  - renders and uploads diff/repo SARIF only while RIPR_UPLOAD_SARIF is true
  - uses continue-on-error for advisory RIPR work and upload steps
  - does not enable baseline failure policy by default

Generated GitLab pipeline (--ci gitlab):
  - runs on merge-request pipelines only with allow_failure: true
  - installs the pinned ripr release, runs `ripr check` and `ripr review-comments`
  - uploads target/ripr/** artifacts for review (no SARIF or MR comment publishing)
"#;
pub(super) const CONFIG_HELP: &str = r#"Validate the repository's ripr.toml without running workspace probes.

Usage: ripr config validate [--root PATH]

Options:
  --root PATH  Workspace root. Defaults to the current directory, then walks up
               to the enclosing workspace or package, or the git top level,
               as `ripr check` does; `--root .` pins this directory.

The command uses the same ancestor-aware loader as analysis and fails with the
path-qualified parser or policy error. Unknown keys and wrong-typed values
are reported together in one run, in file order (up to 64; the count line
then says "at least"); errors found after parsing (an
unknown severity value, a path rule) appear one at a time once those are
fixed. A missing ripr.toml follows the normal
built-in-defaults path; use `ripr init` when you want to materialize those
defaults into a file. It also checks the suppressions manifest the config
selects: a configured [suppressions] path that does not exist fails, and a
present manifest (default .ripr/suppressions.toml) must parse.
Exact-path keys (analysis.production_like_targets, analysis.test_harnesses
target, languages.*.handwritten_files) must each name a file under the root.
Use `ripr config show` to inspect the resolved root, active languages, and
effective settings.
"#;
pub(super) const CONFIG_SHOW_HELP: &str = r#"Show effective configuration and where language settings come from.

Usage: ripr config show [--root PATH] [--json]

Options:
  --root PATH  Workspace root. Defaults to the current directory, then walks up
               to the enclosing workspace or package, or the git top level;
               `--root .` pins this directory.
  --json       Print the effective configuration as JSON.

Read-only inspection of the resolved workspace root, governing ripr.toml (or
built-in defaults), active languages and whether each is `explicit` or
`auto-detected`, effective analysis.mode, analysis.include_unchanged_tests,
analysis.base_ref, oracles, severity, lsp, reports.max_related_tests,
suppressions.path and [typescript]. Also listed when the file sets them:
analysis.production_like_targets, analysis.test_harnesses, the [languages.*]
tables, [perl], [profiles.bun_ub] and [[overrides]]. Exits 0 on valid
configuration and 2 on invalid configuration or usage errors.
"#;
pub(super) const PILOT_HELP: &str = r#"Find the top test gap in this repo and write a packet you can act on.

Usage: ripr pilot [--root PATH] [--base REV] [--out PATH] [--mode MODE]
                  [--max-seams N] [--timeout-ms MS] [--format FORMAT] [--quiet]

Options:
  --root PATH       Workspace root. Defaults to the current directory, then
                    walks up to the enclosing workspace or package, or the git
                    top level; `--root .` pins this directory.
  --base REV        Base for the current change, as `ripr check --base`
                    takes it. Defaults to the detected default branch.
  --out PATH        Output directory for the pilot packet. Defaults to
                    target/ripr/pilot under the resolved root (`--root .` pins
                    this directory). A relative --out resolves against the
                    current directory, not the root.
  --mode MODE       instant, draft, fast, deep, or ready. Defaults to draft
                    unless ripr.toml sets one.
  --max-seams N     Maximum ranked gaps in the pilot summary. Defaults to 5.
  --timeout-ms MS   Maximum analysis budget before writing a partial summary.
                    Defaults to 30000; when the default passes, the same run
                    continues for up to 240000 more (270000 ms total from start,
                    plus up to about 5 s of cancel grace before the partial
                    summary is written). An explicit value is a hard limit with
                    no extension. Milliseconds, unlike `ripr check --timeout
                    SECS`; 0 is refused.
  --format FORMAT   human (default) or json. `--format json` writes the same
                    pilot-summary.json document to stdout and suppresses the
                    human terminal; packet files are still written.
  --quiet           Suppress analysis progress and heartbeats on stderr. Does
                    not change the pilot packet, exit codes, or error reporting.

Progress:
  Long-running pilot analysis writes producer stages to stderr as
  `ripr progress: <stage> [repo]` and, while a stage stays active, throttled
  `still active after <elapsed class>` heartbeats, exactly as `ripr check`
  reports them, including `processed_<n>_of_<total>` once the inventory has
  an honest seam denominator. Non-TTY / CI output is newline-delimited with
  no control sequences and starts after the first 2s of a run; stdout and the pilot packet stay byte-clean. When
  the default timeout passes, the same run continues under the same progress
  stream. `--quiet` turns this stream off.

Environment variables:
  RIPR_PILOT_MAX_COLD_FILES     Maximum selected Rust files on a classified cache miss.
                                 Unset by default. An exact cache hit can serve any size.
  RIPR_PILOT_SEAM_BUDGET        Maximum gaps written to pilot artifacts (repo-exposure.json,
                                 agent-seam-packets.json). Default: 2000. Set to 0 to disable
                                 the budget and write all gaps (may produce very large files).
                                 When the budget is applied, both artifacts include a
                                 limitations[] disclosure naming the env var and a repair route.
  RIPR_PILOT_REPO_EXPOSURE_BYTES Byte budget for the entries in repo-exposure.json. Default:
                                 8000000 (the entry count alone let it reach 13 MB). A cut sets
                                 run_status limited_repo_exposure_bytes, reports the rendered
                                 and total counts in limitations[] and pilot-summary.json, and
                                 `ripr outcome` refuses the file. Set to 0 to write every entry.
  RIPR_PILOT_PACKET_BUDGET      Maximum packets in the pilot packet file. Default: 3, with
                                 actionable packets first, so the file stays small enough to
                                 read. Set to 0 to write every packet (often 2-4 MB). When the
                                 bound cuts, limitations[] reports packets_emitted and
                                 packets_eligible. The `ripr check` packet format is unaffected
                                 and writes the full set.
  RIPR_REPO_EXPOSURE_SEAM_LIMIT Maximum gaps analyzed and ranked in one pilot run.
                                 Default: the pilot seam budget (2000), so pilot does not
                                 classify seams it would not rank; `ripr check` keeps 10000.
                                 Set to 0 to analyze every seam. When the
                                 limit cuts the ranking, the terminal and summary state
                                 the summary reports how many spots were ranked, and actionable totals become
                                 lower bounds until you raise or remove the limit.
  RIPR_GIT_TIMEOUT              Cooperative deadline in seconds for each git invocation
                                 in the current-change discovery path, exactly as `ripr
                                 check` uses it. When the deadline trips, the pilot
                                 scope line reads `current change: git timed out`
                                 (pilot keeps fixed phrases for determinism; the
                                 machine-readable git_invocation_timeout name is what
                                 `ripr check` reports). 0 disables the deadline.
                                 Invalid values are rejected. Default: 300 (5 minutes).

Outputs:
  - repo-exposure.json and repo-exposure.md
  - agent-seam-packets.json
  - pilot-summary.json and pilot-summary.md

The pilot packet is advisory. It reports saved-workspace static gap evidence
and points to one next focused test action; it does not run mutation testing,
edit source files, or configure CI policy. If analysis exceeds the timeout,
pilot-summary.json and pilot-summary.md are written with status=partial and an
explicit retry command.

Timeout exit-code contract: a timeout partial run still exits 0 — the packet,
not the exit code, is the verdict, and a stderr line discloses this at the
time it happens. CI must gate on pilot-summary.json's top-level `status`
field (`complete` vs `partial`), never on the exit code alone, or a timed-out
run reads as success.
"#;
pub(super) const OUTCOME_HELP: &str = r#"Compare before/after static evidence after adding a focused test.

Usage: ripr outcome --before PATH --after PATH [--format md|markdown|text|json]
                    [--out PATH]

Options:
  --before PATH    Static snapshot before the focused test: repo exposure or
                   check JSON.
  --after PATH     Static snapshot after the focused test: repo exposure or
                   check JSON.
  --format FORMAT  md, markdown, text, or json. Defaults to md.
  --out PATH       Write the rendered receipt to a file instead of stdout.

The outcome receipt is advisory. It compares static repo-exposure snapshots by
seam_id and check-output snapshots by canonical_gap_id, then reports moved,
unchanged, regressed, new, and removed gaps or seams. Rust `ripr check --json`
findings carry canonical_gap_id and are compared by it. Check output whose
findings carry no canonical_gap_id is refused rather than compared; repo
exposure carries no Python or TypeScript seams, so preview findings without a
canonical_gap_id have no comparable receipt. The
review receipt summarizes what changed, what RIPR flagged before, which focused
proof signals moved, what remains weak or unknown, and what reviewers should
inspect or avoid inferring. It does not run analysis, edit source, generate
tests, run mutation testing, claim runtime correctness or coverage adequacy,
approve merges, or decide CI policy.

The comparison matches seams/findings by id. It reports the commit named by
head.commit in check JSON or artifact.repository.head in repo-exposure JSON.
A matching SHA alone cannot establish repository identity or identical working
trees. Missing, malformed, and conflicting heads are disclosed in the receipt
and on stderr.
"#;
/// The one-screen default for `ripr check --help` (#8158 item 2). The
/// exhaustive reference stays in [`CHECK_HELP`], reachable with `--help --all`;
/// flag mining for typo suggestions and the help tests read the full text.
pub(super) const CHECK_HELP_SHORT: &str = r#"Analyze the current diff and name the changed behavior your tests may not catch.
Default build: Rust, with Python, TypeScript and JavaScript in preview.

Usage: ripr check [OPTIONS] [PATH...]

Common options:
  --base REV        Compare against this revision. Default: the origin/HEAD
                    ref, then origin/main, origin/master, main, master.
  --diff PATH       Read a diff file instead of running git diff (`-` = stdin).
  --worktree        Include staged and unstaged tracked edits (default if any).
  --committed       Compare committed history only (base...HEAD).
  --format FORMAT   human (default); human-full lists every finding with
                    drill-in commands; json (or --json) for scripts and CI;
                    json-terse has the same findings, much shorter, for agents;
                    agent gives compact triage; github/sarif for annotations.
  --mode MODE       instant, draft (default), fast (same as draft), deep, or
                    ready: how much is indexed (never changes a class).
  --root PATH       Workspace root. Default: the current directory, then walks
                    up to the enclosing workspace or package, or the git top
                    level (never past the repository); `--root .` pins it.
  --quiet           Hide progress lines on stderr. Progress never shows a
                    percentage or ETA for an unknown total, nor a speed claim.
  --timeout SECS    Seconds for analysis (default 600, 0 = none; repo-wide
                    formats ignore it). Loading the diff counts; each git call
                    has its own timeout. If it times out, raise it or pass 0.
Exit status: 0 for a completed run, including findings that are `exposed` or
weak. `unsupported_input` reports exit 2, as do usage errors. Do not build a CI
gate on check's exit code; run `ripr gate evaluate` (exit 3 on `blocked`).
Examples:
  ripr check src/lib.rs     Only that changed file (same as --path).
  ripr check --base origin/main --json --quiet
                            --json on a pipe is already quiet; --quiet also
                            silences a terminal.
  ripr capabilities         Language support and limits for this build.
More: `ripr check --help --all` lists every option, format and env variable."#;
pub(super) const CHECK_HELP: &str = r#"Analyze a diff or workspace and emit findings in human, JSON, SARIF, or badge form.
The default build checks Rust, with Python, TypeScript and JavaScript in preview.
Run `ripr capabilities` for this build's language support and limits.

Usage: ripr check [OPTIONS] [PATH...]

Options:
  --root PATH              Workspace root. Defaults to current directory, then
                           walks up to a Cargo.toml containing [workspace];
                           without one, to the nearest Cargo.toml or the git
                           top level. The walk never leaves the git
                           repository. A moved root is disclosed on stderr.
                           When that move skips a closer ripr.toml, stderr
                           names both files and which one governed. Recovery
                           is `--root .` from that directory.
  --base REV               Base revision for git diff. When omitted, ripr uses
                           the local origin/HEAD ref, then origin/main,
                           origin/master, main, and master in order; when none
                           of those resolves, the analysis does not run. The
                           diff ends at HEAD on a clean tree and at the working
                           tree when it has uncommitted changes (see
                           --worktree and --committed); the human, JSON,
                           GitHub, and SARIF outputs name the base and head
                           that were analyzed.
  --diff PATH              Read a unified diff file instead of running git diff.
                           Use --diff - to read from stdin (e.g.
                           `git diff origin/main | ripr check --diff -`).
  --candidate-tree TREE    Analyze exactly this immutable Git tree object.
                           TREE is a full object ID, or HEAD for the tree of
                           the current commit, resolved when the check starts;
                           outputs record the tree object ID.
                           Derives the diff from Git objects alone; the
                           worktree and index are never consulted. Mutually
                           exclusive with --diff and --base.
  --candidate-base BASE    Base treeish for --candidate-tree (a commit, tag,
                           or tree OID). Defaults to the repository's empty
                           tree.
  --path GLOB              Analyze only changed files matching GLOB
                           (repeatable). A repository-relative file, directory
                           or glob: `src/lib.rs`, `crates/api`, `src/**/*.rs`.
                           Applied before the diff-size limits, so they measure
                           only the chosen files. Changed files outside the
                           scope are named in a requested_scope_excluded
                           scope note and have no finding; the outcome stays
                           complete. Built-in generated skips still make the
                           run partial. A scope that
                           leaves no changed file is an error. Not supported
                           for repo-scoped formats. A bare PATH argument
                           (`ripr check src/lib.rs`) is the same as --path,
                           and may also be an absolute path under the root or
                           an existing path relative to the current directory.
                           Patterns match letter case exactly.
  --exclude GLOB           Skip changed files matching GLOB (repeatable;
                           wins over --path). Same pattern shapes, same
                           disclosure as --path.
  --worktree               Diff the base revision against the live working tree
                           instead of HEAD, including staged and unstaged
                           tracked edits. This is already the default when the
                           tree has staged or unstaged tracked edits;
                           untracked files never select it and stay out of
                           the diff until staged (`git add -N`).
                           Cannot be combined with --diff.
  --committed              Diff committed history only (base...HEAD) even when
                           the working tree has uncommitted changes; the
                           output then notes that those edits were not
                           analyzed. Cannot be combined with --worktree,
                           --diff, --candidate-tree, or repo-scope formats.
  --legend                 Print the Evidence stage and summary definitions in
                           the human output (a lookup: it does not record the
                           first run). They are shown on the first run in a
                           build tree; later runs keep one pointer line. No
                           effect on other formats.
  --color WHEN             When to style the human report: auto (only on a
                           terminal), always, or never. The flag wins over
                           the RIPR_COLOR environment variable; NO_COLOR
                           turns styling off under every choice. Machine
                           formats are never styled. See ADR 0029.
  --mode MODE              How much of the workspace is indexed: instant
                           (changed files only, cheapest), draft (packages the
                           diff touches; the default), fast (same as draft for
                           now), deep and ready (whole workspace, slowest).
                           Modes never change what an exposure class means. Cost
                           class: whole-workspace modes (deep, ready) can take
                           roughly an order of magnitude longer than the
                           diff-scoped modes (instant, draft, fast) on large
                           workspaces. See the analysis modes guide:
                           https://github.com/EffortlessMetrics/ripr/blob/main/docs/CONFIGURATION.md#analysis-modes
  --format FORMAT          Output format. Defaults to human.
                           Choose by task: eye review -> human (the default);
                           every finding with drill-in commands -> human-full;
                           machine consumer (jq, CI scripts) -> json (--json);
                           same document with less whitespace for a machine
                           -> json-compact;
                           same findings, shorter and without the ripr
                           repair command, for a coding agent -> json-terse;
                           shortest report for a coding agent -> agent;
                           one sorted path:line:col gap line per actionable
                           finding, nothing for exposed -> missed-txt;
                           file annotations in Actions logs -> github; code
                           scanning upload -> sarif (bounded minified:
                           sarif-compact); README badge ->
                           repo-badge-shields (repo ledger); PR/CI status
                           badge -> badge-shields (diff); whole-repo
                           inventory -> repo-exposure-json; agent repair
                           evidence -> agent-seam-packets-json. Groups:
                             Analysis (diff-scoped):
                               human, human-full, json, json-compact,
                               json-terse, github,
                               sarif, sarif-compact, agent, missed-txt,
                               check-findings-json (identified snapshot
                               for `agent verify`)
                             Badge (diff-scoped, for PR/CI status):
                               badge-json, badge-shields,
                               badge-plus-json, badge-plus-shields
                             Repo-scope (full-repo analysis):
                               repo-seams-json, repo-seams-md,
                               repo-exposure-json, repo-exposure-summary-json,
                               repo-exposure-md, repo-sarif, repo-sarif-compact,
                               repo-badge-json, repo-badge-shields,
                               repo-badge-plus-json, repo-badge-plus-shields
                             Agent (machine-readable repair evidence):
                               agent-seam-packets-json
                           missed-txt prints `path:line:col: <classification>
                           <probe family>: <expression> -> <missing
                           discriminator>` for each candidate-actionable,
                           unsuppressed, non-exposed finding, sorted; exposed
                           findings print nothing. Static classification only;
                           no runtime mutation outcome is claimed.
                           json-compact is the same check document as json,
                           with only insignificant whitespace removed and one
                           final newline. Evidence, source identity, actions,
                           limitations, refusal documents and exit codes stay
                           unchanged. It uses the same pre-compaction findings
                           budget, not extra findings bought by smaller output.
                           It is not the summarized agent format or the
                           identified check-findings-json verification artifact.
                           badge-plus-* and repo-badge-plus-* formats read
                           target/ripr/reports/test-efficiency.json when present;
                           missing input renders a neutral "needs test-efficiency"
                           badge and warns on stderr. No public ripr command
                           writes that file yet; hand-author the documented
                           minimum shape from real test measurements or wait
                           for the portable producer (not shipped yet).
                           See the badge adoption guide:
                           https://github.com/EffortlessMetrics/ripr/blob/main/docs/BADGE_ADOPTION.md
                           repo-* and agent-seam-packets-json formats render
                           against the full repo baseline; the non-repo badge-*
                           formats remain diff-scoped.
  --gap-ledger PATH        For repo-badge-* formats only, render badge counts
                           from explicit gap-decision-ledger projection targets
                           instead of seam-native/test-efficiency counts.
  --json                   Shortcut for --format json.
  --no-unchanged-tests     Limit the index to changed Rust files.
  --perl-facts PATH        Use the explicit Perl facts packet as the
                           analysis input for Perl files.
  --suppression-policy PATH
                           Apply a suppressions TOML (same schema as
                           .ripr/suppressions.toml) to the findings-based
                           formats (human, human-full, json, json-compact,
                           github, missed-txt, agent) and to sarif and
                           sarif-compact. exposure_gap entries select
                           findings by finding_id, by path + function, or by
                           a path glob (with optional static_class
                           narrowing). Suppressed findings stay visible in
                           JSON with suppressed: true and in SARIF with a
                           suppressions entry; per-class summary counts cover
                           unsuppressed findings only. `--format agent`
                           keeps unsuppressed findings in the bounded body
                           and records the explicit policy on `policy=`,
                           `suppressed=` and `policy_warning=` lines.
                           Relative PATH resolves against --root; a missing
                           or malformed policy fails the run. Every other
                           format (json-terse, badge and repo formats)
                           refuses the flag as a usage error. Without the
                           flag, sarif, sarif-compact, every badge format and
                           repo-exposure-summary-json read [suppressions] path from
                           ripr.toml (default .ripr/suppressions.toml); the
                           flag replaces that file for sarif.
  --output-dir DIR         With a named --diff file, write native badge.json,
                           detail.json and human.txt from one analysis. DIR must
                           be new (parent exists). Verify manifest.json and
                           member hashes before consuming the set. Does not
                           combine with --format/--json, scope switches,
                           --gap-ledger, --write-artifact or
                           --suppression-policy. Bounded input inventory refuses
                           drift, nonregular files and external module reads.
                           See the output schema guide:
                           https://github.com/EffortlessMetrics/ripr/blob/main/docs/OUTPUT_SCHEMA.md
  --write-artifact PATH    Write a full-fidelity check artifact (schema
                           ripr-check-artifact-v2) for later
                           `ripr explain --from PATH` /
                           `ripr context --from PATH` reuse. The artifact
                           records the complete finding set plus the input
                           identity (diff bytes hash, root, mode, languages,
                           analysis options, config identity, analyzer
                           version). It is a local, disposable derivative:
                           never a gate, badge, or proof input. Diff-scoped
                           findings runs only, including --worktree runs
                           (the recorded base-to-worktree diff is re-resolved
                           at reuse time; a changed worktree is refused by the
                           diff bytes hash); not supported for repo-scoped
                           formats, --gap-ledger, or managed [perl] producer
                           packet generation (pass --perl-facts PATH
                           explicitly instead).
                           Stdin (--diff -) is not supported: save stdin to
                           a named diff file and pass --diff PATH instead.
  --git-timeout SECS       Cooperative deadline in seconds for each git
                           invocation in the diff-load path. A git command
                           that exceeds the deadline is terminated and the
                           error names git_invocation_timeout. 0 disables
                           the deadline. Default: 300 (5 minutes). Also
                           settable via RIPR_GIT_TIMEOUT env var.
  --timeout SECS           Analysis-worker wall-clock budget in seconds (not
                           the repo-wide repo-exposure and seam formats).
                           Pre-analysis git work and post-analysis rendering
                           are outside this budget; git-backed diff loading
                           inside the worker counts against it, and each git
                           invocation is bounded separately by RIPR_GIT_TIMEOUT.
                           When the analysis worker exceeds it, check stops and
                           refuses with analysis_timeout: no findings are
                           produced and the result is never a clean pass. 0
                           disables the budget. Default: 600 (10 minutes). Also
                           settable via RIPR_CHECK_TIMEOUT env var.
  --quiet                  Suppress analysis progress and heartbeats on
                           stderr. Does not change machine stdout, exit
                           codes, or error reporting.
  --all                    With --help: print this exhaustive reference
                           instead of the one-screen summary.

Exit status:
  Complete and partial_with_limitations reports exit 0, including findings
  that are `exposed` or weak. A non-zero exit means the analysis did not
  complete, not that it disapproved of the diff.
  `unsupported_input` reports exit 2 after the original report is written;
  limitations and recovery routes remain available in that report. Usage and
  operational errors also exit 2.
  Empty input is complete no_scope (exit 0). Read the outcome in the JSON to
  distinguish partial analysis from complete analysis; a successful exit
  alone does not establish complete scope or a clean gate. Blocking belongs
  to `ripr gate evaluate` (exit 3 on `blocked`). Do not build a CI gate on
  check's exit code; read its output, or run the gate.

Progress:
  Long-running check analysis writes producer stages to stderr as
  `ripr progress: <stage> [<scope>]` and, while a stage stays active,
  throttled `still active after <elapsed class>` heartbeats. When a
  repo-inventory walk has an honest seam denominator, those lines also
  carry `processed_<n>_of_<total>` so a multi-minute `repo-exposure-json`
  run can be told from a hang. Non-TTY / CI output is newline-delimited
  with no control sequences. A TTY may reuse one line and stays silent
  for sub-threshold flashes. Machine formats (json, json-compact, sarif,
  github, missed-txt) keep stdout byte-clean. With json, json-compact, sarif,
  missed-txt, badge-*
  or agent selected and stderr not a terminal, the stream is off by default;
  `RIPR_PROGRESS=1` restores it. Piped machine `check` with an explicit
  `--base` (and no `--diff` / candidate tree) may turn the stream on without
  `RIPR_PROGRESS`; `--quiet` and `RIPR_QUIET` still suppress it. A terminal keeps it. A human format on a
  non-terminal stderr holds it for the first 2s, so a run that finishes
  sooner prints nothing; `RIPR_PROGRESS=1` makes those lines immediate. Unknown totals
  never become a percentage or ETA. Progress does not mean analysis is faster
  or that the command will succeed. `--quiet` turns this stream
  off; so does setting `RIPR_QUIET` to anything but empty, `0` or
  `false`. `repair` and `continue` accept `--quiet` too and drop their
  progress narration and `wrote <path>` lines; refusal prose is never
  suppressed.

Environment variables:
  RIPR_MAX_DIFF_CHANGED_LINES             Maximum added plus removed diff lines recorded
                                          while parsing a unified diff before check
                                          stops with diff_scope_oversized. Counts the
                                          files ripr analyzes, in every language (per-
                                          language adapter limits may still apply); all
                                          other files, such as JSON or lockfiles, share
                                          10 times as much. With --json, stdout carries
                                          a non-consumable limited artifact.
                                          Default: 100000.
  RIPR_MAX_DIFF_CHANGED_RUST_LINES        Maximum added plus removed Rust diff lines
                                          analyzed. A larger diff degrades into a
                                          limited_partial_scope partition; check
                                          stops with diff_scope_oversized only when
                                          no changed file fits within it. With
                                          --json, stdout carries a non-consumable
                                          limited artifact. Default: 2000.
  RIPR_MAX_DIFF_CHANGED_PYTHON_LINES      Maximum added plus removed Python diff
                                          lines analyzed (the Rust guard's memory
                                          bound for the Python adapter); degrades
                                          like the Rust limit. Default: 2000.
  RIPR_MAX_DIFF_CHANGED_TYPESCRIPT_LINES  Maximum added plus removed TypeScript
                                          diff lines (the routed .ts/.tsx/.mts/
                                          .cts/.js/.jsx/.mjs/.cjs family)
                                          analyzed; degrades like the Rust limit.
                                          Default: 2000.
  RIPR_MAX_DIFF_INDEX_FILES               Maximum Rust files loaded into the diff
                                          index before check stops with
                                          diff_scope_oversized (a memory guard).
                                          With --json, stdout carries a
                                          non-consumable limited artifact.
                                          Default: 10000.
  RIPR_DIFF_NARROW_INDEX_FILES            Index size above which Draft/Fast
                                          narrows dependent packages and stops
                                          widening reach searches. Bounds time,
                                          never refuses; clamped to
                                          RIPR_MAX_DIFF_INDEX_FILES. Default: 1200.
  RIPR_DIFF_DEPENDENT_SCOPE               How Draft/Fast indexes packages that
                                          depend on the changed ones: auto (whole
                                          while under RIPR_DIFF_NARROW_INDEX_FILES,
                                          else named), named (only files that can
                                          change a result), or full. Default: auto.
  RIPR_PARTIAL_DIFF_FILE_BUDGET           Changed-line files analyzed before check
                                          returns a bounded limited_partial_scope
                                          partition with exact selected paths,
                                          lower-bound uninspected counts, and a
                                          named stop reason; gate/baseline/badge/Zero
                                          ineligible. Overrides above the effective
                                          limit are clamped with disclosure. Invalid
                                          values are rejected as partial_budget_invalid.
                                          Default: 200.
  RIPR_PARTIAL_DIFF_LINE_BUDGET           Changed lines analyzed before check
                                          returns limited_partial_scope. The first
                                          selected file is always analyzed, even
                                          when it alone exceeds the budget.
                                          Overrides above the effective limit are
                                          clamped with disclosure. Invalid values
                                          are rejected as partial_budget_invalid.
                                          Default: 1000.
  RIPR_CHECK_FINDINGS_BYTES               Pre-compaction findings-array byte budget
                                          for json and json-compact. Retains the
                                          first finding even if it alone exceeds
                                          the budget; further findings may be
                                          omitted with full counts and an explicit
                                          limited_findings_bound disclosure.
                                          Compaction does not change membership.
                                          Set to 0 for unbounded findings;
                                          an unparseable value fails the run.
                                          Default: 1000000 (1 MB).
  RIPR_QUIET                              Silence the stderr `ripr progress:` stream
                                          like --quiet on every command that takes
                                          it (check, explain, context, pilot,
                                          evidence-health, repair, continue, status,
                                          agent repair, reports ci-packet). Any value
                                          except empty, 0 or false silences it;
                                          stdout, exit codes and errors are unchanged.
  RIPR_PROGRESS                           Keep the `ripr progress:` stream for a
                                          machine format on a non-terminal stderr,
                                          where it is off by default. Any value
                                          except empty, 0 or false restores it.
  RIPR_GIT_TIMEOUT                        Cooperative deadline in seconds for each
                                          git invocation in the diff-load path. A
                                          git command that exceeds the deadline is
                                          terminated and the error names
                                          git_invocation_timeout. 0 disables the
                                          deadline. Invalid values are rejected.
                                          Default: 300 (5 minutes).
  RIPR_REPO_EXPOSURE_LATENCY_TRACE        When present, emits diagnostic phase/cache
                                          trace lines for repo-exposure analysis.
                                          Presence enables tracing even if the value
                                          is empty or 0; it does not change the
                                          analysis verdict.
  RIPR_ALLOW_REPO_PERL_EXECUTABLE         Set to 1 to let [perl].executable from
                                          ripr.toml run as the Perl facts exporter.
                                          Unset, ripr ignores it and runs the
                                          exporter from PATH, so a cloned
                                          repository cannot choose a program for
                                          ripr to run.

Examples:
  ripr check
  ripr check --base HEAD~1
  ripr check --base HEAD --worktree
  ripr check --base origin/main --committed
  ripr check --base origin/main --format json-compact
  ripr check --diff crates/ripr/examples/sample/example.diff --format github
  ripr check --mode ready --json
  ripr check --base origin/main --json --suppression-policy policy/ripr-suppressions.toml
  ripr check --diff d.patch --write-artifact target/ripr/last-check.json
"#;
pub(super) const DIFF_HELP: &str = r#"Print the same changed-code analysis as `ripr check` as a smaller report.

For everyday use run `ripr check` (or `ripr check --json` for scripts): it
selects one finding to start from and prints the explain, context and repair
commands. `ripr diff` lists every changed file and finding without that
selection, in its own `ripr_diff` JSON schema.

Usage: ripr diff [--root PATH] [--base REV] [--head REV] [--mode MODE]
                 [--format FORMAT] [--json]

Options:
  --root PATH              Workspace root. Defaults to the current directory,
                           then walks up to the enclosing workspace or package,
                           or the git top level; `--root .` pins this directory.
  --base REV               Base revision for git diff. When omitted, resolved
                           like check: the local origin/HEAD ref, then
                           origin/main, origin/master, main, and master.
  --head REV               Head revision for git diff. Defaults to HEAD.
  --mode MODE              instant, draft, fast, deep, or ready. Defaults to
                           draft.
  --format FORMAT          human or json. Defaults to human. text, md and
                           markdown are accepted aliases for the same plain-text
                           human report; none of them renders Markdown.
  --json                   Shortcut for --format json.
  --no-unchanged-tests     Limit the index to changed Rust files.

ripr diff reads committed history only (the base...head range); uncommitted
edits are not analyzed. For a working tree with edits, use `ripr check`.

The diff report emits changed files, changed seams, static evidence for those
seams, the diff runtime status, an explicit full-repo-limited context
status, and a receipt status (`ripr diff` writes no receipt file). It does not
run mutation testing, edit files, or turn the full-repo limitation into a
success state.

Exit status:
  Complete and partial_with_limitations reports exit 0, regardless of findings.
  `unsupported_input` reports exit 2 after the original report is written;
  limitations and recovery routes remain available in that report. Usage and
  operational errors also exit 2. An empty diff is complete no_scope (exit 0).
  Diagnostic prose stays on stderr; JSON stdout contains one report.
"#;
pub(super) const EXPLAIN_HELP: &str = r#"Print why ripr flagged a specific change.

Usage: ripr explain [--root PATH] [--base REV]
                    [--worktree|--committed|--diff PATH] [--from PATH]
                    [--path GLOB] [--exclude GLOB] [--mode MODE]
                    [--no-unchanged-tests] [--perl-facts PATH]
                    [--suppression-policy PATH] [--format human|agent] [--quiet]
                    [--at] <finding-id|file:line>

Options:
  --at <finding-id|file:line>
               Pass the finding selector positionally or with --at. Use one
               finding id from `ripr check --json` or one changed `file:line`.
  --root PATH  Workspace root. Defaults to the current directory, then
               walks up to the enclosing workspace or package, or the git
               top level; `--root .` pins this directory. A member-relative
               `file:line` selector binds to the directory you ran from and
               is refused when a workspace-root file with the same path
               suffix exists, even without a root finding there (use
               `--root .` or a finding ID; with
               --from or --diff, a selector naming no file is anchored to that
               directory).
  --format F   human (default; text is an alias) or agent. agent prints the
               selected finding as compact `check --format agent` lines (one
               record, its related test, owner=/before= lines, and an explicit
               done=/open=/stop= terminal line plus next=<ripr context command>
               when the JSON packet holds more), static advisory only. For the
               JSON packet use `ripr context --at <finding-id>`.
  --quiet      Suppress analysis progress and heartbeats on stderr, like
               `ripr check --quiet`. Does not change stdout, exit codes, or
               error reporting.
  --base REV   Compare against this revision, as in `ripr check --base`.
               Not combinable with --diff unless --from is also given.
  --diff PATH  Read a diff file instead of running git diff (`-` = stdin).
  --committed  Analyze committed history only (base...HEAD), even when the
               working tree is dirty. Not combinable with --worktree, --diff
               or --from. Without a supplied scope, dirty repositories use
               the same worktree default as `ripr check`.
  --worktree   Analyze staged and unstaged tracked edits, like
               `ripr check --worktree`, so a finding listed from uncommitted
               edits can be selected. Not combinable with --diff or --from.
  --path GLOB  Analyze only changed files matching GLOB (repeatable). Same
               patterns and intake filter as `ripr check --path`. A scoped
               `ripr check` prints this flag on its explain drill-in so the
               pasted command does not re-analyze the full oversized diff.
  --exclude GLOB
               Skip changed files matching GLOB (repeatable; wins over
               --path). Same patterns as `ripr check --exclude`.
  --from PATH  Load findings from a check artifact written by
               `ripr check --write-artifact PATH` instead of re-running the
               analysis. The artifact's recorded diff source is re-resolved
               and its identity is re-verified; any mismatch (diff, root,
               mode, languages, analysis options, config identity, or
               analyzer version) stops with an error naming the
               mismatched fields. --diff/--base passed alongside --from are
               assertions verified against the recording, not overrides.
               Stdin (--diff -) cannot verify a recorded diff identity;
               create and reuse the artifact with a named --diff PATH.
  --mode MODE  instant, draft, fast, deep, or ready. Defaults to draft.
               With --from, this feeds the identity recomputation: an
               artifact written with a non-default --mode is consumable only
               when the same mode resolves here (flag or ripr.toml).
  --no-unchanged-tests
               Limit the index to changed Rust files. With --from, an
               artifact written with this flag is consumable only when the
               same setting resolves here (flag or ripr.toml).
  --perl-facts PATH
               Use this Perl facts file for replay.
  --suppression-policy PATH
               Apply the explicit suppression policy for replay.

Filesystem effects:
  Fresh analysis may create or refresh disposable cache files under
  target/ripr/cache/ (or RIPR_CACHE_DIR when set).

Performance:
  Use --from to skip re-analysis when you already ran
  `ripr check --write-artifact PATH`. This avoids re-parsing the diff and
  re-classifying every changed behavior — useful for large diffs and scripted workflows
  that run check, explain, and context in sequence.
"#;
pub(super) const CONTEXT_HELP: &str = r#"Print one finding's changed code and related tests for an agent or script.

Use this when an agent or tool needs the facts behind one `ripr check`
finding: the changed expression ripr examined, the tests that appear to
reach it, the values they check, and any assertion that seems to be missing.
Output is always JSON; `--json` is accepted and changes nothing.
`--format json-compact` removes JSON whitespace. To read the same finding as
prose, run `ripr explain` with the same selector.

Usage: ripr context [--root PATH] [--base REV]
                    [--worktree|--committed|--diff PATH] [--from PATH]
                    [--path GLOB] [--exclude GLOB] [--mode MODE]
                    [--no-unchanged-tests] [--perl-facts PATH]
                    [--suppression-policy PATH]
                    (--at <finding-id|file:line> | --finding ID)
                    [--max-related-tests N] [--json|--format json|json-compact]
                    [--quiet]

Options:
  --at <finding-id|file:line>
               Required. The finding to describe: an id from
               `ripr check --json`, or a changed `file:line`.
  --finding ID
               Same as --at. Pass the selector only once.
  --format FORMAT
               JSON presentation: json (default) or json-compact.
  --max-related-tests N
               List at most N related tests. Defaults to
               `reports.max_related_tests` in ripr.toml, otherwise 5.
               A Rust finding keeps at most 8 rows, one per assertion,
               so a larger N adds none there and one test can fill two
               rows; `related_tests_total` in the packet counts every
               match.
  --root PATH  Workspace root. Defaults to the current directory, then
               walks up to the enclosing workspace or package, or the git
               top level; `--root .` pins this directory. A member-relative
               `file:line` selector binds to the directory you ran from like
               `ripr explain`; --diff and --from paths are read as typed from
               the current directory.
  --base REV   Compare against this revision, as in `ripr check --base`.
               Not combinable with --diff unless --from is also given.
  --diff PATH  Read a diff file instead of running git diff (`-` = stdin).
  --committed  Analyze committed history only (base...HEAD), even when the
               working tree is dirty. Not combinable with --worktree, --diff
               or --from. Without a supplied scope, dirty repositories use
               the same worktree default as `ripr check`.
  --worktree   Analyze staged and unstaged tracked edits, like
               `ripr check --worktree` (see `ripr explain --help`).
  --path GLOB  Analyze only changed files matching GLOB (repeatable). Same
               patterns and intake filter as `ripr check --path`. A scoped
               `ripr check` prints this flag on its context drill-in.
  --exclude GLOB
               Skip changed files matching GLOB (repeatable; wins over
               --path). Same patterns as `ripr check --exclude`.
  --from PATH  Load findings from a check artifact written by
               `ripr check --write-artifact PATH` instead of re-running the
               analysis (same identity check as explain --from).
               Stdin (--diff -) cannot verify a recorded diff identity;
               create and reuse the artifact with a named --diff PATH.
               --max-related-tests still applies, including beyond the
               check --json render cap.
  --mode MODE  How much of the workspace is indexed: instant (changed files
               only, cheapest), draft (packages the diff touches; the default),
               fast (same as draft for now), deep and ready (whole workspace,
               slowest). With --from, this feeds the identity recomputation (see
               `ripr explain --help`). See the analysis modes guide:
               https://github.com/EffortlessMetrics/ripr/blob/main/docs/CONFIGURATION.md#analysis-modes
  --no-unchanged-tests
               Limit the index to changed Rust files. With --from, feeds
               the identity recomputation (see `ripr explain --help`).
  --perl-facts PATH
               Use this Perl facts file for replay.
  --suppression-policy PATH
               Apply the explicit suppression policy for replay.
  --json       Output is already JSON; passing it also makes usage errors
               and selector misses print a `cli_refusal` JSON document.
  --quiet      Suppress analysis progress and heartbeats on stderr, like
               `ripr check --quiet`. Does not change stdout, exit codes, or
               error reporting.

Exit status:
  0  the JSON packet was printed
  2  usage error (no selector, conflicting flags), a selector that matches
     no finding or several, or a failed analysis. Once the arguments are
     accepted, a failure also prints a JSON refusal document on stdout.
     Usage errors and selector misses keep stdout empty unless `--json` is
     passed, which prints the `cli_refusal` document instead.

Filesystem effects:
  Fresh analysis may create or refresh disposable cache files under
  target/ripr/cache/ (or RIPR_CACHE_DIR when set).

Performance:
  Use --from to skip re-analysis when you already ran
  `ripr check --write-artifact PATH` (see `ripr explain --help`).
"#;
pub(super) const CAPABILITIES_HELP: &str = r#"Show what ripr can establish per language, framework and mode.

Usage: ripr capabilities [--language NAME] [--json | --markdown]

Options:
  --language NAME  Narrow to one language: rust, typescript, javascript,
                   python or perl.
  --json           Emit the versioned machine-readable registry.
  --markdown       Emit the generated registry block for
                   docs/status/SUPPORT_TIERS.md (whole table; not with
                   --json or --language).

The default screen is one plain sentence per language. `--json` and
`--markdown` carry the full table: each cell names a language, framework, mode
(diff or repo) and family (static_facts or repair_routing) with one closed
support state, a tier ceiling, the limit or fallback to honor, and the specs
that define the claim. A combination with no cell is not_proven.

This is a static registry for this build. Adapter availability (compiled or
not) is reported separately and never changes a cell. It does not say whether
a language is enabled for a repository; use `ripr doctor` for that. It reads
no repository, runs nothing and promotes no support tier.
"#;
pub(super) const COMPLETIONS_HELP: &str = r#"Print a tab-completion script for your shell.

Usage: ripr completions <bash|zsh|fish|powershell>

Options:
  --help  Show this help.

The script completes ripr command names, subcommands such as `cache status`,
per-command flags, and closed flag values (for example `--format` and `--ci`).
It prints to stdout and changes nothing on your machine.

Try it in the current shell:
  bash        source <(ripr completions bash)
  zsh         source <(ripr completions zsh)   (run `compinit` first)
  fish        ripr completions fish | source
  powershell  ripr completions powershell | Out-String | Invoke-Expression

To keep it, add that line to your shell startup file (for example ~/.bashrc,
~/.zshrc, ~/.config/fish/config.fish or your PowerShell profile).
"#;
pub(super) const DOCTOR_HELP: &str = r#"Diagnose the local ripr setup (workspace, config, toolchains, paths).

Usage: ripr doctor [--root PATH] [--json] [--timings] [--quiet]
                   [--profile analysis|source-build]

Options:
  --root PATH   Workspace to diagnose. Defaults to the root `ripr check` would
                use: the current directory, then the enclosing workspace or
                package, or the git top level; `--root .` pins this directory.
  --json        Emit the core checks as stable JSON and use the same exit
                status.
  --timings     With --json, include the volatile timing fields (elapsed_ms,
                segments). Default --json output is byte-stable across runs
                that changed nothing: timing fields are omitted. The human
                screen always prints its run-time summary; --timings only
                affects --json.
  --quiet       Suppress stderr progress lines (same as RIPR_QUIET=1). Does not
                change stdout or exit status.
  --profile NAME  Select the doctor profile: analysis (default; checks the
                  installed binary) or source-build (prerequisites for
                  building RIPR from source).

Environment variables:
  RIPR_CACHE_DIR  Relocate the cache base directory (all cache reads and
                  writes use this path instead of the default
                  {workspace_root}/target/ripr/cache). Useful for read-only
                  or immutable source checkouts and for redirecting the
                  cache to a faster or larger volume. Unset or empty keeps
                  the default. Example:
                  RIPR_CACHE_DIR=/var/cache/ripr ripr check
  RIPR_COLOR      Style the status marks: auto (only on a terminal; the
                  default), always, or never. NO_COLOR turns styling off
                  under every choice. JSON output is never styled.

Default human output fits one 80x24 screen: failures first, each with a Fix
line, then compact passing groups. `-v`/`--verbose` prints binary identity,
config defaults, test surfaces, Perl preview, known limitations, and start-here
detail. `--json` remains the full JSON report minus the volatile timing
fields; pass `--timings` with `--json` to include them.

The JSON report is machine-readable advisory setup evidence. A `fail` status
means at least one core check failed; it is not a release or gate decision.
A completed run with failed checks exits 3; exit 2 means the run could not
complete (for example a usage error, where no check ran).

Marks: `!` is a blocking failure that fails the run (exit 3); `~` is an
advisory (for example artifacts under target/ripr not covered by git ignore
rules, tracked artifacts, an unwritable cache, unanalyzed languages) and never
changes the exit status.

Checks:
  - root directory exists
  - Cargo.toml is present at the selected root, an ancestor Cargo project
    bounded by git, or a nested Cargo.toml in this tree (when Rust is in
    scope)
  - ripr.toml load status and effective defaults are visible
  - git is available; cargo and rustc availability is disclosed when Rust is
    in scope. Missing tools or an older workspace rustc are advisory for
    installed-binary static analysis, but fail the source-build profile.
    Missing cargo or rustc on --profile source-build names an install route
    on the `!` line (https://rustup.rs or the OS package manager). An older
    rustc still names `rustup update stable`. Project verification uses the
    project's selected toolchain and its actual execution result; doctor does
    not run verification.

Rust is in scope when it is enabled and Cargo.toml is found at the selected
root, an ancestor Cargo project bounded by git, or nested in this tree; when
.rs files are detected at the selected root; or when no other language is
detected or enabled. Otherwise (for example a Python-only or TypeScript-only
root with no nested or ancestor Cargo.toml) the analysis profile skips the
Cargo.toml, cargo, and rustc checks with the reason and does not fail doctor.
`--profile source-build` still runs cargo and rustc checks.

First-run diagnosis:
  - Detected languages: shallow file-marker scan; each language shows its
    canonical tier (stable or preview) and [adapter not compiled] when the
    feature is absent. Only languages with concrete markers are listed —
    no overclaiming. Printed for every profile.
  - Detected test surfaces: per detected language, the first recognizable
    framework marker (cargo test, pytest, jest, vitest, bun). Prints
    "test framework not detected" rather than guessing. Printed with
    `-v`/`--verbose`.
  - Known limitations: static notes on preview coverage, cross-language
    oracle visibility (unknown is never assumed safe), large-repo scan bounds, and advisory
    nature of preview-language evidence. Printed with `-v`/`--verbose`.
  - Recommended first command (analysis profile; not printed for --profile
    source-build): ripr check (no base: the loader resolves this
    repository's own default branch). When git is not on PATH, the `!` git line
    names install git or `--diff PATH` / `--diff -`, and the recommended
    command is `ripr check --diff PATH`. Outside a Git work tree it names the
    repository-free scan, and a missing root is named in the recovery command
    through its lossless spelling.

Start-here next step (analysis profile; not printed for --profile source-build):
  - open `target/ripr/reports/start-here.md` first when it exists
  - when it does not, run `ripr check` first: `ripr first-pr` and
    `ripr start-here` compose that packet from analysis evidence and run no
    analysis of their own, so on a fresh workspace they report
    `missing_artifacts`
  - to compose or refresh the packet, run
    `ripr first-pr --root . --base <ref> --head HEAD`
    or `ripr start-here --root . --base <ref> --head HEAD`
  - safe next action means repair one named gap, regenerate missing or malformed
    evidence, refresh stale evidence, fix wrong-root setup, or stop on no-action
  - treat missing artifact, stale evidence, wrong root, malformed artifact,
    no actionable gap, and preview-limited evidence as explicit stop or
    regeneration states, not hidden success
  - verify command, receipt command, and receipt path are the static proof rail;
    receipts stay advisory and do not prove runtime adequacy or gate approval
"#;
pub(super) const LSP_HELP: &str = r#"Start the experimental ripr LSP server over stdio.

Usage: ripr lsp [--stdio] [--version]

Options:
  --stdio       Run the language server over stdio LSP framing. This is the
                default.
  --version     Print the language server version.

Server-executed commands (workspace/executeCommand), with their arguments:
  ripr.refresh                  no arguments; re-runs analysis with the full seam inventory
  ripr.collectContext           one object: {"finding_id": "probe:..."},
                                {"seam_id": "...", "evidence_identity": {...}}, or
                                {"gap_id": "...", "gap_ledger": "..."} (gap_ledger optional)
  ripr.collectEvidenceContext   one object: {"seam_id": "...", "evidence_identity": {...}}
  ripr.collectRepairPacket      no arguments for the top packet, or {"gap_id": "..."}
  ripr.collectWorkspaceStatus   no arguments
  ripr.collectTopLimitation     no arguments
  ripr.collectReceiptStatus     no arguments
  ripr.showRelatedTest          one object: {"uri": "file:///...", "line": N, "input_identity": "..."};
                                asks the client to open the related test via window/showDocument

  Copy ids and evidence_identity from a ripr diagnostic's data; a finding
  diagnostic's data.diagnostic_id (its canonical gap id) is accepted as
  gap_id without a gap ledger. A shape the server cannot read, or an id
  missing from the current snapshot, is a -32602 InvalidParams error that
  names the accepted shapes; it is never null.
  `ripr/listActionableItems` (private request, advertised only to a client
  that sends `experimental.riprAgent`) lists the delivered and
  omitted diagnostics by canonical id, and under `hidden_gaps` the gaps the
  default actionable profile never publishes because they have no repair
  route, such as a new function no test calls. Each listed canonical id and
  hidden-gap finding_id is accepted by `ripr.collectContext` (seam ids
  together with the envelope's `seam_evidence_identity`). Set `[lsp]
  diagnostic_profile = "full"` in ripr.toml to publish those as diagnostics
  too.
"#;
