# Fixture: invisible_change_tuple_agreeing_component

Spec: RIPR-SPEC-0197

## Given

`pair` returned `(a, a > 0)` and the diff changes the second component to
`a >= 0`. The only related test asserts `pair(5) == (5, true)`.

## When

The exact diff is analyzed.

## Then

The return-value finding is not `exposed`: `pair(5)` is `(5, true)` on both
versions, so the whole-tuple assertion cannot notice the change. The tuple
tail is folded one component at a time (#15272). The tuple-tail predicate is
`weakly_exposed`, not `propagation_unknown`: static flow credits the comparison
as reaching the returned tuple even though the only test uses an agreeing input
(#16006 item 1).

## Must Not

- Promote the change to `exposed` from an exact tuple assertion at an input
  where both versions build the same tuple.
