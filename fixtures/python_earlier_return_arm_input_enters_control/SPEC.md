# Fixture: python_earlier_return_arm_input_enters_control

Spec: RIPR-SPEC-0260
Spec: RIPR-SPEC-0108

## Given

The same `grade(score)` owner as `python_earlier_return_arm_takes_the_input`. The test asserts `grade(95) == "A"` and `grade(75) == "C"`.

## When

The `score >= 70` arm changes from `"C"` to `"D"`. The `grade(75)` assertion fails on the edit.

## Then

One `exposed` finding. `score = 75` fails the earlier exit and satisfies the guard, so an observed input runs the changed line under an exact-value assertion.

Expected class (checked against `expected/check.json` by `check-fixture-contracts`):

```expected-classes
probe:grading.py:python_preview:ce1a5910 -> exposed
```

## Must Not

Withhold credit because an earlier exit precedes the guard.
