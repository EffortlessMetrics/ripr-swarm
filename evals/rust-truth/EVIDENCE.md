# What real pull requests say about RIPR's Rust results

Measured 27 December 2026 with `ripr` at 15cd7a31 (main) and this instrument.
It answers [#21212](https://github.com/EffortlessMetrics/ripr-swarm/issues/21212)
for Rust. Third-party projects ran in a disposable container; nothing was sent
to them.

## 1. Rust pull requests of the first panel

| Pull request | Findings | Actionable gap | Misleading gap | Cannot tell, real gap | Cannot tell, tested | Old code passes | No answer | Removed code | Repeats | Seconds |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| axum 3926 | 12 | 1 | 3 | 0 | 1 | 0 | 5 | 2 | 2 | 162 |
| bat 4313 | 11 | 0 | 0 | 0 | 0 | 7 | 0 | 4 | 7 | 234 |
| clap 6575 | 5 | 0 | 0 | 0 | 0 | 4 | 0 | 1 | 3 | 123 |
| fd 2243 | 5 | 0 | 0 | 0 | 0 | 0 | 5 | 0 | 0 | 154 |
| http 892 | 42 | 0 | 4 | 0 | 4 | 2 | 27 | 5 | 10 | 173 |
| indexmap 456 | 22 | 8 | 4 | 4 | 0 | 0 | 6 | 0 | 7 | 44 |
| jiff 803 | 7 | 0 | 0 | 0 | 0 | 7 | 0 | 0 | 6 | 90 |
| reqwest 3171 | 14 | 0 | 0 | 0 | 0 | 0 | 6 | 8 | 7 | 144 |
| toml 1274 | 6 | 0 | 0 | 0 | 0 | 0 | 2 | 4 | 3 | 54 |
| **Total** | **124** | **9** | **11** | **4** | **5** | **20** | **51** | **24** | **45** | |

Repeats overlap the other columns. syn 2090 is left out: its full test suite did
not build with the current compiler, and part of a suite proves nothing.

"Old code passes" is not a gap by itself: clap 6575 and jiff 803 are speed-ups,
so it is the right result there.

Of the nine Rust lines the panel calls useful, seven come back as gaps (axum
`strip_prefix.rs` 204; indexmap `map.rs` 1287 and `set.rs` 972, 999, 1001, 1033,
1035). On axum 203 a test catches the version tried here, and indexmap `map.rs`
230 has no answer. The four indexmap lines `ripr` leads with (`inner.rs` 162 to
165) are caught, as the panel says.

## 2. How the panel was scored

The published method is careful and its corrections are public. Six things
limit what its numbers can carry:

1. **Untried counted as unhelpful.** 76 of 451 findings had no edit on their
   line. When 34 of them were tried, 7 were useful, so 12 became 19. The 4%
   share is a floor.
2. **One edit clears a line.** About 210 edits settle the panel. "Already
   caught" usually rests on one of them, while one passing edit makes a gap.
3. **The denominator changed.** 4% counts all findings. The later 18% to 22%
   counts lines named on the default screen. On the first 30, useful lines went
   from 16 to 17 while named lines went from 248 to 93: the share rose because
   the screen says less.
4. **Few independent cases.** 5 of 30 pull requests had a known gap, and one
   change holds 39 of the 54 useful findings of the second set. Shares per
   finding hide that; count pull requests.
5. **The blind set is no longer blind.** Its counts were fed back after each of
   six builds. It is a validation set now.
6. **Refactors look like gaps.** When a change is meant to keep behavior, old
   code passes every test and should. The panel dropped such lines by hand; an
   automatic score has to count them apart.

A quarter of the panel's findings repeat a statement (955 findings in about 709
statements over 60 pull requests). Actual repairs: a right test was written for
12 findings, all 12 catch the broken line, and `ripr` called none of them
closed. No governed repair on real Rust code is recorded in
`metrics/rust-repair-trust`.

## 3. Held-out pull requests

Three sets, each picked by a script under a rule written first, one pull request
per repository, from repositories this project does not mention. A separate
scorer saw the names and reported counts only. The instrument was frozen before
each set and changed after it, so each set was unseen once and only the last
column describes this version. `ripr` was the same build throughout.

| | Set 1 | Set 2 | Set 3 |
| --- | --- | --- | --- |
| Pull requests | 12 | 8 | 10 |
| Async or future changes among them | 0 | 3 | 3 |
| With a real gap | 8 | 7 | 8 |
| `ripr`'s opening finding is a real gap | 3 | 3 | 4 |
| The first card is a real gap | 7 | 2 | **5** |
| Cards shown, worth a test | 11 of 17 | 5 of 9 | **9 of 11** |
| Repair tests written from worthwhile cards, accepted | 11 of 11 | 5 of 5 | **9 of 9** |
| False statements printed | 2 | 0 | **1** |
| Hand edits that agree with the instrument | 17 of 23 | 21 of 29 | **27 of 35** |
| Wrong versions that got an answer | 89 of 331 | 116 of 242 | **155 of 388** |
| Seconds, median (`ripr` / instrument) | 2.0 / 248 | 0.7 / 154 | **0.4 / 104** |

