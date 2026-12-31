# RIPR-SPEC-0243 addendum: bit operators

**Running both versions (#22885).** The reader follows `&`, `|`, `^`, `~`, `<<`,
`>>` and `>>>` on numbers as the language defines them: each side becomes a
32-bit whole number (the fraction goes, `NaN` and the infinities give 0, what is
too large wraps around), only the last five bits of a distance count, and `>>>`
gives an unsigned result. A `bigint` on either side ends the reading.

## Implementation Mapping

- `crates/ripr/src/analysis/language/typescript/version_run/interpreter.rs`:
  `whole_32` and `of_bits`.
