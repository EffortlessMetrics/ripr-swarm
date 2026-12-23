<!-- section: Fixed -->
- Python checkouts with CRLF line endings now read the same as their LF
  checkout, so Python oracle text no longer carries `\r`. The TypeScript reads
  that #18071 left on raw bytes (configuration files and a few classifier
  re-reads) now read CRLF and a byte-order mark the same way (#14230).
- In a CRLF (or BOM) Rust checkout, `check` again offers the `ripr agent stub`
  command for field-construction findings, and `ripr agent stub --write`
  inserts the stub at the right place with CRLF line endings (#14230).
