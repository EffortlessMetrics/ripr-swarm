# Fixture: python_param_skip_row_other_row_enters_control

Spec: RIPR-SPEC-0028
Spec: RIPR-SPEC-0260
Spec: RIPR-SPEC-0108

## Given

The same `grade(score)` owner as `python_param_skip_row_not_an_observed_input`. Here the skipped row is `pytest.param(10, "F", marks=pytest.mark.skip(reason="later"))` and the row that runs is `(75, "C")`.

## When

The guarded return changes from `"C"` to `"D"`. The `score = 75` case fails on the edit.

## Then

One `exposed` finding. Leaving a skipped row out does not hide the rows that run: `score = 75` enters the guard and the exact-value assertion compares the changed return.

Expected class (checked against `expected/check.json` by `check-fixture-contracts`):

```expected-classes
probe:grading.py:python_preview:ce1a5910 -> exposed
```

## Must Not

Withhold credit because one row of the table carries `marks=`.
