<!-- section: Changed -->
- `ripr mcp` reuses Rust parse results across the diff check, the full seam
  inventory and later refreshes in the same session. The check and inventory
  keep their distinct scopes and still verify current source bytes (#21685).
