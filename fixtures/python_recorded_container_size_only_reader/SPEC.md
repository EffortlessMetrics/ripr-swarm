# Fixture: python_recorded_container_size_only_reader

Spec: RIPR-SPEC-0238

## Given

A `Clock` whose `tick(n)` records into the private container `self._seen`
and returns an unrelated sum. `count()` reads only the container's size,
`len(self._seen)`, and `total()` reaches the size through `count()`. The
related test pins `tick`'s result and asserts `c.count() == 1`.

## When

The diff changes the recorded value from `append(n)` to `append(n + 1)`.
One value is recorded either way, so the size is 1 on both versions.

## Then

The changed `tick` has one finding that is not `exposed`: a size-only
observation passes on the old and the new code, so it cannot confirm the
recorded-value change (#16569). Executed Python confirms the
counterfactual: `count() == 1` and `total() == 2` hold for both
`append(n)` and `append(n + 1)`, while `_seen == [3]` holds only for the
new code.

## Must Not

Promote `tick` to `exposed` through the size-only `count` assertion.
RIPR-SPEC-0108 independently enforces the finding count and
`must_not_promote`, even if the generated goldens are re-blessed.
