# Fixture: rival_method_trait_method_by_value

Spec: RIPR-SPEC-0114

Owner: analysis-fixtures

Issue: #18010

## Given

`P` and `Q` each have an inherent `go(&self)` that calls their own `unit`. The
trait `Go` declares `fn go(self)` with a body and is implemented for `P`. `top`
imports `Go` and calls `P { s: n }.go()`. Rust tries the methods that take the
receiver by value first, so the call runs `Go::go` and not `P::go`. The changed
`P::unit` never runs, and the test asserts a value that does not depend on it.

## When

`cargo xtask fixtures rival_method_trait_method_by_value` runs the public diff analyzer.

## Then

The finding for the edit to `P::unit` is not `exposed`: when a trait of the
workspace declares a method of the name, the same-name rival chain does not
bind the call to the inherent method. It keeps its uniqueness stop and names
where the helper chain stops.

## Must Not

- Read the edit to `P::unit` as `exposed` or link `top_is_seventy_seven` to it.
- Use mutation-runtime outcome vocabulary.
