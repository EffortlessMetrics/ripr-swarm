# RIPR-SPEC-0243 addendum: an edit of a comment alone

**Findings (#22971).** An edit that touches only the block comments of a line
gives no finding, wherever the comment stands: `return n; /* a */` to
`return n;`, or `return n /* a */ * 2;` to `return n /* b */ * 2;`. Comment
positions come from the parser, so text that only looks like a comment is code.
All other text must be equal character for character; the blanks that touch a
comment may differ. A version that does not parse gets no such exemption.

## Implementation Mapping

- `crates/ripr/src/analysis/language/typescript/comment_whitespace_only/block_comments.rs`:
  `comment_only_lines`.
