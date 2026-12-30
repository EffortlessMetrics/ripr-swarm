# RIPR-SPEC-0243 addendum: a changed line behind a block comment

**Findings (#22886).** A changed line that holds a comment alone gives no
finding. One that starts with block comments and goes on with code is judged as
the code: `/* heavy */ if (weight > 11) return 5;` gives the finding of the
comparison.

## Implementation Mapping

- `crates/ripr/src/analysis/language/typescript/probe_shape.rs`:
  `should_ignore_typescript_changed_line`.
