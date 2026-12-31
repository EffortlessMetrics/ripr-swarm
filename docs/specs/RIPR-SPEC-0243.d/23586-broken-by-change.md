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

## Implementation Mapping

- `crates/ripr/src/analysis/language/typescript/version_run.rs`: `notices`.
