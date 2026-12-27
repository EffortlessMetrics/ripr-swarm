# Fixture: rival_method_generic_param_named_like_type

Spec: RIPR-SPEC-0114

Owner: analysis-fixtures

Issue: #18010

## Given

`P::unit` and `Q::unit` share a name. `top<P: Maker>` calls `P::make(n).unit()`,
but its `P` is the generic parameter, not `struct P`: the test passes a `Q`, so
the call is `Q::make(n).unit()`. The changed `P::unit` is never called by
`top`, and the test that runs `top` asserts a value that does not depend on it.

## When

`cargo xtask fixtures rival_method_generic_param_named_like_type` runs the public diff analyzer.

## Then

The finding for the edit to `P::unit` is not `exposed`: a receiver is not typed
by a name that a generic parameter in scope may shadow, so the same-name rival
chain keeps its uniqueness stop and names where the helper chain stops.

## Must Not

- Read the edit to `P::unit` as `exposed` or link `top_is_three_times_n` to it.
- Use mutation-runtime outcome vocabulary.
