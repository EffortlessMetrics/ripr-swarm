# Fixture: python_param_skip_row_not_an_observed_input

Spec: RIPR-SPEC-0028
Spec: RIPR-SPEC-0260
Spec: RIPR-SPEC-0108

## Given

`grade(score)` returns `"C"` inside `if score >= 70:` and `"F"` after it. The only test is parametrized over two rows: `pytest.param(75, "C", marks=pytest.mark.skip(reason="later"))` and `(10, "F")`. pytest reports the first case skipped, so the body runs only with `score = 10` (real-repo idiom sweep, #17845).

## When

The guarded return changes from `"C"` to `"D"`. The test run is `1 passed, 1 skipped` before and after the edit.

## Then

One `weakly_exposed` finding. The skipped row is left out of the recorded cases, the remaining row `score = 10` leaves the guard untaken, and the finding names `score >= 70` as the missing input.

Expected class (checked against `expected/check.json` by `check-fixture-contracts`):

```expected-classes
probe:grading.py:python_preview:ce1a5910 -> weakly_exposed
```

## Must Not

Report the edit as `exposed`. Before #17845 the `marks=` keyword made the whole table unread, the guarded-arm gate had no rows and kept the exact-value oracle's verdict, while every test passes.
