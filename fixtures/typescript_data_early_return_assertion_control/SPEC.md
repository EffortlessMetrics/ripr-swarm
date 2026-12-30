# Fixture: typescript_data_early_return_assertion_control

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #17987.

## Given

An owner returns `qty * 5`; the change makes it `qty * 6`. The only test
binds `const total = price(2)`, returns early when `total === undefined`,
and then asserts `expect(total).toBe(10)`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding stays `exposed`: the guard is a condition on the test's own
data, which keeps the credit of the assertion after it (RIPR-SPEC-0243
rule 11, #8714). The run discloses the guard with
`typescript_conditional_assertion_credit`.

Separate executed evidence (vitest 5.1.2, node 22, recorded for #17987): the
test exits 0 before the change and exits 1 after it
(`expected 12 to be 10`).

```expected-classes
probe:src_m.ts:typescript_preview:9a48fb9a -> exposed
```

## Must Not

- Withhold an assertion because an early `return` on the test's own data
  precedes it.
- Name the guard with `typescript_conditional_assertion_withheld`.
- Infer a runtime mutation result from static evidence.
