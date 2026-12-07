<!-- section: Fixed -->
- A Rust checkout with CRLF line endings (Windows `core.autocrlf`) now reads the
  same as its LF checkout: multi-line oracle text no longer carries `\r`, and a
  test that passes identically on both sides of the change is no longer
  credited as `exposed` there (#14230).
- `repo-seams` JSON and Markdown print the seam file with `/` separators on
  every platform (#14230).
