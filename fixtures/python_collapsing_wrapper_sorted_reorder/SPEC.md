# Fixture: python_collapsing_wrapper_sorted_reorder

Spec: RIPR-SPEC-0238
Spec: RIPR-SPEC-0108

## Given

`f(n)` returns `[n, 1]`; the test asserts `sorted(f(2)) == [1, 2]` (#17968).

## When

The edit reorders the list to `[1, n]`. `sorted` collapses the order, so the test passes on both versions.

## Then

One `weakly_exposed` finding: the assertion compares an order-collapsing projection of the result, which the edit leaves unchanged.

## Must Not

Promote the owner to `exposed` on the strength of an `exact_value` oracle that cannot see the reorder.
