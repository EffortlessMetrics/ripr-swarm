# RIPR-SPEC-0243 addendum: a call that tells the versions apart

**Running both versions (#22944).** When every tested call gives one value on both
versions, the finding loses its credit only if some call near a tested one tells
them apart. These calls are tried as well:

- an object with one more member, for each member name the owner reads, that
  holds a literal the code writes;
- for a parameter typed `any` or `unknown`, a tested object with one member
  replaced by such a literal, whatever its type.

`sort` runs step by step as V8 does it for fewer than 64 items, so a comparator
that contradicts itself (`a > b ? 1 : -1` for equal items) has a result too.

## Implementation Mapping

- `crates/ripr/src/analysis/language/typescript/version_run.rs`:
  `separating_call`, `inputs_near`.
- `crates/ripr/src/analysis/language/typescript/version_run/builtins.rs`:
  `sorted`.
