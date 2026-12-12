# Fixture: python_earlier_return_arm_takes_the_input

Spec: RIPR-SPEC-0260
Spec: RIPR-SPEC-0108

## Given

`grade(score)` returns `"A"` under `if score >= 90:`, then `"C"` under `if score >= 70:`, then `"F"`. The test asserts `grade(95) == "A"` and `grade(10) == "F"` (Python idiom sweep, #17848).

## When

The `score >= 70` arm changes from `"C"` to `"D"`. The test passes before and after the edit.

## Then

One `weakly_exposed` finding. `score = 95` satisfies `score >= 70` but leaves at the earlier `if score >= 90: return "A"`, and `score = 10` fails the guard, so no observed input runs the changed line. The missing input is `not (score >= 90) and score >= 70`.

Expected class (checked against `expected/check.json` by `check-fixture-contracts`):

```expected-classes
probe:grading.py:python_preview:ce1a5910 -> weakly_exposed
```

## Must Not

Report the edit as `exposed`. Before #17848 the guarded-arm gate read early exits only at the changed line's own level, so the exit beside the enclosing guard was not seen and `score = 95` counted as entering the arm.
