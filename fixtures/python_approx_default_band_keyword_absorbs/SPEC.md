# Fixture: python_approx_default_band_keyword_absorbs

Spec: RIPR-SPEC-0238
Spec: RIPR-SPEC-0108

## Given

The same test as `python_approx_default_band_absorbs`, except that `expected` is passed by keyword: `pytest.approx(expected=expected)`. That spelling leaves `rel` and `abs` unset, so pytest's default band (`rel=1e-6`, `abs=1e-12`) applies exactly as for the positional form.

## When

The float branch adds `1e-9` to its result. Every row's result moves by `1e-9`, inside the default band, so the test passes before and after the edit.

## Then

One `static_unknown` finding with `unsupported_syntax` naming the `approx` band, the same verdict as the positional spelling.

## Must Not

Treat `expected=` as a tolerance keyword, read the call as an exact-value pin, and report the edit as `exposed` (review finding on #17684).
