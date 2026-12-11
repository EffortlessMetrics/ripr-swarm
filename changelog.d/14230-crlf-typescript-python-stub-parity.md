<!-- section: Fixed -->
- Python checkouts with CRLF line endings now read the same as their LF
  checkout, so Python oracle text no longer carries `\r`. The TypeScript CRLF
  fold from #18071 now also covers capped committed and working-tree reads,
  through one shared reading for both languages (#14230).
- In a CRLF (or BOM) Rust checkout, `check` again offers the `ripr agent stub`
  command for field-construction findings, and `ripr agent stub --write`
  inserts the stub at the right place with CRLF line endings (#14230).
