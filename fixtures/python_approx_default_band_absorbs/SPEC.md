# Fixture: python_approx_default_band_absorbs

Spec: RIPR-SPEC-0238
Spec: RIPR-SPEC-0108

## Given

A parametrized pytest test compares `rounding_by_fmt(fmt, value)` with a bare `pytest.approx(expected)`. With no `rel` or `abs`, pytest uses its default band: `rel=1e-6`, `abs=1e-12`. The shape comes from humanize's `rounding_by_fmt` (real-repo sweep, #17641).

## When

The float branch adds `1e-9` to its result. Every row's result moves by `1e-9`, inside the default band, so the test passes before and after the edit.

## Then

One `static_unknown` finding with `unsupported_syntax` naming the `approx` band. The owner's body is outside the bounded band evaluation, and the edit only nudges a numeric literal by a margin the default band could absorb.

## Must Not

Read the bare `approx(expected)` as an exact-value pin and report the edit as `exposed`. Before #17641 it did, while the test passes on the edit.
