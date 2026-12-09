# Fixture: typescript_null_guard_object_argument

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #17978.

## Given

The changed line is the return inside `if (u === null)` of `label(u)`. The
only related test calls `label({ name: "bo" })` and asserts the exact value
`"bo"`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

One `reachable_unrevealed` finding: an object literal argument is never
`null`, so the only related call leaves `u === null` unmet and the changed line
never runs under the tests. The unentered-guard reader (#8569) compares an
object, array or function literal argument with `null`.

Separate executed evidence (not a ripr claim): vitest 5.1.2 on this tree
passes with `"anon"` and with `"nobody"`.

## Must Not

- Promote the exact assertion on `label({ name: "bo" })` into credit for the
  untaken arm.
- Infer a runtime mutation result from static evidence.
