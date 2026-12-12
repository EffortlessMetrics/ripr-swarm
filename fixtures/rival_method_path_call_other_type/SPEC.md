# Fixture: rival_method_path_call_other_type

Spec: RIPR-SPEC-0114

Owner: analysis-fixtures

Issue: #18010

## Given

`P::unit` and `Q::unit` share a name. `top` calls `P::into_q(P { s: n }).unit()`:
the receiver text starts with `P::`, but `into_q` returns a `Q`, so the call
is `Q::unit`. The changed `P::unit` is never called by `top`, and the test
that runs `top` asserts a value that does not depend on it.

## When

`cargo xtask fixtures rival_method_path_call_other_type` runs the public diff analyzer.

## Then

The finding for the edit to `P::unit` is not `exposed`: a path call binds a
receiver to its first path segment's type only when the function is declared to
return `Self` or that type. Without a typed receiver the same-name rival
chain keeps its uniqueness stop and names where the helper chain stops.

## Must Not

- Read the edit to `P::unit` as `exposed` or link `top_is_three_times_n` to it.
- Use mutation-runtime outcome vocabulary.
