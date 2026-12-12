# Learnings

This log captures repo knowledge that should survive individual PRs and chat
sessions. It is intentionally short and actionable.

## 2026-12-10: Semantic analyzer changes take no seam-cache generation bump (#6852)

Persisted cache entries are keyed on `build_identity::cache_identity()`
(#4564): the build commit, the `build.rs` source digest for a dirty or
commit-less build, and the compiled language features. Two builds whose
extraction or classification differs never share entries, so bumping
`CACHE_SCHEMA_VERSION` and its sharded, compact and file-fact twins for a
semantic change protects nothing. On 2026-12-09 those bumps were ordering
open Rust PRs by generation number instead of readiness: one PR held 1.248
in the merge queue for over 20 hours, two were held out of the queue behind
it, another claimed the same pair, and each renumber recaptured about 69
honesty-corpus reports. Bump a generation only when a stored envelope's
shape changes. This supersedes the "re-derive schema version numbers"
entry below for semantic changes; that entry still applies to a real shape
bump.

## 2026-11-03: Backlog-campaign merge operations: funnel order, label discipline, dual runs, one writer, exact-head review

Nov 1-3 backlog-campaign triage across a crowded PR funnel distilled five
operational rules for merge work on `ripr-swarm`:

- Triage in funnel order: `mergeable_state` first (BLOCKED/BEHIND/DIRTY stop
  before any CI read), then required-on-exact-head status, then review
  threads. Read mergeability via REST; the GraphQL `mergeStateStatus` field
  lags reality by 5-35 min after pushes and label changes, so a stale
  BLOCKED/UNSTABLE read must be re-checked before acting on it.
- Cycle `merge-ready` deliberately, never rapidly. Fast remove/re-add
  manufactures superseded FAILURE+SUCCESS check pairs on the same head that
  poison the rollup into UNSTABLE and burn a full qualification each lap.
  Remove the label, confirm the removal landed, let in-flight runs settle,
  re-add, then confirm a single fresh run started.
- Expect dual runs on one head. A label cycle or push-while-queued routinely
  leaves a SUCCESS and a FAILURE side by side on the same SHA. Compare
  latest-per-check-name before diagnosing: a superseded FAILURE beside a
  newer SUCCESS for the same workflow is funnel noise, not a product signal.
- One writer per owner-active branch. When a lane owner is mid-repair, do
  recon read-only (status, checks, threads) and hand findings back;
  concurrent pushes, label flips or thread resolves from a second writer
  invalidate the owner's exact-head evidence and force re-qualification.
- Exact-head review checklist before any merge judgment: (1) diffstat scope
  matches the claimed objective, no drive-by files; (2) no gate, policy,
  public-API or workflow-trigger changes hiding in the diff; (3) required
  checks green on the published head itself, not a sibling SHA or an older
  base; (4) all threads read back, including outdated unresolved inlines.
  Never dispatch workflows manually to help a funnel along; the label route
  owns CI requests.

## 2026-11-03: A gate that builds the merge base fails every PR when main is broken; re-runs cannot fix it (#12466)

The rust-gates base-matcher step checks out the merge-base worktree and compiles it, so an uncompilable base fails EVERY PR, including the repair: the E0061 arity break (combined #12322 + #12357 merge without a combined build) kept the verified-green head of #12466 red on pre-fix base code, and main healed only via #12496. Distinguish candidate failure from harness-on-broken-base by comparing the merge-ref content against the failing compile unit; a re-run tests the same broken base. Resolution needs an owner decision (admin merge or harness fail-open, cf. #12759), not another retry.

## 2026-11-03: Label-cycle re-queues can reuse a stale merge ref; verify the tested SHA (#12471)

Removing and re-adding `merge-ready` does not recompute GitHub's merge ref; the run tests the SHA computed at creation (seen on #12271 and #12471). Before attributing any re-queued failure, compare the run's tested merge SHA against the current head. A push recomputes the ref; a label toggle alone never does (same family as the #11875 entry below and the draft-to-ready re-route note under the #7150 entry).

## 2026-11-03: A `CANCELLED` run with no failed steps is a supersede-cancel, not an infra kill (docs/CI.md)

Cancellations showing no failed steps and no logs are supersede-cancels from concurrency cancel-in-progress (documented in `docs/CI.md`), not runner deaths; true preemption shows exit 143 mid-step with partial logs. Open a product repair lane for neither without that distinguishing evidence: a supersede-cancel means "a newer run replaced this one," and a logless cancel carries no failure signal at all.

## 2026-11-03: Adjudicate each bot-thread claim against current source before replying (#12492)

Bot claims must be verified one by one against current source: all 3 of 3 checked on #12492 were real, including a fail-open; other threads came back mixed. Unverified agree-replies and a premature REVIEW_READY on an unreviewed head (#12736) must be superseded in writing with exact resume conditions. Agreement without source evidence is endorsement of an unread diff.

## 2026-11-03: Re-derive schema version numbers from current main at rebase time (#12460)

Main moves fast (cache schema 1.136 to 1.148 in days), so a rebased schema bump must re-derive the next free number from current main, never assume the pre-rebase one; the collision recurred 3x across #12376/#12460. At rebase time, re-check `CACHE_SCHEMA_VERSION` plus its sharded and compact twins together; bumping one twin against a stale number re-collides on the next gate.

## 2026-11-02: A step timeout below the job cap is not leftover time (#12338)

Shard 3 of `windows-advisory-shards.yml` was cancelled at the 80-minute job
cap with no log twice (runs 39854834481, 41359717895). The lane already had a
44-minute nextest watchdog, a 55-minute step timeout, streamed `tail -F`
output, and `always()` summarize/upload (#9812, #12096). None of those fire
when warmup has already consumed most of the job: the step clock starts when
the test step starts, the job clock started at checkout, and a job-cap cancel
tears the runner down before `always()` upload. GitHub then returned
BlobNotFound for the job log.

Durable rules: (1) a watchdog that must leave an artifact has to bound itself
by *remaining job time minus an upload reserve*, not by a fixed duration from
step start; (2) write a heartbeat of in-flight SLOW/TIMEOUT rows during the
wait so the next hang names a test even if the log blob is lost; (3) do not
treat `timeout-minutes` on a step plus `if: always()` on upload as proof that
a job-cap cancel will keep evidence.

## 2026-10-14: One path can spell three ways on Windows; compare at a shared owner (#7937)

Fifteen lib tests failed deterministically on Windows at a Linux-green main.
The diagnosis grouped them into one family — the same path spelled three
host-dependent ways — with four distinct leak sites:

- `fs::canonicalize` returns the verbatim `\\?\F:\...` form on Windows. A
  canonicalized root carried into a component comparison against a
  plain-spelled counterpart misses (`Prefix(VerbatimDisk)` is a different
  component from `Prefix(Disk)`): the cargo-metadata inventory anchored
  verbatim roots against cargo's plain echoed keys, and the gap-ledger
  selected root dropped stamped entries whose file did not exist (the
  `canonicalize(path)` fallback arm cannot rescue an absent file). Compare
  both sides in the plain drive family (`plain_drive_verbatim_path`,
  `strip_absolute_root`), not at each call site.
- `components()` round-trips re-synthesize with the native separator. A
  confinement that re-pushed each accepted component spelled git's
  `src/a.rs` as `src\a.rs` in every Windows consumer while tests, goldens
  and rendered locations spell `/`. When a boundary accepts components of
  a TEXT path (diff paths are always `/`), re-join with the text's own
  separator.
- A rooted path (`/tmp/x`) is absolute on POSIX but only rooted on Windows,
  where `PathBuf::join` rewrites it against the process drive. Two
  producers of the same string must pass the root through the SAME
  spelling owner (`root_display` vs `bound_root` disagreed); a test
  expectation must call that owner, not rebuild the spelling from
  `Path::display`.

Durable rules: (1) never compare paths across a canonicalize boundary
without normalizing both sides to one family; (2) never rebuild a rendered
path spelling in a test — call the producer's own owner; (3) a stamped
entry with `digest: null` is legal and must survive derivation for absent
files, so lexical prefix strips must not depend on `canonicalize`
succeeding; (4) these failures are invisible to a Linux-only lib CI lane —
a Windows lib run at the exact base is the discriminator.
## 2026-10-15: Pytest evidence must not skip the unittest scan (#7664)

`detect_python_test_frameworks` collects a set. Config markers and
`import pytest` add pytest; they must not `return` before the unittest
import scan. Doctor emits one `test_surfaces[]` row per confirmed
framework. The singular `detect_python_test_framework` is pytest-first
primary-of-set for adapter repo-input, not mixed catalog authority.
Django `tests.py` admission landed in #7706: the detector reuses the
shared `is_test_file` predicate (`tests.py` / `test.py` / `*_test.py`,
files under a `tests`/`test` component, `.py` only) and descends one
level into immediate app directories, keeping the 64-entry / 4096-byte
prefix bounds.

A 4096-byte evidence prefix that cuts `import unittest_extra` after
`import unittest` is not unittest evidence. Read one extra byte; if the
file continues and the last line is not newline-terminated (and the extra
byte is not that newline), drop the incomplete line. Fail-closed is
correct; a false `python: unittest` surface is not.

`from unittest import mock` is not a runner. Parenthesized and multiline
forms (`from unittest import (mock)` / `from unittest import (\n    mock,\n)`)
must be accumulated and have delimiters stripped before that mock-only
check; classifying each line independently treats `(` as a non-mock name.
Strip `#` comments before joining those lines, or `mock,  # patching`
becomes a `#` token and mints a false unittest surface. Explicit
backslash continuations (`from unittest import \\\n    mock`) must wait
for the next line; classifying `\\` as a name is the same false surface.

## 2026-10-12: A timed-out pilot packet must not keep the previous run's repo-exposure (#7425)

`ripr pilot` reuses `--out`. The timeout path writes only `pilot-summary.{json,md}`.
If it leaves `repo-exposure.{json,md}` and `agent-seam-packets.json` from the last
complete run, a human or `ripr agent status --root` can read last run's seams as
this run. Remove those unwritten siblings on timeout; do not mark them stale
in-place. `outputs` stays the packet path map so schema `0.3` is unchanged;
`outputs_written` remains the authority for what this run produced.

## 2026-10-13: Nested Cargo.toml keeps doctor Rust checks in scope (#7506)

`detect_languages` is a shallow root scan. A `package.json` at a polyglot
git root therefore omitted Rust, and `rust_toolchain_scope` skipped
`cargo_toml` before the cargo-only locator could name `rust/Cargo.toml`.
Keep that locator cargo-only; do not fold nested-manifest discovery into
language detection, rebind `--root`, or change which `ripr.toml` applies.
When the locator finds a nested or ancestor Cargo.toml and Rust is still
enabled, the toolchain checks stay required. A TypeScript-only root with no
such manifest still skips. `enabled = ["typescript"]` still puts Rust out of
scope even when a nested Cargo.toml exists.

## 2026-10-12: An oversized `ripr_get_gap` must not recover by calling itself (#7462)

The MCP response bound is 128 KiB. One canonical item can exceed it. The
failure used to say "read narrower evidence (one item through ripr_get_gap)",
which is the call that just failed. A too-large item now names `ripr check
--committed --format json` outside MCP — `--committed` because the snapshot
analyzed the committed default-branch diff, and a plain `ripr check` on a
dirty tracked worktree silently analyzes a different diff — and discloses
that the CLI JSON is a bounded summary (related tests cap per finding, a
large findings array can omit findings). Recovery advice must be reachable:
`ripr_list_gaps` byte-fits every page and refuses when nothing fits (#6021),
so its overflow guard says there is no narrower read instead of promising a
smaller-limit page no caller can need. Other tools name their own next read,
or say there is no narrower MCP read.

## 2026-10-13: Calibrate mutants.json-only imports still count in matched_total (#7451)

`ripr calibrate cargo-mutants` accepts `mutants.json` without
`outcomes.json`. Those records default `runtime_outcome` to `unknown` and
still join. `matched_total` is `report.matched.len()`, so a skimmer of
the Markdown Summary sees 1 of 1 matched with no on-page flag that zero
runtime observations exist. Disclose on `--help` and immediately after
the default Markdown Summary; keep the same sentence in `precision_notes`
so JSON consumers see it. Do not change `matched_total`'s meaning or add
a schema field — that needs `docs/OUTPUT_SCHEMA.md`. Do not fold
producer-help (#7450), provenance (#7449), or the xtask duplicate
renderer (#6691) into this disclosure.

## 2026-10-12: Calibrate joins are identity-blind; disclose like outcome (#7449)

`ripr calibrate cargo-mutants` joins by `seam_id` / span / file+line. It
cannot tell a same-repo mutant from a foreign record that happens to share
a path and line. `ripr outcome` already discloses missing or differing heads
on the same snapshot family. Calibrate must print the same class of caveat
on stderr and in `--help`. Do not treat a file+line match as proof the
artifacts share a subject, and do not refuse that join in the provenance
fix. Do not fold producer-help (#7450), `matched_total` meaning (#7451), or
the xtask duplicate renderer (#6691) into this disclosure.
## 2026-10-12: Implicit `check` skips a closer `ripr.toml` after the root move (#7468)

Config discovery walks ancestors of the *selected analysis root*, not of the
invocation cwd. Implicit `ripr check` rebinds that root to the enclosing
workspace, so a member `ripr.toml` is never a candidate. `doctor` and `pilot`
keep `--root` (default cwd) and load that closer file. Do not retarget which
file `check` loads — that is per-crate config (#2671) — and do not fold
doctor/pilot into `resolve_project_root` just to make the three commands agree.
Name the skipped directory entry and the file that governed on stderr.
Recovery is `--root .` (cwd is still the invocation directory; that spelling
is shell-neutral). A member symlink to the workspace file is the same
config, not a skip; a symlink to a *different* file still names the member
entry, not the canonical target. Human-header `config:` and JSON
`config_path` remain a follow-up: they churn every golden and need
`docs/OUTPUT_SCHEMA.md`.

## 2026-10-12: Doctor `cargo_toml` is not `resolve_project_root` (#7466)

`ripr check`'s `resolve_project_root` walks *up* and can return a git top
level or a JS/Python workspace marker that is not a `Cargo.toml`. Sharing it
as the doctor `cargo_toml` existence test would leave `rust/Cargo.toml` under
a polyglot git root failing, and could pass a pnpm/uv root that has no Cargo
manifest. Doctor keeps the selected-root `exists()` check, then a cargo-only
ancestor walk bounded by `.git`, then a breadth-first nested walk (depth 8,
512 directories) that skips `target/`, `.git`, `node_modules`, `.direnv`,
`.venv`, `vendor`, `fixtures/`, and `.ripr/`, and that skips every symlink
fail-closed. Do not rebind doctor's `--root` to the nested workspace (that
is which `ripr.toml` applies). Empty roots and Rust sources with no
manifest must still fail.
A TypeScript marker at the git root used to skip `cargo_toml` before the
locator ran (`detect_languages` is shallow); #7506 keeps the locator
cargo-only and teaches `rust_toolchain_scope` about its result.

## 2026-10-12: An evidence window pointer is a command of the surface that prints it (#7476)

Check's human evidence window may say `--format json`, because `ripr check`
accepts that flag. `ripr explain` reuses the same window and does not. A
footnote on explain must name check's JSON format, not a flag of the command
the reader is already running. Do not emit a bare `ripr check --format json`
line from explain: the printed-command paste suite will try to run it, and
that invocation has no root or diff.

## 2026-10-11: Digest `Related test (1 of N)` counts matched rows, not tests (#6807)

`Finding::related_tests_total()` is `related_tests_matched_total`: matched
related-test/oracle rows after dedup and before bounded packing, one row per
admitted assertion plus examined-miss rows. The human digest used to print
`Related test (1 of N)` from that count, so one test with 81 `assert_eq!`
rows read as 81 tests. Name the unit (`matched rows`) in the renderer; do
not treat the packed `related_tests` window as a distinct-test census, and
do not add a JSON distinct-test field without a schema change. The
all-no-path note already splits tests vs rows after #5359 (RIPR-SPEC-0090).

## 2026-10-10: A helper-chain uniqueness refusal is not `no_static_path` (#7080)

`callee_is_unique` / `test_call_is_shadowed` correctly refuse a hop when
the callee name has more than one workspace definition. That refusal is
not "no test reaches the owner": tests may call `parse` / `from_str`
while ripr cannot tell which same-named function they invoke. When no
other relation remains, classify as `static_unknown` naming the
ambiguous entry. Keep `no_static_path` only when no test enters that
name — a unique wrapper of a non-unique helper (`outer` → second
`inner`) is the negative control (`helper_chain_controls`,
`rust_transitive_reach_positive`). A receiver call of the same name
(`req.parse()`, including the raw-identifier spelling `req.r#parse()`)
is not an entry; `Version::parse(...)` is when it targets the hop, not a
qualified sibling (`B::parse` must not credit hop `A::parse`; bind the
stop-name branch to that hop's `FunctionSummary` like extras already use
`tests_call_function`) (#7268). Bare unresolved `parse(` still enters.
`call_name_bounds_before_paren`
walks only `[A-Za-z0-9_]`, so skip one preceding `r#` before the
receiver / path / `fn`-item checks or `raw_before` is `#` and the
occurrence falls through to Free (#7270). Bare `r#parse(` stays an
entry. `CallFact.text`
is the original source line, so match after masking comments and strings
and reuse the extractor's call-paren bounds (`parse (...)`,
`parse::<T>(...)`); a receiver sharing a line with `"parse("` is still
not an entry. A path-qualified call enters only when some workspace
function of that name could be the `T` in `T::name(`
(`VersionReq::from_str` yes; `serde_json::from_str` no). A non-unique
wrapper counts only when it invokes the refused helper the same way, not
a wrapper-local `parse`. A test-local `fn`/`let` of that name is not an
entry, including on lexical-fallback files. A `fn parse()` item on
`CallFact.text` is not a call (`property_macro_noop_named_test` names
its test after the owner). Do not credit `helper_owner_call` through
the ambiguous name. After the class rewrite, reach is `unknown` naming
that identity limit — not `no` with a leftover no-path summary — and
the stop reason is `helper_identity_unresolved`, not
`static_probe_unknown`'s probe-shape gloss (#7272). Bless only
verdict-corpus rows `verdict-corpus check` actually moves: neighboring
`semver-max-comparators` and the rusqlite `no_static_path` sibling stay
as labeled, because they are not uniqueness-only refusals that tests
enter.

## 2026-10-08: A green PR head plus clean mergeability does not prove the squash result compiles (#7150)

#6836 was reviewed and gated on an Oct-5 tree. By merge time, main had changed
the same file's callee signature and walker logic in disjoint hunks, so git
auto-merged cleanly and the squash landed an inconsistent tree: E0061 at
`seam_inventory.rs:2667` plus a silently dropped twin filter. PR-head CI
cannot see the combined tree, and squash merges do not re-run CI.

Durable rules:

- Before merging a PR whose base is older than the files it touches, verify
  the combined tree: merge current main into a scratch checkout and run at
  least `cargo check` on the affected crates. `mergeable: MERGEABLE` answers
  conflicts, not coherence.
- A semantic mirror (bounded copy of a walker, second implementation of a
  rule) must be re-compared against the CURRENT source at merge time, not the
  reviewed base; the oracle fixtures that pinned the old tree may not cover
  what main added (here: no twin case).
- Reconciliation must include a compile check of the landed tree, not just a
  content check of the squash.
- A draft-to-ready re-route does NOT refresh GitHub's merge ref: after #7151
  repaired main, #6686's re-routed gate still tested `Merge ... into
  551456df5` (pre-fix main) and failed on the old E0061. Pushing the branch
  recomputes the ref, so after main moves under a PR, merge main into the
  branch (or push) instead of toggling alone, and distrust a re-routed gate
  until `git fetch origin pull/N/merge` shows the expected base as an
  ancestor.

## 2026-10-07: PowerShell string pipelines add BOMs and mojibake; verify bytes (#7091)

Round-tripping a file through `Get-Content`/`Set-Content` or `>` redirection
re-encodes it: one merge repair gained a UTF-8 BOM plus Latin-1-decoded
em-dashes in `process_allowlist.txt` (failing `check-process-policy`), a BOM
in a test file, and a BOM plus a dropped sentence in a corpus SPEC.md, across
three lanes (#6306, #5745, #6577). Worse, PowerShell string pipelines are
BOM-blind on read, so grepping the diff for damage finds nothing. Resolve
merges with byte-exact tools, never a shell string round-trip, and verify
with byte reads (`[IO.File]::ReadAllBytes`, `git cat-file` through `cmd`,
or a script that opens files in binary) before pushing.

## 2026-10-07: Diff-routed gates let a broken main hide; prove behavior changes fully (#7114)

#5997's dirty-tree default flipped a `hostile_repos` assertion (the 0112
deleted-file notice fires only on committed-history reads), but its gate ran
a diff-routed subset that never executed that binary, so main broke silently
at `9cc79a167`. Only full-suite gates (#6638's, then #6715's) caught the
single FAIL. A green diff-routed gate on a behavior change proves the
touched paths, not the suite. Behavior changes that alter CLI defaults,
output contracts, or shared validators need full-suite evidence (or an
explicit routing justification) before merge.

## 2026-10-07: Split corpus records must match the writer's null/empty conventions (#6577)

Two comparisons guard a split, and they disagree about missing keys. `split`
itself re-reads an existing record through its type before comparing, so a
key serde fills (`mutated_line` omitted becomes `None`, then `null`) is not
a conflict — but a field with no `#[serde(default)]` fails to parse before
any comparison. The round-trip test then reassembles `corpus.json` from the
raw record files, where a missing key differs from `null` and from `[]`.
And `validate` separately refuses a `behavior_preserving_rewrite` mutant
without `mutated_line`. So a hand-grafted record must carry every key the
writer emits (nulls and empty arrays included) while still satisfying the
struct and the validate laws; a new optional `Vec` needs both
`#[serde(default)]` and `skip_serializing_if` (`spec_examples` is the
precedent). Migrate through the real `split` writer where possible.

## 2026-10-04: Generated tests need indexing and admission in the expansion (#5334)

Tests written through a same-file `macro_rules!` generator were invisible:
the parser sees token trees, so an owner they fully test read `ungripped`
(repo mode) or `no_static_path` (diff mode). Indexing them alone is not
enough. Assertion admission (`classify/owner_pin.rs`) looks a test up in the
file text by its lines, so a generated test's `assert_eq!` was refused and
diff mode turned the old `no_static_path` into a `reachable_unrevealed` gap.
Admission now reruns over the invocation's expansion. Two more traps: the
test-style normalizer rebuilds tests from parsed functions, so generated
tests must be registered after it; and wrapping a single-literal `expr`
argument in parentheses hid the boundary value from activation.
## 2026-10-07: Call-path scans must treat non-ASCII as identifier text (#7062)

`called_paths` walked bytes with an ASCII identifier set. `módulo` became
the tail `dulo`, and `rfind(..) + 1` sliced inside `ó`, aborting `ripr
check`. Non-ASCII bytes are identifier bytes there; the qualifier slice
skips the whole found character. ASCII paths stay unchanged. Do not
assume an ASCII identifier vocabulary is a char-boundary walk.
## 2026-10-07: Pin-side refusals need reach mirrors, and raw spellings need every matching site (#7067)

The owner pin refused single-file receiver renames while reach kept
`direct_owner_call` for the same file: `owner_call_relation_reason`
shared the module and parent shadow checks but never the file-wide rename
check. A trust fix on one side must audit the other before claiming the
hole closed. Separately, `r#Name` denotes `Name` at every matching site,
not just declarations: the rename matcher tested the plain spelling only,
so `use x::Y as r#Window` escaped while `struct r#Window` was already
caught. Audit all spellings at all related sites when changing one.

## 2026-10-07: Out-of-line shadows live at parent roots, and owner-side gates fire first (#6950)

The module-declaration producer emits top-level `mod` declarations only, so
a recorded parent edge's scope is always the parent file's root: reasoning
about inline modules enclosing a `mod` declaration is vacuous against real
provenance. A test-local shadow in a parent file therefore sits at the
parent root, and only the owner's own root (a root-level owner in that
file) is exempt.

Separately, the owner-side pin gates fail closed before the test-side
receiver check ever runs: `derived_equality` refuses a type declared in
two files (rule 6), and method competition refuses a compiling shadow
method (rules 1-2). The #6950 code-reading traced only the test-side
check; the end-to-end fail-open was in reach (`direct_owner_call`), not
the pin. Reproduce a trust hole end-to-end before designing the fix, and
keep honest fixtures compiling: a `tests/` child naming parent items
breaks dual crate-root compilation, while `src/`-nested layouts compile.

## 2026-10-06: The MCP tool envelope is a wire cost, not a free re-render (#6021)

Serializing the same document twice into one tool response — pretty
`content[0].text` plus `structuredContent` — made the wire response ~2.4x
the compact document, so a listing the document guard approved at 65 KB
died `result_too_large` at the 128 KiB bound after every budget layer had
passed. Zero-finding fixtures cannot witness this; it needs hundreds of
items. The envelope is now the calibration owner: compact text always,
`structuredContent` only while the complete envelope measures under the
bound, typed failure past that, and `ripr_list_gaps` byte-fills pages to
`MAX_TOOL_DOCUMENT_BYTES` (half the response bound — worst-case JSON
escaping doubles the text copy). When changing a wire shape, measure the
final envelope, not the document.

## 2026-10-30: Do not flip a wire default on an assumption about the host (#9360)

The MCP tool result carries the document in `content[0].text` and in
`structuredContent`, doubling the tokens an agent pays. Replacing the text with
a digest looks free, but whether a host hands `structuredContent` or the text to
its model is a host property the server cannot observe: a text-only host given a
digest silently loses the result, while a structured host given the copy only
pays tokens. Make the lossy side an explicit per-process opt-in
(`RIPR_MCP_TEXT_CONTENT=summary`), keep the lossless copy the default, make an
unrecognized value fall back to the lossless side, and measure refusal
boundaries on the double-carry envelope in both modes so paging does not depend
on the mode. Flip the default only after a host's behavior is observed.

## 2026-10-07: Windows spawn and path spellings that tests must not assume (#6855)

Windows `CreateProcess` resolves the executable through the parent's PATH
and ignores the child's custom `PATH`, so restricting `PATH` to an empty
directory never produces a missing-binary spawn failure on Windows (probed:
bare `git` still spawns, exit 0). Force the miss with a deterministically
absent absolute program instead. Separately, Git for Windows rejects
verbatim path arguments (`worktree add` fails with "could not create
leading directories"), so fixture setup must pass a plain or relative path
even when the fixture root itself is verbatim.

## 2026-10-04: Operand-position error lexemes are not error observers (#5255)

`assert_eq!((rdr.len(), error_count), (10, 0))` observes a successful length
and a test-local zero, not an error path. `assertion_observes_error` must not
treat a leading, middle, or undelimited `error`/`err` segment in a compound
identifier as an error observer (`error_count`, `nonerror`). Trailing tokens
still count (`Err`, `unwrap_err`, `last_error`, `ParseError`). Diagnostic
stripping from #4748 is unchanged.

Pin the operand twin beside the message twin: `error_path_operand_error_lexeme`
must stay `weakly_exposed`, matching `error_path_diagnostic_error`. Existing
`error_path_diagnostic_*` goldens stay green. Sibling ErrorPath confirmation
sites (diagnostic operand stripping, guarded owner-result matches, exact-variant
pins, Python's typed-oracle gate) do not scan identifier lexemes. Do not reopen
#4748.

## 2026-10-04: cancellation is the token's observed abort, not a phrase (#4860)

Analysis checkpoints render `analysis cancelled: <Kind>` and the text then
travels through ~120 `Result<_, String>` call sites, where callers wrap it.
The LSP refresh wrapped it as `workspace analysis failed: ...`, so its
`starts_with("analysis cancelled:")` check read a real deadline abort as an
analysis failure. Decide cancellation from
`AnalysisCancellationToken::observed_abort()`: the recorded kind, set only
once a checkpoint handed it to the work. A recorded reason that no checkpoint
saw is not an outcome, because the work failed or finished on its own.
Inside `CoreError` code (git invocation, diff load) the abort is the typed
`CoreError::AnalysisCancelled`. `is_cancellation_error(&str)` is test-only
and asserts rendered wording.

## 2026-10-04: Initialize-session `ping` is the method name, not `params._meta` (#6022)

Pinned `rmcp` 3.5.0 answers pre-init `ping` in the handshake loop (any
params, including handshake `_meta`) with `{}`. After `initialize`, the
same SDK classifies a ping whose `params._meta` names `2026-07-28` as a
discovery-lifecycle request and returns `-32601` with message `"ping"`.
Empty-params ping on that session still succeeds, so that control is not
proof. Route initialize-session ping from the negotiated peer version
(`has_initialize`), not `RequestContext::protocol_version()` — that helper
prefers request `_meta` over the session. Do not change
`server/discover` ping rejection. Do not treat this as a `#5267` pre-init
repair.

## 2026-10-04: `help --json` must project the typed 0/2/3 exit contract (#5066)

`stop_states` is free-text. An orchestrator that branches on process status
cannot recover that `ripr check` exits 0 on `exposed` findings, that
`gate evaluate` maps `config_error` to 2 and `blocked` to 3, or that
standalone `agent verify` refuses with exit 3 and empty stdout. Put a closed
`exit` object on every command row, pin the orchestrator-branching rows to
the implemented `CommandError` / `gate evaluate` mapping, and bump
`HELP_JSON_SCHEMA_VERSION`. The `config_error` / `blocked` tokens are owned
by `output::gate` (`top_level_status`); the CLI exit map consumes those
bytes. `ExitJson::GateEvaluate` still declares those names as fixed serde
keys; a compile-time assertion requires the keys to match the producer
tokens. Do not treat a limitation sentence or a "non-zero" stop-state as
the contract.

## 2026-10-04: Weak grip needs established activation (pilot accuracy)

`ripr pilot` ranks `weakly_gripped` first. The mutation spot check scored its
top ten recommendations on five crates: 9 of 37 pointed at a missed
mutant. Most top weak seams had `activate: unknown`. Some had #4214's
boundary hint with no observed value, others only same-file related tests.
Real mutants caught 8 of the 11 seam-precise "missing boundary" claims of
that shape. `classify_seam` now grades weak grip only when activation is
known. Otherwise the seam is `ActivationUnknown`. The missing-discriminator
hint stays in the evidence as guidance. Score ranking changes with
`cargo xtask mutation-spot-check`, whose receipt now carries
`pilot_top_recommendations`. Do not judge them from verdict agreement:
`weakly_gripped` and unknown classes are unscored there.

## 2026-10-04: `help --json` must be named and self-reported (#5266)

A machine-only route that human `ripr help` does not name is undiscoverable.
`json_support` is the catalog's own authority: if `ripr help --json` parses
and emits the document, `cmd:help` cannot report `json_support: false` or
claim it prints text only. #5398 landed the default-screen `More:` line
and `json_support: true`. That is not enough: `ripr help --all` was still
a discovery dead end, and naming the route next to "global flags accepted
in any position" is a second honesty hole because `help --json` rejects
`-v`/`--verbose`. Pin the `More:` line, the `--all` header, and the
projected catalog row together, and qualify the adjacent `-v` claim with
the same usage phrase the parser already emits.
## 2026-10-04: A recorded timeout is not process-group-gone (#5382)

`capture_output_with_timeout` used to set `timed_out: true` after the first
Unix group-kill and a bounded pipe drain. Drain-truncated output proves the
helper returned, not that every group member died. A descendant can miss the
first `kill -KILL -- -<pgid>` by forking around it (GNU `time` starting `ripr`
is the concrete case), keep running, and skew later timings on a shared runner.

After reaping the direct child, the timeout path must confirm the process group
is empty (re-sending SIGKILL while a short budget remains) or fail closed that
it could not. Callers may record `timed_out` only when that confirmation
succeeds. Do not treat Job Object containment on Windows as covering this Unix
group-confirm gap, and do not fold the check into scale-cliff or another
caller: the shared wait/timeout owner is the authority.

On Linux, a complete `/proc` scan of every readable numeric pid is the member
list so SIGKILL zombies are not "still running" and a live other-uid descendant
is not hidden behind a same-uid zombie. An empty scan is not gone by itself:
`kill -0` ESRCH (or a successful probe of a zombie) may confirm empty, while
EPERM or an unreadable/unparseable `stat` must not. The probe runs under
`LC_ALL=C` so ESRCH is English "No such process". A stdout-to-file capture must
delete its temp file when confirmation fails.

## 2026-10-03: Windows `where` is not a PATH probe (#5103)

`where prove` searches the process current directory first. Doctor's Perl
runner line printed "prove available on PATH" for a checkout `prove.cmd` that
was never on PATH. Walk PATH entries only; skip empty and `.` components (cwd
aliases). Keep a repo-local `prove.cmd` control that must stay missing, and a
PATH `prove` control that must still count. Do not spawn `which`/`where` from
the checkout cwd, and do not treat a cwd file as the displayed exporter path.

## 2026-10-03: source-subject stamps must not trim path identity (#5128)

`subject_relative_path` used to `trim()` a named file and then reject leftover
whitespace. Valid paths such as ` leading.py` collapsed onto `leading.py`; a
directory like ` spaced/discount.py` was rewritten; Git-quoted tab names were
dropped. The currentness consumer then treated a correctly spelled whitespace
stamp as `source_subject_malformed`.

Keep filesystem identity in the source-subject owner. Split `path::test_name`
selectors, but do not trim the file part or reject interior whitespace. Walk
`Path` components so parent, root, and prefix segments stay rejected; a
slash-split rewrite dropped Windows drive-relative and rooted identities.
Paths remain the limitation-path rule: they are identities, not prose. Do not
add a second filesystem authority in a renderer or `lsp/diagnostics.rs`.

## 2026-10-09: first-pr preflight and agent receipts still treated a dangling `ripr.toml` as absent (#6690)

#5455 routed workspace status and the two Python repair config-profile sites
through `config_present_at_root`. First-pr preflight still used
`Path::is_file()`, and agent-receipt fingerprinting mapped `ErrorKind::NotFound`
to `Ok(None)`, so a dangling `ripr.toml` looked like built-in defaults.

Do not consult `config_present_at_root` first and treat `false` as absent:
`symlink_metadata` `PermissionDenied` also returns false, which would map an
unreadable lookup to built-in defaults. Read first; only a `NotFound` read
consults presence to distinguish a dangling link from a missing file.
`Path::is_file()` is also not readability: a chmod-000 regular file is still
a file, so preflight must bounded-read before emitting `ok`. Stat the resolved
target first: `bounded_input::read_to_string` opens FIFOs and can wait for a
writer, so a FIFO named `ripr.toml` must be classified unreadable without
opening. Keep a dangling-link control and a non-`NotFound` unreadable control
at each leftover site. Chmod-000 tests skip when a privileged process can still
read.

## 2026-10-04: `Path::is_file()` is not `ripr.toml` presence (#5404)

`Path::is_file()` follows symlinks. After `load_for_root` started treating a
dangling `ripr.toml` as present-but-unreadable, workspace status and the two
Python repair config-profile checks still used `is_file()`, so they reported
built-in defaults. Use `config_present_at_root` / `config_entry_present`
(`symlink_metadata`) at every presence site. Keep a dangling-link control per
site that must not say defaults while `load_for_root` names `ripr.toml`.

## 2026-10-03: record-count sharding is not a byte bound (#4999)

`RIPR_REPO_SEAM_CACHE_LIMIT` / `RIPR_COMPACT_REPO_SEAM_CACHE_MAX_SEAMS` cap
how many `ClassifiedSeam` records share one file. They do not cap encoded
bytes. On `origin/main` `3fb4f1675` the sharded path still did `chunk.to_vec()`
and `codec::encode(&_shard)` into a full `Vec<u8>`; the single-entry path did
the same two representation classes with `seams.to_vec()`. That is the
`cache_store` amplification previously OOM-killed around #4291 (~5.2 GB cache,
~11.7 GB anonymous RSS). Record-count sharding can still emit one huge shard
when records are large.

The write-side repair is borrowed serde plus a bounded IO buffer into the
existing atomic temp-file protocol, with an encoded-byte ceiling on both the
single-entry and sharded paths. Size planning may use a same-length
placeholder digest so planning does not retain a second encoded body.
Generation-atomic shard names keep a failed replacement from mixing
manifests. Load prefers any non-`Miss` single entry over a sharded
manifest, and `publish_single_entry` currently leaves the previous
sharded manifest in place. A parked restore therefore cannot treat
`manifest.exists()` as “newer shards”: that leftover file is not a
newer generation. Compare the parked-at snapshot; restore when it is
unchanged, and refuse restore when the bytes changed or the file is
unreadable. Load/decode auxiliary memory is a separate claim (#5124).
A passing record-count test is not RSS proof; host-scoped 10k/self-dogfood
store-phase RSS stays `not_established` until #3794 observes it. After
#5291, owned envelopes serialize `classified_seams` through
`related_test_table`. Borrowed store envelopes must use the same adapter
(`serialize_with = related_test_table::serialize`); a sequence body is
load-incompatible even when checksums are well-formed.

## 2026-10-03: `Path::is_dir()` is not a missing-path probe (#5101)

`Path::is_dir()` is false for a missing path and for an existing file. Doctor
used that boolean as "the root directory does not exist", so `ripr doctor --root
Cargo.toml` (and `doctor --json`) contradicted `ls`. Classify with
`metadata`/`symlink_metadata` once and reuse the result for evidence, skip
reasons, and MissingRoot guidance. Keep a missing-path control that must still
say "does not exist"; a symlink to a directory must still pass. A live name
whose follow fails with a non-`NotFound` error (symlink into an unreadable
directory) is unreadable, not a non-directory. Do not give MissingRoot's
Directory re-classify arm the missing-path sentence.

## 2026-10-03: typed timeouts must survive the current consumer path (#4859)

Git timeout classification belongs to the crate-internal `CoreError` variant;
`Message` never acquires that meaning from its Display text. Structured context
preserves the family until the public String boundary. The current worktree
check returns output, Rust diagnostic origins, and consumed source commitments
and observes producer progress. Carry the typed error through that tuple route
and its open-path variant; replacing it with an older check adapter discards
landed behavior. Committed-source reads retain the typed family through context.

Control placement matters: wrapped timeout and lookalike Message tests invoke
the production LSP error decision before the renderer. The framed server control
uses numeric `gitTimeoutMs = 0` with explicit base `HEAD`, then restores the normal
deadline and requires a nonempty recovery. Preserve spawned-timeout repair
guidance: `--git-timeout SECS` or `RIPR_GIT_TIMEOUT=<seconds>` for CLI runs
(`0 disables it`), and the editor session `gitTimeoutMs` initialization option.
Editor zero remains the explicit fail-fast stimulus in the framed control.
Fixed root-probe guidance has its own escape hatch; bounded cat-file session
deadlines, cancellation Display, and terminate/reap behavior remain independent
compatibility obligations. Source inspection and a patch
application receipt establish bytes, not compilation or behavioral execution.

## 2026-10-02: property macro spelling is not execution provenance (#4789)

The #4835 overlay indexed token-tree functions as tests and accepted
`prop_assert*` names as strong oracles. Exact native CLI controls subsequently
reported `exposed` for a no-op property assertion whose test passed both correct
and wrong owner behavior, and for no-op property blocks that collected zero
tests. Indexing-only goldens did not discriminate these failures.

The corrective quarantine restores opaque parser authority. Property blocks
retain only source-level macro/identifier mentions to name the existing macro-reach
limitation; these are not function, test, call or oracle evidence. Calls
appearing only inside property assertions remain unresolved too; an independent
ordinary call or helper path keeps its own evidence. Parser-failure fallback
cannot synthesize tests from opaque token trees, and known unrelated packages
cannot use a shared identifier to suppress a real gap. No broad macro resolver
or role migration is introduced. The old blank overlay is removed, including its allocation and second parse on files
with no property macros. Framework execution and static support remain separate
claims; a syntax-only fixture cannot establish the former.

## 2026-10-02: Assertion diagnostics are not error observers (#4748)

`assert_eq!(rdr.len(), 10, "read error")` observes a successful length, not
an error path. Exclude every formatting operand, including non-string arguments,
before typing an assertion or confirming a changed reader/error variant. A
quote-stripper alone still credits identifiers passed as diagnostic arguments;
a reveal-only filter still trusts an error kind manufactured during extraction.

Keep the argument boundary in `analysis/extract/oracles/arguments.rs`, shared
by classification, bound-error recognition and ErrorPath matching. Preserve the
original oracle text for rendering. The `error_path_diagnostic_*` fixtures pin
absent, neutral, raw, escaped, formatted and typed-diagnostic controls in the
RIPR-SPEC-0108 honesty corpus. Genuine typed and guarded Result oracles retain
their producer-owned evidence; this is not general Rust name/dataflow resolution.
Operand-position identifier residual (`error_count`) is #5255; do not reopen
this diagnostic-operand claim for that mechanism.

## 2026-09-29: Absent worktree files are not `no_static_path` (#4586)

Rust discovery walks the disk. A changed file that is in the diff but not
on disk (sparse checkout, local delete) drops out of the index. Probes
are still built from the diff text, find no owner, and used to classify
as a complete `no_static_path`. That is a false-clean: a test may reach
the owner; ripr could not see the file.

Name `changed_file_absent_from_worktree`, withhold the probe (or emit
`static_unknown`), and keep the outcome partial. Do not read git objects
as a silent substitute for the missing worktree file in this lane.
review-comments must list the dropped path the same way; `0/0` scoped
production files without that disclosure is the same false-clean.

Presence is not `root.join(diff_path)` alone. Git diffs keep the
repository-relative path while `--root` is often a crate subdirectory;
treat a suffix as the same file only when the stripped prefix is a
trailing component sequence of `--root`. A sibling crate's `src/lib.rs`
must not satisfy another crate's missing path.
## 2026-09-29: Same-crate trait methods are not unique just because they share a crate (#4760)

`body_contains_owner_call` and `tests_by_call_name` match `size_hint(` including
`.size_hint()`. That is correct for a unique impl method (`ledger.apply(5)` is
how a test calls `Ledger::apply`). It is not identity when two impls of one
trait method live in the same crate.

The uniqueness bypass only gates *cross-crate* package-prefix filtering. A
name seen twice in one crate (`WhileSome::size_hint` vs `Combinations::size_hint`)
still became `direct_owner_call`, and the Combinations test's strong
`assert_eq!(it.size_hint().1, …)` then reported itertools `WhileSome::size_hint`
as `exposed` 1.0. Mutation: with `(0, None)` applied, every suite still passed.

Fail closed: an impl method whose name has more than one workspace definition
is `direct_owner_call` only when the receiver resolves to this impl (let
binding that names the type, UFCS `Type::method`, or `Type { }.method` prefix).
Unresolved receivers (`let it = (0..3).combinations(2); it.size_hint()`) stay
`weak_token_substring`. Unique impl methods are unchanged. Full `CallFact`
receiver fields remain #3727.

A second effect: one Combinations test can occupy several of the eight
`related_tests` render slots (one row per matching assertion). Collapse only
when the list exceeds that cap, putting unique tests first. Under the cap,
keep per-assertion rows.

Pin both sides: `rust_adversarial_same_method_other_type` must stay below
`exposed`; `rust_same_method_owner_type_positive` must keep `exposed`. Do not
absorb #4478 (confirmation pin), #4486 (proximity-only oracle), or #3727.

## 2026-09-29: Repo-seam FieldConstruction missing facts need parser-backed owner-result identity (#1981)

`CallFact`, `LetBindingFact`, and `ValueEnv` cannot prove that a local is the
direct return of the seam owner. A nearby test name or a `.field` token on
another object must not emit a compatible missing discriminator. Derive the
fact only after activation is already `Yes`; with activation known, nonempty
`missing_discriminators` classifies `WeaklyGripped` before
`ActivationUnknown`, so an unconditional field fact would invent
actionability. Keep helper-transfer and qualified or
method callees as named limitations until a later producer can resolve them.
A same-name local or imported callee, a mutable borrow of the observed field,
an assertion-message-only field mention, and an assertion-local shadow of the
owner-result binding are also not owner-result observations: credit only a
parser-backed discriminating condition or compared operands, and fail closed
when the bare callee identity is ambiguous, including a local binding of the
owner name that is not itself the parser-backed direct owner-result. A grouped
nested-`super` import is the production owner only when the resolved module
path uniquely matches this seam's owner; do not whitelist every `super::`
prefix. The same spelling from another module, an unresolved import, or two
cfg-ambiguous same-name owners stay non-ready. A leading `::` path selects
the extern prelude and is not this seam's owner. A
DirectOwnerCall related test that failed target admission stays `Missing`;
ranking must not fall through to a Proposed InlineUnit or Integration target
just because the `field_value` fact is now present. Advisory related observers
(`SameModule`, `WeakTokenSubstring`, `ImportPathAffinity`) do not occupy that
existing-test slot.

## 2026-09-29: Boundary input and oracle from different tests is a false `exposed` (#4828)

Infection ("related test input at the changed boundary") and discrimination
("strong oracle") were independently Yes across the related-test set. One test
called `gate(10)` with no assertion; another asserted `gate(100) == true`.
The mutant `>=` → `>` passed both. `exposed` for a predicate now requires one
test that both feeds a boundary input to the owner and holds a discriminating
oracle on that call's result. The split names `same_test_pairing_missing`.
Do not absorb helper credit (#4574), proximity-only oracles (#4486), or
bare-name method relation (#4760) into this pairing gate. Pairing reuses
activation's `==` facts so a same-test oracle that already infected through
a named constant or helper hop stays `exposed`.

## 2026-10-05: A boundary literal buried in an argument expression is a false `exposed` (#6668)

Same-test pairing reused `owner_argument_values`, which collects every scalar
token inside the argument text. `assert_eq!(gate(if false { 10 } else { 50 }),
true)` and `assert_eq!(gate(std::cmp::max(10, 50)), true)` therefore paired as
boundary inputs even though both calls evaluate to 50; the `10 <= value` →
`10 < value` mutant still passes. Bool-owner `assert!(gate(..))` pins inherit
the same matcher. Pairing now admits an argument only when it is the literal
itself, a named local bound to that literal, or a call infection already
recorded as `==` the boundary. Do not "fix" this by changing
`owner_argument_values` / `scalar_values` (those remain the activation
authority; #5638 / #5359). Activation `==` fallback is refused when the
compared argument is compound, not when an unrelated extra argument is
(`gate(LIMIT, make_context())` still pairs) or when the compared argument
is a path-qualified constant (`bulk_rate(parcels::BULK_ITEMS)`). When a
compared operand is a local alias rather than a parameter name, activation
fallback fail-closes to the whole argument list so a buried literal in the
aliased slot cannot restore pairing. The reverse direction, helper-built
inputs that read as gaps, is #6615.

## 2026-10-07: A reassigned boundary binding is a stale pairing, not an observed result (#7004)

Same-test pairing kept a `let`-bound boundary name live until a re-`let`
shadowed it. `let mut got = gate(10); got = true; assert_eq!(got, true)`
therefore paired the assertion with a call whose result it no longer
observed, promoting the predicate toward `exposed`. A post-`let`
reassignment, compound assignment, or `&mut` borrow now voids the binding
fail-closed. `let mut` alone still pairs, and a mutation before the
boundary `let` does not void the fresh binding. Compound assignment voids
even when the shift preserves the value (`got += 1`): without value
analysis the rule cannot tell a preserving shift from a destroying one
(`*= 0`), so it fail-closes. Do not "fix" this with dataflow; alias and
field/index mutation stay unmodeled by design. A per-line `;` scan still
missed `got` then `= true;` on the next line (#7042 item 4): identifier and
operator never shared a segment, so the later exact assertion kept pairing.
Voiding now masks the whole body and walks `;` statements in order. Do not
reintroduce a line-at-a-time mutation scan; unmutated bindings, including a
`let` on its own line inside a block, must keep pairing. Register a `let`
only when the masked line still looks like one; `CallFact` text stays on the
original line. Otherwise a string-interior `let got = gate(10);` can replace
a real binding, while `gate("alpha")` must still pair. Whole-test voiding used
to ignore assertion position (#7042 item 1): a mutation after the assertion
voided an earlier valid pairing; voiding now stops at each assertion line.
Bindings are tracked per brace depth (#7042 item 3) so an inner block's
mutation of a shadow name does not void an outer boundary binding. Whole-body
masking already applies to mutation scans (#7042 item 2): comment and string
interiors must not void a live binding.

## 2026-09-29: Whole-object equality is not an effect observer of a different collection (#4575)

A SideEffect `items.push(...)` on a passed collection can be confirmed by
`assert_eq!(items, expected)` and must stay unverified for `assert_eq!(other, expected)`
or `assert_eq!(other, items)`. Kind-matching `WholeObjectEquality` / token
coincidence on the expected side is not identity with the mutated receiver.

Pin this as a should-stay-`weakly_exposed` control for the sibling collection.
Do not generalize that rule to every effect family: mock/snapshot/whole-object
observers for `persist_audit(record)` and `notifier.send(...)` remain on the
existing Part C path. `cache.insert` is a delivered CallDeletion fixture, not
this family's `push` admission; sharing the `insert` method name must not
rewrite that golden. Reuse `PropagationWitnessV1`; do not mint a second
witness DTO.

## 2026-10-09: A collection value-read with a trailing operator is not a discriminator (#7135)

`subject_names_collection` used to accept any trailing operator after the
first read method, and `capacity` was on the value-read list. That credited
`assert_eq!(items.capacity() >= 1, true)` as observing an `items.push`
mutation even though capacity does not constrain the pushed values, and
credited `assert_eq!(items.is_empty() || true, true)` and
`assert_eq!(items.len() * 0, 0)`, which stay true if the push is deleted.
A `Vec::new()` fixture can make `capacity() >= 1` notice a deleted push;
that is not a reason to treat capacity as a contents discriminator.

The subject must be exactly the root, an index/slice of the root that ends
there, or one value-read call that ends there. Drop `capacity`. Pin the three
refused shapes as should-stay-`weakly_exposed` controls; keep ordinary
`len()`, index, and whole-collection equalities as the credit controls.

This is cause 1 of #7135 only. A snapshot of the same collection, a twin that
also ran the owner, and a right-hand-side owner call under `&&`/`||` are
separate observers and were not taken here.

## 2026-09-29: Missing git and a missing cwd share `NotFound` (#4735)

Spawning `git` with `current_dir` yields `ErrorKind::NotFound` both when the
binary is absent from PATH and when the working directory does not exist.
Remapping every `NotFound` to "git was not found on PATH" would misdiagnose an
invalid `--root` as a missing binary (the #3880 argv-leak class). The shared
git spawn authority therefore names the PATH repair only when the program is
git and the cwd exists (or is unset). Doctor's `tool_git` probe already
classifies tool spawn `NotFound` separately from a missing repository, so it
can consume the same PATH message without that cwd check.

`ripr check` and `--worktree` both need git. When `tool_git` did not pass,
doctor must not recommend either, even on a dirty tree; the reachable route is
`--diff PATH` / `--diff -`.

Default-base probes treat any git spawn failure as "ref absent". A gitless
`ripr check` with no `--base` therefore used to say `Pass --base`. The
git-root probe on that failure path must name PATH/`--diff` ahead of the
default-base text. An explicit `--base` still falls through to `run_git_diff`,
which already passes the named missing-git error through.

## 2026-09-29: Shared-witness adapters must not promote candidate reach (#4790)

`analysis::witness` projects existing `Finding` and `ClassifiedSeam` facts. It
does not recompute stage meaning. Two traps showed up while writing the
parity corpus:

- A producer `reach=yes` backed only by `weak_token_substring` (or other
  candidate relations) must keep those identities in `candidate_facts`. Copying
  them into established reach is a false promotion even if the producer class
  stays unchanged.
- Inherent `diff_only_subject_set` versus `workspace_complete` is the normal
  cross-path pairing. Treating that pair as an explaining scope difference
  collapses exact-vs-broad, sibling-field, and missing-observer contradictions
  into `explained_scope_difference`. Only partial index, stale/wrong input,
  preview language, and named cross-language limits explain a difference.
- Scope tokens cannot explain an owner, family, discriminator, or sink
  mismatch. A partial-index witness paired with the wrong identity is a
  `contradiction`, not an explained scope difference.
- Stage `source_identities` belong in the digest. Clearing one without
  rewriting the digest must make the row `not_comparable`.

Pin both with the #4790 corpus. Later slices (#4792–#4794) migrate authority;
they must not delete these controls.

## 2026-09-29: Default output-dir create failures must name the relocate flag (#4774)

`ripr pilot` and `ripr first-pr` create `target/ripr/pilot` and
`target/ripr/reports` before they do useful work. On a read-only checkout the
raw `Read-only file system (os error 30)` names neither command's output flag.
`check`, `doctor`, and `cache status` already tolerate that layout.

Keep the OS error, keep exit 2, and append `; write elsewhere with --out PATH`
or `--output-dir PATH` only for `PermissionDenied` / `ReadOnlyFilesystem`. A path
that is already a file is a different failure and must not grow that hint.
Both commands share `output::file_write::create_output_dir`; do not special-case
one command's prefix or flag in the other.
## 2026-09-29: `proptest!` / `quickcheck!` bodies are token trees (#4789)

The outer Rust grammar retains macro bodies as opaque token trees. An overlay
can recover source-shaped functions and assertions, but cannot establish that
these items are emitted or executed. The initial #4835 overlay promoted that
syntax into test/oracle evidence; the 2026-10-02 quarantine above supersedes
that authority after no-op and zero-test controls disproved it. Property macro
support requires independently established provenance before promotion.

## 2026-09-16: Parallel-build test flakes are shared-state mechanisms (#3742)

A rotating family of suite failures under parallel cargo builds (observed
2026-09-10..13 across `doctor`, `edit_cage`, `repair_attempt`, git-deadline,
`cli_smoke`, and `output::gate` fixture-matrix members) classified into five
shared-state mechanisms, each with a fixed shape:

- (a) Fixed-path collisions: tests reading/writing fixed `target/` paths or
  spawning `target/debug/` binaries race concurrent cargo builds. Fix at the
  spawn site: stage a private copy under the test's temp root
  (`xtask/src/reports/eval_sweep_refresh.rs`, `staged_ripr_binary`); fix at
  the read site: root evaluations at an explicit temp dir, never the CWD
  (`crates/ripr/src/output/gate/tests.rs`, slice 3 for CWD-rooted inputs).
- (b) Live-repo dependence: the gate fixture matrix roots at `repo_root()`,
  so worktree git state leaks into compared outputs. Mitigated slice by
  slice; the corpus-relative matrix still requires its root (residual).
- (c) Wall-clock assertions: assert kill-completion via process probes, not
  human-time bounds; keep the short discriminating deadline as the input
  (`crates/ripr/src/git.rs`, slice 2).
- (d) Unhardened fixture git: bare `Command::output()` git spawns starve
  under load. Route every fixture-git call through the shared deadline +
  idempotent-retry + reconcile helper
  (`crates/ripr/src/testing/fixture_git.rs`, slice 1).
- (e) Env-triggered re-bless: `RIPR_UPDATE_FIXTURES` bare presence silently
  converted asserts into rewrites. Only the explicit value `=1` opts in
  (`crates/ripr/src/testing/rebless.rs`); the crate forbids `unsafe_code`
  and `set_var` is `unsafe` in edition 2024, so the leak simulation runs
  through the ambient environment, never in-test mutation.

Lesson: classify first by shared-state mechanism, then fix one mechanism per
slice with a discriminating control. New family members get their own
investigation per the escalation rule (same operation green in isolation and
red only under concurrency = structural).

## 2026-09-29: Unchanged lexical-fallback test files and complete runs (#4775)

#2698 discloses lexical fallback on the repo/seam-inventory path (stderr).
Diff-scoped `ripr check` did not. An unchanged test file with a nightly-only
construct (`Some(y if y > 0)`, `Err(!)`, or any other reference-parser
refusal) was indexed lexically; compact `#[test] fn p() { ... }` registrations
then vanished from related-test discovery. The changed production owner read
`no_static_path` while `analysis_outcome` stayed complete.

#4722/#4773 cover *changed* files as `producer_failure`. This lane is the
unchanged test-file follow-up. The TypeScript analog is #4261: do not mark
every run in a nightly-feature crate partial merely because some unused test
file failed extraction. Emit `rust_lexical_test_index_partial` only when a
classified owner actually consulted that file.

Lesson: stderr disclosure on a different analysis mode is not a machine
limitation. Related-test dropout is a completeness fact, not a classification
vocabulary change. Owner-call scans must mask comments and strings so a
comment mentioning the owner cannot make the crate partial. A `fn owner()`
declaration, a same-named call in another crate, and a long repository path
are not reasons to abort analysis or mark an unused nightly file as
consulted; a turbofish `owner::<T>(...)` and `#[ test ]` still are.

## 2026-07-29: Property tests and lexical fallback disclosure

Added the first property-based tests (`proptest`) for the diff parser. The
three highest-value properties: parser totality (never panics), structural
invariants (no empty paths, no newlines in text), and line-number validity
(`new_side_line >= 1`). The existing hand-rolled LCG fuzz tests stay as
deterministic regression sets; proptest adds automatic shrinking.

Also fixed the lexical adapter's `used_lexical_fallback` flag: it was hardcoded
`false` inside the function that IS the lexical fallback. The dispatcher
overwrote it at the call site, but direct calls (including unit tests) saw the
wrong value. Now set to `true` inside the adapter so the flag is honest
regardless of caller (#2698).

Lesson: hand-rolled LCG fuzzing with fixed seeds finds specific regressions
but cannot prove invariants hold across the input space. Property tests with
shrinking are the right tool for parser totality and structural soundness.

## 2026-05-01: Product Contract

`ripr` answers a narrow question:

```text
For the behavior changed in this diff, do the current tests appear to contain
a discriminator that would notice if that behavior were wrong?
```

This should remain the filter for roadmap, architecture, and output decisions.

## 2026-05-01: Static Language

Static findings should use conservative exposure language:

- `exposed`
- `weakly_exposed`
- `reachable_unrevealed`
- `no_static_path`
- `infection_unknown`
- `propagation_unknown`
- `static_unknown`

Do not use mutation-runtime outcome language such as `killed` or `survived`
unless explicit real mutation data is being reported in a calibration context.

## 2026-05-01: Architecture Shape

Keep one published package until there is a real external contract:

```text
Package: ripr
Binary: ripr
Library: ripr
Automation: xtask, unpublished
```

Internal modules remain the seam:

- `domain`
- `app`
- `analysis`
- `output`
- `cli`
- `lsp`

## 2026-05-01: Current Bottleneck

Distribution and product framing are in place for alpha. The next bottleneck is
analyzer truth:

```text
line-oriented scanner
-> facts
-> parser-backed syntax
-> owner symbols
-> oracle facts
-> flow facts
-> activation values
```

## 2026-05-01: Extension Path

The normal editor path must not require `cargo install ripr`. The extension
should resolve the server in this order:

```text
ripr.server.path
bundled server binary
downloaded cached server binary
verified first-run download
ripr on PATH
actionable error
```

## 2026-05-02: Runtime State Is Not Repo State

Durable repo knowledge belongs in reviewed docs, campaign manifests,
capability metadata, traceability, specs, and fixtures. Runtime/session state
belongs under generated artifact directories such as reports, receipts, or
learning output.

Do not commit local checkout notes, machine-specific paths, chat transcript
artifacts, or one-run command transcripts as repository state.

## 2026-05-03: Reasoned Policy Allowlists

Narrow exception files that bypass repo-wide checks should be structured, not
bare paths. Every entry needs an `owner` and a written `reason`, and the
checker should fail on missing or blank values, duplicate matchers, absolute
paths, backslash paths, and overly-broad globs.

The current example is `.ripr/static-language-allowlist.toml`, validated by
`parse_static_language_allowlist` in `xtask/src/main.rs`. Glob entries are
restricted to a small scoped set (`docs/*.md` and `docs/**/*.md`); broader
patterns are rejected at parse time. The legacy `.ripr/static-language-allowlist.txt`
file is rejected with a migration message if both files coexist.

Future narrow exception files should follow the same contract:

- `.ripr/test_intent.toml` (planned in `test-intent/v1`)
- `.ripr/suppressions.toml` (planned in `suppressions/v1`)

A reviewer one year from now should be able to look at any allowlist entry and
understand why it exists, who owns it, and whether the exemption could be
rewritten away. "Allowlisting because tests fail" is not a reason; "this file
defines the language boundary and must quote prohibited terms verbatim" is.

## 2026-05-04: Empty Diff Is Not Repo Baseline

A `git diff origin/main...HEAD` is empty on `main` itself. Any analysis
driven by that diff produces zero findings on `main`, regardless of
the repo's actual state. Public README badges and store-facing signals
must therefore come from a baseline that does not consult the diff.

In `ripr`: `cargo xtask badge-artifacts` is diff-scoped and feeds PR
review; `cargo xtask repo-badge-artifacts` is repo-scoped (via
`analysis::run_repo_analysis`) and is the only path safe for public
badges. Native badge JSON carries `scope: "diff"` or `scope: "repo"`
on schema 0.2 so consumers can distinguish.

Companion: a repo baseline must include test files in its index even
when probe seeding stays production-only. Otherwise the classifier's
`find_related_tests` cannot reach integration tests under `tests/`,
and `no_static_path` silently inflates.

Generalizes beyond `ripr`: any tool whose primary mode is
diff-relative needs an explicit repo-baseline mode before it can
drive public signals. Graduated from
`docs/FRICTION_LOG.md` 2026-05-03 entry "diff-scoped badge artifacts
mistaken for repo-scoped baseline."

## 2026-05-04: Live Source Beats Paraphrased Schema

When briefing a subagent or a fresh session on a schema, paste the
live JSON output (or the source-of-truth code path) into the brief.
Do not paraphrase from memory. Tests built against a paraphrased
schema pass against fixtures that match the brief, not against the
real output, and the mismatch surfaces only at integration smoke.

Same pattern applied to file paths, CLI arguments, and config keys:
the live source is the contract. A planning packet that paraphrases
the contract is a proposal, not a spec.

Graduated from `docs/FRICTION_LOG.md` 2026-05-03 entry "briefing off
in-memory schema instead of reading source."

## 2026-05-04: Step 0 Premise Check

Before editing on a long-context resume, the executor verifies the
operating brief's premises against current repo state:

- `git fetch origin` and check whether `main` has advanced
- `git status` and `git log --oneline origin/main..HEAD` to see what
  is actually on the working branch
- `cargo xtask check-goals` and `cargo xtask goals next` to see
  the manifest's "next item"
- `gh pr list` for open PRs that may already do part of the work
- read cited files at cited line ranges; live source over paraphrased
  schema

When a premise is stale, **stop, surface the delta, and ask** rather
than silently adapt. Stale premises that slip past Step 0 cause
re-implementation of merged work, silent path-locks, and missed
dependencies between concurrent PRs.

The cost of pausing for Step 0 is low; the cost of acting on a stale
premise is a wasted PR or a misaligned campaign. Graduated from
`docs/FRICTION_LOG.md` 2026-05-03 entry "two-voice operating brief"
and the Campaign 4A pattern across #204, #209, #212. Codified in
[`docs/reference/AGENT_HANDOFF_PROTOCOL.md`](reference/AGENT_HANDOFF_PROTOCOL.md).

## 2026-05-04: PR Bodies Are LLM Context

PR descriptions, commit messages, and issue bodies are read by future
sessions, code-review bots (CodeRabbit, ChatGPT review passes), and
the author themselves weeks later. Densify them:

- exact schema fields, exact version strings, exact line ranges
- the load-bearing test names, not "tests added"
- explicit non-goals so reviewers do not expect them
- the *why* first, then the *what*

A short PR body that says "fixes X" forces every downstream reader to
re-derive the context. The owner skims; CodeRabbit, ChatGPT, and
future sessions consume. Codified in
[`docs/reference/AGENT_HANDOFF_PROTOCOL.md`](reference/AGENT_HANDOFF_PROTOCOL.md).

## 2026-05-04: CodeRabbit Silence Is Not Approval

CodeRabbit's review output is advisory:

- positive review = signal worth reading
- silence (rate-limit, queue depth, missed trigger) = **not** approval

CI gates are the floor. Real human review is the ceiling. CodeRabbit
sits between them and helps, but the absence of feedback should never
be read as endorsement. Surfaced repeatedly across Campaign 4A; codified
in [`docs/reference/AGENT_HANDOFF_PROTOCOL.md`](reference/AGENT_HANDOFF_PROTOCOL.md).

## 2026-05-04: Checked-in JSON Beat Pages for v1 Dogfood Hosting

Custom Shields endpoints need a stable public URL. For `ripr`'s own
v1 dogfood badge, **two committed JSON files served via
`raw.githubusercontent.com` are simpler than a GitHub Pages
deployment**:

- no Pages enablement requirement
- no deploy workflow + `policy/workflow_allowlist.txt` entry
- no implication that downstream users must enable Pages
- badge changes show up in PR diffs (useful while the count is still
  stabilizing)

The product contract that survives is `ripr emits Shields-compatible
JSON` — hosting is a replaceable layer. The v2 path is a hosted
service or org-level badge-host repo so users do not self-host at all
(see `deferred/hosted-badge-service`).

Graduated from the #209 design pivot (Pages prototype rejected for
v1; checked-in JSON adopted). See `docs/BADGE_POLICY.md` § "Why
checked-in JSON, not GitHub Pages."

## 2026-05-04: Worktree Mode Defaults

Subagent dispatch:

| Mode | When |
| --- | --- |
| Inline (current branch) | 1–2 disjoint sub-tasks, current branch state matters |
| Manual worktree | 3+ agents in parallel on disjoint files, explicit base |
| Auto worktree isolation | rarely; cuts from the wrong base for active feature-branch continuation |

When using a manual worktree, the agent prompt **must** forbid:
`git checkout`, `git switch`, `git branch -D`, `git stash`, `git
reset --hard`, `git worktree remove`. The agent stays in the
assigned directory, edits files, runs tests, and reports back. If
branch state looks wrong, it stops and reports rather than repairing.

Reason: worktree agents that reach for ordinary repo-level Git
commands disturb the main worktree's branch state in ways the owner
cannot easily diagnose. Codified in
[`docs/reference/AGENT_HANDOFF_PROTOCOL.md`](reference/AGENT_HANDOFF_PROTOCOL.md).

## 2026-05-01: Engineering Debt to Track

The repository currently contains `unwrap`/`expect` usage in code and tests.
That conflicts with the target engineering bar. Do not normalize this pattern in
new work. Pay it down in a scoped PR with explicit fallible handling and tests.

Observed inventory during PR 0:

```text
1 production expect() call site:
  crates/ripr/src/lsp.rs

13 test unwrap() call sites:
  crates/ripr/tests/cli_smoke.rs
  crates/ripr/src/analysis/mod.rs
  crates/ripr/src/lsp.rs

4 string-pattern matches in rust_index.rs intentionally detect unwrap/expect in
analyzed user code and are not panic-family call sites.
```

## 2026-05-12: Evidence Text Now, Structured Field When Second Consumer Appears

### Context

A recurring situation while extending analyzers: a new evidence kind
needs to flow from an adapter to the rest of `ripr`, and a spec
already documents a structured shape for it. The textbook move is to
add the typed field today. In practice, doing that for a single
producer with no consumer balloons the diff and pulls in renderer,
fixture, and golden churn that defends nothing observable.

Surfaced concretely during Campaign 27 work on TypeScript preview
facts, where `mocked_module` static-limit detection had a choice
between adding a structured `Finding.static_limit_kind` enum field
and emitting a stable-prefix string in the existing
`Finding.evidence` array.

### The pattern

For a new evidence kind, ship as a stable-prefix string in the
existing `evidence` array first:

```text
static_limit mocked_module: `./api`
```

The prefix is grep-friendly (`starts_with("static_limit ")` is a
stable contract). The renderer, JSON shape, SARIF emitter, badge
output, and the LSP all keep working without changes. Fixture
re-bless touches the one file that actually gained evidence.

Promote to a structured field on `Finding` (or wherever the spec
places it) when a real second consumer appears. Until that trigger
exists, the text-with-prefix carries the information forward without
paying for schema ceremony that nothing reads.

### When text-with-prefix is the right call

- At the time of the scoped text-prefix ship, a single adapter is the
  only producer of the signal.
- At that same decision point, no live consumer reads the typed shape:
  no scanner aggregating by kind, no LSP code-action keyed on the
  variant, no policy aggregator counting cases.
- The scoped-PR contract is pushing for one production delta in
  this PR; promoting to a schema field would expand the diff several
  times over (constructor sites, every renderer, every TS fixture
  re-blessed to confirm field absence, serialization tests).
- The signal is straightforward enough that one stable prefix
  encodes it cleanly.

### When to promote to the structured field

- A second adapter wants to emit the same kind of signal, and the
  text prefix is starting to feel like a small parallel protocol.
- A real consumer materializes: a policy-readiness scanner that
  needs to aggregate by kind, an LSP code-action that branches on
  the variant, a metric over the typed vocabulary.
- The prefix family has grown past two or three forms and the
  string-parser at the consumer side is becoming non-trivial.
- The spec's structured vocabulary needs to be enforced — at that
  point, the typed enum carries the closure over the variant set
  and the text prefix cannot.

### Hazard

A structured field that exists on paper in a spec but is not yet
emitted by any adapter is an attractive nuisance. The next reader
sees the spec, sees the absence, and reads the text-only ship as
under-delivery rather than as a deliberate deferral.

Mitigation: file the follow-up issue at the same time as the
text-only ship. Name the second-consumer trigger explicitly in the
issue, link the spec line that documents the structured shape, and
link the analyzer site that emits the text form today. The deferral
is then recorded, not hidden.

### Concrete example

- PR #791 (`analysis(ts): TypeScript preview facts — mocked-module
  static-limit reporting`) chose the text-with-prefix form before a
  live typed consumer existed.
- Issue #807 (`domain: emit structured static_limit_kind field on
  Finding`) records the follow-up after the consumer pressure became
  real.
- The scanner that aggregates by kind once the typed field is emitted:
  `crates/ripr/src/output/policy_readiness.rs:800-810`.
- The spec defining the structured vocabulary:
  `docs/specs/RIPR-SPEC-0026-language-adapter-contract.md`
  (`static_limit_kind`).

## 2026-05-12: Cache-TTL-Aware CI Watcher Economics

### Context

Agent loops that poll external state during a long-running task - CI
watchers, deploy waiters, queue drainers, anything that sleeps and
then checks - have a non-obvious cost dimension beyond API rate
limits: the LLM's prompt-cache TTL shapes the optimal polling
interval. Surfaced concretely during Campaign 27's PR watcher work
(PRs #794, #801, #804).

### The math

The Anthropic prompt cache TTL is roughly five minutes. Around that
window, three regions emerge:

```text
warm zone:        sleep <  ~5 min   conversation stays cached
danger zone:      sleep ~= 5 min    cache miss, no amortization
committed sleep:  sleep >> ~5 min   one cache miss across a long wait
```

- A watcher that sleeps under the TTL wakes up against a warm cache
  and reads only the new tool output.
- A watcher that sleeps exactly through the TTL pays a full re-read
  of the conversation context every cycle. This is the worst-case
  region: highest token cost per useful poll.
- A watcher that commits to a long sleep (twenty-plus minutes) pays
  one cache miss, but spreads that cost across many minutes of
  external progress.

This is a generally true coordination protocol for any agentic system
that polls external state. The specific TTL is an Anthropic prompt
cache fact today; other providers have their own cache windows, but
the three-region structure is the same.

### What works

- Active CI watch: 180-270 s backoff. Stays inside the warm zone,
  with enough headroom that one slow tool call does not push the
  cycle over the TTL.
- Genuinely idle ticks (no active PR, waiting for an unrelated
  trigger): 1200-1800 s. Commits to one cache miss per long wait
  instead of churning.
- Exit-early signals on every wake: a CI state of `CLEAN`, `UNSTABLE`,
  or `HAS_HOOKS` means ready to merge; a failure conclusion means stop
  and report; a `BEHIND` mergeable state means rebase, then re-watch.

### What doesn't

- `gh pr watch` default cadence (three-second polling). Burns the
  authenticated GitHub API rate limit fast and re-enters the agent
  loop too often to amortize cache cost meaningfully.
- Roughly 300 s polling. Lands in the danger zone: each wake pays a
  full cache miss without buying much external progress.
- Tight infinite loops with no backoff. Same failure mode as the
  default `gh pr watch`, plus the agent has no chance to terminate on
  the exit-early signals above.

### Operational signals to watch for

For GitHub PR watchers specifically, the merge-readiness signals worth
handling explicitly:

```text
CLEAN       ready
UNSTABLE    ready (non-required check failing)
HAS_HOOKS   ready (waiting on optional hook)
BEHIND      needs rebase, then re-watch
DIRTY       conflict, stop and report
```

Without GitHub merge queue or auto-merge enabled, concurrent merges on
a busy repo produce repeated `BEHIND` transitions; Campaign 27 saw
five to six rebase cycles per PR. Merge queue removes that class of
loop entirely.

### Limitations

- The five-minute number is the current Anthropic prompt-cache TTL.
  If that window changes, or if the watcher runs on a different
  provider, the warm/danger/committed boundaries shift but the
  three-region structure does not.
- The exit-early signals above are GitHub-specific. The general
  principle - wake, check, exit on a small set of terminal states,
  back off otherwise - transfers to other coordination targets.

## 2026-05-12: Agent-Readiness Emerges From Doctrine And Gates

Most repositories that call themselves agent-ready import a Python
orchestration framework, an LLM client, or a prompt-templating library
and call the job done. This repo deliberately does not. There is no
agent SDK, no orchestration runtime, no retry-with-backoff helper, no
prompt template, and no LLM-coupling crate in `Cargo.toml`. The
production surface is plain Rust, the automation surface is
`cargo xtask`, and the merge surface is GitHub primitives.

### What we have instead

The agent-readable layer is doctrine plus checks that fail fast:

- `cargo xtask check-*` gates such as `check-architecture`,
  `check-static-language`, `check-no-panic-family`, `check-file-policy`,
  `check-public-api`, `check-workspace-shape`, `check-dependencies`,
  `check-output-contracts`, `check-traceability`, `check-network-policy`,
  `check-capabilities`, and `check-fixture-contracts`.
- ADRs that supersede their own prior versions with hash references.
  `docs/adr/0009-python-parser-substrate.md`, for example, cites the
  original decision in commit `d70f1802`.
- `.ripr/traceability.toml` mapping spec to tests to code to outputs
  to metrics for every behavior, enforced by `check-traceability`.
- `.ripr/goals/active.toml` as a single-file machine-readable
  campaign state, drivable by `cargo xtask goals next`.
- Per-fixture `SPEC.md` files turning fixtures into compiled
  documentation, enforced by `check-fixture-contracts`.
- Squash-merge with descriptive commit titles, making `git log
  --oneline` a searchable campaign history.
- Symmetric durable preference stores: an agent-side cross-session
  store for habits and operator preferences, and repo-side
  `docs/LEARNINGS.md` for repo knowledge worth surviving sessions.

### Why this works

Three reasons.

First, agent-readiness is an emergent property of engineering
practice, not a dependency to import. The same artifacts that make a
human reviewer effective - specs, fixtures, ADRs, gates, and
traceability - also make an agent effective. The repo does not need a
separate agent layer because the doctrine layer is already there.

Second, the right abstraction layer is doctrine that humans and agents
both consume, enforced by checks that fail fast. Doctrine written down
but not enforced rots quietly; doctrine enforced by a gate fails
loudly the first time it is violated. The `check-*` gates turn taste
into CI signal.

Third, the investment compounds. Every campaign deposits more
traceability, more fixtures, more ADRs, and more repo learnings. The
next campaign - for the next agent, the same agent in a fresh session,
or a human contributor - starts from a richer base. Agent-specific
tooling ages out fast: the SDK gets deprecated, the prompt format
shifts, or the orchestration framework forks. Doctrine in Markdown
plus gates in Rust does not.

### How to keep this working

When tempted to add an agent-specific dependency or a hand-rolled
orchestration helper, write the doctrine artifact first:

- If the new behavior changes a public contract, add a spec under
  `docs/specs/` and an entry in `.ripr/traceability.toml`.
- If it constrains future contributors, add an ADR under `docs/adr/`.
- If it can be expressed as "this thing must never appear in output,"
  add a `cargo xtask check-*` gate and a row in the relevant `policy/*`
  or `.ripr/*` allowlist.
- If it changes how an agent should behave across sessions, add an
  entry here in `docs/LEARNINGS.md`.

Only reach for a tool, agent-specific or otherwise, when doctrine
alone cannot express the constraint and a gate alone cannot enforce
it. This ordering keeps the repo's durable conversation in the repo.

### Concrete example: Campaign 27 substrate recovery

Campaign 27 (Language Adapter Preview) initially picked
`ruff_python_parser` as the Python substrate in ADR 0009, original
version in commit `d70f1802`. That choice rested on an assumption that
the parser was published; in fact `ruff_python_parser` is a workspace
crate inside the Ruff monorepo and is marked `publish = false`. The
original ADR even named `rustpython-parser` as the documented fallback
under Revisit Criteria.

The recovery - switching the substrate from `ruff_python_parser` to
`rustpython-parser` mid-campaign, then landing the Python preview
adapter scaffold in #804 - required no agent-specific tooling. It
required:

- ADR 0008, the TypeScript parser substrate template, as the
  structural precedent for ADR 0009.
- Fixture-with-`SPEC.md` examples already in the repo as the contract
  for what the new adapter must extract.
- The `check-dependencies` gate forcing the substrate switch to be
  documented in `policy/dependency_allowlist.txt` before the new
  dependency could land.
- An ADR supersession arc visible from `git log --oneline`:
  `d70f180 adr: Python parser substrate ADR (#770) (#794)` to
  `d871d05 adr(py): switch Python parser substrate to rustpython-parser (#801)`
  to `463b0b9 analysis(py): Python preview adapter scaffold (#804)`.
- A short agent-side preference entry that "proceed" means
  act on the obvious next thing.

Eight PRs shipped in one session, from an agent that had not seen this
codebase before, with the recovery executed cleanly. The agent did not
need to remember the original substrate failure; the ADR text recorded
it, and the gate would have caught any quiet regression.

### Evidence the gates are not theater

The static-language gate (`cargo xtask check-static-language`) has, on
at least one occasion, flagged its own author for writing one of the
banned-vocabulary words in a code comment. A gate that catches its
author is doing real work. The same gate is the reason this learning
describes those terms as "the banned-vocabulary list" rather than
emitting them in plain prose: doctrine constrains the doctrine
document itself, and that is the point.

### Posture for future readers

- Resist adding an agent SDK or LLM-coupling crate to `Cargo.toml`.
- When adding a new behavior, add the gate that enforces it.
- When making a one-off architectural decision, write the ADR before
  the code.
- Treat the conversation as latency; treat the repo as the durable
  conversation.

## 2026-05-21: Repair Loop Is the Product-Critical Lane

When parallel improvement ideas compete for attention, keep the `ripr-swarm`
repair loop on the critical path:

```text
canonical actionable gap
-> repair packet
-> dry-run / attempt
-> verify command
-> receipt command
-> outcome report
-> readiness / next action
```

A repo control-plane/source-of-truth model is useful, but should be treated as
supporting infrastructure unless it directly increases repair-loop operability.
Durable product truth remains in repo-owned docs/spec/proposal/ADR/traceability
surfaces (or a future `.ripr-spec/` namespace), while tool-local goal state
remains operator state that references those durable artifacts.

Practical sequencing rule:

1. ship bounded repair-attempt evidence movement;
2. then tighten proposal/spec/ADR/closeout templates and validators as a
   separate infra lane.

## 2026-06-11: Verification Discipline And Gate/Cache Gotchas

Hard-won during a multi-PR autonomous campaign. Each item cost a real CI failure
or a near-miss.

### Verify with the aggregate policy path

Running a few `cargo xtask check-*` gates by hand before pushing missed two
required gates twice in a row (`check-generated`, then `check-static-language`).
The required Rust gate set runs as the named per-producer steps in
`.github/workflows/rust-gates.yml` (routed by `routed-rust.yml`). Mirror it
locally with one command:

```bash
cargo xtask ci-policy
```

The current aggregate policy path runs the required policy checks and catches
what a subset misses. The original facade is now Windows-only for retained
evidence admission (#5044/#13012); other hosts avoid its repeated scan (#12916).
Pair it with a behavioral repro of the actual change — gate-pass is necessary,
not sufficient.

### Subagent builders emit stale diagnostics; `cargo check` is ground truth

Long builder runs leave the IDE diagnostic snapshot mid-edit, so rust-analyzer
reports E0425/E0308 that are already fixed. Do not trust them and do not trust
the builder's "all green" self-report. Run `cargo check -p ripr --all-targets`
(0 errors = clean) and a behavioral repro every time.

### The static-language gate scans all tracked prose, not just output

`check-static-language` walks every tracked `.md/.rs/.txt/.json/.toml/.yml/.yaml`
file (minus the `docs/*.md` glob exemption and path allowlist) and bans
`killed/survived/untested/proven/adequate` anywhere — including YAML comments and
policy-file reasons, where those are innocent English. In output, use the
exposure vocabulary; in prose, a plain synonym. `xtask/src/main.rs` is
self-exempt (it must name the forbidden terms).

### Default caps and the cache: a truncated hit must not read as complete

When a full-repo run is bounded by default (`repo-exposure` 10k seam cap), the
seam-cache key must include the effective limit (`seam_limit_key`) and the cache
envelope must persist the limit metadata. Otherwise a capped run and an
unbounded run share a cache file, or a cache hit serves a truncated result as
`run_status: "complete"` — silently reintroducing the dishonesty the bound was
meant to fix. `#[serde(default)]` on the new envelope field keeps old (full-run)
caches readable as "complete".

### Any hash over a path must normalize separators

Content-addressed ids hash a filesystem-walked path; `\` on Windows vs `/` on
Linux produced different ids and failed Linux CI on Windows-blessed goldens.
Normalize `\` -> `/` before hashing.

### Strict "up to date branch" serializes merges

Under branch protection requiring up-to-date branches, every merge forces all
other open PRs behind, each needing `update-branch` + a full re-run on the slow
self-hosted lane. Merge the higher-cost lane's PR first; a merge queue would
remove the thrash but is a deliberate settings change.

## 2026-06-11: The Evidence-to-Repair Campaign — Product/Process Isomorphism And Delegability

Synthesis from the wave that built RIPR's PR/LSP/agent surfaces (pr-evidence
summary, review repair cards, the four LSP cockpit commands + restrained
diagnostics, the VS Code surface). The durable, transferable lessons — kept here
because they outlive any single PR.

### The product is the process; that is why it is agent-buildable

RIPR's loop — raw signal -> canonical evidence -> actionability decision ->
bounded repair packet OR named limitation -> verify -> receipt — is the same
loop a competent agent runs to build it: scout -> spec -> build -> verify-self
-> scoped PR -> CI gate -> merge. They are isomorphic. RIPR is not "a tool for
agents"; it is an externalization of the discipline that makes work safe to
delegate. The builder and the built share an architecture, which is exactly why
a fleet could build it. When designing a new surface, design it as that same
loop.

### Legibility + bounded scope + fenced irreversibility = delegability

The repair packet (edit-cage + verify + receipt + must_not_change), the
operating model (scoped PR + facade gate + merge, with the crates.io publish as
the only hard stop), and the repo's own authorship all reduce to one shape:
bound the task, make the limits legible, fence the irreversible, verify rather
than trust. Keep new work inside that shape; it is what lets non-authors (other
agents, or a non-specialist human) own the result.

### Honesty is the product; silence that reads as "clean" is the cardinal sin

The most valuable fixes were all the same shape: a run that did not fully do its
job *looking* like it did — a bounded full-repo run reporting `complete`, a
cache hit serving a truncated result as complete, preview-language content
yielding "no findings" when it was not really analyzed. Fail-closed means the
tool must self-declare what it could not determine. The honesty primitives
(`run_status`, `limitations[]`, `source_location_unresolved`,
`not_actionable_or_incomplete`, `no_limitation`, `no_snapshot`) are one
"evidence-state" word in different costumes — **unify them into one shared
vocabulary** rather than re-inventing per surface (the highest-leverage refactor
left).

### Plausible-but-wrong is the dominant failure mode — verify the claim, not the symptom

Subagent builders report "all green" while live IDE diagnostics show compile
errors (almost always stale mid-edit snapshots — `cargo check` is ground truth).
A `doctor` shipped recommending `ripr check --diff origin/main...HEAD`, which
fails because `--diff` wants a file — the line was verified to *print*, not to
*run* (textbook weak oracle). A "not fail-closed" bug was nearly filed that was
actually a `| head` pipe masking the real exit code. The discipline: trust
`cargo check` + a behavioral repro of the *effect*, never a self-report or an
IDE diagnostic; run the aggregate policy gate set with
`cargo xtask ci-policy` before
pushing (cherry-picking gates leaked `check-generated` and a forbidden word);
and verify the claim, not the pipeline that measured it.

### Adoption breakage is invisible to the people who built the tool

The issue tracker was full of infra/CI/spec items. The genuinely user-facing
break — the documented `check -> explain/context` drill-down dead in the default
(human) output mode — had no issue, because maintainers already knew the magic
incantation. The "easy to adopt" property cannot be assessed from inside; it can
only be *walked*. Dogfooding the actual user/agent path found more real value
than grinding the backlog. The unwalked path that matters most next: the full
agent loop end-to-end (status -> packet -> edit-in-cage -> verify -> receipt ->
re-status).

### Navigation guidance must be replayable, not merely printable

The first `check -> explain/context` route looked correct when inspected as
text, but a user replaying it could lose the analyzed scope or pass options the
follow-up parser did not accept. The reliable contract is an executable
round-trip: preserve the finding identity, analysis scope, artifact inputs,
mode, and supported configuration flags, then run the copied command against a
fresh binary. Golden output proves the guidance is present; CLI smoke tests
prove that the guidance actually works.

### Constraints produced autonomy — the intuition inverts

Conservative-language gates, the scoped-PR contract, traceability, and the
facade test are what let many PRs ship without a human reading each line: the
machine-checkable doctrine substitutes for human trust. For autonomous work,
more well-designed constraints = more delegable autonomy, not less. The gates
are a feature of the product (they are why it is buildable), not overhead — do
not erode them to move faster; they are the load-bearing wall.

## 2026-06-12: Closing the receipt → outcome → route-quality loop — the honesty-detection discipline

The "unwalked path that matters most next" from the prior entry — the full agent
loop `status -> packet -> edit-in-cage -> verify -> receipt -> outcome ->
route-quality` — was built and closed across ten PRs (#1130–#1139, then surfaced
through CLI, PR summary, LSP, VS Code, and an agent flow doc). The durable
lessons are not about the features; they are about how to add a *number* to an
honest tool without lying.

### `not_available` is better than a fake zero — and a fake zero is the cardinal sin in numeric form

A count reported as a number — *even `0`* — asserts "we inspected this condition
and here is the result." That assertion is only honest if a real production
condition can produce a non-zero value. A `verify_failed_receipts: 0` computed
over a field that no production path ever populates reads as "no receipts failed
verify" when the truth is "nothing can make this non-zero." That is strictly
worse than `not_available`, which honestly says "not derivable yet." This bit us
once for real (#1130: counted `gap-ledger receipt.state`, which the build never
sets — reverted to `not_available` with regression guards), and the rule then
caught two later attempts before they shipped.

### Trace the *producer*, not the consumer — and demand an end-to-end proof

For any `not_available -> count` flip, the question is never "does the field
exist?" but "what *writes* this field in non-test code, and can a real condition
make it non-zero?" `verify_failed_receipts` became real (#1131) only because
`verify_result` is genuinely populated by the swarm-ingest verify flow and `fail`
is a validated, supported value — proven by a fixture flowing a real failed
verify end-to-end, not a unit test that hand-sets the field. `stale_receipts`
stayed `not_available` because the honest investigation found the staleness
signal lives in `swarm-ingest.json`, which the attempt-ledger build never
consumes — so a non-zero is not producible, and declining to ship a count was
the correct result. The negative finding is a feature, not a failure.

### Verify the *claim* against the *real* repro, on a *fresh* binary

A builder's green test suite proves the cases it chose to test, which can be
exactly the cases that miss the bug. #1140's first pass disclosed preview-language
files only when the adapter was *enabled* — its tests passed, but the issue's
actual repro (`ripr check --diff ts.diff` with no config) was still silently
empty, and the builder's own "proof" had run a stale binary built from `main`.
Only a behavioral repro of the *reported* repro, against a freshly-built binary,
caught it. Stale IDE/editor diagnostics flagged phantom compile errors ~11 times
across this campaign; the committed `RUSTFLAGS="-D warnings"` build was clean
every time. The discipline that held the line: never merge on a report — merge on
the compiler and a fresh-binary repro of the real thing.

### The analysis usually already exists; the work is honestly *surfacing* it

Route-quality metrics, the attempt ledger, receipt lifecycle states — most were
already computed deep in the codebase. Each loop-close PR was a *surfacing*
exercise (a standalone report, an LSP field, a VS Code command), and the only
real risk at each step was fabricating a field whose producer wasn't actually
reachable. Cheap adversarial validation caught two such gaps on paper (a VS Code
command with no LSP producer; an agent doc describing commands that didn't exist
yet) before any code was written. Plan with cheap agents, surface with stronger
ones, and put the verification budget on the producer-reachability question.

## 2026-06-12: Release-State Boundary and crates.io Query Honesty

Two operator-grade lessons surfaced from a single stale sign-off phrase
("published 0.9.x untouched, crates.io the one hard stop") that turned out to be
wrong in two independent ways. Both are reliability lessons, not release notes.

### The release hard stop is the version bump, not an ad-hoc `cargo publish`

The published-vs-unreleased boundary, stated precisely:

```text
0.9.0 is published on crates.io.
ripr-swarm main is ahead of published 0.9.0 (all current campaign work is unreleased).
crates.io publish is AUTOMATED by the gh version-bump / GitHub release workflow.
The irreversible trigger is therefore the VERSION BUMP, not a manual `cargo publish`.
swarm CI only ever runs `cargo publish -p ripr --dry-run` (validation, never a real publish).
```

So the rule for autonomous work: normal swarm development is fine (PRs, tests,
dry-runs, docs, changelog drafts, release-candidate prep, source-sync prep), but
do **not** bump the release version or trigger the release workflow without
explicit approval — that lever auto-publishes. Since #2711 the version lives in
the root `Cargo.toml` under `[workspace.package]`, and `crates/ripr/Cargo.toml`
inherits it with `version.workspace = true`. The approval boundary is the
*version value*, wherever it is declared: editing the root `[workspace.package]
version`, or replacing the member's `version.workspace = true` with a literal,
both cross it. Publishing the
current work is an explicit next-release decision (choose 0.9.1 vs 0.10.0, audit
what is on main since 0.9.0, draft changelog, source sync, then bump).

### crates.io API errors are not release facts

A crates.io `403` can mean the request *reached* crates.io but failed the API
data-access policy — most often because no identifying `User-Agent` was sent. Do
not parse an HTTP error body as crate metadata; check the HTTP status first.

```text
Bad:  HTTP 403 body parsed as JSON -> max_version = None -> conclusion: "not published"
Good: HTTP 403 -> status: crates_io_query_failed (data-access / missing user-agent)
                -> conclusion: UNKNOWN, not "unpublished"
```

For any release-state check: use an identifying `User-Agent`
(`curl -H "User-Agent: EffortlessMetrics-ripr-release-check/0.1 (contact: ...)"`),
treat non-2xx as `unknown`/error rather than absence, and confirm published state
through a 2xx response or the crates.io UI. This is RIPR's own philosophy turned
on its own tooling:

```text
unknown is not zero
limited is not clean
failed lookup is not absence
```

The meta-lesson: the original misread blamed the local *sandbox* for what was
crates.io's *policy* (the network was wide open — 200s everywhere once a
User-Agent was sent). That is the exact proxy-for-artifact failure the tool
exists to catch, aimed at the operating environment instead of the code. Read the
error the artifact actually returned; do not round it off to the nearest
convenient cause.

## 2026-06-12: TypeScript repair-packet flip reuses the Rust validator, never a parallel path (RIPR-SPEC-0087)

The TypeScript `repair_packet_ready: false → true` flip (RIPR-SPEC-0087 §PR7)
calls the **existing shared** `validate_agent_gap_record_packet` in
`output/agent_seam_packets.rs`. It does NOT introduce a parallel TypeScript
completeness validator, mirror, or inline re-implementation.

The projection lives in `output/typescript_packet_projection.rs::typescript_gap_record_for`,
which builds a `GapRecord` from preview evidence. If the shared validator returns
`Ok(())`, the finding flips; otherwise it stays preview. This architecture means
there is exactly one source of truth for "what counts as a complete repair packet".

Key constraints for any future change:
- `analysis/**` must NOT import `crate::output` (architecture gate enforces this).
- The projection is in `output/`, not `analysis/`, to satisfy this constraint.
- G-A (category must be `incomplete_repair_packet`) is the most important precondition —
  it prevents static_limitation, strong_oracle_observed, ambiguous_related_test, and
  missing_context findings from accidentally flipping.
- The only flip condition: G-A through G-F ALL hold AND `validate_agent_gap_record_packet`
  returns `Ok(())`. There is no shortcut.
- `authority_boundary` stays `"preview_advisory_only"` even when flipped. TypeScript
  remains preview; the flipped finding is delegatable but not gate authority.

## 2026-06-13: Surface projection for a TypeScript packet goes through the shared renderer, not a parallel TS renderer (RIPR-SPEC-0088)

RIPR-SPEC-0088 (§PR8) projects the GapRecord computed in §PR7 into four surfaces:
human field-note, JSON `typescript_repair_packet` field, LSP hover section, and
LSP copy code action. The key architectural lesson is **reuse the shared helpers,
not a new renderer**.

Concretely:
- `typescript_gap_record_for(finding)` (in `output/typescript_packet_projection.rs`)
  returns `Option<GapRecord>`. Call it from each surface. `None` means "not actionable".
- `allowed_edit_surface_for_gap_route` and `gap_record_packet_do_not_do` from
  `output/agent_seam_packets.rs` provide the canonical allowed-surface and
  must-not-change lists. Use them everywhere to avoid drift.
- Forbidden-files computation was left inline in the JSON renderer (it filters the
  anchor file against the edit surface) because `forbidden_files_for_gap_record` is
  private. That is fine; the pattern is tiny.
- The LSP code action reads from `data.typescript_repair_packet` if present, with
  fallback to `data.verification_commands[0]`. This is because the JSON field is
  not yet in `diagnostic.data` — if a future PR adds it there, the action will
  prefer it.

The "not actionable" case surfaces a named limitation section in human output for ALL
TypeScript findings (not just specific ones). That drifted ~28 golden fixtures. Bless
them all: the named limitation section is the correct output for blocked findings.

When bless-count is unexpectedly large: first confirm that every drifted fixture
really is a TypeScript/JavaScript finding. If yes, bless with a reason that
cites the spec section. Do not suppress the limitation output.

Authority boundary reminder: `preview_advisory_only` stays in all four surfaces
even when the packet is actionable. No surface promotes TypeScript to gate or badge
authority.

### §PR8 follow-up: the flip must also rewrite the evidence strings, not just the boolean

The first §PR8 cut flipped `repair_packet_ready`/`gap_state`/`category` and added
the new field-note, but left the OLD incomplete-packet evidence strings
(`why_not_actionable`, `repair_route` = "...only after verify/receipt/edit
boundaries are available", `evidence_needed_to_promote`, and the analysis-layer
`recommended_next_step` "no actionable repair packet is emitted until...")
flowing straight through to the `Preview actionability` block, the preview card,
and the LSP hover. Result: the flagship actionable output simultaneously said
"category: complete_repair_packet / repair packet ready: true" AND "why not
actionable: ... / evidence needed: [the fields it already has] / project ... only
after [those fields] are available". A direct honesty contradiction.

Root cause: those strings are authored in the analysis layer for the BLOCKED
cases and are reused verbatim. The flip happens later in `output/` (via the
shared validator), so the analysis-layer strings never learn about it.

Fix pattern (one place, three consumers):
- In `output/preview_actionability.rs::preview_actionability_for`, when
  `repair_packet_ready`, replace `repair_route` with the actual repair action
  (assertion shape / missing discriminator via `actionable_repair_route`), set
  `evidence_needed_to_promote` to the empty string, and make
  `why_not_actionable` an actionable confirmation. JSON keys stay stable for
  schema compatibility; only content changes.
- In the three human/hover renderers, branch on `repair_packet_ready`: relabel
  "why not actionable"→"why actionable", "repair route"→"repair action", and
  omit the empty "evidence needed" line for the actionable case.
- The analysis-layer `recommended_next_step` is corrected at RENDER time
  (`next_step_for_finding`): strip the "; no actionable repair packet is emitted
  until ..." tail and confirm completeness. The analysis layer can't see the
  output-layer flip, so the renderer is the right seam.

General lesson: when a downstream layer flips a status, audit EVERY string that
was authored for the pre-flip status and still rides through. A boolean flip
without a message rewrite produces output that contradicts itself — the exact
proxy-for-artifact dishonesty `ripr` exists to catch, turned inward.
## 2026-06-13: Discrimination vs Coverage — `exposed` requires sink alignment

`ripr`'s value over coverage is one invariant: a strong oracle discriminates a
change only if it *observes the changed sink*. The Python classifier had drifted
into the coverage mistake — `reach + strong oracle => exposed` — crediting a
strong-but-orthogonal assertion (a wrapper's return value) as discrimination.
`classify_change` now requires the strong oracle's assertion to reference the
changed owner (by name or import alias) or a changed-sink identifier/literal from
the changed line before crediting `exposed`; otherwise it downgrades to
`weakly_exposed` with a typed reason. Protect this invariant on any future
classifier work — it is the line between a discriminator and coverage with extra
steps. See `docs/STATIC_EXPOSURE_MODEL.md` (Discrimination vs Coverage),
`RIPR-SPEC-0028` revealability, and the `strong_oracle_observes_owner` tests.

## 2026-06-13: Two error rates — and the dangerous one is silent

Trust requires tracking both: false-actionable (routed a repair for a behavior
that is discriminated; visible in emitted output) and false-`exposed` /
over-credit (called covered when no oracle discriminates; *silent* — emits
nothing). False-`exposed` is the worse failure: it is what makes a discriminator
indistinguishable from coverage, and a robustness sweep that counts emitted
findings is structurally blind to it. Measuring it needs ground-truthed
should-stay-quiet cases, not gap counts.

## 2026-06-13: External evidence finds blind spots; build the engine first

A saturated in-repo dogfood corpus (e.g. 26/26 all-pass) is necessary but says
nothing about accuracy — it is authored by the same people who wrote the
analyzer. Every real accuracy bug this campaign — `not_run` reporting a vacuous
`pass`, eval-sweep runtime measuring `cargo run` overhead, and the `exposed`
over-credit — was surfaced by running on external code, not by reasoning about
it. Build the external eval-sweep before deciding what to fix; the bugs come from
running it.

## 2026-06-13: Eval diffs must test both directions

Synthetic boundary-flip diffs only exercise the should-gap direction, so a
maximally over-eager analyzer scores perfectly on them. A trustworthy judged
panel needs deliberately-constructed should-stay-quiet cases (direct-boundary
assertions that must read `exposed`) alongside should-gap cases — otherwise the
eval itself has a weak oracle.

## 2026-06-13: A CI gate that runs but does not block over-credits itself

The `source-of-truth` job runs the policy gates — `check-support-tiers`,
`check-static-language`, `check-doc-index`, `check-campaign`, and the rest — but
branch protection on `main` requires only one status check (`Ripr Rust Small
Result`). Every policy gate is therefore *advisory at merge time*: it appears on
the PR, but a red result does not block the merge button. A PR merged with its
`source-of-truth` red (RIPR-SPEC-0088 landing without a `SUPPORT_TIERS.md`
reference), which silently broke `check-support-tiers` on `main` for every
subsequent PR until a one-line fix repaired it.

This is the product thesis turned inward. A gate that runs but does not block is
exactly a test that *reaches* the behavior but does not *discriminate* it: it
looks green, the run happened, but nothing actually caught the regression — the
gate over-credited itself the same way `reach + strong oracle` over-credits
`exposed`. The check executing is not the signal; the check *being able to stop a
bad merge* is. Verify which checks are genuinely required
(`gh api repos/<owner>/<repo>/branches/main/protection/required_status_checks`),
not which checks appear to run. Making `source-of-truth` a required check is the
fix; tracked as hardening issue #1181. This is distinct from the deliberate
`strict=false` choice recorded in the concurrency entry below — dropping the
*up-to-date* requirement is orthogonal to requiring `source-of-truth` *to pass*;
a check can be required-to-pass without being required-to-be-current. Until then,
every agent and reviewer must read the `source-of-truth` result themselves and
refuse to merge on red — the self-gate the watcher already enforces. Same
weak-oracle shape as the adjacent "all gates pass" entry, a different axis: this
one is about *merge authority* (an advisory gate cannot block), that one is about
*output honesty* (a well-formed artifact can pass every gate while lying).

## 2026-06-13: Gates and a builder's "all gates pass" are weak oracles — run + read the artifact

The TypeScript actionable wave shipped its sharpest dishonesty bug, the §PR8
honesty contradiction, *through* a fully green pipeline: `repair_packet_ready:
true` and "category: complete_repair_packet" were emitted right next to "why not
actionable: ... / evidence needed: [the very fields it already had]". That output
passed `cargo fmt`, clippy `-D warnings`, every `check-*` policy gate, and the
full test suite. Nothing flagged it — a self-contradicting string pair is still
well-formed Rust that serializes to valid JSON. It was only caught by **running
`ripr check` on a real TypeScript finding and reading the emitted block**. Tests,
gates, and a sub-builder's "all gates pass" report are proxies for the artifact,
not the artifact — exactly the proxy-for-artifact substitution `ripr` exists to
catch, here turned inward. For any output-shape change: run the binary on a
finding that reaches the new branch and read the human + JSON output with your
own eyes before declaring done. The fix lived at the render seam
(`crates/ripr/src/output/preview_actionability.rs:60-125` makes the flip atomic;
`crates/ripr/src/output/human/sections.rs:167-209` relabels "why not actionable"
to "why actionable" and drops the "evidence needed" line only when the packet is
complete).

### Builders also miss the gates outside their assigned subset

A second failure mode of "all gates pass": a builder runs the gates *it knows
about* for *its* slice and reports green, while a different `check-*` gate it
never invoked is red. This wave hit it twice — a goldens slice left
`check-generated` and `check-dependencies` failing (re-blessed goldens and
fixture `package.json` / `pnpm-lock.yaml` manifests were not reconciled into
`policy/generated_allowlist.toml` and `policy/dependency_allowlist.txt`), and the
projection slice left `check-network-policy` failing (new `curl`/`http`
references in `typescript_packet_projection.rs` needed allowlisting in
`policy/network_allowlist.txt`, even though they are comments and
absence-assertions that never touch the network). The CI definition of done is
the **full routed-rust `check-*` list**, not the builder's mental subset. Before
handoff, run every `cargo xtask check-*` gate the route runs, not just the ones
touched by the diff.

## 2026-06-13: Reuse the shared validator/renderer — a fork is caught by parity, not by review

The TypeScript `repair_packet_ready` flip does not introduce a TypeScript
validator: it projects a `GapRecord` and calls the same
`validate_agent_gap_record_packet` that owns the Rust flip
(`crates/ripr/src/output/preview_actionability.rs:66-68`,
`crates/ripr/src/output/agent_seam_packets.rs:839`). This is load-bearing and is
*enforced*, not merely a convention — the `validator_parity_*` tests in
`crates/ripr/src/output/typescript_packet_projection.rs:382-494` fail the moment
a fork drifts the TypeScript decision away from the shared authority. If you find
yourself writing a second validator or a second renderer for a new
language/surface, stop: wire it to `typescript_gap_record_for` plus the shared
validator and the shared helpers (`allowed_edit_surface_for_gap_route`,
`gap_record_packet_do_not_do`) instead. The corollary, learned from §PR8:
**reconcile derived/relabelled messaging in the layer that owns the final
decision.** The honesty contradiction happened because the flip lived in
`output/` but the contradicting strings were authored upstream and rode through
unchanged. The fix belonged at the output seam (the renderer that can see the
flip), never by teaching the upstream layer about an output-only status it cannot
observe. This ADR-anchored rule is recorded in
`docs/adr/0019-language-adapters-reuse-shared-packet-contract.md`.

## 2026-06-13: Concurrent N-wide campaigns collide on single-writer registries

Running the TypeScript wave alongside the Python eval-sweep campaign, both
4-wide, both grabbed `RIPR-SPEC-0086` from the single-writer spec registry
(`policy/doc-artifacts.toml` + `docs/specs/README.md`). The resolution that held:
**renumber-the-later-claimant** (the TypeScript specs advanced to `0087` and
`0088`) while keeping *both* registrations intact — do not delete the loser's
row, advance it. Registries with a single next-free slot (spec numbers, ADR
numbers, golden bless ledgers) are contention points that no per-PR gate detects
until merge. When launching concurrent N-wide campaigns, partition or pre-reserve
the shared-counter ranges up front; treat `check-spec-numbering` as the late net,
not the plan.

### Branch-protection `strict=true` is a merge livelock under N-wide concurrency

Under 4-wide concurrency, GitHub's "require branches to be up to date before
merging" (`strict=true`) is a livelock: every merge invalidates the other three
branches' up-to-date status, forcing a rebase + full re-run, during which another
merge lands and re-invalidates. With auto-merge already disabled (manual
`gh pr merge` after CI), `strict=true` adds no safety it does not already have —
it only serializes the queue into starvation. The fix was a **config change**
(`strict=false`), not a workflow change. The required check ("Ripr Rust Small
Result") still gates correctness; dropping strict only drops the up-to-date
*ordering* requirement that concurrency cannot satisfy.

## 2026-06-13: Escalate when the obstacle is structural, not after N grinds

The `strict=true` livelock above cost **three futile rebase-and-rerun cycles**
before it was recognized as a configuration property of branch protection rather
than a transient CI flake or a workflow bug to grind through. The signal that
should have triggered escalation immediately: the same operation succeeds in
isolation and fails *only* under concurrency, and each retry is invalidated by an
event outside the PR (another merge), not by anything in the PR. That is
structural — a property of the system's configuration — and no number of retries
fixes a structural obstacle; it is changed by editing the config or the topology.
Rule: when a retry's failure is caused by state outside the unit you control,
stop retrying after the first confirmation of the pattern and escalate to the
structural fix (config, branch protection, serialization policy). Distinguish
this from a genuinely transient tempfail (e.g. CX43 GC-age races), which *is*
fixed by an age-aware re-run — the test is whether the failure cause lives inside
or outside your PR.

## 2026-06-13: Watch for vacuous pass states

The same shape recurred four times this campaign, in four different subsystems:

```text
eval-sweep with repos_run == 0        -> a green-looking "pass" proving nothing
a CI gate that runs but isn't required -> green-looking branch protection
a strong-but-orthogonal oracle         -> exposed-looking discrimination
a README gate enforcing the old shape  -> docs-looking compliance
```

All four are one failure: **a system reports success without a discriminator for
the claim being made.** A pass needs both a denominator (something was actually
checked) and a discriminator (the check could have failed on the real condition).
Whenever a state can read "pass" with an empty denominator or a misaligned
discriminator, give it an explicit honest state instead — `not_run`, `advisory`,
`weakly_exposed`, or a typed `limitation` — never a silent green. This is the
unifying name for the eval-sweep `not_run` gate, the required-check gap, the
`exposed` sink-alignment rule, and the README gate retarget below; treat a new
"it passed" the way `ripr` treats a strong oracle: ask what it would have caught.

## 2026-06-13: Move the gate when the contract changes

A docs/artifact rewrite is only half-done if the validator still enforces the old
shape. The README could not actually become a front door while `check_readme_state`
still required `## Current Scope` / `## Current Capability Snapshot` — the repo's
own gate was pinning the stale capability-ledger model in place, and any future
edit would be dragged back to it. The gate is part of the product model: a stale
gate is a fossilized old decision that outvotes the new one. When changing a
governed contract, change the artifact, the gate that preserves it, and the docs
together in the same PR; otherwise the gate quietly wins.

## 2026-06-13: Background workflow agents mutate the shared working directory

A background planning fanout — whose agents were Explore (no Edit/Write tool) and
prompted as "read-only research" — nonetheless **authored a whole spec plus a
fixtures directory and edited four tracked files** into the working tree, because
Explore agents still have shell access (`cat >`, `git apply`, `mkdir`). The
files landed on whatever branch the main session occupied, and a `git add -A`
swept them into an unrelated PR; the contamination was caught only by reading
`git status` before pushing. Orchestration agents are not sandboxed from the
repo. So: run any workflow whose agents might write with **worktree isolation**,
not the shared tree; word planning prompts to forbid file creation; never
`git add -A` while a background workflow is live — stage explicit paths; and
diff `git status --short` against what *you* authored before every commit,
reverting foreign tracked files (`git checkout origin/main -- <path>`) and moving
untracked drafts aside rather than committing them. "Read-only by intent" is not
"read-only by capability."

## 2026-06-13: The wrong-key recurrence — count what the artifact emits

`eval_sweep::findings_have_parse_failure` reads `finding.get("class")`, but real
`ripr check --json` emits `"classification"` (`output/json/report.rs`). The
`"class"` branch is dead; parse-failure detection silently undercounts. Its unit
test uses `{ "class": "static_unknown" }` — the wrong key — so it stays green
against a fixture that does not match live output. This is the 2026-05-04 "Live
Source Beats Paraphrased Schema" learning recurring inside a metric: a parser and
its test agreed with each other and with neither the producer. When a consumer
reads another component's output by key, pin the key against a real emitted
sample (a committed golden `check.json`), not a hand-written fixture — and when a
new consumer is added (the classification-distribution counter), make it read the
*verified* key even if a sibling reads a legacy one. Tracked as a fix in #1191.

## 2026-06-13: Measured on real code — `ripr` is safe, and noisy for one reason

The Tier A sweep and Tier B judging across eight real external Python repos
(recorded on issue #1160) gave the first numbers on the two error directions, and
they are decisive about where `ripr` actually stands:

- **false-`exposed` (silent over-credit): zero**, on every repo. The conservative
  `exposed` rule — credit only a strong oracle that observes the changed sink —
  holds on code we did not author. This is the load-bearing result: `ripr` does
  not give false confidence.
- **false-actionable (over-suggestion): common**, and from a single cause. Every
  one (tenacity, anyio, structlog) was an oracle that *does* discriminate the
  change but reaches the owner through an **indirect call** the syntax-first
  analysis cannot trace: a local binding (`r.stop = stop_after_attempt(3)`), a
  function-result binding (`iterator = repeat(x, 0)`), an inline construct-call
  (`LogfmtRenderer()(...)`), or framework dispatch (a jinja template filter). The
  jinja case is genuinely opaque and a defensible limitation; the others are
  tractable.

So the honest support-tier verdict is **safe but imprecise**: trustworthy not to
over-credit, but currently low signal-to-noise on idiomatic real-world code. The
single precision lever is tracing indirect calls in **relation + oracle
extraction** (not sink-alignment). A `usable` claim must caveat this; the safety
half — the harder half — is already in hand. The error *shape* is what matters:
`ripr` errs visible-and-conservative (over-suggest), never silent-and-dangerous
(over-credit).

## 2026-06-13: Every layer of `ripr` can fail the way `ripr` exists to catch

`ripr` catches "a test that reaches the behavior but does not discriminate it."
This session that exact shape appeared at every layer of *building* `ripr`: a CI
gate that runs but is not required (reaches, does not block); a parser keyed on
`class` while the artifact emits `classification` (green, checks nothing); a
sweep over zero repos reporting a vacuous pass (no denominator); a worktree-
isolated implementation plan rated "go" that *assumed* a strong oracle running
the binary disproved (reached the files, discriminated nothing); and `ripr`'s own
indirect-call false-actionable. One failure: **a pass without both a denominator
and a discriminator** — the "vacuous pass" family already in this log. The
counter-discipline is one rule applied everywhere: **verify the artifact, not the
proxy.** Run the binary, not the code-reading. Read the required check's result,
not the merge button. Diff the golden, not "it passed." Treat an agent plan,
SHA, or diff as a lead, not a fact. Every time it was honored this session it
paid off; the two times a proxy was trusted (an "infra" failure that was a real
golden drift; a plan that assumed a non-existent oracle) it cost a cycle. The
full narrative lives in `docs/STATIC_EXPOSURE_MODEL.md`
("The discriminator test, turned inward").

## 2026-06-13: Dogfood Honesty-Audit Method — a repeatable playbook

This multi-wave method surfaced and fixed approximately ten real honesty bugs across a single campaign. Record it here so a future agent can re-run it cold.

### The audit question

For every surface and every pipeline stage, ask: can `ripr` emit a **fake-clean** (silence or under-report a real gap) or a **false-actionable** (claim `exposed`/covered when it is not)? Fail-open is the dangerous direction; fail-closed (`*_unknown` / `weakly_exposed` / named limitation) is safe. The product question under audit is the same one `ripr` answers on user diffs: "do the current tests appear to contain a discriminator that would notice if THIS changed behavior were wrong?"

### Two audit axes

**(a) Rendering surfaces.** Every surface that emits a finding — human, JSON, SARIF, GitHub annotation, LSP diagnostic, LSP hover, badge, repo-md, repo-SARIF, `explain`, `context` — must AGREE and must each carry the relevant disclosure. A fix applied on one surface (e.g. `reconcile_next_step`) must reach ALL surfaces via a shared helper plus an all-surface parity test; never fork a per-surface copy of the logic. See the "Reuse the shared validator/renderer" entry above for the parity-test pattern.

**(b) RIPR pipeline stages.** At each stage — Reach → Infect → Propagate → Observe → Discriminate — the classifier must fail-closed to `*_unknown` when it cannot prove its answer. A single fail-open default at any stage inflates the whole finding to `exposed`. Check every stage independently; an `exposed` rating that cannot be traced to a confirmed discriminator at the Discriminate stage is the silent over-credit this audit exists to catch.

### Per-gap discipline (non-negotiable sequence)

1. **Dogfood with adversarial fixtures.** Run `cargo xtask dogfood` and `cargo xtask fixtures`. If a new fix candidate is unclear, add a should-gap fixture and a should-stay-quiet fixture before writing any code.
2. **Producer-trace first.** For any classification or count change, identify the real production code path that would drive the field. A wrong flip — crediting a heuristic or a hand-set field — creates the inverse bug (a fake-zero or false-`exposed`). See the "not_available is better than a fake zero" and "Detection needs a real producer" entries.
3. **Fail-closed slice with BEFORE/AFTER fixtures.** The fix must: (a) downgrade the over-claim, AND (b) leave a correctly-discriminated case at `exposed`, proving no over-correction.
4. **Verify the artifact yourself.** Run the real command on a real finding and read the output. Gates, tests, and a builder's "all gates pass" are weak oracles — this campaign's sharpest honesty contradiction (`repair_packet_ready: true` next to "evidence needed: [the fields it already has]") passed every gate. The required discipline: `cargo check` for compilation, a fresh-binary behavioral repro of the exact reported scenario, and the full `cargo xtask check-*` gate list (not a hand-picked subset) before declaring done.

### Cross-references

This playbook generalizes several earlier entries: the "Detection needs a real producer" rule (fake-zero anti-pattern), the "any hash over a path must normalize separators" rule (content-addressed ids), the "full routed-rust gate list" rule (partial-gate leakage), the "register before launch" rule (spec-number collision under N-wide concurrency), and the "fail-open is the cardinal sin" principle throughout.

## 2026-06-13: The Single-Assertion Escape Hatch — method-level reach is not sub-expression discrimination

### The bug (first fixed in #1200, generalized in #1216)

`analysis/classify/reveal.rs` contained an escape hatch: when `assertion_count == 1`, the classifier credited the test with discriminating the changed sub-expression even when the assertion text referenced **none of the changed tokens**. A test that merely reached the owner method was being credited as observing the specific change, inflating the finding to `exposed` / confidence 1.00.

The fix for `MatchArm` (#1200) revealed the same pattern in `ReturnValue`, `FieldConstruction`, `SideEffect`, and `CallPresence` (#1216). A further variant — the type-blind-token hole — was found where a sibling-arm assertion could clear a guard via a shared enum qualifier without naming the discriminating arm's tokens.

### The durable rule

**Method-level reach must never be credited as sub-expression-level discrimination.** When the only basis for `exposed` is the single-assertion escape hatch with no token match between the assertion text and the changed sub-expression's tokens, downgrade `exposed` → `weakly_exposed`:

- Reach, Infect, and Propagate hold (the test reaches the owner and the change can infect the execution path).
- Observe and Discriminate are unconfirmed (the single assertion does not reference the specific changed token, so the oracle's discriminating power for this sub-expression is unknown).
- Emit `arm_observation_unverified` (or the analogous typed reason for the probe family) as the downgrade reason so consumers understand what evidence is missing.

### Why this matters

This is the Observe/Discriminate-stage instance of the general fail-closed rule (see "Discrimination vs Coverage" and "Two error rates" entries above). The escape hatch was intended for the case where a single comprehensive assertion covers the entire changed expression, but it over-fired whenever any assertion existed at all. Because the over-credit is silent — `ripr` emits a clean `exposed` with no caveat — it is the dangerous direction. The fix is to require at least one assertion token to match a changed token before the escape hatch fires; absent that match, `weakly_exposed` with a named reason is the honest answer.

Any future work on `reveal.rs` or the classification heuristics must apply this check per probe family and must be backed by both a should-gap fixture (where the single assertion genuinely does not observe the changed token, producing `weakly_exposed`) and a should-stay-`exposed` fixture (where a direct-token assertion keeps the finding at `exposed`, proving no over-correction).
## 2026-06-13: The local-callable "flip to exposed" goal was aimed at the wrong case

A multi-agent design pass confidently proposed a ~35-line relation fix to flip
`fixtures/python_local_callable_binding` (the tenacity
`stop = stop_after_attempt(3); self.assertTrue(stop(3))` shape) from
`weakly_exposed` to `exposed`. Reading the actual classifier disproved it twice
over, and the second disproof reframed the whole work item:

1. **A relation fix alone cannot reach `exposed`.** `classify_change` yields
   `exposed` only when `strongest_strength >= Strong` **and** `alignment.observes()`.
   `oracle_for_call` maps `assertTrue`/`assertFalse` to `OracleStrength::Smoke`.
   So even with a perfect relation, the smoke oracle falls through to
   `weakly_exposed`; and `classify_sink_alignment` only inspects `Strong`-rank
   oracles, and the oracle text `stop(3)` carries the local var `stop`, not the
   owner tokens `stop_after_attempt`/`__call__`, so it would read `orthogonal`
   anyway. Three coupled barriers, not one.
2. **`exposed` is the *wrong target*.** The golden
   `fixtures/python_broad_boolean_assertion` pins `assert is_priority(amount)` — a
   *direct* call to the changed predicate owner under a broad boolean — as
   `weakly_exposed`/`smoke` **by design**. The tenacity case is that exact shape
   plus a local binding. Flipping it to `exposed` would contradict the golden and
   the discrimination-not-coverage contract: `assertTrue(predicate())` is a weak
   oracle on purpose (a single truthy check does not pin the boundary). The
   local-callable problem is therefore a **relation-diagnosis bug** (the card
   falsely implies no direct test exists), not a classification bug; the correct
   resolved state is `weakly_exposed`/`smoke`/direct-relation, *matching*
   `broad_boolean`.

The deeper correction is to the Tier B reading itself: the four measured
false-actionables split by **oracle strength**. tenacity's discriminating
assertion is `assertTrue(stop(3))` — a *smoke* oracle — so the *correct resolved*
state is `weakly_exposed`/smoke per `broad_boolean`, not a clean false-actionable.
(Be precise about cause: today `ripr` reaches `weakly_exposed` for a *different*
reason than the resolved one — the `same_stem` relation miss means it never links
the test, so it surfaces `oracle_strength: unknown`, not `smoke`. The relation fix
*surfaces* the smoke oracle and corrects the misleading "no direct test" card
without changing the class. Don't conflate "the assertion is smoke" with "`ripr`
detected smoke" — it currently detects neither the relation nor the oracle.)
jinja (`tmpl.render() == "exact"`, ExactValue), structlog
(`pytest.raises(ValueError, match=...)`, ExactErrorVariant) and anyio
(`pytest.raises(Cancelled)`) are *strong* oracles `ripr` never saw because of
relation/extraction misses (framework dispatch, cross-file, function-result
binding) — those are the **true** false-actionables, and the only ones
legitimately flippable to `exposed` (an empirical grep corroborates the gate: 14
smoke oracles classify `weakly_exposed`, 7 strong un-limited oracles classify
`exposed`). So the real precision lever is **linking the
strong oracle `ripr` is missing**, not crediting the weak smoke oracle it already
half-sees. The fixture and tracker were built around the weakest example.

**How to apply:** before "fixing" a `weakly_exposed`, check the oracle *strength*
of the discriminating test against the `broad_boolean` golden. If it is a broad
boolean / smoke assertion, `weakly_exposed` is correct and the work is a card-text
fix, not a classification change — chasing `exposed` there would drift `ripr`
back toward coverage. Reserve `exposed` flips for missed *strong, sink-aligned*
oracles. See the "verify the artifact, not the proxy" entry above — an agent panel's plausible
plan was disproved only by reading the classifier and the golden, not the plan.

## 2026-06-13: The first false-`exposed` — substring token alignment over-credits

An adversarial sweep across eight cloned Python repos found `ripr`'s first
confirmed false-`exposed` (the silent over-credit direction the whole product
exists to avoid). In anyio, changing `len(buffer) < max_buffer_size` to `<=` in
`send_nowait` read `exposed`/`changed_sink_token` even though no *strong* oracle
observes that boundary — because `classify_sink_alignment` matched changed-sink
tokens by **substring** (`text.contains(token)`), and the changed token `buffer`
is a substring of an unrelated `buffered_stream` oracle from a *different class*.
Crediting coincidental co-occurrence as discrimination is exactly the "drift back
to coverage" this log keeps warning about — and short, common tokens (`buffer`,
`len`, `key`, `_state`) are the worst offenders. Fix (#1224): match tokens only at
Python identifier boundaries (`oracle_text_observes_token`). `buffer` no longer
matches `buffered_stream`; whole words like `key` in `Invalid key` still observe.

Two durable points:

- **Verify an agent's count, not just its claims.** The sweep agents reported "6
  confirmed false-`exposed`." Reading the actual `ripr` output cut it to **one**:
  four were conservative classes (`static_unknown`/`weakly_exposed`) the agents
  mislabeled as over-credit, and one was a *correct* `exposed` they flagged in
  error. A false-`exposed` is only real when `ripr` actually emits `exposed`;
  bake that into the adjudication prompt or the agents conflate "the test doesn't
  discriminate" with "`ripr` over-credited." Re-running the sweep with the strict
  definition on the fixed binary returned **0** across the corpus, confirming the
  vector closed with no siblings.
- **The natural sweep stayed clean; this needed adversarial construction.** The
  honest claim is "0 false-`exposed` on natural single-diff sweeps; one found
  under adversarial token-coincidence probing, now closed." Both halves matter:
  the safety result is real, *and* the heuristic had a reachable hole.

**How to apply:** any token/substring match feeding `exposed` (alignment, escape
hatches, relation heuristics) must use identifier boundaries, never raw
`contains`. Guard new alignment code with a should-stay-`weakly_exposed` fixture
built from a *coincidental* substring (proven `exposed` without the guard,
`weakly_exposed` with it) — see `fixtures/python_substring_sink_alignment`.

## 2026-06-13: Cross-file inline construct-call — the precision lever that *is* contract-safe

The companion to the smoke-oracle reframing above: the Tier B false-actionables
that legitimately flip to `exposed` are missed **strong** oracles, and the
tractable one was a *relation* miss, not an alignment miss. structlog's
`LogfmtRenderer.__call__` change was discriminated by
`pytest.raises(ValueError, match='Invalid key…')` calling `LogfmtRenderer()(…)` —
an exact-error oracle — but `ripr` linked the wrong test file by name proximity
and never saw it. The fix (#1228) adds a `ConstructCall` relation that recognises
an **inline** construct-call `OwnerClass(…)(…)` on a `__call__` owner, so the
strong oracle is found and `key` aligns (post-#1224, as a whole word). structlog
flips `weakly_exposed → exposed`, correctly.

The discipline that kept it safe is the same boundary thinking: it is gated to
`__call__` owners (Guard A), requires the test to *import* the class (Guard B,
blocking same-name cross-module collisions), and an inline-only balanced-paren
check distinguishes `C()(…)` from the bound local `x = C(); x(…)` — so
`python_local_callable_binding` and `python_broad_boolean_assertion` stay
`weakly_exposed`, preserving the contract from the entry above. This is the shape
of a *good* `exposed` flip: a missed **strong, sink-aligned** oracle, linked
without widening the net. jinja (framework filter-dispatch) and anyio
(function-result binding + async non-value oracle) remain defensible limitations,
not bugs.

## 2026-06-14: Token coincidence is a false-`exposed` *family*, not one bug — and "no siblings" was premature

The substring entry above closed the `buffer ⊂ buffered_stream` vector (#1224)
and concluded the fixed re-run found "no siblings." Adversarial construction on
2026-06-14 disproved that: a second, structurally distinct false-`exposed`
exists, and it is the same disease.

The new vector (found while building the adversarial guard panel, #1244): owner
`TokenValidator.validate` changes `token` → `token.strip()`; the only related
test calls `proc.validate(...)` on an **unrelated class** `PaymentProcessor` and
asserts `== True`. `ripr` reads `exposed`. Two token-only steps compound:

- `body_calls_owner` links a `syntactic_call` via
  `contains_any_attribute_call(body, owner.name)` — a bare `.validate(` on *any*
  receiver, no type resolution.
- `classify_sink_alignment` credits `direct` /
  `strong_oracle_observes_owner_name` because the strong oracle text contains the
  owner's **bare method-name** token `validate`.

The unifying root cause is **alignment matches tokens, not entities**.
`buffer⊂buffered_stream` was a *substring* failure; this is a *whole-word* failure
where the word matches the *wrong owner*. Identifier-boundary matching (#1224)
does not help — `validate` is a whole word; it just belongs to a different class.
So the family is larger than "substring": **every alignment/relation site that
credits `exposed` on a name match without resolving identity is a latent
false-`exposed`.** The token-only sites today: `oracle_text_observes_token`
(owner-name / changed-sink), `contains_any_attribute_call` (bare `.method(`), and
same-stem relation.

Two durable points:

- **A closed-corpus "no siblings" is a statement about the corpus, not the
  analyzer.** Silent over-credit is found only by *construction* — engineering an
  input that *should* stay quiet — never by re-sampling. The first sweep's clean
  re-run was real; it just could not see a vector no diff in the corpus
  exercised. Read every "0 false-`exposed`" as conditional on the probe set.
- **Each confirmed false-`exposed` graduates into a pinned golden fixture.** #1244
  ships `fixtures/python_adversarial_buffer_token` and
  `python_adversarial_mock_call_not_value` as end-to-end goldens that fail CI if
  the coincidence ever credits `exposed` again — the unit test for
  `oracle_text_observes_token` is not enough; pin it at the *classifier output*.
  The owner-name vector
  (`fix/py-false-exposed-attribute-call-owner-name`) has its first guard pinned
  this way — `python_adversarial_same_method_other_class` is held at
  `weakly_exposed` — but this is a **partial hardening, not a closure**. The
  shipped gate requires owner-*class* identity for method owners; oppositional
  review found the same token-only disease still open on sibling vectors
  (free-function module identity, changed-sink receiver identity). The proper
  closure — resolving *receiver* identity at the relation layer — is deferred to
  `analysis/python-method-owner-receiver-binding-identity`, which supersedes the
  token-guard approach. Read this family as in-progress, not done.

**How to apply:** before crediting `exposed` from any name/token match, ask "does
this resolve to the *same entity*, or only the same *string*?" For a method
owner, the bare method name is too collision-prone to credit `direct` alone —
require the owner's class token / a receiver bound to it. When you touch one
token-matching site, audit the others; they share the disease. Prefer downgrading
token-only credit to a *visible* `weakly_exposed` over a *silent* `exposed` —
visible over-suggestion is the recoverable error.

## 2026-06-14: The fake-`exposed` is one cross-language class — now a standing gate, not whack-a-mole

The token-coincidence family above (Python identity vs string) and the oracle/seam
mismatches fixed across the fleet this run are **the same disease in different
taxonomies**: *evidence may not promote a finding to `exposed`/`strongly_gripped`/
`strong_oracle_observed` unless it **structurally matches the seam**.* The
instances:

- **Identity, not token** (Python): a strong oracle whose text merely *contains*
  the owner's bare name credits `exposed` (#1244/#1247).
- **Oracle kind, not just strength** (TS RIPR-SPEC-0104 #1248; Rust exemplar
  RIPR-SPEC-0103 #1243): an `exact_error_variant` oracle promotes a value/predicate
  seam, or a sibling `exact_value` oracle promotes an error seam — the kind must
  match the seam family.
- **Variant, not just family** (Rust RIPR-SPEC-0106 #1252, RIPR-SPEC-0107 #1254): an
  `unwrap_err` test credits only the seam whose parsed `Err(Variant)` it pins; a
  sibling variant or a generic `is_err()` stays `weakly_exposed`.
- **Stage confidence caps the headline** (Rust RIPR-SPEC-0109 #1219-D): an
  unproven infect/propagate stage caps the reported confidence; it can never read
  as certain.

**The capstone: RIPR-SPEC-0108 (`cargo xtask check-evidence-promotion-honesty`).**
Each confirmed fake-`exposed` graduates into a cross-language corpus
(`fixtures/evidence-promotion-honesty-corpus/corpus.json`) as a
`must_remain_non_promoted` case (plus `control` cases that must stay `exposed`).
The gate reads each charter fixture's **pinned golden** and asserts the class —
so it pins the *semantic* expectation **independent of the golden itself**, which
is the point: `goldens check` only asserts `binary == golden`, so a regression
that makes a charter fixture produce `exposed` **and** re-blesses the golden to
match would pass `goldens check`. **Goldens can encode dishonesty; the meta-gate
catches the dishonest re-bless.** Design rule: **share the invariant + the
adversarial corpus + the gate; do *not* unify the per-language matcher functions**
— Rust/TS/Python have legitimately different taxonomies and edge policies. A new
fix ADDS a `cases[]` entry; it never forks a matcher.

**Performance is part of honesty.** The LSP first-open ran the full-repo seam
inventory (~336s vs the CLI's ~14s diff pass), so every cockpit feature was
dead-on-arrival and agents would act on no state at all. The fix (RIPR-SPEC-0105)
defers the seam inventory off the interactive path — but it must **disclose** the
deferral (`run_status: "seams_deferred"`, a `limited`-family value) and never
present a partial/deferred run as complete. A fast path may be partial only if the
status says so.

**Verification harness can lie too.** "Verify the artifact, not the report" cuts
*both* ways: a wrong harness manufactures false **negatives**. Twice this run a
correct fix read as broken because (a) the behavioral run used a long relative
path (`../../../../../target/debug/ripr.exe`) that escaped the worktree and ran the
*main* checkout's stale binary, and (b) a local `cargo fmt --check` used a
non-pinned rustfmt and disagreed with CI's 1.95.0 / rustfmt 1.9.0. Run the
**absolute** worktree binary (`<worktree>/target/debug/ripr.exe`) and `cargo fmt
--check` under the pinned toolchain. When a fix "doesn't work" but the builder
insists it does, suspect your own harness before the builder — inject a unique
string into the output to confirm your edits are even in the binary you're running.

## 2026-06-15: Not every adversarial "false-`exposed`" is a bug — separate the runtime-equivalence floor from the static missing-discriminator

A broad red-team round (40 traps) surfaced a large residue after the token-identity
families were closed. Triaging by the **missing signal** — not the surface vector —
split them three ways, and only some are `ripr`'s to fix:

- **Tractable sink-precision (fix it).** The oracle observes the owner's *output* but
  the wrong *part* of it: a sibling dict key (`{"port": 9090}` changed,
  `cfg()["host"]` observed), a sibling list index, or an aggregate (`len(...)`). This
  is syntactic and in-contract — credit only when a strong oracle observes the
  *changed* element (changed key/index subscript, changed value, or whole-collection
  comparison). Fixed via the dict/list element gate (`field_construction_credit_ok`).
- **Runtime-equivalence floor (do NOT fix; document).** The oracle observes the
  changed output, but only *evaluation* shows old ≡ new for the test's input
  (operator identity at `0`/`1`, coincident slice/`len`, boolean short-circuit,
  ASCII `lower`/`casefold`). Detecting these = running the mutant; `ripr` is static
  and cannot, and cannot conservatively downgrade without also dropping the genuine
  discriminators (it can't tell `compute(10,3)==7` from `apply_discount(5,100)==5`
  without evaluation). This is the honest floor — see
  `docs/STATIC_EXPOSURE_MODEL.md` § The static/runtime boundary.
- **Static missing-discriminator (in scope, as a gap).** A boundary change
  (`>= → >`) is discriminated only at `total == threshold`; a far-from-boundary test
  is genuinely non-discriminating, but the gap is *nameable* and stays a valid
  repair-routing candidate — not floor, not `exposed`.

**The durable rule:** input-specific old/new equivalence is a runtime floor; a
syntactically nameable missing discriminator stays in scope. "Drive false-`exposed`
to zero" is not achievable purely statically — the honest target is *zero confirmed
in-contract false-`exposed`*, with the floor explicitly bounded. **A regression
caught the same run:** a literal-element gate that locates the brace with `find('{')`
mis-reads an f-string (`f"{value:.3f}"`) as a dict literal — require the expression
to *start with* the literal opener, and re-run the full adversarial trap set after
merge to catch downgraded positives (goldens won't cover a synthetic trap that has no
fixture).

## 2026-06-16: "Observed but not reached" is a distinct, tractable false-`exposed` family from "observed the wrong part"

Trap 45 (changed default value not exercised) is a *third* tractable sink-precision
shape, orthogonal to the dict/list/f-string "wrong part of the output" gates. Here the
oracle observes the owner's output *correctly and exactly*, but the changed code path
is **never reached**: `def render(name, verbose=True)` changes its default, yet the
only strong test calls `render("Sam", verbose=False)` — binding the parameter
explicitly, so the default is irrelevant and the assertion passes identically before
and after. This is *static and in-contract* (no evaluation needed — argument binding is
syntactic), so it is `ripr`'s to fix, unlike the runtime-equivalence floor. The
mirror image of error-path Class C (`raise` change on an untaken branch): both are
"strong oracle reaches the owner but the *specific changed behavior* is not exercised."

**Implementation rule that keeps it honest (fail open, never false-clean):** block
`exposed` only when you can *positively prove* every strong reaching call overrides the
changed default. Concretely (`changed_default_overridden_params`): (a) restrict to a
*pure* default-value change (added/removed default, rename, or method/classmethod owner
→ fail open — a method's implicit `self`/`cls` shifts positional indexing); (b) require
**each** strong related test to contain at least one *directly analyzable* `owner(...)`
call — if a strong test reaches the owner via an alias/wrapper the scanner can't
resolve, fail open (it might omit the parameter and be the real discriminator); (c)
treat `*args`/`**kwargs` unpacking or any unparseable call as fail-open. A coarse
"does any related test omit the param" gate is *not* safe — a sibling override test plus
an aliased omitting test would wrongly block. Per-candidate "must have a direct call I
can read" is what avoids the false-clean.

## 2026-06-16: Annotation-only suppression is safe at module scope, not in class bodies

The #1289 annotation-only no-probe family splits cleanly on owner scope. At **module
scope**, Python annotations are never enforced at runtime, so an annotation-only change
(identical target name and value, only the annotation text differs) has no behavior
delta and can be safely suppressed — mirror the `def`-header skeleton pattern
(`variable_annotation_skeleton` re-parses the line as an `AnnAssign` and compares the
target+value, excluding the annotation). Inside a **class body**, the same change is
behavioral: `@dataclass`, Pydantic `BaseModel`, and `attrs` drive runtime validation and
coercion from field annotations, so suppressing there would be a false-clean. The guard
is therefore `owner.is_module_owner()` first, and fails closed for every class body
until base-class tracking exists. This is the recurring rule for the whole annotation
family: the suppression's safety comes from *where* the annotation lives, not just from
*what* changed. (See `docs/DEFERRED.md` § python-annotation-only-no-probe for the two
remaining open sub-cases: class-body annotations and multiline-docstring interiors.)

## 2026-06-26: Perl mapper honesty — owner-target is not sink observation; the producer gate is the wrong harness

From the Campaign 31 Phase D mapper hotfix (PR H1, #1409). Two distinct lessons,
both load-bearing for any preview-language adapter that consumes a producer's
fact packet.

### Owner-target identity is not changed-sink observation

The Perl packet can prove `oracle.target_owner_id == changed_owner_id` — the
oracle targets the same owner the change lives in. That is **not** the same as
the oracle observing the **specific changed sink**. The production Finding
leaves `observed_sink`, `oracle_alignment`, and `alignment_reason` all `None`
because the packet carries no sink-level detail. Crediting reach-plus-a-strong
-oracle as "already discriminated" on owner-target identity alone is exactly the
recurring false-`exposed` family (cf. "Token coincidence" above): proximity
dressed up as discrimination.

The honest interim policy, until the producer contract adds
`ChangeFact.changed_observable` and `OracleFact.observed_sink`, is to **fail
closed**: a strong oracle aligned to the owner stays `WeaklyExposed` (or is
downgraded to `ReachableUnrevealed` for advisory relations), never promoted to
an "observed" claim. Do not encode the three-way matrix until sink alignment is
real; split "mapping integrity" (H1) from "classification semantics" (H2) so the
integrity fix can land without assuming the unprovable. This mirrors the
"Real producers only" rule: do not flip a field to a fabricated taxonomy before
a real production condition populates it.

### The feature gate makes the default-feature gate a false-green oracle

`lang-perl` is **not** a default feature (`crates/ripr/Cargo.toml`: `default =
["lang-rust","lang-typescript","lang-python"]`). The Perl module is
`#[cfg(feature = "lang-perl")]`. CI's `cargo clippy --workspace --all-targets`
runs on default features, so it **never compiles the Perl module** — it reports
green for code it did not see. Any validation command for a feature-gated module
must pass `--features <feature>` explicitly, or it is the wrong harness
manufacturing a false negative. (This is the "verify the artifact" rule cutting
the other way: a gate that passes because it never ran is not evidence.) The
signal that you have the right harness: the targeted test count is non-zero and
the module's symbols resolve.

### Concrete shape

PR H1 rewrote `packet_to_findings` to route through the packet-owned helpers
(`related_test_evidence_for_change`, `verify_command_for_test`,
`has_blocking_dynamic_boundary`, `canonical_gap_identity_for_change`) instead
of a parallel classifier. Before H1, every `related_test.file` was built from
the **production** source path (`PathBuf::from(&file.path)`) — the edit surface
could point at `lib/*.pm`. The cardinal regression was latent (the projection
gate returns `None` at the `gap_state:` check before production findings reach
it), not live — but it would have flipped `repair_packet_ready: true` against a
production file the moment H2 wired the evidence. The 8 adversarial tests added
were the **first** direct coverage of the mapper; it previously had zero, which
is why the bug survived three merged PRs.

Followups tracked separately: H2 classification semantics (after cross-repo
contract freeze adds sink fields), and a `perl-lsp-swarm` CI scratch-GC fix
(that repo's orphan reaper searches `/mnt/ci-scratch -maxdepth 1 -name 'ripr-*'`
but the per-run dirs nest under `/mnt/ci-scratch/perl-lsp-swarm/ripr-*` and
`/mnt/ci-scratch/tmp/ripr-*` — `ripr-swarm`'s own `scratch-gc.yml` does the
sweep correctly and is the reference pattern).

## 2026-07-12: A related test is not a repair route without producer facts

The first authorized internal-repository pilot found a real false-actionable
shape in `ub-review`: a field-construction seam was rendered `actionable` even
though producer evidence supplied no concrete missing discriminator, and the
suggested test selection resolved to a production source file. The targeted
rerun correctly rejected that selector as ambiguous, but the earlier review
projection had already made the route look safe.

The shared Rust evidence-record decision now fails closed when either invariant
is absent: no producer-owned discriminator means `static_limitation`, and a
test target equal to the production seam means `static_limitation`. Review
comments project the same decision: limitations have no repair target, verify
command, or receipt command; they carry the named investigation route instead.
Keep the real pilot row excluded until the corrected analyzer produces a
complete before/after route. A plausible test name or weak related-test match
is context, not permission to mutate.

## 2026-07-19: The gate does not gate — hardcoded seam_id breaks the blocking path

`gate/repair_route.rs:114` hardcodes `seam_id: None` for gap-ledger candidates.
`missing_route_fields` always pushes `"seam_id"`, so `gate_repair_route_is_complete`
is always false for them. Since `candidate_is_policy_eligible` requires a complete
route, `eligible` is always false, so `would_block` is always false. The gate
emits `advisory` and `gate_decision_should_fail` returns false — CI exits 0.

The tests named `*_fails_closed_*` (`tests.rs:764`, `tests.rs:1761`) assert
`advisory` status with `!gate_decision_should_fail` — they are **fail-open at
the CI level** despite their names. This contradicts `CALIBRATED_GATE_POLICY.md:74-75`
which says baseline-check/calibrated-gate "blocks for new baseline misses."

The recurring lesson: a test named `fails_closed` that asserts exit-0 is not
fail-closed. The exit code is the oracle, not the test name. When the product
contract says "blocks," the test must assert a non-zero exit — otherwise the
test encodes the bug as the expected behavior, and the bug survives indefinitely.
This is the "verify the artifact, not the report" rule applied to the gate's
own test suite.

## 2026-07-19: Static receipts are advisory — fabrication is trivial

The repair-receipt chain (`ripr agent verify`, `ripr agent receipt`,
`ripr receipt write`) performs no test re-execution, no git head binding, and no
signature verification. `ripr agent verify` reads two JSON files and computes
static movement between them. `ripr receipt write --current-head` is optional
and only format-validated (40 hex chars) — never compared to `git rev-parse HEAD`.

This is honest about ripr being a static analyzer: the receipt is a static
movement record, not a runtime proof. The output carries `status: "advisory"`,
`safe_to_merge: false`, and `provenance.runtime_mutation_execution: false`.

But downstream consumers (CI gates, dashboards, agents) who treat the receipt
as proof of testing are deceived. The lesson: a static analyzer's receipt is
only as trustworthy as the chain of custody from the analysis to the consumer.
ripr should stamp the receipt with the analyzed head SHA (resolved via git,
not caller-supplied) and the artifact content hashes, so a consumer can at least
verify the receipt corresponds to a real analysis at a known commit — even if
it cannot verify the analysis was correct.

## 2026-07-19: Every save re-runs the full pipeline — the cache exists but isn't wired in

`RustAdapter::analyze_diff` (`rust.rs:655`) calls `rust_index::build_index` →
`build_index_with_adapters` (`build.rs:80`, **uncached**). The cached variant
`build_index_from_loaded_files_with_cache` (`build.rs:19`) and `RepoFilesFactCache`
(`seam_cache.rs:769`) exist and work — but are only wired into the repo-seam
inventory path. Every `ripr check` and every LSP `did_save` re-reads and re-parses
every indexed file with `ra_ap_syntax` from scratch.

Additionally, `advance_workspace_revision` (`backend.rs:628`) bumps a counter on
every `did_save`, and the counter is part of `LspAnalysisInputIdentity`
(`input_identity.rs:17`). The dedup path at `refresh_scheduler.rs:204-221` compares
identity — but since every save produces a different revision, dedup never fires
for saves. The one cheap fast-path that exists is dead code in practice.

The lesson: a cache that isn't wired into the hot path is documentation, not
infrastructure. When you build a cache, wire it into the diff-scoped path (the
path that runs on every save), not just the repo-scoped path (which runs rarely).
And: a dedup identity that includes a monotonic counter will never dedup — use a
content hash or omit the counter from the identity comparison.

## 2026-07-19: `continue-on-error: true` on every step makes green meaningless

The generated CI workflow (`init.rs`) uses `continue-on-error: true` on ~30 of
~31 steps. Only the gate step and the diff-capture step lack it. A consumer
sees a green job and missing artifacts (SARIF, badge, reports) with no signal
that anything failed.

The lesson: advisory CI steps are fine, but they must be clearly separated from
load-bearing steps. A step that produces the gate input (`review-comments`) is
load-bearing — if it fails, the gate has no input and the "green" is a
false-clean. Reserve `continue-on-error` for genuinely advisory outputs (badge
rendering, policy reports), never for the analysis pipeline itself. Add a final
summary step that checks for expected artifacts and surfaces missing ones as
a visible warning.

## 2026-07-19: `Result<_, String>` everywhere is the single highest-leverage refactor target

2,474 `Result<_, String>` signatures across 170 files, with 1,254
`.map_err(|err| format!("...: {err}"))` call sites. Zero typed error enums in
production (only 2 defined: `DiagnosticBudgetError`, `ArtifactReadError`).

This blocks:
- Programmatic error handling for library consumers (callers cannot match on
  error variants)
- Clean `# Errors` documentation on public API functions
- The public library surface from being credible (`Ok::<(), String>(())` in
  the quick-start example is a tell)

The lesson: `String` errors are acceptable for a CLI binary but become
technical debt the moment a library surface is exposed. The fix (introduce
`thiserror`, migrate module by module) is mechanical and low-risk, but the
payoff is structural: every downstream consumer (the LSP backend, the agent
loop, external embedders) gains the ability to distinguish `Io` from `Git`
from `Parse` from `Analysis` errors.

## 2026-07-19: Cross-language consistency requires a shared vocabulary layer

`SeamKind` (7 variants) is Rust-only. Preview adapters use `ProbeFamily` (8
variants) — different variant names, different cardinality, no canonical
crosswalk. Perl defines its own `OracleKind` (12 variants) and `OracleStrength`
(5 variants) separate from the domain enum (9/6). Python and TypeScript never
emit `ReachableUnrevealed`, `InfectionUnknown`, or `PropagationUnknown`.

The lesson: a shared `LanguageAdapter` trait is necessary but not sufficient.
The trait ensures structural consistency (same method signatures), but the
*classification vocabulary* diverges because each adapter independently
decides which domain values it can produce. A shared vocabulary layer — either
a trait method that declares "this adapter can emit these ExposureClass values"
or a canonical crosswalk from `ProbeFamily` to `SeamKind` — would prevent the
silent gaps where a preview-language change whose probe is reached-but-unrevealed
falls through to `StaticUnknown` instead of `ReachableUnrevealed`.

## 2026-07-19: A file-policy gate that fails on main breaks every subsequent PR

During this session, a merged PR (#1836, authority map) added
`.allow/conformance/legacy-dialect.json` without adding a `non-rust-allowlist.toml`
entry. `check-file-policy` — a required CI gate — broke on main. Every subsequent
PR inherited the failure. The fix (#1848) was a one-line allowlist addition, but
it blocked ~15 open PRs until it landed.

The lesson: when a gate validates "every file must be in an allowlist," adding
a new file type in one PR without the allowlist entry is a main-breaking change.
The fix is either: (a) make the gate advisory with a warning instead of
required, or (b) add a pre-commit hook / xtask check that proposes the
allowlist entry when a new file type is detected. At minimum, the gate's error
message should say "add an entry to `policy/non-rust-allowlist.toml`" — which
it does, but the breakage was on main, not in the PR that added the file.

## 2026-07-19: Duplicate run-status logic drifts — extract or unify

`workspace_status_run_status` (`backend.rs:2518-2545`) and
`snapshot_run_status` (`diagnostics.rs:821-843`) are near-identical
implementations of the same five-state decision tree. The `diagnostics.rs`
version's doc comment says "This replicates the logic of
`backend::workspace_status_run_status`" — an acknowledged copy. They differ
subtly: `backend.rs` checks `gap_artifacts.iter().any(|a| a.has_static_limit())`
at line 2533, which `diagnostics.rs` omits.

The recurring lesson (cf. "Reuse the shared enforcement layer" in AGENTS.md):
when two functions implement the same decision, they will drift. The drift is
not a question of *if* but *when*. Extract the logic into one function and call
it from both sites. The cost of extraction is always lower than the cost of the
bug that drift produces — especially when the drift is in a fail-closed
posture (one copy discloses `seams_deferred`, the other doesn't).

## 2026-07-22: The required CI lane must invoke the local gate table, not enumerate a copy

The routed-rust lanes enumerated an xtask check list that had drifted from
`cargo xtask precommit` by ten gates (`check-architecture`,
`check-readme-state`, `check-workspace-shape`, `check-public-api`,
`check-doc-artifacts`, `check-doc-index`, `markdown-links`, `check-pr-shape`,
`check-proof-packs`, `check-lint-policy`). Main broke three times in one day
(#2234, #2240, #2257) when PRs passed the required lane but violated a gate
that only ran locally — and `check-architecture` is textual, so docs-only and
test-only diffs are not exempt. The fix (#2265) makes every required lane and
the docs-gate invoke `cargo xtask precommit` as the single shared table and
pins the composition with drift tests.

The lesson: never maintain two enumerated copies of a gate list — one always
drifts. A lane should invoke the same entry point developers run locally; if
a gate is too slow for the lane, narrow the documented contract explicitly
rather than letting the lane silently skip it. Command-catalog truth then
needs a semantic expansion rule (an enforced `precommit` invocation
transitively enforces its table), not just string matching.

## 2026-07-22: Advisory databases move under a green main

`cargo deny check advisories` went red on main with zero repo changes when
RUSTSEC-2026-0190 (anyhow `Error::downcast_mut` unsoundness) was published;
the locked anyhow 1.0.102 predated the patched >=1.0.103 floor. The fix was
an in-range lockfile bump (#2263), not a suppression.

The lesson: a cargo-deny failure on an unrelated PR is often a newly
published advisory, not the PR's diff. Reproduce on clean main first; the
fix is usually `cargo update -p <crate>` within the existing semver
requirement. Related verification: cargo-deny 0.18.9 does not deserialize
`until` fields on advisory ignores (verified at 0.19.0), so expiry enforcement
for long-lived suppressions must live in repo tooling (an xtask check reading
dated comments), not in deny.toml syntax (#1949).

## 2026-07-22: Canonical-input validation must compare bytes, not parsed values

The receipt verify-input validator compared two parsed `serde_json::Value`s;
hand-authored JSON with identical values but different key order or spacing
passed as "canonical" (codex P1 on #2254, reproduced by compact
re-serialization of real `agent verify` output). The fix compares the
supplied document against the canonical rendered bytes (trailing-newline
tolerant) and parses the downstream value from the canonical body, with a
regression test that re-renders real output differently and expects
rejection.

The lesson: whenever a contract says "must be the exact output of tool X",
equality of parsed values is not the contract — byte identity is. Parsed-value
equality silently accepts any producer that emits semantically equal JSON.
This generalizes beyond receipts: any "canonical" or "producer-bound" input
check should pin bytes (or a digest of bytes). On the fail-closed seams
(repair packets, receipts, provenance) that distinction is the difference
between validation and theater.

## 2026-07-22: A squash merge is invisible to branch-ancestry checks

A builder reported "PR #2259 is not merged" because the PR's branch head was
not an ancestor of main — but the PR had squash-merged hours earlier, so main
contained every change under a new commit while the branch head remained
outside the ancestry. The builder still flagged the right collision risk (its
own diff rewrote the same file), but for the wrong reason.

The lesson: in a squash-merge repo, "does my base include PR N" means "does
main contain N's squash commit" (check `git log main --grep "(#N)"` or the
PR's merged-at timestamp against your base), never "is the PR branch head an
ancestor". Sub-agent prompts should state the merge mechanism whenever base
recency matters, and builders should re-fetch main before pronouncing a PR
unmerged.

## 2026-07-23: A both-append rebase splice can silently corrupt JSON with duplicate keys

During the #2272 rebase, a "take both appended blocks" splice of
`fixtures/evidence-promotion-honesty-corpus/corpus.json` fused two case
objects into one object with duplicate `id`/`language`/`tier`/`source_fixture`
keys. `serde_json` (and Python `json`) apply last-wins to duplicate keys, so
the file still parsed, every gate stayed green — and the
`ts_hoc_wrapped_owner` case silently vanished from the parsed corpus, taking
its non-promotion pin with it. Caught only by a coderabbit review thread.

The lesson: JSON is not append-splice-safe the way TOML/Markdown lists are.
When a rebase conflicts on a JSON array, re-apply your own append on top of
the new base (or parse the result and compare case counts/ids against both
parents) instead of text-splicing. And when a corpus is authority for a
fail-closed gate, the loader should reject duplicate keys outright — the
gate hole itself is fixed in #2279 (`parse_json_rejecting_duplicate_keys`),
with a red-verified negative test. Verify the artifact, not the parse: "it
parsed" is not "it contained all the cases".

## 2026-07-23: A PR-body verification claim must be an executed experiment

While opening #2279 the draft body asserted the negative test was "verified
red before the loader swap" — but the parser and test had been written
together and only ever run green. The claim was caught before merge and made
true by actually reverting the loader swap, watching the test fail with the
exact last-wins symptom (the spliced corpus returned `Ok` and the surviving
case was the wrong one), then restoring.

The lesson: treat verification sentences in PR bodies as debt until executed.
"Red before, green after" is a two-run experiment, not a narrative device —
if you wrote fix and test together, you have only run one of the two arms.
This is the guard-disable-experiment discipline applied to prose: every
behavioral claim in a PR description should name a run that could have
contradicted it.

## 2026-07-23: Merge-then-cleanup must be `&&`-chained, and red-arm experiments must not use `git checkout --`

Two self-inflicted recovery incidents in one day, same family:

1. `gh pr merge N && gh-cleanup; git branch -D ...` — the cleanup ran on `;` even when the merge was refused (unresolved threads, GitHub recompute lag), deleting the local branch and worktree out from under an open PR. Three recoveries. Chain cleanup behind the merge's exit code with `&&`, or run cleanup only after confirming `state: MERGED`.
2. During a red-arm experiment (revert the fix, watch the test fail), restoring with `git checkout -- <file>` also reverted the *uncommitted fix itself* when the fix had not been committed yet — twice. For uncommitted work, snapshot with `git stash` (and `git stash pop`), or re-apply the edit explicitly, never `checkout --`. After any red arm, re-run the full target suite and read `git status` before believing "restored".

The lesson: a recovery command restores the LAST COMMITTED state, not the state you were just working in. Any destructive-restore step in an experiment protocol needs the uncommitted-delta question answered first: "what is the nearest committed checkpoint, and is everything I care about behind it?"

## 2026-07-23: mergeState BLOCKED is usually recompute lag, not a policy wall — and auto-merge rides it out

Branch protection here is one required check (`Ripr Rust Small Result`), `strict: false` (no up-to-date requirement). Several merges were refused with `BLOCKED` while the required check was green and `mergeable: MERGEABLE`: GitHub's mergeState computation lags a fresh check completion or a main move. The earlier habit of attributing every BLOCKED to a stale base (and rebasing reflexively) was partly superstition — strict:false means old-head checks stay valid.

The working protocol: check the required check + `mergeable` + unresolved threads. If all green and BLOCKED persists, `gh pr merge N --squash --auto --delete-branch` queues the merge and it fires when GitHub's state settles (#2287). Rebase for content reasons (real single-writer collisions, golden freshness), not to placate a lagging state machine.

## 2026-07-23: Queued-forever CI runs, local gate-list discipline, and worktree-first cleanup

Three lane-operations lessons from the #1628/#2119 wave:

- A workflow run can sit `queued` forever while newer runs on other branches get picked — the queue is not strict FIFO and a wedged queued run cannot be `gh run rerun` ("workflow file may be broken"). Diagnose by comparing `gh run list --workflow <name>` across branches: if a newer run started while yours sat queued for >10 min, cancel it and push an empty re-trigger commit (`git commit --allow-empty`); the fresh run schedules normally (#2306, run 29996424587).
- Run the FULL routed `check-*` list locally before pushing, not a hand-picked subset: `check-local-context` caught a Windows drive-letter path literal that the "usual" subset missed (#2289). The gate also scans docs — quoting such a literal in Markdown re-trips it (this entry's first draft failed CI that way); describe the class ("drive-letter path"), never the literal. HEAD-scanned gates (check-process-policy and friends) only see committed content — run them after committing, and re-run after any amend.
- `gh pr merge --squash --delete-branch` fails its local branch deletion when a worktree still holds the branch, and exits non-zero even though the merge itself succeeded — the `&&`-chained cleanup then never runs. Remove the worktree BEFORE the merge, but only after confirming `git status --short` is clean in it (or deliberately stashing/committing what matters): `git worktree remove --force` discards uncommitted work silently. Alternatively chain cleanup as separate steps and verify each. Treat a non-zero `gh pr merge` exit as ambiguous: always confirm the merge state with `gh pr view N --json state` before assuming failure.

## 2026-07-23: Verify the worktree branch a builder left behind — twice burned in one PR

A builder switched its worktree onto `main` twice (once mid-run, once at completion as a "courtesy"), and two rounds of root commits landed on local `main` instead of the feature branch — the tell was `git push` attempting `main -> main` and bouncing off branch protection. Recovery each time: force-move the feature branch to the stray commit, `git switch` to it (cherry-pick when the stray commit's parent was wrong — and expect the cherry-pick to conflict against context the branch already changed), then restore the shared `main` pointer from the main worktree with `git reset --mixed origin/main` (content-identical, so non-destructive). The cheap prevention: `git branch --show-current` is now part of the pre-commit ritual in any builder-touched worktree, and commits in builder worktrees always run with an explicit branch check before `git push origin <branch>` (never bare `git push`).

Two adjacent lessons from the same PR (#2317): adding a field to a widely-constructed struct (`AnalysisOptions.git_timeout`) cascades `field: None` into every literal site — including files outside the planned cage (`cli/commands.rs`) and into `policy/no-panic-allowlist.toml` receiver fingerprints, which embed the literal text and must be updated in the same PR. And the xtask policy facade (`tests::policy_checker_facade_runs_current_repo_checks`) runs gates a hand-picked `check-*` list misses — it caught a second `allow(dead_code)` over the per-file cap that the individual gate list never ran. Run `cargo xtask ci-policy` locally before pushing policy-adjacent changes; prefer deleting a dead wrapper over bumping an allowlist cap.

## 2026-07-23: Branch-switching builders are a repeating class, and stall recovery has a pattern

Third instance of a builder leaving its worktree on `main` (agent-96, #2300) — the recovery protocol from the earlier entry worked unchanged, but the prompt rule needs to be sharper than "verify `git branch --show-current` before commit-adjacent steps": builders must treat *finding themselves on main* as a stop-and-report condition, never something to commit through. Root-side, `git push` output now gets read, not skimmed: "Everything up-to-date" after a feature commit is the tell that the commit went to the wrong branch.

Two stall recoveries from the same wave: (1) a builder that sits 60+ minutes with zero files and no process is not "reading carefully" — kill it and either re-spawn fresh with a capped-reading, start-writing-immediately directive (agent-94 → agent-95 produced the full #1972 slice within the hour) or take over in root when the design context is root-held (agent-91 → #2299 shipped root-built). (2) A resume after TaskStop preserves context and breaks model loops — a narrow "write exactly these N steps, reading is done" resume prompt finished the stalled backend.rs step on the first try.

Also: `Duration::from_mins` / `from_hours` ARE stable in the pinned 1.95.0 toolchain (core/src/time.rs:450) — review bots flag them as nonexistent roughly once per PR now; the rebuttal is one line with the toolchain evidence, and the required check compiling is the proof. And one CI-hygiene note: a `HEAD...HEAD: unknown revision` failure signature in fixture tests on CX43 was a one-off setup race under runner load (rerun green, taskset-clean locally) — if it recurs, it becomes a flake issue, not a debug-the-diff issue.

## 2026-07-25: A green check is not evidence — five ways a passing signal covered a broken surface

The #2390/#2391/#2409/#2429/#2393 wave fixed 27 deterministic Windows failures. Every one of them had been green on `main` indefinitely, and the recurring shape was not "nobody tested it" but "the passing signal did not exercise the thing it appeared to cover." Five distinct instances, all worth recognising by shape:

- **A single-platform test cannot cover a platform-specific branch.** A path-confinement guard was hardened to reject rooted anchors; the pre-existing test passed on Linux *with the old code*, because `is_absolute()` already caught the Unix form. Green CI proved nothing about the new branch. The repo's own `tests-oracle` check caught this. The rule: when platform semantics select different branches, expose the branch decision as a small pure function returning *which* reason fired, order the checks so the shared shape is attributed identically everywhere, and assert each platform-specific branch under `#[cfg(...)]` with a counterpart asserting the other platform's correct behavior. A test that looks cross-platform and proves nothing on one side is worse than two honest per-platform tests.
- **WSL settles cross-platform questions in seconds, and reasoning does not.** Three claims about Unix `std::path` behavior were wrong in one session, including asserting that a backslash-leading path yields a root component on Unix (it does not; a backslash is not a separator there) and shipping a `replace('\\', "/")` normalizer that rewrites the legal Unix filename `od\d.rs` into a two-segment path. `wsl -d Ubuntu` has `rustc`; a ~20-line probe compiled there answers definitively. For portable path output, join `Component::Normal` parts with `/` — never string-replace separators.
- **`cargo test` stops after the first failing target, so later targets are invisible.** While `--lib` was red, the `cli_smoke` binary never ran; a deterministic failure in it therefore appeared to "fail 1 of N runs" and was filed as a flake. What actually varied was whether an unrelated flake aborted the run first. Any "failed N of M runs, therefore flaky" claim is unsafe while an earlier target is also red — establish presence by running that target directly. Each fix in the chain revealed the next previously-unreachable failure, three layers deep.
- **A fixture helper that swallows a prerequisite failure blames the wrong subsystem.** `init_git_repo` used `Command::output()?`, which propagates only *spawn* failure; a git command that ran and exited non-zero was ignored, so the helper returned success having produced a repo with no commit and no refs. Seven tests then failed asserting things about default-base resolution. Fixture helpers must fail at the prerequisite boundary and name the command, status, and stderr. Likewise a fixture built by interpolating a path into a raw JSON string parsed to zero records on Windows, and the tests ran anyway — a test over a parsed artifact must assert its own input is non-empty before asserting anything downstream.
- **A policy gate can be structurally blind to the file class it governs.** `check-workflows` passed a workflow whose `run:` was truncated mid-command, because it does line-budget and text checks and never parses YAML. In a plain YAML scalar, ` #` starts a comment; the command was cut, leaving an unterminated quote. The dangerous variant is silent: with balanced quotes, truncation runs a *shorter* command and reports success. Now gated (plain-scalar `run:` containing ` #` is rejected) and every lane step uses a `|` block scalar.

Two method notes from the same wave. A mutation experiment must make behavior wrong, not code uncompilable — deleting a match arm produced a compiler error and demonstrated nothing; making the arm inert produced the vulnerable return value and the assertion failed as intended. And in PowerShell, `-match` and `Select-String` are case-insensitive by default, so a check for `FAILED` matches `0 failed` and inverts the result: an experiment reported "3/3 runs failed" for a subset that was 8/8 clean. Detect failures with an anchored case-sensitive match on the libtest shape so the measurement yields failing test *names* rather than a boolean.

Finally, two disclosure lessons. Third-party review providers post quota-exhaustion notices as ordinary comments — one as a `COMMENTED` review — so a PR page can show four reviewers "having reviewed" when none read the diff; unavailable review is evidence of missing review, never clean review (#2432). And a CI watcher must distinguish `cancelled` from `failure`: a run superseded by a newer push is expected and meaningless, and collapsing every non-success conclusion to "failed" produced two false alarms.

## 2026-07-25: False-confidence gates — the enforcement-layer cardinal sin

A full-repo audit (54 issues across every surface) revealed a recurring
defect family that the existing doctrine did not name: **gates, fields, and
commands whose stated contract is stronger than their enforcement.** This is
the policy-layer mirror of a wrong `repair_packet_ready: true` — the cardinal
sin applied to the enforcement layer rather than the finding layer.

Thirteen instances were identified in one session:

- `expires` field validated as present but never compared to today (#2344)
- traceability paths checked for file existence but not symbol resolution (#2345)
- `shell_arg` escaped backslash and quote but not `$` or backtick (#2347)
- `is_absolute()` not sufficient on Windows (#2392)
- process-allowlist `max_count` stale — bound rots silently (#2399)
- `"analyzed"` JSON field mirrored `"enabled"` — name promises more than value (#2403)
- receipt lifecycle defaulted unrecognized movement to RECEIPT_FOUND (#2404)
- `goldens bless` was a raw byte-copy with no JSON parse or count sanity (#2410)
- dogfood exit code reflected report-write success, not scenario outcomes (#2411)
- network-policy detected only 7 hardcoded substrings (#2412)
- count-based gates checked one direction only — stale bounds never flagged (#2413)
- `npm test` was a no-op — compiled but ran zero tests (#2437)

Four recurring shapes produce this family:

1. **Presence-without-value:** a field is validated as non-empty but its value
   is never checked (the `expires` shape).
2. **One-directional bounds:** a count gate flags `actual > allowed` but not
   `actual < allowed` (the `max_count` shape).
3. **Exit-code/report mismatch:** a gate's final expression is a report-write,
   not an outcome aggregation (the dogfood shape).
4. **Denylist-only detection:** a policy gate detects hardcoded substrings
   without an allowlist fallback (the network-policy shape).

The doctrine fix: **when you write or touch a gate, field, or command, bind
the enforcement to the claim.** If the schema says "burn-down ready," the gate
must compare against the current date. If the field is named `analyzed`, it
must reflect actual analysis. If the gate claims to detect network calls, it
must cover the common networking crates. A gate whose stated contract is
stronger than its code misleads every future reader who trusts it.

The existing cardinal-sin doctrine covers *findings* ("under-emit before
over-emit"). This extends it to the *enforcement layer*: a false-confidence
gate is worse than no gate, because it creates the impression of enforcement
where none exists. The evidence-promotion corpus defends goldens against
dishonest re-bless; the false-confidence doctrine defends gates against
incomplete enforcement.

Cross-references: #2346 (doctrine ask), #2463 (contract-parity meta-gate),
#2466/#2479/#2484 (implementation PRs for individual instances).

## 2026-07-29: A visible fallback must survive the warm path

Fallback disclosure is only honest if the provenance survives caching. Emitting
the lexical-fallback file list during cold computation is insufficient: a warm
file-facts or classified-seam cache can otherwise replay the result without
the limitation that explains its weaker evidence. Persist the fallback paths in
each relevant cache envelope/manifest and replay one stable, sorted disclosure
on every supported route. The same audit applies to policy candidate lists:
include the actual editor languages and pin each extension with focused tests.

The claim remains deliberately narrow. Disclosure explains where static
evidence was weakened; it does not prove runtime behavior, test adequacy, or
release readiness.

## 2026-07-29: Preserve the source vocabulary at every operator boundary

When an output adapter maps an internal value to a platform vocabulary, test
the values produced by the real upstream contract, not only nearby internal
labels. The annotation path received literal `warning` values while its first
repair tested `medium`; matching only oracle-strength names silently downgraded
warnings to notices. Keep the mapping fail-closed for unknown values, but pin
the exact warning and quiet paths. The same discipline applies to submodule and
gate disclosures: preserve the non-claim and first actionable reason at the
terminal boundary instead of requiring artifact archaeology.

## 2026-08-13: Empty evidence is not identity evidence

Equality over an empty set does not establish receipt identity. A receipt
fallback must require a selected before/after class and at least one parsed
value for each dimension; every parsed value must be recognized and normalize
to the selected value. Negative oracles should keep movement-coherent tokens
identical while removing only the intended discriminator, and static findings
must retain conservative repair language when that discriminator is absent.

## 2026-08-15: Workflow-level concurrency starves a matrix lane, and `cancelled` never alerts

The scheduled scratch-GC lane (#1028) ran 22 consecutive times over 11 hours
and reclaimed nothing: every run ended `cancelled`, none `success` (#3274).

The tell was arithmetic, not log-reading. Each run's cancellation timestamp
equaled the *next* run's creation timestamp to the second, for 20 of 21
consecutive transitions. That signature means pending-run eviction: the run
never acquired a runner, sat `pending`, and was displaced when the next
scheduled fire entered the same concurrency group.

The cause was scope. Concurrency was declared at workflow level over a
three-pool matrix. A workflow run is not complete until every matrix job is,
so one pool without an available runner holds the single group slot
indefinitely, and every later fire queues behind it and is evicted by the fire
after it — including the fires for the two pools whose runners were free.
`fail-fast: false` was already set and did not help: it decouples job
*failure*, not queue *occupancy*. `jobs.<job_id>.concurrency` has the `matrix`
context available, so keying the group on the pool restores the isolation the
matrix implies.

Two durable lessons:

- Concurrency scope must match the independence the matrix claims. A
  workflow-level group silently re-couples pools that `fail-fast: false` was
  written to decouple.
- `cancelled` is the quietest failure conclusion there is. It trips no
  required check, no annotation, and no notification, so a lane can be dead
  for hours while looking routine. When a scheduled lane's contract is
  reclamation or recovery, absence of `success` is the signal to watch — not
  presence of `failure`. This is the same false-confidence class as
  2026-07-25, arriving through scheduling rather than through assertions.

## 2026-09-22: A test that pins a defect fails when the defect is repaired, and a platform gate hides that locally

The non-unix corpus fingerprint (#3848) reproduced exactly across a same-length
edit that restored the modification time, so the stored mapping served an
aggregate content hash taken before the edit. The repair makes
`corpus_fingerprint` produce no signature at all where no field of the stat
tuple is a content-change witness, and every consumer degrades to the
read-everything path it already handled.

The candidate passed `cargo xtask precommit` and every required check while
being broken on Windows. The test that failed there,
`analysis::seam_inventory::tests::given_preserved_signature_when_content_is_swapped_then_stored_hash_is_reused`,
had pinned the defect as the intended fast path: it swapped a file's bytes for
different same-length content, restored the mtime, and required the doctored
(empty) cache entry to be served. Its name reads as a feature, and it is gated
`#[cfg(not(unix))]`, so it compiles nowhere on a Linux development host.

Two durable lessons:

- A repair's blast radius includes the tests that pinned the old behavior.
  Those tests are found by searching the defect's vocabulary — here the
  scenario, "preserved signature", "swapped content", "reused hash" — not by
  searching the symbols the diff changed. An assertion of the defect is
  indistinguishable from an assertion of a contract until it is read.
- `#[cfg(not(<host>))]` code is invisible to every local gate, so its
  correctness is not established by any number of green local runs. It can be
  executed on the host by temporarily forcing the production branch it guards:
  making the unix arm of `corpus_fingerprint` return `None` and running the
  library suite runs the non-unix expectations on Linux in seconds. The
  failures that arrive are either the unix-only tests, which is the expected
  noise, or the other platform's real breakage. This is the cheapest available
  discriminating experiment for a platform-gated change, and the advisory
  Windows lane — whose job conclusion is green by design and therefore proves
  nothing on its own — should be a confirmation of it rather than the first
  place the breakage is seen.

## 2026-09-22: A directory's mtime is not a lease on the tree below it

Both scratch cleaners ran `find /mnt/ci-scratch/{cargo-home,target,tmp}
-mindepth 1 -maxdepth 1 -mmin +30 -exec rm -rf {} +` (#3841). A per-run
directory's mtime changes only when an entry directly inside it is created,
renamed, or removed. Cargo writing deep inside `target/<run>/debug/...` never
refreshes it, so a 120-minute job with a 3,600-second evidence step becomes
"stale" to every other job and to the scheduled sweep after 30 minutes. A
reproduction with `touch -d '40 minutes ago'` and a fresh nested write deletes
the live tree without any real wait. No age threshold fixes this; a larger one
only delays it.

Durable rules:

- Liveness comes from something the kernel ties to the owner's lifetime. The
  lease is an exclusive `flock` held by a background process for the whole
  job, which the runner kills with the job's other orphan processes, so
  completion, cancellation, timeout, and crash all release it. Reclaim takes
  `flock -n` on the lease and deletes while still holding it, so no job can be
  observed dead and then come back before the delete.
- Unknown is not permission. A tree with no lease, a lease from another
  repository, a malformed lease, a symlink, or a root that is itself a symlink
  is skipped and counted. The cost is that trees left by the old selector, and
  crashed jobs that never took a lease, stay until an operator removes them
  on an idle host; `ci-disk-guard` and the exit-75 hosted fallback bound that
  leak. A cleaner that deletes what it cannot attribute will eventually delete
  a sibling consumer's live state.
- Every cleaner sharing the roots must use the same authority. A second
  cleaner that ignores the lease re-opens the defect however correct the
  first one is, so inventory the cleaners (other repositories and host
  services included) before calling it fixed.
- Test the lock, not the story. The harness in
  `tools/repo-policy/src/ci_scratch/tests.rs` runs the action's own script, and two
  negative controls (lock check removed; lock check replaced by an mtime test)
  must make the same harness fail. Also wait on the lock, not the PID, when
  simulating job death: in containers without a reaping init, `kill -0` keeps
  succeeding on a zombie long after its descriptors, and its lock, are gone.

## 2026-09-24: Stale-PR sweep — two recurring repair classes

Two failure classes recurred across 5+ PRs in one stale-branch sweep
(golden-envelope class: #3986, #3984, #4023, #3956; stacked-branch handling:
#3978, #3982).

**Pre-envelope-change goldens ride along on rebased branches.** After
squash-rebasing an old branch onto main, `cargo xtask goldens check` fails
with `formatting_only` drift on `check.json` fixtures, first difference at
the top-level `"base": "origin/main"` line. Cause: the branch carries goldens
blessed before RIPR-SPEC-0084 (#4002, the no-default-base change) while main
carries re-blessed copies. Repair: restore main's copies
(`git checkout origin/main -- <fixture paths>`) rather than re-blessing; for
fixtures *new* in the branch, re-bless to the new envelope (drop top-level
`"base"`, set `base_revision` null). Rule: diff the PR's golden fixture files
against main before pushing a rebase — re-blessing a pre-envelope file
re-imports the drift main already repaired.

**`git merge --squash` cannot be undone with `git merge --abort`.** No
`MERGE_HEAD` is recorded, so a conflicted squash merge leaves the index
conflicted and `checkout -B` carries the mess forward. Repair: first commit
or back up unrelated local work (a hard reset discards tracked changes and
may overwrite untracked files), then `git reset --hard <base>` before
re-trying. Related: piping
`git apply --3way` through `head` kills it with SIGPIPE mid-apply — capture
full output to a file instead.

## 2026-09-24: A shared sccache server inherits the TMP of whichever lane started it

2026-09-24, multiple concurrent agent lanes on one Windows host
(`ripr-swarm`). Two lanes lost 30+ minutes each to an sccache failure that
looked like a broken tree. `ripr`'s `.cargo/config.toml` sets
`[env] TMP/TEMP` to a target-relative path, so an `sccache` server auto-started
by cargo inside a lane worktree bakes that worktree's absolute TMP into the
user-level server process. Every later compile on the host — including lanes
in *other* worktrees, which resolve their own TMP fine — then fails with
`Failed to create temp dir` when the server's cached TMP points at a worktree
that was removed (lane cleanup deletes its worktree; the server outlives it).
The poisoned server also survived until explicitly restarted; a `tail` pipe in
one lane's proof wrapper masked the real non-zero exit behind a success-looking
line, which is exactly the hidden-gate failure the repo validation rules warn
about.

Durable rules:

- A user-level daemon started from inside a configured workspace inherits that
  workspace's env for its whole lifetime. Anything that auto-starts such a
  daemon (cargo via `sccache` in `RUSTC_WRAPPER`, caches, language servers)
  must be started once from a stable path, or its TMP/cache-dir environment
  must be pinned explicitly, before lanes fan out.
- Deleting a worktree is not enough lane cleanup when a host-level daemon may
  reference it; the cleanup pass for a lane that used sccache should treat
  `sccache --stop-server` (or a health check) as part of reaping.
- Read the native exit status, not a piped summary: a wrapper that ends in
  `| tail` reports the pipe's status, and a red gate behind it looks green.
  Running wrappers under `set -o pipefail` (or the repo's `-o pipefail`
  convention) propagates the real status instead.

## 2026-09-25: Retired goal-scheduler commands survive in old playbook entries

The 2026-05-04 "Step 0 Premise Check" and 2026-05-12 "Agent-Readiness" entries
below still tell an executor to run `cargo xtask check-goals` and
`cargo xtask goals next` against `.ripr/goals/` campaign state. That machinery
was retired by #1701: `.ripr/goals/` is gone, and xtask now answers those
command names with an explicit retired-command error pointing at GitHub
issues/PRs and `cargo xtask help --all` as the live work-selection surfaces.
Treat the retired commands in those entries as historical record only — do not
copy them into new playbooks, and replay the premise check with
`git fetch origin`, `git status --short`, `gh issue list --state open`,
and `gh pr list --state open` instead.

## 2026-10-04: A shallow glob manufactures a false capability claim (Windows PowerShell)

While implementing #5213 I searched the vendored `winsafe-0.0.29` crate with
`Select-String -Path "$w/src/**/*.rs"` and concluded that Windows had no safe
per-process CPU or memory counter, publishing that claim in a module doc, an
unavailable-state enum, and `docs/OUTPUT_SCHEMA.md`. It was false.
`winsafe-0.0.29/src/kernel/handles/hprocess.rs:115` has
`HPROCESS::GetProcessTimes() -> SysResult<(FILETIME, FILETIME, FILETIME, FILETIME)>`
and `src/psapi/handles/hprocess.rs:126` has
`HPROCESS::GetProcessMemoryInfo() -> SysResult<PROCESS_MEMORY_COUNTERS_EX>`.
Both are safe `fn`; the `unsafe` lives inside `winsafe`.

The cause was the search, not the crate. On Windows PowerShell, `**` in a
`-Path` argument is not recursive, so `src/**/*.rs` expanded to one directory
level and read only `src/kernel/ffi.rs` and `src/psapi/ffi.rs` - the raw
extern declarations - while skipping every `handles/` wrapper. The evidence
looked like a thorough sweep and supported the opposite of the truth.

Durable rules:

- A capability-absence claim needs a search that provably covered the tree.
  `Get-ChildItem -Recurse -File | Select-String` does; a `**` glob passed to
  `-Path` does not. On PowerShell, use `-Path (Get-ChildItem -Recurse -Filter
  '*.rs').FullName` or `git grep` rather than a shell glob.
- "The grep found no implementation" and "the API does not exist" are
  different claims. Only the second may reach published documentation.
- When a review or a later read contradicts a published absence claim, fix the
  claim before optimizing the explanation of it. An unreachable enum variant
  plus docs describing it is the same defect one layer down.
- Prefer proving a negative twice on two independent paths - e.g. the safe
  wrapper listing and a compile attempt that uses it - before writing that a
  capability is unavailable.

## 2026-10-25: Receiver and helper admission needs execution and declaration identity (#8004)

An assertion operand parsed in a synthetic function must not borrow the outer
receiver through an operand-local item: `struct value;` introduces a value
constructor, and aliases, enums and modules can replace nominal type paths.
Refuse operand items as a class and exempt the synthetic wrapper by syntax
identity, never its name. This is a refusal boundary, not type resolution.

Direct, helper and repository calls must share one admission boundary; audit
every consumer when extending it. Descendant syntax is not execution: an
uncalled nested fn, closure or async body can hold a perfect assertion without
running the owner. A helper-name graph supplies candidates, not identities, so
resolve each hop's free call in its own module/import scope and keep boundary
tests on the candidate route, not a vacuous negative. Repeated parsing is
performance work under #8005.

## 2026-10-16: Per-macro full-file `use` scans hang dogfood PR evidence

`cargo xtask ripr-pr` builds this branch's `ripr` and runs `ripr check` on
the PR diff. On #8181 that producer stayed in `analyzing` for 3600s with
no JSON. A 17-line `terminal_text.rs` slice of the same tree hung the same
way. gdb showed `literal_json_import_visible` walking every descendant of
the SourceFile for each macro in `has_escape`. When `json` is trusted,
every `assert_eq!` / `format!` / `json!` in a 20k-line test file repeats
that walk. Probe count times file size times macros is hours, not a
flake, and splitting doctor tests does not remove it.

Durable rules:

- Dogfood PR evidence uses the PR's own binary. An analyzer quadratic on
  large in-tree test files is a required-check failure of that PR, not a
  reason to raise the 3600s ceiling or `workflow_dispatch` routed-rust.
- Import visibility (or any lexical query whose answer is file-scoped)
  must scan the file once and filter by call scope, not rescan descendants
  per macro. Pin the scan count, not a wall-clock.
- A tiny-diff hang that still names `analyzing [diff]` after index
  disclosure is CPU work on indexed test files, not "the diff is too
  many lines". Sample the stack before splitting the changed file.

## 2026-10-16: Per-owner `includes_external_docs` parses hang dogfood PR evidence

The per-file JSON-import use-scan (#8181 first hang) was necessary but
not sufficient. After that landed, `ripr check` on the doctor diff still
stayed in `analyzing [diff]` until the 3600s PR-evidence ceiling. gdb
showed `parse_clean_source_file` under `includes_external_docs` under
`owner_may_be_reached_unseen` under `AdmissionQuery::insert_owner`.
`includes_external_docs` parses every indexed file that mentions `doc`
and `!`. Asking that per changed-span owner re-parsed `crates/ripr` on
every `doctor.rs` / `cli_smoke.rs` function. `UnseenReachNames` already
existed for seam inventory; classify and dependent-scope still used the
uncached per-owner walk. `owner_pin_assertions` of those same files
finished in seconds, so a per-file owner-pin timing test does not catch
this.

Durable rules:

- A workspace-scoped lexical query whose answer is "does anything name
  this owner outside `fn`, or does any file pull external docs" must
  scan the index once (`UnseenReachNames::build`) and answer from the
  set. Pin the parse count against owner count, not a wall-clock.
- Dependent-scope admission runs before classify. Caching only the
  classify/`RelatedTestCandidateIndex` path still leaves
  `AdmissionQuery::from_core_index` quadratic on every changed function.
- Do not raise `RIPR_PR_EVIDENCE_TIMEOUT_SECS` or `workflow_dispatch`
  routed-rust to hide an analyzer quadratic.

After those two caches, gdb on the same doctor diff moved into classify
`workspace_macro_binding_site` → `binding_free_local_wrapper`. That helper
walked every `UseTree` / `macro_rules!` / `mod` / `MacroCall` descendant
for each untrusted macro. `cli_smoke.rs` and `doctor.rs` make that
macros × file size again. Collect those nodes once per parse and filter
per call; pin the collect count, not a wall-clock.

## An `icacls /deny` that exits 0 is not an enforced deny (#9688)

Sharded Windows run 39764872026: the doctor fixtures ran
`icacls <dir> /deny USER:(AD)`, got "Successfully processed 1 files", and
`create_dir` inside the directory still succeeded on the hosted runner,
while the sibling `(WD)` file deny with the same principal was enforced.
Three tests then failed as if `ripr doctor` had missed an unwritable cache.

Durable rule: a permission fixture establishes its precondition by
attempting the denied operation, on every host (the Unix branch already
did this for root). When the precondition cannot be established, the test
says so in its log and links the coverage issue; it does not count as a
pass of the oracle.

A log line is not enough: libtest captures output of passing tests, and
the Windows receipts classify an `ok` row as a pass. So an unestablished
Windows deny now fails with `NOT_ESTABLISHED`, and the oracle itself moves
to an injected `create_dir` refusal that needs no ACL and runs everywhere.
Cause, established on a hosted runner: Git for Windows bash enables
`SeBackupPrivilege` and `SeRestorePrivilege` and every child inherits them;
with both enabled the `(AD)` deny does not stop `CreateDirectoryW` (a pwsh
child of bash created the directory). A step with `shell: pwsh` starts with
both disabled, and there the same deny is enforced. The sharded workflow
therefore runs the real-ACL tests in a pwsh step and excludes them from the
bash shards. `File::create` was never affected (the `(WD)` deny was
enforced). The failure message still records the privilege state.

## 2026-10-31: Goldens blessed on one platform fail on the Linux arbiter platform

`goldens check` is the merge arbiter for output contracts, and hosted Linux
is the arbiter for goldens: the repo is continuously validated on Linux only,
and the advisory Windows lane deliberately runs no golden gate and no
blessing (#2337; `docs/CI.md`, "Advisory Windows Lane"). A bless rendered on
Windows fails on that arbiter in recorded shapes: 43 local Windows drift
entries against 35 hosted Linux entries for the same tree, so the eight
Windows-only fixtures must never be blessed from a Windows run (#8437);
Windows renders a base-side evidence suffix the committed Linux goldens do
not carry (#8525); and a bless from a CRLF working tree embedded
`input_identity` hashes that no `eol=lf` checkout reproduces, burning a
hosted qualification run on PR #8559 (run 39072364336) until the fixtures
were re-blessed from an LF tree (#8614; the bless-time guard now refuses that
shape, `xtask/src/reports/fixtures.rs`).

Durable rules:

- Never bless or hand-edit golden expected-files from a Windows host. The
  re-bless route is WSL Ubuntu with the pinned toolchain
  (`rust-toolchain.toml`) or hosted Linux qualification —
  never a Windows renderer. Run the failing check under WSL, confirm the
  drift is `formatting_only` (or semantically justified per the output
  contract), then bless from the WSL checkout so expected-file bytes come
  from the Linux renderer.
- A renderer-wording re-bless records classifications unchanged: diff the
  blessed fixtures' `expected/check.json` and keep it empty, citing the
  landed renderer change in the blessing reason. A `check.json` change is
  semantic drift and needs the fixture's own justification;
  `check-evidence-promotion-honesty` (RIPR-SPEC-0108) still rejects a
  dishonest re-bless.
- Attribute the cost lines correctly: the three blocked merge-ref
  qualification runs on PR #10532 (runs 41000730801, 41008685127,
  41022609903) are the #11197 binary-swap class (in-suite xtask builds
  replacing `target/debug/ripr` mid-run), not a golden bless; the recorded
  Windows-bless qualification cost is #8614/PR #8559.

## 2026-10-31: One owner, two branches, one silent leading-slash asymmetry (#4207)

`normalized_relative_import_module`
(`crates/ripr/src/analysis/language/typescript/related_tests.rs`) filtered
empty path components on its relative-specifier branch, which dropped the
leading `/` of an absolute test path, while the alias branch and
`normalized_module_path` kept it. With absolute paths on both sides a
specifier module and an owner module could never be equal. A positive
assertion failed loudly (the hosted failure that found it); a negative
assertion would have passed vacuously, because the comparison could not
succeed. Two sibling fixtures (#4164, #4176, both closed unmerged) built
absolute `std::env::temp_dir()` paths and hit exactly this. #11595 fixed the
relative branch and pinned absolute inputs on both sides.

Production reachability of an absolute path at the relation gate: not
reachable, from source (answer to #4207 item 3):

- Workspace test and owner files come from the TypeScript walk
  (`typescript/discovery.rs`), which starts at `options.root` and so always
  strips to a workspace-relative path; the `unwrap_or(&path)` fallback never
  fires for a walked entry.
- The only other way a path joins the workspace set is a changed file named
  by the diff when the walk truncates (`typescript/mod.rs`). Diff paths pass
  `confine_to_relative_path` (`analysis/diff/path.rs`), which rejects any
  root, prefix or parent component, so an out-of-root or absolute path never
  becomes a `ChangedFile` (covered by
  `rejects_new_path_marker_with_absolute_path` and
  `rejects_new_path_marker_with_parent_dir_traversal` in `diff/parse.rs`).

This is source inspection plus those existing tests, not a run that fed an
out-of-root file through the analyzer, so it is a not-reachable-by-construction
claim, not an observation.

Durable rules:

- When one function canonicalizes the same identity on two branches, give both
  branches one shared normalizer, or document the intended difference where
  the code is.
- Build relation-gate unit fixtures with production-shaped workspace-relative
  paths; an absolute-path fixture depends on a branch the pipeline does not
  use. Pin absolute inputs separately, as a control, so the asymmetry cannot
  return.
- Pair every negative assertion with a positive control built from the same
  fixture shape, or the negative can pass because the comparison is
  unsatisfiable.

## 2026-11-02: Experiential feel-checks are a distinct oracle from code review

Round 11 of the convergence campaign ran six experiential lanes — real
subjects, verbatim output quotes, wall-clock timings, gut ratings, and an
honesty lens over the rendered results — and filed nine issues, among them
two analyzer-semantic defects: contradictory-fold withholding lost under
file-mate composition, where unrelated tests flipped `infection_unknown` to
`exposed(1.00)` while citing the self-contradictory test as a strong oracle
(fixed along the #12412/#12559 line, with the composed case graduated into
the RIPR-SPEC-0108 honesty corpus), and inserted-guard diffs recommending a
boundary value that discriminated nothing (`amount == 0` passed on both
sides, #12414). The same lanes surfaced projection and inconsistency defects
across the JSON, human, LSP and MCP surfaces. The exact-head review sweeps
over the same period read more than 120 PRs and did not surface this class.

Reviews read diffs; feel lanes exercise the product and record what it
actually says. Different oracles find different defect classes — the
repository's own reviewers-add-value-through-different-oracles principle,
applied to the product itself.

Durable rules:

- Run experiential lanes between feature waves, not only after a defect is
  already suspected; do not substitute review coverage for feel coverage
  when certifying a wave.
- Treat a rendered-surface claim (JSON field, human line, LSP diagnostic,
  MCP payload) as unverified until some oracle has quoted the actual bytes.
## 2026-11-01: Premises rot at fleet velocity

The Oct 29 – Nov 2 convergence campaign (~140 agent-lane merges) measured how
fast a researched premise decays on a moving main. Three of ten investigation
briefs had their central hypothesis falsified at implementation time, and four
of six open owner decisions dissolved before any ruling — main merged the
resolution while the decision was still waiting on the #11501 ledger. The
sharpest instance: #11770 was filed 2026-10-31 15:55Z with live, reproducible
evidence — two named renderer strings, "…there is no seam to start a repair
from…" (`app/navigation.rs`) and the `kind: static_unknown` state-token rows
in default human text — and main reworded both the same day, via #11764
(18:41Z, `kind: unclear`) and #10297 (22:34Z, "no gap to start a repair
from"), well inside the ~31-hour premise-rot window the campaign measured.
The 2026-05-04 "Step 0 Premise Check" still holds, but at fleet velocity a
check at session start is not sufficient.

Durable rules:

- Re-verify every premise against current `origin/main` at the moment of
  filing AND at the moment of ruling, not only when the session starts. An
  anchor that no longer matches the brief at code time is a stop-and-record,
  not an improvisation prompt.
- Prefer class-keyed process rules over string-keyed ones. A rule naming two
  specific renderer strings decayed within hours of being filed; the
  class-keyed version — "new fixture goldens inherit live renderer wording" —
  does not, because it keys on the mechanism, not the wording.

## 2026-11-01: A green compile is not a green product — run the built tests

In the same campaign, a Windows compile break (#11187-era) masked two runtime
test failures behind it: once the break was repaired, `cargo test --no-run`
went green while 2 of the 4 `capture_error` tests still failed at runtime.
The defect was not a compile error at all — the tests hard-coded Unix
single-quoted refspecs where the producer quotes with `shell_arg` (host-aware
single quotes on Unix, double quotes on Windows), so only executing the built
test binary could observe it. #11608 fixed the quoting ("host-aware quoting
and printed paths in Windows-failing tests", #11444). This is the
compile-specific sibling of the 2026-07-25 "A green check is not evidence"
entry: there the passing signal was a platform-blind branch; here it was a
build gate standing in for the oracle.

Durable rule: after any compile repair or test enablement, execute the
affected tests, not just the compile. `--no-run` proves the code compiles; it
proves nothing about the assertions inside it.

## 2026-11-07: A re-requested CI run can test a stale merge - read the merge ref (#11875)

A PR's hosted qualification failed identically across three `merge-ready`
re-requests on a Python test its one-file comment/test diff could not
affect. The cause was not flake: GitHub kept testing merge-ref
`refs/pull/11875/merge` pinned at an old main (`9230fe145`), which predated
the owning repair (#11918) even though main already contained it. Re-requests
do not always recompute the test merge.

Durable rules: (1) when a failure survives re-requests unchanged, fetch the
PR's merge ref and check the expected fix is an ancestor of its main side
before attributing anything; (2) merging latest main into the candidate
refreshes the head and forces recomputation — behind-only merges are still
discouraged in general, but a provably stale test merge is a concrete reason,
not unrelated movement; (3) verify the owned repair is actually in the merge
tree under test, not merely landed on main.

## 2026-11-07: PR admission checks literal template lines - validate the body first (#11875)

The `merge-ready` qualification refused admission with
`claim_identity_missing` because a shortened PR body dropped the template's
`Governing issue or accepted claim:` and `Acceptance delta (one sentence):`
lines — even though the same information existed elsewhere in the body. The
checker parses lines, not meaning.

Durable rule: before requesting CI on a new PR, confirm the body contains the
exact required template lines (copy from `.github/pull_request_template.md`);
a reworded equivalent fails closed.

## 2026-11-07: Downgrade guard rules only on affirmative foreign evidence (#11244)

The TypeScript effect-branch observation guard confirmed any strong assertion
whose observed expression merely did not name the owner (`classifier.rs`
side-channel arm) — including assertions on genuinely unrelated values —
while the value branch explicitly failed closed on the same shape. The
asymmetry was spec-blessed ("may be a side channel"), which made the tests
pass and the heuristic wrong in exactly one direction (false clean).

Durable rules: (1) a confirm-on-absence rule ("does not name X, therefore
observes") needs an affirmative-foreignness gate before it can downgrade —
downgrade only on positive foreign evidence (foreign callee, foreign-bound
initializer), never on mere absence of linkage; (2) unit-test-only signals
cannot be downgrade requirements — `scope_bindings` is empty in unit tests,
so absence there must keep confirming; (3) every guard tightening ships as a
red/green pair: a red test that fails before (unrelated assertion downgrades)
and a green control that must not move (bare-local channel keeps confirming)
— the pair, not the golden count, is what proves the boundary moved the
right way.

## 2026-11-03: A stale issue body re-runs a rejected experiment; check all-state PRs first (#11594)

#11594's body still said "Not started; no code written" after PR #11861 had
measured the nextest-archive experiment and #11968 had removed the steps with
an explicit stop decision. An agent following the body alone would re-run a
rejected ~6.5 GiB experiment. Before starting any issue-prescribed
experiment, check all-state PRs and comments for prior measurement or stop
decisions; when step outcomes land, reconcile the governing body (done for
#11594 on 2026-11-03). Evidence: PR #11861 (measurement), PR #11968
(removal with stop conditions).

## 2026-11-03: Windows-local binary sizes do not transfer to Linux-hosted (#11594)

`x86_64-pc-windows-msvc` splits debuginfo into `.pdb` (local sample: 2.7-5.3
MB PDB next to 0.7-1.3 MB EXE) while Linux ELF carries DWARF inline, and
whether PDBs ride in a nextest archive is undecidable from nextest 0.9.132
help (no include knob; later verified: zero `.pdb` entries in the local
archive). Treat local numbers as relative-only (binary ranking, zstd curve
shape); absolute GiB and strip/debug deltas need Linux-hosted confirmation.

## 2026-11-03: Nextest count: partitions are deprecated upstream; hash: won on measured evidence (#12777, #12784)

`count:` is per-binary round-robin (uneven, unstable). Upstream nextest docs
recommend `slice:` (global round-robin) or `hash:` (stable placement), but a
same-day lane settled it with stronger evidence: #12777 projected
count/slice/hash from run 41553610419's real JUnit using nextest 0.9.149's
pinned partitioner source (`xxh64(test_name) % 4`) — slowest shard slice
1336 s (the two longest cases stay together), hash 1302 s (they separate),
count 1589 s — and #12784 qualified native `hash:N/4` on a real hosted run
(merged 2026-11-03). Do not propose `slice:` over `hash:` without beating
that measurement. Switch touch list (as executed): `rust-test-shards.yml`,
`verify_test_shards.rs` + tests (exact-command contract now refuses
non-hash modes), `rust_gate_workflow_contract.rs`, help/allowlist/docs
wording; `linux-nextest-shards.yml` (count: timing baseline) and
`windows-advisory-shards.yml` (different profile) stayed out.

## 2026-11-03: There is no [profile.test] section; test inherits dev (#12726)

`Cargo.toml:171-221` has no `[profile.test]`; test inherits dev
(`debug=line-tables-only`, `opt-level=0`, default `codegen-units=256`,
incremental on, strip none) plus `dev.package.*` opt overrides. No
policy/workflow pins test debuginfo, size, or backtraces, so profile
experiments need no policy change. Note dev's default 256 codegen units also
inflates peak rustc memory, linking archive-size work to the #12726
compiler-memory work. Self-profile attribution (2026-11-03, same head):
mir_borrowck is diffuse (115 s over 76,536 bodies), mono breadth is 673,763
instances — no single hotspot, so targeted simplification (option 3) is
contraindicated as the primary lever; the ~5 GB gap to ≤8 GB must come from
cfg(test) extraction and/or the crate split.

## 2026-11-04: Agent-efficiency study — needed subset is 26% of delivered context; uplift needs harder scenarios

A 3-scenario × 3-variant A/B (Nov 2-4; run on a local off-repo harness tree
whose corpus encoding lands at `benchmarks/agent-discrimination/`) measured
whether ripr context helps an agent write a discriminating test. Three scenario crates (`inserted-guard`,
`flipped-comparison`, `silent-return`), three context variants (vanilla
diff-only, ripr-context handed over, ripr-tool runnable), one model, and one
objective mutation evaluator — the test must fail on the changed behavior and
pass on the original. All nine solvers wrote a discriminating test in exactly
one test-production round, so discrimination uplift was unmeasurable at this
difficulty (the Wilson 95% floor at 3/3 is 43.8% — with every run a success
there is no separator to measure). That makes ripr's value proposition for
agents unproven on easy diffs, not disproven.

The measured cost delta: ripr-context delivered 3.69× the vanilla context
bytes (14,897 vs 4,039 across the three scenarios), and a
mechanically-extracted needed subset was 26.1% of that delivered context
(−73.9%) with zero loss of the facts all six ripr-variant runs named
decisive — the top finding's one-line check record (150 bytes in the study's
measure, 101-153 re-measured from the retained contexts) carried the
discriminating input (`missing=age == 65`). The same payloads expose the
render problem: the explain surface triple-rendered each related-test
assertion (check `t1=` line, evidence bullet, "Why this verdict" row) and
repeated an unconfirmed-observation phrase to 28.5% of one context.

Durable rules:

- An analyzer's agent-surface value must be measured with scenarios hard
  enough that the vanilla baseline sometimes fails, at N ≥ 12 with Wilson
  intervals; an all-success baseline cannot certify or refute uplift.
- Render each fact once. Duplication is not emphasis; it is context cost
  plus drift risk across the copies.
- The harness is part of the measurement: 9/9 PATH failures, 4-5/9 writer
  collisions on shared scenario crates, a swallowed evaluator exit code, and
  zeroed structured record fields invalidated or unrecorded more than the
  study measured (fixes tracked on #13113).

The benchmark corpus encoding lives at `benchmarks/agent-discrimination/`
(sibling entry).

## 2026-11-30: CLI fixture commits must retain the shared Git owner (#3742)

The #16674 merge-group run `46370971459` reported an unlocalized `NotFound`
in `first_pr_spellings_withhold_uninspected_explicit_ledger_regeneration`.
Its producer fixture used the shared Git helper for initialization and staging,
then bypassed it for the commit. The basic fixture and head-advance helpers had
the same split. Their raw `Output` was used only to assert successful exit.

The #16085 helper already disables detached maintenance, bounds the command,
and reconciles an uncertain commit without blindly committing twice. Routing
all three setup commits through that owner preserves their exact arguments
and propagates failure. Do not hide a possible writer by excluding lock files
from the complete no-write snapshot or by sleeping before the comparison.
Snapshot errors now name the operation and path while preserving the error
kind; producer-copy errors name both paths.

A bounded local Git 2.56.1 comparison observed a detached maintenance launch
for all eight raw commits and none of eight commits with the existing helper
configuration. It did not reproduce a post-return missing-file race and did
not execute the Rust control. The original bare error therefore remains
unlocalized; the source repair removes a demonstrated unowned-write path,
and hosted qualification must establish the resulting test behavior. Other
direct Git probes and broader Windows/load acceptance remain separate work.

## 2026-12-04: An owned deadline hid an artifact-directory lock wait (#17052)

Three release-harness tests reported `exceeded owned process deadline` on
every Windows host that ran them, hosted and local, and passed in WSL. Since
#16584 the owned Cargo configuration pinned `build.build-dir` to the canonical
target while the `--target-dir` operand kept the caller's spelling. On
Windows the canonical form adds the `\\?\` verbatim prefix, so the two named
one directory with different texts. Under the pinned Cargo 1.95.0 a qualified
install then printed `Blocking waiting for file lock on artifact directory`
and waited: one idle thread, no child process, and the deadline as the only
visible symptom. One test alone on a quiet host reproduced the fifteen-minute
stop. By hand the same install finished in seconds under 1.95.0 with different
build and target directories, with one spelling for both, and under 1.100.0 in
every shape. The four tests pass on Linux with either spelling, where
`canonicalize` returns the operand's own text when the operand is already
resolved. Why 1.95.0 waits on two spellings of one directory was not
established; the repair keeps the operands alike instead.

The deadline message carried neither the deadline, the measured time nor the
child's last stderr line, so the daily Windows advisory, which reports and
does not fail, recorded a timing symptom in every run checked from 2026-12-01
to 2026-12-04. The roster fixture had the same blind spot in miniature:
`git -c` before `clone` configures that one process only, and the stage's own
later `reset --hard` followed the host's `core.autocrlf=true`.

Read an owned deadline as "the child is waiting" until a process sample shows
work, and name the wait in the message. Keep two operands that name one
directory spelled alike. Give a fixture's later Git commands the configuration
its first one had, and prove it under a simulated host setting on every
platform.

## 2026-12-08: An added alternative was credited on inputs that never reach it (#17417)

The per-language sweep found the first real TypeScript over-credit on unjs/ufo:
adding `".../"` to `["./", "../"].some((p) => s.startsWith(p))` read `exposed`
("no repair to make") while all 489 Vitest tests passed on the edit. The table
test asserted exact values, but no row started with `.../`. An appended
`.replace(/~/g, "&#126;")` with no `~` in any tested input was the same shape.
Reach plus an exact oracle says the result is pinned for the tested inputs; an
edit that adds an alternative changes the result only for inputs the
alternative matches, so the oracle discriminates nothing unless one of them is
tested. The same reasoning already governed `??` / `||` swaps (#15285) and a
dropped boolean operand (#16969); each input-conditional edit shape needs its
own activation witness. The withdrawn finding also withholds the repair
packet: the generic changed-value target would ask for another exact
assertion on a tested input, which cannot tell the versions apart.
## 2026-12-10: The doctor's repository reads were outside the bounded reader (#18877, #18897)

`ripr doctor` never returned when the checkout had a FIFO at `.mcp.json`,
`.vscode/mcp.json` or `.cursor/mcp.json`. `output::doctor_binary::ripr_config_dependents`
read each launch config with `std::fs::read_to_string`, and opening a FIFO for
reading waits for a writer, so the run waited on a read that can never
complete. The config decides whether a project starts `ripr` by name, so the
read sits on the default doctor screen. The same shape reached the Perl
framework detectors, which read every `t/*.t` and `t2/*.t` file with
`std::fs::read_to_string` once a CPAN layout made Perl a detected language.

This is the same shape as the 2026-10-04 note above: a repository artifact
must be read through `bounded_input::read_repository_artifact`, which refuses a
path that is not a regular file before it opens it. The plain
`bounded_input::read_to_string` is not the bounded reader for this purpose; it
opens FIFOs. An unreadable launch config already counted as "not a
dependent", and an unreadable Perl test file is not evidence of a framework,
so refusing a non-regular file changes no advisory for the inputs that were
readable before.

Audit every site that reads a repository-controlled path for the reader it
uses, not only for a size bound: a bounded size limit still blocks on a FIFO.
