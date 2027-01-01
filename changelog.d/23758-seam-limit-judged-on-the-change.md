<!-- section: Fixed -->
- The MCP repair tools no longer refuse every item in a repository past
  20,000 seams. The seam limit is judged on the seams the change can select
  from, so a small change in a large repository gets its real repair
  verdicts; a change that is itself past the limit still refuses, and the
  refusal names narrowing the change as the first step. An MCP refresh no
  longer counts every seam in the repository. `ripr repair` resolves its
  start menu and a named item (a `gap:rust:` id, a `probe:` id or a seam id)
  the same way, but the CLI attempt that follows still reads an inventory
  capped at the seam limit (#23777), so in a repository past the limit the
  MCP tools offer the repair packet and no CLI start, and `ripr repair`
  refuses the start before writing an attempt and names the budget to widen
  (#23758).
