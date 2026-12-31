# Fixture: typescript_throw_limit_rest_plain_code

Spec: RIPR-SPEC-0097

Additional contract: RIPR-SPEC-0108; #23391.

## Given

A limit that throws changes from `n > 10` to `n >= 10`. The code after the
guard is `return [...new Array(n)].map((_, i) => i)`, and the only test calls
`reserve(10)` and checks `toThrow()`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

One `exposed` finding. Before the change the code after the guard returns for
10, so the test fails there and passes after the change.

```expected-classes
probe:src_m.ts:typescript_preview:98bd0c0e -> exposed
```

## Must Not

- Report the check as missing.
- Infer a runtime mutation result from static evidence.
