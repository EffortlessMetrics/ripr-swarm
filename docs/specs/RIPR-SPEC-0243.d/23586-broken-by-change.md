# RIPR-SPEC-0243 addendum: an equality that holds on the old version alone

**Extends "Running both versions" (#22921) to tests that the change breaks
(#23586).** The finding is also `exposed` when one strong equality of a related
test holds on the old version in every row it runs under and fails on the
changed one in at least one. A test that is older than the change notices it in
this way.

Every condition of #22921 stays: the edit replaces one line, the test is sure
to run the assertion, both values are plain data, and nothing replaces a
module, a method or a built-in. An equality that fails on both versions grants
nothing, because its test is not read right or was broken before.

A test file whose setup may change what the test does grants nothing, on
either version: a hook that is handed something, a matcher registered under the
name of an equality or under a name ripr can't read, `expect` given to another
name, a use of `process` that may end the run, or a project file loaded for
what it does (`import "./setup"`). Nor does a test that may skip itself: one
that calls `skip()` or hands its context to other code.

## Implementation Mapping

- `crates/ripr/src/analysis/language/typescript/version_run.rs`: `notices`.
- `crates/ripr/src/analysis/language/typescript/version_run/unread_setup.rs`:
  `leaves_the_run_unread`.
