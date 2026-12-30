# Fixture: typescript_vitest_assigned_strictness_edit

Spec: RIPR-SPEC-0027

Additional contract: #22229.

## Given

The assigned value `value == null ? "none" : "some"` of `label(value)` becomes
`value === null ? "none" : "some"`. The one Vitest test calls `label(null)` and
`label("a")`, which both versions answer alike.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding is `weakly_exposed` and names the missing check
`value == undefined`, the one input that tells the versions apart.

## Must Not

- Read `exposed`: both versions pass the test.
- Offer `label(null)` or `label("a")` as the call that observes the change.
- Infer a runtime mutation result from static evidence.
