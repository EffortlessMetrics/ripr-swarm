# Fixture: typescript_one_line_comparison_boundary_input_exposed

Spec: RIPR-SPEC-0108

Additional contract: #17361; #17412 (real-repo honesty pairs, 2026-12-08).

## Given

A one-line TypeScript function `export function f(a: number): boolean { return
a > 1; }` changes to `a >= 1`. The Vitest test asserts
`expect(f(1)).toBe(true)`. The input `1` is the boundary, where old and new
return different values.

## When

Analyze the committed change in `diff.patch`.

## Then

The finding is `exposed`. The test calls the owner at the changed boundary
with an exact-value oracle. Since #17433 (the fix for #17361) the one-line
comparison is a `predicate` probe; this boundary-input control stays exposed.

The honesty corpus holds this as a `must_stay_exposed` control. Its paired
fixture `typescript_multi_line_comparison_agreeing_input_weak` is the other
half of the case.

## Must Not

- Refuse credit for an exact assertion made at the changed boundary.
- Infer a runtime mutation result from static evidence.
