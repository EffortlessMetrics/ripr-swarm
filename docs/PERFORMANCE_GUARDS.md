# Performance regression guards

Which check notices when `ripr` gets slower to run, parses more, larger in
what it prints, or slower to start, and where that check runs. Each guard is a
regression ceiling over a fixed subject. None of them is a product guarantee, and passing
one says nothing about workloads it does not measure (#12906).

| Axis | Guard | Subject | Signal | Runs |
| --- | --- | --- | --- | --- |
| Startup | `cli_smoke::startup_budget` | `--version`, `--help`, `check --help`, `capabilities` | the process's own CPU time (#5213 receipt) and the memory it owns when it ends (#21259); best-of-five wall time against a loose ceiling; identical output from an unparsable working directory | with the `ripr` test suite |
| Output size | `cli_smoke::agent_output_budget` | one five-gap Rust diff through the outputs an agent reads | bytes and lines per output (#13673) | with the `ripr` test suite |
| Run time, classifier work | `cli_smoke::check_work_budget` | the same five-gap Rust diff, one worker | indexed reads the classifier reports per probe (`RIPR_PROBE_READ_TRACE`), summed (#15049) | with the `ripr` test suite |
| Run time, scans per related test | `cli_smoke::related_test_scan_budget` | one changed Rust predicate with 3 and with 12 integration tests calling its owner, one worker | whole-set reads (`universe`) per call site from the `RIPR_PROBE_READ_TRACE` site tallies; no site may read more with more related tests (#23711) | with the `ripr` test suite |
| Run time, parse work | `cli_smoke::parse_work_budget` | one five-gap diff each in Rust, TypeScript and Python, one worker | real (memo-missing) parses per language and TypeScript parse workers started, from the `ripr_work_counts` trace line (#17484) | with the `ripr` test suite |
| Run time, large test file | `cli_smoke::large_test_file_work` | one changed line beside 300 and 600 Rust tests in one module, one worker | bytes of Rust text parsed, masked or walked for name scopes, from the `ripr_work_counts` trace line (#21393) | with the `ripr` test suite |
| Run time, changed Python lines | `cli_smoke::python_changed_lines_work` | one Python file of 200 functions with 10 and with 40 changed lines, one worker | bytes of Python text parsed, lexed for strings or scanned whole, from the `ripr_work_counts` trace line (#20592) | with the `ripr` test suite |
| Run time, agent loop | `cli_smoke::agent_loop_work_budget` | the five-gap Rust diff through check, warm check, `explain` and `context`; the repair-route fixture through `agent card`, `agent repair --phase before` and `ripr continue`; one worker | real Rust parses per step; classifier calls and indexed reads of each single-gap step against the whole check (#17612) | with the `ripr` test suite |
| Run time, MCP refresh work | `mcp_refresh_work_budget` | one `ripr_refresh` after one edit, in a repository of 10,406 seams (inside the default-cut widen band), one worker | seams handed to evidence passes and to the compact path (`evidence_seams_evaluated`, `compact_evidence_seams_evaluated`) from the `ripr_work_counts` trace line (#18584) | with the `ripr` test suite |
| Run time, Git processes and file reads | `cli_smoke::repo_growth_work` | one project per language (Rust, TypeScript, Python) at 4 and 24 source files, with 1 and 8 of them changed | Git processes started (`GIT_TRACE`), and on Linux the most times one source or test file is opened (inotify) (#21212) | with the `ripr` test suite |
| Run time, growth | [Size scaling gate](SIZE_SCALING.md) | generated Rust, Python and TypeScript files at 1x, 2x, 4x | cost ratio per doubling | nightly `size-scaling.yml` |
| Run time, this repository | [warm-ab](SIZE_SCALING.md#warm-check-ab-on-riprs-own-diffs-10639) | pinned diffs, baseline build against candidate build on one runner | candidate over baseline ratio | nightly `size-scaling.yml` |
| Run time, consumers | [dx-scoreboard](METRICS.md) | pinned external repositories | warm-check ceilings | nightly `dx-scoreboard.yml` |

## Startup budget

The four startup commands do no analysis, so what they cost is what every
invocation pays before it starts work. The test runs each five times from this
repository's root with `RIPR_REPO_EXPOSURE_LATENCY_TRACE` set and reads the
`ripr_resource_cost_receipt` and `ripr_private_memory` lines. It fails when:

- a command owns more than 8 MiB when it ends;
- CPU time summed over the five runs is over 100 ms;
- the fastest of the five runs takes longer than two seconds;
- a line is missing, repeated, reports a number as unavailable, or reports
  under 1 MiB. A measurement that was not taken does not pass as zero.

Owned memory is the heap, the stack and zero-initialized statics: the anonymous
pages of mappings no file backs, from `/proc/self/smaps`. The peak resident set,
which this guard judged before, is mostly pages of the `ripr` program file. It
moved between 41 and 58 MiB for one unchanged file with the state of the page
cache, and failed queue runs that had not touched startup (#21259). CPU time and
owned memory do not rise when the runner is busy, which is why they carry the
signal and wall time only catches a gross regression. Measured on 2026-12-25
(Linux x86_64, dev profile): 4.1 to 4.2 MiB for every command, within 0.1 MiB in
every run, CPU time under one 10 ms clock tick, wall time about 10 ms. Negative
experiment, red: with a 5 MiB table built ahead of command dispatch the test
fails on `--version`.

A second test starts the same commands in a directory whose `ripr.toml`,
`Cargo.toml` and source do not parse and requires the same output as from an
empty directory, so a workspace read added ahead of dispatch that acts on what
it read fails on every platform with no timing involved. A read whose result
and errors are both discarded leaves the output unchanged and passes this test.

Limits:

- The memory and CPU ceilings are judged on Linux only.
- Memory given back before the command ends is not seen, nor is a larger program
  file.
- A run with `LLVM_PROFILE_FILE` set (coverage instrumentation) prints that it
  was not judged and passes.
- An added startup allocation under about 3.8 MiB passes. CPU time under one
  clock tick per run is invisible on a kernel that samples it.
- Dev-profile numbers. A release binary starts smaller; the ceilings are upper
  bounds for both.

A change that needs more startup cost raises the ceiling in the same change and
says why. `cargo test -p ripr --test cli_smoke -- startup_ --nocapture` prints
one `startup-budget` line per command.

## Classifier work budget

Wall time cannot be judged per change without flaking, so this guard counts
work. The test checks the five-gap diff once with `RIPR_PROBE_READ_TRACE` set
and `RAYON_NUM_THREADS=1`, reads the `ripr_probe_read_trace` row of each
classifier call, and sums `observed_read_events`, the number of indexed reads
that call made. It fails when:

- there are not exactly 8 rows, or a row reports an interrupted or unreturned
  classification;
- the sum is over 1,150 reads;
- the sum is under 500 reads, which would mean the trace stopped counting or
  the subject shrank;
- a row does not parse or lacks a field.

Measured on 2026-11-18 (Linux x86_64, dev profile): 996 reads in 44 of 44
one-worker runs, with a cold and with a warm cache. With four workers the sum
was 1,002 to 1,011 over 50 runs, because workers race to fill the shared run
memo; that is why the test pins one worker. With eight redundant index reads
per related test added to the classifier the test failed at 1,316 reads; the
judge and the row reader have their own refusal tests.

The ceiling has about 15% headroom on purpose. Analyzer changes add a few reads
for good reasons, and a pin that every such change must bump would stop meaning
anything. The regressions this guard is for (reading the index again per probe,
per test or per oracle) multiply the count.

Limits:

- It counts indexed reads by the Rust classifier. Time spent inside one read,
  index construction, parsing, rendering and every other language are not
  counted, so a quadratic scan inside a single read passes.
- One small diff. A cost that only appears with many related tests is left to
  the scans-per-related-test guard below, and one that only appears with many
  files to the nightly lanes.
- A row's `dropped_read_events` is not judged: it counts reads missing from the
  row's per-site detail (64 distinct reads per row), not reads missing from the
  total.

`cargo test -p ripr --test cli_smoke -- check_work_budget --nocapture` prints
the `check-work-budget` line.

## Scans per related test

The classifier work budget sums reads over a diff with one test per owner, so
a whole-workspace scan that runs once per related test adds a few reads there
and passes. On a workspace the size of this repository the same scan runs
thousands of times per probe: #22064's rival check read the function set 2,334
times for one probe, about 15 s of a 46 s editor save (#23706), and it more
than doubled the pull-request evidence check of this repository (#23783).

`cli_smoke::related_test_scan_budget` checks one changed predicate twice, with
3 and with 12 integration tests calling its owner, on one worker. From each
`ripr_probe_read_trace` row it takes the per-site tallies of `universe` reads
(a read of the whole function, test or file set, recorded with its call site)
and fails when any site reads more with 12 tests than with 3, whatever the
other sites saved. It also fails when a row is incomplete or dropped a site,
when no whole-set read was traced, or when the finding, its class or its
related tests are not the ones the fixture was built for.

Measured on 2027-01-01 (Linux x86_64): no site grows. Before the rival check
kept its answer per test file and owner name, its site read the function set
9 times with 3 tests and 36 times with 12 while the sum over all sites fell
from 64 to 61, and the test failed naming that site.

A site that fails keeps its answer per index (a memo keyed by what the answer
depends on) or reads by key instead of taking the set.

Limits:

- It counts how often a site takes a whole set, not how often it walks it or
  what one walk costs. A set taken once and walked per test passes, and so
  does a walk of one file's own function list.
- All the tests are in one file and call one owner, so a read per test file
  or per owner name passes.
- A trace row keeps 64 distinct read sites. A run that drops one fails as
  incomplete; that is a reason to raise the cap, not a per-test scan.
- One shape: a free owner called from an integration test file. A scan on a
  path this fixture does not take (methods, same-file tests, helper chains) is
  not seen.
- Growth with files, probes or findings, and work after classification, are
  not seen. #23104 (a rescan of the crate after classification, 22 s of a
  save) and the `extern crate` alias scan of #23783 were of that kind; the
  size scaling gate is the guard for growth with files.

Run it with
`cargo test -p ripr --test cli_smoke -- related_test_scan_budget`.

## Large test file

A pass over the whole file that runs once per test makes a check quadratic in
the size of a test module (#15185: 4,000 tests took 38 seconds in a release
build). A time limit caught that only on an idle runner and failed queue runs
for unrelated changes on a busy one, so this guard counts text instead. The
same one-line change is checked beside 300 and 600 tests, cold and on one
worker, and `rust_text_bytes_read` is compared. It fails when twice the tests
read more than 2.5 times the bytes, or when the smaller run reads its source
more than 384 times over, or fewer than 8, which means the counter stopped.
Measured on 2026-12-25: 255 times over and 2.05 times the bytes, the same on
every run. Negative experiment, red: with the name scopes read from the whole
file once per test (the shape before #15185) the runs read 1,154 times over and
3.6 times the bytes.

`fuzz_inprocess::large_test_module_regression_finishes_within_the_deadline`
still checks the answer on 1,000 tests; its five-minute limit only ends a hang.

Limits: parses, the comment and string mask and the name-scope walks are
counted. Any other whole-file pass per test is not, and neither is time spent
on text already read.

## Changed Python lines

A pass over the whole file that runs once per changed line makes a Python
check grow with file size times changed lines. Between 25 and 30 December 2026
several new checks each added one, and a repeat check of pandas went from 13.5
to 23.7 seconds (#20592). The parse budget did not see it, because it counts
parses and a one-line snippet counts the same as the file. So this guard counts
text. One file of 200 functions is checked with 10 and with 40 changed lines,
cold and on one worker, and `python_text_bytes_read` is compared. It fails when
an extra changed line reads more than 4.5 times the file, or when the smaller
run reads its source more than 120 times over, or fewer than 4, which means the
counter stopped. Measured on 2026-12-30 on main: 4.05 times the file per extra
line and 66 times over, the same on every run. With the open fixes of #20592
it is 0.05 times the file; the limit drops to half a file per line when they
have landed. Negative experiment, red: with the lex for strings that cross a
line run once more per call, an extra line read 8.05 times the file.

Limits: parses, the string lex, the module-constant scan for namespace writes
and the reach name walk are counted. Any other whole-file pass per line is not,
and neither is time spent on text already read, such as a walk of every
function of the project per caller.

## Parse work budget

`check_work_budget` does not count parsing, and covers Rust only. The worst
recent slowdowns were parse explosions: a zod check started 23,669 TypeScript
parse workers (#10925) and a cargo warm check ran 2,813 Rust parses for 873
sources (#9794). This guard counts parses instead of timing them.

Each language has one small subject: five functions with a changed
comparison each, plus unchanged tests. The test checks it once with
`RIPR_REPO_EXPOSURE_LATENCY_TRACE` set and `RAYON_NUM_THREADS=1` and reads the
end-of-run `ripr_work_counts` line. The counters are relaxed process-wide
atomics at each language's shared parse entry (`ripr-contract` `analysis/work_counts.rs`):

- `rust_file_parses`: calls that miss the per-thread Rust parse memo, and
  `rust_syntax_parses`, the edition parses those calls ran;
- `typescript_parse_jobs`: `parse_on_worker` calls past the nesting budget,
  and `typescript_parse_workers_started`, large-stack worker threads started;
- `python_module_parses`: calls that miss (or, over its per-text cap, bypass)
  the per-thread Python module parse memo and reach the parser.

It fails when a bounded count is over its ceiling or under its floor, when a
count for another language is not zero, or when the line is missing, repeated
or malformed.

| Subject | Count | Measured | Floor | Ceiling |
| --- | --- | ---: | ---: | ---: |
| Rust | `rust_file_parses` | 149 | 75 | 186 |
| Rust | `rust_syntax_parses` | 153 | 75 | 191 |
| TypeScript | `typescript_parse_jobs` | 66 | 30 | 82 |
| TypeScript | `typescript_parse_workers_started` | 1-3 | 1 | 6 |
| Python | `python_module_parses` | 52 | 26 | 65 |

Measured on 2026-12-08 (Linux x86_64, dev profile, cold cache): identical
counts in every run and with 1, 2 or 4 CPUs, except that TypeScript starts one
parse worker on one CPU and three on more, because fact prefetch adds calling
threads. The test points `RIPR_CACHE_DIR` into its fresh workspace, since a
warm cache skips parses. Negative experiments, all red: with the Rust parse memo bypassed the Rust
subject made 441 file parses; with a new TypeScript worker per parse (the
pre-#17053 shape) it started 66 workers; with the Python module parse memo
bypassed (the pre-#17677 shape) it made 123 parses.

The Rust count is far above one per file because the classifier also parses
test bodies, owner bodies and rewritten snippets as files. The Python count is
each distinct text once per thread: the two source files and the empty
`shop/__init__.py` on each of two threads plus
46 snippets (range headers, test bodies, assertions). Both are recorded as they
are; a change that removes more parses lowers the bounds.

Limits:

- Snippet parses outside each language's shared parser are not counted (a few
  Rust snippet parses, TypeScript discovery and table-row parses, Python body
  parses). `ripr-contract` `analysis/work_counts.rs` names them.
- Time inside one parse, index construction and every other kind of work are
  not counted. A quadratic scan over one parsed tree passes.
- One small diff per language. Costs that appear only with many files are left
  to the nightly lanes.
- A TypeScript worker retires after ten idle seconds, so a much slower runner
  could start one or two more workers; the ceiling of 6 leaves room for that.

`cargo test -p ripr --test cli_smoke -- parse_work_budget --nocapture` prints
one `parse-work-budget` line per language.

## Repository growth

One changed line should start as many Git processes in a large repository as in
a small one, and open each file as often. This guard compares cold
`check --base HEAD~1` runs of the same generated project at two sizes instead
of pinning a count, so an added fixed cost passes and a cost per file fails.
The uncommitted case below uses `check --base HEAD --worktree`:

- 24 source files against 4, one changed: the number of Git processes must be
  equal, and the most opened file may be opened at most four times more often
  (worker threads race to fill shared memos, which moves the count by one or
  two);
- 8 changed files against 1, in 24: the number of Git processes must be equal.
- 8 uncommitted Rust files against 2, beside a finding whose repair start has a
  commit step: the number of Git processes must be equal (#22092). In both
  runs, immediately before reading HEAD for that step, the route asks Git
  once about a nested root and the edit cage verifies the root again (#21209).

Every committed run must report one finding per changed file, and the
uncommitted runs must reach the commit-step check. Negative experiment, red:
with Git asked about the cache folder once per changed Rust file, as before
#21212, the Rust subject started more Git processes for 8 changed files than
for 1.

Limits:

- The guard compares total Git starts across sizes. Only the two root reads
  before the commit check have a fixed count. Rust routes look at no more than
  21 findings, so growth past that window is not seen.
- File opens are judged on Linux only, and count Git's own opens. How often a
  file is opened as more files *change* is not judged.

## MCP refresh work budget

#17051 stopped `ripr_refresh` from running a repo-wide reclassification per
edit (tokio: 170 s to 5 s). The removed rerun fired when the default seam cut
(10,000) was lifted for a repository up to the repair ceiling (20,000 seams):
it classified every seam again and discarded the result. Nothing guarded that
end to end, and wall time cannot be judged per change, so this guard counts the
seams handed to evidence passes instead.

The test builds a temporary git repository with a small `src/pricing.rs` and
its tests, and `src/unrelated.rs` with 5,200 generated one-comparison
functions, which puts the repository at 10,406 seams inside that band. It edits
only `src/pricing.rs` in the worktree, serves one `ripr_refresh` with
`source: worktree` over `ripr mcp --stdio` (trace set, one rayon thread, cold
`RIPR_CACHE_DIR`, no `RIPR_REPO_EXPOSURE_SEAM_LIMIT`), closes stdin, and reads
the single `ripr_work_counts` line. `evidence_seams_evaluated` is a relaxed
process-wide atomic bumped beside the test-only per-thread counter in
`analysis/test_grip_evidence.rs`. `compact_evidence_seams_evaluated` counts
seams classified by the compact (badge/count) path, which runs without an
evidence pass. The MCP route emits the line from
`mcp::run`, because it does not pass through `cli::run_with_policy`.

It fails when `evidence_seams_evaluated` is under its floor (the counter
stopped counting or the refresh stopped analyzing the edit), when the two
counts together are over the ceiling (a repo-wide pass through either
path), or when the line is
missing, repeated or malformed. It also fails unless the same line shows the
subject inside the band, from the producer: `repo_seam_cuts_lifted`, set where
the seam-limit fact lifts the built-in default cut, must be at least 1 and
`repo_seam_total_max` must be over the default limit. A change to seam
counting, the default limit or the repair ceiling that moves the subject out
of the band therefore fails instead of passing without exercising the path.

| Subject | Count | Measured | Floor | Ceiling |
| --- | --- | ---: | ---: | ---: |
| One edit, 10,406 seams | `evidence_seams_evaluated` | 6 | 3 | 100 (both counts) |
| One edit, 10,406 seams | `compact_evidence_seams_evaluated` | 0 | none | 100 (both counts) |

Measured on 2026-12-08 (Linux x86_64, dev profile, cold cache): 6 in every
run, in about 2 s. Negative experiment, red: with the lifted-cut widening in
`repo_seam_limit_from_index` disabled, so `repair_card::gather_seam_inventory`
takes the `inventory_for_repair` rerun again, the count was 10,412 and the run
took about 150 s (and the band premise also fails, since no cut is lifted).

Limits:

- A rerun added only inside the `widen` arm of `repair_card.rs` (reached when
  the cut is NOT lifted upstream) is not exercised by this subject: upstream
  lifting returns no limit fact for it. An unconditional rerun, or one on the
  no-index fallback, is caught.
- Only the evidence passes and the compact path are counted. Time in indexing, parsing or any other
  work is not, and repositories outside the widen band are not covered.

`cargo test -p ripr --test mcp_refresh_work_budget -- --nocapture` prints one
`mcp-refresh-work-budget` line.

## Agent loop work budget

The guards above judge one `ripr check`. An agent keeps going after it, and
every later command analyzes again, so a change that makes `context` reparse
per gap or `ripr continue` stop reusing the cache slows every agent loop
without moving a check-only count. This guard runs two fixed sequences on one
worker with `RIPR_REPO_EXPOSURE_LATENCY_TRACE` and `RIPR_PROBE_READ_TRACE`
set, and reads each step's `ripr_work_counts` line and probe-read rows.

| Subject | Step | Rust file parses | Syntax parses | Floor | Ceiling (file / syntax) |
| --- | --- | ---: | ---: | ---: | ---: |
| five-gap diff | cold `check --format agent` | 149 | 153 | 75 | 186 / 191 |
| five-gap diff | warm `check --format agent` | 133 | 137 | 67 | 166 / 171 |
| five-gap diff | `explain` first gap | 91 | 95 | 46 | 114 / 119 |
| five-gap diff | `context --at` first gap | 92 | 96 | 46 | 115 / 120 |
| repair route | `agent card` | 8 | 8 | 4 | 12 / 12 |
| repair route | `agent repair --phase before` | 2 | 2 | 1 | 4 / 4 |
| repair route | `ripr continue` after one added test | 10 | 10 | 5 | 14 / 14 |

It also fails when:

- `explain`, `context` or the warm check runs more classifier calls or more
  indexed reads than the cold check (measured: 8 calls and 1,114 reads in each
  of the four diff steps), or a call does not complete;
- the warm check parses more files than the cold check;
- `ripr continue` does not record an improvement, which would mean the repair
  subject no longer closes its gap;
- any step's line or rows are missing or malformed, or another language's
  parse count is not zero.

Measured on 2026-12-08 (Linux x86_64, dev profile): identical counts in every
run from fresh fixtures, on one or four CPUs, and with an inherited
`RIPR_CACHE_DIR`: each step points `RIPR_CACHE_DIR` at its own workspace's
`target/ripr/cache`, so a shared cache cannot make a cold step warm. A single-gap step costs as much classifier work as
the whole check today, because `explain` and `context` classify every probe in
the diff before selecting one; the relation pins that as a ceiling rather than
an aim.

Limits:

- Rust only. TypeScript and Python agent loops, LSP sessions and MCP tools
  other than the refresh guarded above are not covered.
- Probe-read relations cover the diff steps only; the repair-route steps go
  through seam analysis and report no probe-read rows.
- Small fixtures. Costs that appear only with many gaps or many tests are left
  to the nightly lanes.

`cargo test -p ripr --test cli_smoke -- agent_loop_work_budget --nocapture`
prints one `agent-loop-work-budget` line per step.

For an all-no-path Rust change, the human check report can name unlinked
Python tests (#6340). The single-finding `explain` output never shows that
note. `cargo test -p ripr --lib -- explain_skips_the_human_check_python_test_walk`
counts the extra workspace walk on the human check and requires no additional
walk for that note when explaining the same change (#17656).

## Local Cargo edit measurements

Use the `repo-policy` example `cargo_edit_report` to compare two observed Linux
builds under one experimental plan (#16837). Each accepted report contains the
native Cargo command, rebuilt artifact identities, fresh counts and time or
space deltas (right minus left). A matched inventory describes Cargo's emitted
packages, targets, profiles, features and output paths. Recursive dependency
equivalence, exact linker identity, compiler-self memory and hosted savings
require separate evidence.

Start with an isolated clean Git worktree, the pinned Rust toolchain, downloaded
dependency sources and an absent or empty product target. Keep one writer on
that worktree and target throughout the experiment. Put evidence and the
reporter's final and intermediate outputs outside the worktree. Charge the
following bootstrap separately. Run it in the reporter checkout, then change
to the isolated measurement worktree before invoking the reporter.

```bash
evidence=$(mktemp -d)
CARGO_BUILD_BUILD_DIR="$evidence/tool-build" CARGO_TARGET_DIR="$evidence/tool-target" \
  cargo build --offline --locked -p repo-policy --example cargo_edit_report
reporter="$evidence/tool-target/debug/examples/cargo_edit_report"
```

Declare the package, target, edits and command order before executing. For a
short control on RIPR, select `ripr-contract --lib` and change the closure
parameter from `entry` to `row` at the binary search in
`crates/ripr-contract/src/path_unicode.rs`. Apply the edit only in the owned
worktree between the warm and edited captures.

```bash
jq -n '["cargo","build","--offline","--locked","-j","1","--timings",
        "--message-format=json","-p","ripr-contract","--lib"] as $argv
       | ["cold","warm","edit"] | map([.,$argv])' > "$evidence/slots.json"
"$reporter" init "$evidence/run" "$evidence/slots.json" > "$evidence/plan-pin"
pin=$(jq -er .plan_sha256 "$evidence/plan-pin")
"$reporter" record "$evidence/run" "$pin" cold > "$evidence/cold-pin"
"$reporter" record "$evidence/run" "$pin" warm > "$evidence/warm-pin"
# Apply the declared source edit here. Verify its Git diff against the intended patch.
"$reporter" record "$evidence/run" "$pin" edit > "$evidence/edit-pin"
jq -n --arg pin "$pin" --slurpfile warm "$evidence/warm-pin" \
  --slurpfile edit "$evidence/edit-pin" \
  '{schema:1, plan_sha256:$pin, left:$warm[0], right:$edit[0]}' > "$evidence/request.json"
"$reporter" "$evidence/run" "$evidence/request.json"
```

Keep the request and its pinned head, tree, changed-input and receipt digests
with the experiment record, independently of files subsequently offered for
import. Verify the recorded sources against the declared experiment. Reusing
these pins checks the same observations offline. Generating new pins from
replacement input gives that input a new identity.

The producer fixes one native job, disabled incremental compilation, default
Cargo build directories and an offline lockfile. It accepts a library or named
binary and an optional feature or profile selection. It also accepts the same
fixed Cargo options with `run -p repo-policy -- check-agent-skills` or
`preflight`, and `test -p PACKAGE --lib -- TEST_NAME --exact`. An exact
test comparison requires one named passing test. It reports the effective
tool environment in `plan.json` and rejects unsupported Cargo configuration.
The first slot must be `cold`. A failed command retains its receipt and yields
a nonzero exit. Optional CPU, memory, time diagnostics and byte measures appear
as null when unavailable. If Cargo creates one new bounded timing HTML file, the recorder retains it
as a human diagnostic and records its digest. A missing or ambiguous report
leaves the optional digest unavailable.
The producer's disk observation is the allocated size of the retained target
after the command. Reporter wall time brackets the native process and stdout
drain. All observations apply to the recorded Linux worker, cache and profile.

For existing native captures, compare retained receipts with the same plan and
pin format. The reader accepts a separately observed successful `cargo build`,
`cargo run` or `cargo test` command and checks the native exit independently
of Cargo's terminal JSON. A request for a different source, an incomplete
capture or a different unit inventory yields `unavailable` and a nonzero exit.
The protected workflow's two-phase dependency-seed report has its own producer
and context. Its aggregate counters alone cannot supply this comparison.
