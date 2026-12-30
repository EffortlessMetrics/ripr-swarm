# RIPR-SPEC-0243 addendum: an assertion that passes on both versions

**Running both versions (#22932).** An equality hides the edit when it passes on
both versions, also when the two values differ or it runs on one of them alone:

- A condition around the assertion, or an `if (..) return;` before it, passes
  over the assertion when it does not hold. Such a condition counts as read when
  both versions read it. It does not when the other way through may fail the test
  (`throw`, an `else`, another statement beside the assertions), or when the file
  counts its assertions (`expect.assertions(1)`, `t.plan(2)`).
- `toEqual` sees neither the class of an object nor a member that holds
  `undefined`. `toStrictEqual` sees both. In a file that names Jasmine, `toEqual`
  is read like `toStrictEqual`.

## Implementation Mapping

- `crates/ripr/src/analysis/language/typescript/version_run.rs`: `both_pass`.
- `crates/ripr/src/analysis/language/typescript/version_run/test_scope.rs`:
  `Otherwise`.
