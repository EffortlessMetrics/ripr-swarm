# RIPR-SPEC-0243 addendum: runners that hand each test its checks

**Caller reach (#23405).** The walk back from a changed function to a test that
uses its callers (#21293) stops at test files that assert something. A file that
loads `tap`, `tape`, `ava` or `zora` is one of them, also where ripr reads none
of its checks as an assertion: `t.is(..)`, `({ same }) => same(..)`. The test
itself must take what the runner hands it; `test("a", () => { run(); })` names
no caller. The reading gives no credit. It turns "no test path" into "cannot
tell" and names the file.

## Implementation Mapping

- `crates/ripr/src/analysis/language/typescript/caller_reach.rs`,
  `CallerReachIndex::hands_checks`.
