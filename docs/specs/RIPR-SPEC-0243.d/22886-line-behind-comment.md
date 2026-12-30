# RIPR-SPEC-0243 addendum: a changed line behind a block comment

**Findings (#22886).** A changed line that holds a comment alone gives no
finding. One that starts with block comments and goes on with code is judged as
the code: `/* heavy */ if (weight > 11) return 5;` gives the finding of the
comparison.

An edit that touches only the comments of a line gives no finding, wherever the
comment stands: `/* a */ return n;` to `/* b */ return n;`, or
`return n; /* a */` to `return n;`. Comment positions come from the parser, all
other text must be equal character for character, and a version that does not
parse gets no such exemption.

## Implementation Mapping

- `crates/ripr/src/analysis/language/typescript/probe_shape.rs`:
  `should_ignore_typescript_changed_line`.
- `crates/ripr/src/analysis/language/typescript/comment_whitespace_only/block_comments.rs`:
  `comment_only_lines`.
