# Julia preview calibration

How `ripr`'s Julia verdicts compare with what the tests did when the same line
was really edited. Every edit is one operator or constant in package source.
Julia 1.12.2 ran each package's own tests on it. `ripr` read the same edit
without running anything. `calibration.tsv` has one row per edit.

## Result

**It has not named a gap that was not there. On packages it was not tuned on, it
named none at all, and answered `unknown` for more than nine edits in ten.**

| Set | Edits | Tests stayed green | Gap named | of those, tests green | Exposed | of those, tests failed | No test path | Unknown |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Tuning: NaNMath, StatsBase, IterTools, Combinatorics | 679 | 144 | 28 | 28 | 108 | 105 | 0 | 543 (80%) |
| Blind 1: IntervalSets, DualNumbers, QuadGK, LogExpFunctions | 228 | 79 | 0 | 0 | 10 | 9 | 0 | 218 (96%) |
| Blind 2: ColorTypes, Measures, SplitApplyCombine, StructTypes | 84 | 46 | 0 | 0 | 1 | 1 | 7 | 76 (90%) |

"Gap named" is `weakly_exposed`. All 28 are in one package, Combinatorics: plain
functions of integers, tested with literal arguments. That is the code this
slice reads well. On the other eleven packages it named no gap.

An `unknown` on a comparison can still carry a suggested call that reaches the
equal case. That happened for 19 boundary edits, in NaNMath, LogExpFunctions and
Combinatorics, and 18 of them left the tests green.

Comparison boundaries are the weakest spot in all three sets: 45 of 81, 55 of 92
and 27 of 37 boundary edits left the tests green.

## What the blind sets changed

The table shows the current analyzer. The blind sets were scored first with a
frozen version, and that first score is the fair one:

- **Blind 1, first score:** no gap named, 9 exposed (all correct), 6
  `no_static_path`, of which 4 were wrong. The tests called those methods as an
  operator (`a ± b`), which `ripr` did not count as a call. Fixed: operators are
  calls.
- **Blind 2, first score:** no gap named, 1 exposed (correct), 9
  `no_static_path`, of which 2 were wrong. Both were methods called through a
  type, `(::Type{C})(x)`. Fixed: such methods are `unknown`.

After those fixes neither set is blind any more. Measure the next change on
packages not listed here.

## Limits

- An edit that leaves tests green is not always a missing test. Some edits change
  nothing, and those were not removed.
- The rates are not natural rates. Boundary edits were oversampled in the blind
  sets.
- Tests ran in a warm process with the edited method redefined. 48 edits were
  repeated as real file edits in fresh processes, and all agreed.
- Slow or environment-specific test files were left out: Aqua, JET and plotting
  tests, and for StatsBase and Combinatorics everything outside eight source
  files. Primes, Roots, Distances and FixedPointNumbers were dropped because
  their suites were too slow or failed before any edit.
- Two of the 681 tuning runs are not in the table: they hung, and their exact
  edit was not recorded.
