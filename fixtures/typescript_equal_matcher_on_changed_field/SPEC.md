# Fixture: typescript_equal_matcher_on_changed_field

Spec: RIPR-SPEC-0250

Additional contract: RIPR-SPEC-0108; #17983.

## Given

An exported `build(name, age)` returns one object literal with the fields
`name`, `adult` and `level`; the change rewrites `level: age * 2` as
`level: age * 3`. The only test asserts
`expect(build("bo", 40)).toEqual({ name: "bo", adult: true, level: expect.any(Number) })`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding is `weakly_exposed` and the test's oracle reads
`relational_check` / weak (RIPR-SPEC-0250 rule 1, amended for #17983): the
expected literal holds an asymmetric matcher, so the matcher pins only the
keys it writes as scalar literals (`name`, `adult`), and the changed field
`level` is not one of them.

Separate executed evidence, recorded when the fixture was added (vitest
3.2.4, node 22): the test exits 0 before the change and exits 0 after it.

The honesty corpus independently rejects promotion to `exposed`, even if
the golden report is regenerated.

```expected-classes
probe:src_m.ts:typescript_preview:0b2fd2fd -> weakly_exposed
```

## Must Not

- Read `toEqual` as an exact value check of a field its expected literal
  gives to an asymmetric matcher.
- Infer a runtime mutation result from static evidence.
