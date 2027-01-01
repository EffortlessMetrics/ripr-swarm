# Fixture: python_approx_expected_scale_factor_credits

Spec: RIPR-SPEC-0238
Spec: RIPR-SPEC-0108

## Given

A test pins `band("1000000") == pytest.approx(3000000)` with pytest's default band, 3.0 wide (#19429).

## When

The owner's `int(text) * 2` becomes `int(text) * 3`. The literal moves by 1, inside the band, but it scales the whole returned product, so the result moves by 1,000,000 and the test fails on the old code.

## Then

One `exposed` finding. The changed literal is a factor of a returned pure product, so the expected-value band of #17881 does not apply and the bare `approx` keeps its exact-value reading (RIPR-SPEC-0238 rule 21).

## Must Not

Abstain on a bare `approx` comparison because a factor literal moves by less than the band of the pinned expected value. The band bounds a literal's own move, which is the result's move only for a term added to the result.
