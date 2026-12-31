# RIPR-SPEC-0243 addendum: tests a file registers through a function of its own

**Caller reach (#23626).** The walk back from a changed function to a test that
uses its callers (#21293) also ends at a test file whose tests stand in the
callback of a function of that file, as negotiator's
`whenAccept("*", function () { it(..) })`. That function must call `describe`,
`suite` or `context` and run what it is given, or hand it to the suite. A test
of such a file counts under the rules for any other test; a file that mentions
a mock does not count, because its mocks are not read here. A call of the
changed function itself in such a test counts too, because the related-test
graph does not read it. The reading gives
no credit and relates no test. It turns "no test path" into "cannot tell" and
names the file.

Functions of a module are known before its first statement, as when the code
runs: `module.exports = f; module.exports.f = f;` may stand above `function f`.

## Implementation Mapping

- `crates/ripr/src/analysis/language/typescript/caller_reach/wrapped_tests.rs`,
  `registers_through_a_wrapper`.
- `crates/ripr/src/analysis/language/typescript/caller_reach.rs`,
  `CallerReachIndex::wraps` and `module_names`.
