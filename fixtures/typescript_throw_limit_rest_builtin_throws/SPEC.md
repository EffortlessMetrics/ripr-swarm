# Fixture: typescript_throw_limit_rest_builtin_throws

Spec: RIPR-SPEC-0097

Additional contract: RIPR-SPEC-0108; #23390.

## Given

A limit that throws `RangeError("Invalid size")` changes from `n > 10` to
`n >= 10`. The code after the guard is `return new Array(9 - n)`, and the only
test calls `reserve(10)` and checks `toThrow("Invalid")`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

One `weakly_exposed` finding. Before the change `new Array(-1)` throws
`RangeError("Invalid array length")`, which the check accepts as well.

```expected-classes
probe:src_m.ts:typescript_preview:8b48ce38 -> weakly_exposed
```

## Must Not

- Read the check as `exposed`.
- Infer a runtime mutation result from static evidence.
