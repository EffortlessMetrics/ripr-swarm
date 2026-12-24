# Fixture: python_loop_selector_imported_inf_no_exposed_credit

Spec: RIPR-SPEC-0028

## Given

`largest` seeds `best = -inf` from `from math import inf` and changes its
selection comparison from `x > best` to `x >= best`. The only test asserts
`largest([1, 5, 3]) == 5`; equal integers are indistinguishable, so the
assertion passes with both comparisons.

## When

`cargo xtask fixtures python_loop_selector_imported_inf_no_exposed_credit`

## Then

The finding is `infection_unknown`, not `exposed`: the imported-infinity seed
takes the first element under either operator, so static evidence does not
place a discriminating input at the changed equality boundary. This is the
#12954 residual for the `from math import inf` spelling.

## Must Not

Promote the finding to `exposed` from an integer value pin alone. The
RIPR-SPEC-0108 honesty corpus independently forbids promotion.
