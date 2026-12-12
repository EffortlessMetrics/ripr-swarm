# Fixture: typescript_equal_matcher_on_other_field_control

Spec: RIPR-SPEC-0250

Additional contract: RIPR-SPEC-0108; #17983.

## Given

An exported `build(name, age)` returns one object literal with the fields
`name`, `adult` and `level`; the change rewrites `level: age * 2` as
`level: age * 3`. The only test asserts
`expect(build("bo", 40)).toEqual({ name: expect.any(String), adult: true, level: 80 })`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding is `exposed`: the asymmetric matcher sits on `name`, and the
expected literal writes the changed field `level` as the scalar literal
`80`, so the assertion pins it as `toMatchObject({ level: 80 })` would
(RIPR-SPEC-0250 rule 1, amended for #17983).

Separate executed evidence, recorded when the fixture was added (vitest
3.2.4, node 22): the test exits 0 before the change and exits 1 after it.

```expected-classes
probe:src_m.ts:typescript_preview:0b2fd2fd -> exposed
```

## Must Not

- Withdraw the credit of a field the expected literal pins with a scalar
  literal because another field holds an asymmetric matcher.
- Infer a runtime mutation result from static evidence.
