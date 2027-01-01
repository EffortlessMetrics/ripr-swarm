<!-- section: Fixed -->
- `ripr repair` (with a Rust production diff, or for a `gap:rust:` item) and
  the MCP repair tools no longer refuse every item in a repository past
  20,000 seams. The seam limit is judged on the seams the change or the
  named item can select from, so a small change in a large repository gets
  its real repair verdicts; a change that is itself past the limit still
  refuses, and the refusal names narrowing the change as the first step. An
  MCP refresh no longer counts every seam in the repository (#23758).
