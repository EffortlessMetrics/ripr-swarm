# Fixture: python_one_element_collapse_reorder

Spec: RIPR-SPEC-0238
Spec: RIPR-SPEC-0108

## Given

One pytest test reads `sum(pairs(3, 5)[0])` and `len(pairs(3, 5)[0])` (#20425).

## When

The one element of the returned list changes from `(a, b)` to `(b, a)`. The sum and the length stay the same, so the test passes before and after the edit.

## Then

One `weakly_exposed` finding: rule 30 reads a builtin over the changed element as a coarse projection of that edit.

## Must Not

Credit the exact assertions with the reorder. Before #20425 the edit was reported as `exposed`.
