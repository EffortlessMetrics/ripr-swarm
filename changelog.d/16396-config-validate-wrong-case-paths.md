<!-- section: Fixed -->
- `ripr config validate` now refuses an exact-path entry whose spelling
  differs in case from the real directory entries (which a case-insensitive
  filesystem would otherwise accept while analysis, which matches case-sensitively,
  ignores it), naming the key, the configured spelling and the real one. A
  wrong-case entry that is missing on a case-sensitive host also names the
  real spelling (#16396).
