# What real pull requests say about RIPR's Rust results

Measured 27 December 2026 with `ripr` at 15cd7a31 (main) and this instrument.
Sections 1, 4 and 6 use the version in this pull request; section 3 names the
others.
It answers [#21212](https://github.com/EffortlessMetrics/ripr-swarm/issues/21212)
for Rust. Third-party projects ran in a disposable container; nothing was sent
to them.

## 1. Rust pull requests of the first panel

| Pull request | Findings | Actionable gap | Misleading gap | Cannot tell, real gap | Cannot tell, tested | Old code passes | No answer | Removed code | Repeats | Seconds |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| axum 3926 | 12 | 1 | 3 | 0 | 1 | 0 | 5 | 2 | 2 | 173 |
| bat 4313 | 11 | 0 | 0 | 0 | 0 | 2 | 5 | 4 | 6 | 291 |
| clap 6575 | 5 | 0 | 0 | 0 | 0 | 4 | 0 | 1 | 3 | 147 |
| fd 2243 | 5 | 0 | 0 | 0 | 0 | 0 | 5 | 0 | 0 | 143 |
| http 892 | 42 | 0 | 0 | 0 | 4 | 2 | 31 | 5 | 8 | 184 |
| indexmap 456 | 22 | 8 | 4 | 4 | 0 | 0 | 6 | 0 | 7 | 49 |
| jiff 803 | 7 | 0 | 0 | 0 | 0 | 7 | 0 | 0 | 6 | 94 |
| reqwest 3171 | 14 | 0 | 0 | 0 | 0 | 0 | 6 | 8 | 7 | 168 |
| toml 1274 | 6 | 0 | 0 | 0 | 0 | 0 | 2 | 4 | 3 | 45 |
| **Total** | **124** | **9** | **7** | **4** | **5** | **15** | **60** | **24** | **42** | |

Repeats overlap the other columns. syn 2090 is left out: its full test suite did
not build with the current compiler, and part of a suite proves nothing.

"Old code passes" is not a gap by itself: clap 6575 and jiff 803 are speed-ups,
so it is the right result there.

Of the nine Rust lines the panel calls useful, seven come back as gaps (axum
`strip_prefix.rs` 204; indexmap `map.rs` 1287 and `set.rs` 972, 999, 1001, 1033,
1035). On axum 203 a test catches the version tried here, and indexmap `map.rs`
230 has no answer. Two of the nine actionable findings (`map.rs` 1251, 1285)
are redundant assertions, so a test for them is worth little. The four indexmap lines `ripr` leads with (`inner.rs` 162 to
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
5. **The blind set is no longer blind.** Its counts were published for at least
   three builds and used to choose the next fixes. It is a validation set now.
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
  that claim a gap and are settled either way, 25 of 55 are actionable. That
  counts findings by the instrument's own answer and leaves out 26 where only
  the old code passes, so it is not the same measure as cards judged by hand.
- The same scorer wrote the repair tests, so acceptance shows that the cards can
  be acted on. It is not a maintainer's opinion.
- After set 3 the instrument changed again. `repair` stopped accepting a test
  that never fails. Reviewers found four kinds of false answer: "caught" from
  state an earlier test left behind, "missed" when a test starts a program that
  was not rebuilt, "no test runs this" for code coverage cannot see (a stopped
  process, a `const fn`, a macro crate), and a compiled-out edit counted as a
  change.
- The corrected version then ran again on sets 2 and 3. That is a regression
  check, not a new score. Set 3 gives the same 5 of 8 and 9 of 11. Set 2 gives 4
  of 7 for the first card, against 5 of 7 for the version used on set 3. Of the
  two gaps lost there, one is an unused public `const fn`, for which it
  no longer dares to say that no test runs it. The other was hidden by a wrong "caught": a test that
  depends on time failed twice in a row by chance on a busy machine. A test must
  now fail five times in a row.
- In sets 2 and 3 the instrument mostly had no answer where it disagreed. In set
  1 it was wrong on four lines, which is why it changed. In set 3 it missed one
  whole gap because `>=` to `>` is never tried.
- The implementer saw one repository name of set 1 in a process list after that
  set's freeze, and all names of set 3 after its scoring, to prepare section 5.

Rows without names are in [held-out-rows.json](held-out-rows.json). The `final`
field holds the regression run.

## 4. Independent checks of the instrument

cargo-mutants 27.1.0, run by itself on axum, http, jiff and toml with lints
capped, gives the same answer for all 32 mutants it lists there: 25 caught, 1
missed (axum 204), 1 timeout, 5 that do not build (one of those skipped here
after three failed guesses for the same body). It is also
quicker: 73 s against 173 s on http, and 81 s against 162 s on axum, on an
earlier version of this instrument. The extra time buys old code put
back, deleted statements, lines no test runs, the name of the test that noticed,
and the check that a program changed.

A second agent, working before this instrument existed, hand-wrote 20 wrong
edits on indexmap 456. They leave the same seven lines as real gaps that the
panel ended with, plus two redundant assertions. It also built all versions of three changes into one test program behind a
switch: the verdicts matched one build per version on 113 of 113, and cold time
fell by 3 to 8 times. That is not used here; see the end of section 7.

Three reviewers then tried to break the version used for set 3. They got four
kinds of false answer from it, listed in section 3, and one wrong row in section
1. All are fixed, with an end-to-end case each. Breaking a rule on purpose makes
a test fail for the head version passing
again, repeated failures (unit and documentation tests), running every test
program, shifted lines, timeouts, aborts, code coverage cannot see, macro
crates, `const fn`, the lint cap, lines run by documentation tests, and unusable
receipts.

A later review found seven more faults, each now fixed with a test that fails
without the fix. Three could give a wrong answer: files that a confirmation left
for the next version, a failing documentation test that hid those of later
packages, and examples that expect a panic. Section 1 was measured again after
that, and all answers are the same. `repair` is also stricter since: it accepts
nothing while a version noticed before has not run again. The acceptances in
section 3 were given before that rule.

No test fails for two rules: rebuilding every program before a unit test answers
(another rule covers the same case), and a version that changes the list of
tests.

## 5. Do agents write better tests with it?

No clear difference. Rules, faults and scorer were fixed before any run.

Eight changes of set 3 with a real gap. Other agents, who saw no tool output,
wrote 6 faults for each. All 48 pass the project's own tests, and each has a
test that proves it can be noticed. The same agent then had to strengthen the
tests with at most 5 new ones, twice per change, in three ways.

| | The change alone | With `ripr`'s output | With the cards |
| --- | --- | --- | --- |
| Faults caught, of 48 (mean of two runs) | **37** | 36.5 | 37.5 |
| Each run | 36, 38 | 37, 36 | 37, 38 |
| Changes ahead of / behind "alone" | | 1 / 1 | 1 / 1 |
| New tests per change | 3.7 | 3.6 | 3.4 |
| Output tokens per change | 5,300 | 5,500 | 5,200 |

- The mark for "cards help" was 5 more faults and more changes ahead than
  behind. They reach half a fault.
- **Asking for the tests is what works.** An agent told to strengthen the tests
  of a change catches 37 of 48 faults the project missed, for about 5,000 output
  tokens, with no tool. Many broke the code on purpose to check their own tests.
- Per change, mean faults caught of 6 (alone / `ripr` / cards): 5/5/5, 5/5/4.5,
  3.5/3.5/3.5, 6/5/6, 4/4/4, 5/5/5, 6/6/6, 2.5/3/3.5.
- The scorer catches 0 of 48 without new tests and 48 of 48 with the proof
  tests. No run opened the faults or another run, or changed product code.
- Limits: one model, eight changes that all had a gap, room for 11 more faults.
  It does not test whether a card helps to decide that a change needs no more
  tests, or helps a person who reviews it.

## 6. RIPR's own merged changes

| Change | What it does | Tests | Settled | Result |
| --- | --- | --- | --- | --- |
| #19436 | Queue admission and the qualification plan | 550 | 18 of 249; the 900 s budget ran out | 7 unnoticed changes, 29 lines no test runs |
| #19908 | Strips `merge-ready` after a refusal | 538 | 6 of 6 | all caught |
| #20978 | Coverage run limits | 568 | 3 of 4, the other is a comment | all caught |

On #19436 one unnoticed removal is a guard no test holds. Without
`paths.extend(delta.changes..)` in `qualification.rs`, a Rust change can be
planned as docs-only and skip the Rust jobs, and all 550 tests stay green. It
matters only when the base already contains the Rust change. The code on main is
right; no test held it. This pull request adds that test and one for the
"duplicate obligation" refusal. Each fails with its line broken and passes on
main's code. Four of the other six remove one half of a checkout check that is
made before and after the work, so the other half covers it. `ripr check` opened
the same change with a different line of that file, among 644 findings.

How far the budget reaches varies. A second run of #19436 settled 12 of the
249, 5 of them unnoticed, on a slower run: the unchanged tests took 267 s
against 194 s. All 12 answers matched the first run, and so did every answer on
the other two changes.

Cost is not small: a change here takes 7 minutes, and #19436 took 23 to 26 with most
of its versions untried. That suits an occasional check of queue and admission
code, not every edit. No saving in queue time has been measured.

## 7. Order of the five bets

Ranked by value seen to maintainers, accuracy, cost and adoption. No money
figures: there is no data for them.

| Order | Bet | What the evidence says |
| --- | --- | --- |
| 1 | **Truth instrument** (built here) | A model over 24 facts `ripr` already has separates tested lines from gaps no better than chance on Rust (AUC 0.54, [#21212](https://github.com/EffortlessMetrics/ripr-swarm/issues/21212#issuecomment-8114927331)). Running the wrong version does separate them. The semantic engine and the cards were judged against it. |
| 2 | **Agent verification and economics** | A plain "strengthen the tests of this change" catches 37 of 48 faults (section 5). In queue time: of 7,402 merge-queue runs from 14 to 26 December (Actions API), 21% passed and 70% were cancelled, and in 58 green runs the test programs were built twice, 22 and 23 minutes at the median. [#14500](https://github.com/EffortlessMetrics/ripr-swarm/issues/14500) and [#8194](https://github.com/EffortlessMetrics/ripr-swarm/issues/8194) own that. Runner minutes on a public repository are not a bill. |
| 3 | **Semantic exposure engine** | Most of the wrong claims left are gaps `ripr` reports on lines a test does notice. Open drafts #21806, #21808 and #21809 (head 316385a5) change no class on the 124 findings of section 1: they only recheck lines that read `exposed`, and none do. Against the commit they start from, all output is the same. Tracing the 11 misleading or undecided tested lines by hand points to one missing fact: a test reads back what a `&mut self` method wrote. By reading alone, it settles 8 of the 11 and hides none of the 13 real gaps; 11 of those gaps are in code nothing calls, so that is weak. Not built. |
| 4 | **One or two result cards** | Fewer wrong claims than the full report (section 3), but no gain for an agent that writes tests (section 5). Earlier, agents with `ripr` caught 61% of breaks against 64% without, and took 215 s against 124 s ([#21212](https://github.com/EffortlessMetrics/ripr-swarm/issues/21212#issuecomment-8067935548)). Worth it only if it helps to decide or to review; that is not measured. |
| 5 | **Precise test repair** | All 25 repairs from worthwhile cards were accepted, but the agent writes equally good tests without a card. |

Next for speed: one build for all versions of a change. It meets the rule that
no program is credited for a version it does not contain only if the program can
list the versions compiled into it. Next for coverage: `>=` to `>`, dropped
operands, and code that no test instantiates.
