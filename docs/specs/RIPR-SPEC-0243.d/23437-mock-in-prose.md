# RIPR-SPEC-0243 addendum: words of a mocking API in prose

**Rule 5, replaced members (#23437).** A test file that names `mock`, `mocked`,
`spyOn`, `doMock` or `stubGlobal` without calling it may hold an alias of the
API, so ripr counts every member as replaced. A mention in a comment is no
alias, and neither is one in a string that holds a space (a test title).

A mention in code still counts (`const spy = vi.spyOn`), and so does a string
that is the bare word (`vi['mock']`), a package name (`'simple-mock'`) or a
relative path (`'./mock'`): that file can hold the helper that replaces the
member.

## Implementation Mapping

- `crates/ripr/src/analysis/language/typescript/prose_mention.rs`, `is_prose`,
  decides.
- `crates/ripr/src/analysis/language/typescript/tests_extract.rs`,
  `member_replacement_names_scan`, asks it.
