<!-- section: Fixed -->
- `ripr check` no longer stalls or runs out of memory on Rust or TypeScript
  files with very deep nesting, long comment blocks, or an unclosed `if`
  block that runs to the end of the file (#11738).
