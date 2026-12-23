# Fixture: python_approx_expected_scale_absorbs

Spec: RIPR-SPEC-0238
Spec: RIPR-SPEC-0108

## Given

A pytest test compares `band("1")` with a bare `pytest.approx(1000001)`. With no `rel` or `abs`, pytest's default band around that expected value is `1e-6 * 1000001`, a little over 1. The owner's `int(text)` is outside the bounded band evaluation (over-credit audit, #17881 item 2).

## When

The owner's `+ 1` becomes `+ 2`. The result moves by 1, inside the default band, so the test passes before and after the edit.

## Then

One `static_unknown` finding with `unsupported_syntax` naming the `approx` band. The replaced literal moves by no more than the default band of the pinned expected value, and the edit's effect on the result is not evaluated.

## Must Not

Read the bare `approx(1000001)` as an exact-value pin and report the edit as `exposed`. Before #17881 it did, because the literal's own change (1 to 2) is large, while the test passes on the edit.