- The project's first pass mark asks for a useful first finding in at least half
  of the changes with a real gap. Set 3 gives 5 of 8 for cards and 4 of 8 for
  `ripr`. **One pull request is not a difference.** The set is too small to
  say that cards lead better than `ripr` does.
- What cards do show is fewer wrong claims: 9 of 11 are worth a test, and both
  changes of set 3 without a gap got no card. Among `ripr` findings of set 3
  that claim a gap and have an answer, 25 of 55 are actionable.
- The same scorer wrote the repair tests, so acceptance shows that the cards can
  be acted on. It is not a maintainer's opinion.
- After set 3, `repair` stopped accepting a test that never fails (the scorer
  got an empty one through), and two misleading messages changed. Which cards
  are shown did not change.
- In most disagreements the instrument had no answer. In set 3 it missed one
  whole gap because `>=` to `>` is never tried.
- The implementer saw one repository name of set 1 in a process list after that
  set's freeze.

Rows without names are in [held-out-rows.json](held-out-rows.json).

## 4. Independent checks of the instrument

cargo-mutants 27.1.0, run by itself on axum, http, jiff and toml with lints
capped, gives the same answer for all 32 mutants it lists there: 25 caught, 1
missed (axum 204), 1 timeout, 5 that do not build (one of those skipped here
after three failed guesses for the same body). It is also quicker: 73 s against
173 s on http, 81 s against 162 s on axum. The extra time buys old code put
back, deleted statements, lines no test runs, the name of the test that noticed,
and the check that a program changed.

A second agent, working before this instrument existed, hand-wrote 20 wrong
edits on indexmap 456. They leave the same seven lines as real gaps that the
panel ended with, plus two redundant assertions. It also built all versions of three changes into one test program behind a
switch: the verdicts matched one build per version on 113 of 113, and cold time
fell by 3 to 8 times. That is not used here; see bet 3.

Each refusal has a control that fails without it, in `tests/end_to_end.rs` and
the unit tests: compiled-out code, code only a doc test runs, denied lints, a
blind repair test, an empty repair test, a project without tests, and a test
that already fails on the head version.

## 5. RIPR's own merged changes

| Change | What it does | Tests | Settled | Result |
| --- | --- | --- | --- | --- |
| #19436 | Queue admission and the qualification plan | 550 | 6 of 271; the 400 s budget ran out | 3 unnoticed removals, 29 lines no test runs |
| #19908 | Strips `merge-ready` after a refusal | 538 | 6 of 6 | all caught |
| #20978 | Coverage run limits | 568 | 3 of 4, the other is a comment | all caught |

On #19436 one removal is a false-green path. Without
`paths.extend(delta.changes..)` in `qualification.rs`, a pull request that
changes Rust behind a docs-only scope is planned as docs-only and skips the Rust
jobs, and all 550 tests stay green. The code on main is right; no test held it.
This pull request adds that test and one for the "duplicate obligation" refusal.
Each fails with its line broken and passes on main's code. `ripr check` opened
the same change with a different line of that file, among 644 findings.

Cost is not small: this suite takes about 100 s a pass, so a change here takes 9
to 14 minutes, most of it in tests, not builds. That suits an occasional check
of queue and admission code, not every edit. No saving in queue time has been
measured.

## 6. Order of the five bets

Ranked by value seen to maintainers, accuracy, cost and adoption. No money
figures: there is no data for them.

| Order | Bet | What the evidence says |
| --- | --- | --- |
| 1 | **Truth instrument** (built here) | A model over 24 facts `ripr` already has separates tested lines from gaps no better than chance on Rust (AUC 0.54, [#21212](https://github.com/EffortlessMetrics/ripr-swarm/issues/21212#issuecomment-8114927331)). Running the wrong version does separate them. Every other bet needs this to be judged. |
| 2 | **One or two result cards** | Agents given `ripr` caught 61% of breaks against 64% without, a difference within the noise, and took 215 s against 124 s. The report's reason: it lists every changed line ([#21212](https://github.com/EffortlessMetrics/ripr-swarm/issues/21212#issuecomment-8067935548)). `cards` prints two. Next: the same agent test with cards. Not run yet. |
| 3 | **Precise test repair** | A card names the wrong version, sometimes the input that separates it, and the nearest test. All 25 repairs from worthwhile cards were accepted, but by one scorer. Next: a different agent writes them from the card alone. |
| 4 | **Semantic exposure engine** | The largest prize for the default path, and the least certain. Reading a receiver's type alone "would credit almost nothing" ([#21212](https://github.com/EffortlessMetrics/ripr-swarm/issues/21212#issuecomment-8066851107)); the bounded evaluator in #21806 to #21809 already goes further. Judge it on these receipts before adding a second engine. |
| 5 | **Agent economics** | Of 7,402 merge-queue runs from 14 to 26 December, 21% passed and 70% were cancelled, and each green run builds the test programs twice (22 and 23 minutes). [#14500](https://github.com/EffortlessMetrics/ripr-swarm/issues/14500) and [#8194](https://github.com/EffortlessMetrics/ripr-swarm/pull/8194) own that. Runner minutes on a public repository are not a bill. |

Next for speed: one build for all versions of a change. It meets the rule that
no program is credited for a version it does not contain only if the program can
list the versions compiled into it. Next for coverage: `>=` to `>`, dropped
operands, and code that no test instantiates.
