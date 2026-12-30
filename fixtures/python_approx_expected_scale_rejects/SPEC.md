# Fixture: python_approx_expected_scale_rejects

Spec: RIPR-SPEC-0238
Spec: RIPR-SPEC-0108

## Given

The same test as `python_approx_expected_scale_absorbs`: `band("1") == pytest.approx(1000001)` with pytest's default band, a little over 1 (#17881 item 2).

## When

The owner's `+ 1` becomes `+ 9`. The result moves by 8, outside the default band, and the test fails on the edit.

## Then

One `exposed` finding. The replaced literal moves by more than the band of the pinned expected value, so the bare `approx` keeps its exact-value reading (RIPR-SPEC-0238 rule 12).

## Must Not

Abstain on a bare `approx` comparison whenever the expected value is large. This control bounds the #17881 abstention to literal moves the band of the expected value could absorb.
