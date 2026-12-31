# RIPR-SPEC-0243 addendum: a function handed to an imported suite

**Caller reach (#23476).** Rule 13 expands a suite factory that the test file
declares. A suite of another file (`import arrays from './suites/arrays'`,
`arrays(dset)`) is not read. When no test relates to the changed function, no
caller of it leads to a test, and a test file hands it, or its class, to an
imported suite, the finding reads `static_unknown` and names the test file and
the call. No test relates and nothing is credited.

A suite is an import from a file of test code that mentions `expect` or
`assert`, or from a barrel that re-exports such files, or, for a package, one
whose own name or local name says "suite". The function may stand anywhere in the arguments, also as a call
(`testDriver({ driver: driver(opts) })`), or in a variable built with it;
`typeof` and types do not count. Re-exports of the function are followed, and so
are the functions of its own module that use it.

## Implementation Mapping

- `crates/ripr/src/analysis/language/typescript/caller_reach/handed_suite.rs`:
  `suite_handed_the_owner`.
