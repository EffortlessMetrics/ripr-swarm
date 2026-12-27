# Fixture: typescript_vitest_keyword_boundary_call

Spec: RIPR-SPEC-0087

Additional contract: #21888.

## Given

The clause `value === undefined` of `isPlain(value)` becomes `value === null`.
The one Vitest test calls `isPlain("a")` and `isPlain("c")`, which both versions
answer alike.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding is `weakly_exposed` and names the missing check `value == null`. No
repair packet is complete: the suggested shape is a call with a boundary input,
not one more check of `isPlain("a")`.

## Must Not

- Offer `isPlain("a")` as the call that observes the change.
- Infer a runtime mutation result from static evidence.
