# Fixture: python_approx_default_band_rejects

Spec: RIPR-SPEC-0238
Spec: RIPR-SPEC-0108

## Given

The same parametrized test as `python_approx_default_band_absorbs`: `rounding_by_fmt(fmt, value) == pytest.approx(expected)` with pytest's default band (#17641).

## When

The float branch adds `0.5` to its result, far outside the default band. The `%.2f` row fails on the edit.

## Then

One `exposed` finding. The edit is not a literal nudge the default band could absorb, so the bare `approx` keeps its exact-value reading (RIPR-SPEC-0238 rule 12, example 7).

## Must Not

Abstain on, or downgrade, a bare `approx` comparison whenever the changed line holds a number. This control bounds the #17641 abstention to sub-tolerance literal edits.
