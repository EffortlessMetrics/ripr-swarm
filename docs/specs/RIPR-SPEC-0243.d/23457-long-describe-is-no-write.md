# RIPR-SPEC-0243 addendum: a long call is no prototype write by itself

**Related tests (#23457).** A test file that writes a class prototype in a form
that names no member may have replaced any method, so its tests reach none. A
call whose end is out of reach of the scan (8 KB) is such a write, unless its
first argument is a string, a function, or a dotted name that is neither a
prototype nor an alias of one, and no prototype or alias stands between it and
the call's first function: `describe('store', () => { .. })`,
`beforeEach(async () => { .. })`. Comments are blanked before the scan, so an
apostrophe in a comment opens no string and a parenthesis there is no call. The
calls inside a long block are read one by one, as before.

## Implementation Mapping

- `crates/ripr/src/analysis/language/typescript/prototype_write_guard.rs`:
  `long_call_takes_no_prototype`.
- `crates/ripr/src/analysis/language/typescript/tests_extract.rs`:
  `without_comments`.
