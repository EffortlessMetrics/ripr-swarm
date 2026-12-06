<!-- section: Fixed -->
- TypeScript and Python checkouts with CRLF line endings now read the same as
  their LF checkout: a TypeScript change under a guard no test enters reads
  `reachable_unrevealed` instead of `infection_unknown`, and Python oracle text
  no longer carries `\r` (#14230).
- In a CRLF (or BOM) Rust checkout, `check` again offers the `ripr agent stub`
  command for field-construction findings, and `ripr agent stub --write`
  inserts the stub at the right place with CRLF line endings (#14230).
