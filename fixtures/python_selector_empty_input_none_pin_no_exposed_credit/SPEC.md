# Fixture: python_selector_empty_input_none_pin_no_exposed_credit

Spec: RIPR-SPEC-0028

## Given

`largest` changes its selection comparison from `x > best` to `x >= best`.
The test asserts `largest([1, 5, 3]) == 5` and `largest([]) is None`. Equal
integers are indistinguishable, and the empty input never enters the loop, so
both assertions pass with both comparisons.

## When

`cargo xtask fixtures python_selector_empty_input_none_pin_no_exposed_credit`

## Then

The finding is `infection_unknown`, not `exposed`: the `is None` check on the
empty input does not observe the changed comparison. This is the #12954
false-exposed correction for the common empty-input assertion.

## Must Not

Promote the finding to `exposed` because of the empty-input `None` check.
The RIPR-SPEC-0108 honesty corpus independently forbids promotion.
