# RIPR-SPEC-0243 addendum: an equality that holds on the changed version alone

**Running both versions (#22921).** When the text rules leave a finding without
credit, both versions of the owner run on the inputs its related tests write.
The finding is `exposed` when one strong equality of such a test (`toBe`,
`toEqual`, `toStrictEqual`, `strictEqual`, `deepStrictEqual`) holds on the
changed version in every row it runs under and fails on the old one in at least
one. This asks for all of the following:

- the edit replaces one line and nothing else;
- the test is sure to run the assertion: it stands in a plain test, with no
  `try`, loop with an exit, unread condition or unknown callback around or
  before it;
- both values are plain data: no function, class instance, promise or hole;
- the test file replaces no module, method, clock or built-in, and registers no
  matcher;
- no file without tests of its own (a setup file, a helper, a module the owner
  loads) replaces a built-in, as `Math.floor = ..` or
  `Object.assign(Array.prototype, ..)` do.

Rules that ask for an input on which the edit shows step aside for such a test.

A negated matcher, `.resolves` and weaker matchers grant nothing here.

## Implementation Mapping

- `crates/ripr/src/analysis/language/typescript/classifier/unseen_change.rs`:
  `ts_test_that_notices`.
- `crates/ripr/src/analysis/language/typescript/version_run.rs`:
  `assertion_that_notices`.
- `crates/ripr/src/analysis/language/typescript/replaced_builtins.rs`:
  `may_replace_a_builtin`.
