<!-- section: Fixed -->
- A per-path diff driver's function-name pattern (a `diff=rust` attribute,
  or `diff.<driver>.xfuncname` in personal Git config) no longer changes
  `ripr check`'s `input_identity` or the `pr.diff` a CI packet records. The
  driver chooses the text Git prints after a hunk header's closing `@@`;
  ripr never read that text and now drops it from the patch it loads, so the
  recorded `pr.diff` hunk headers end at the closing `@@` (#14230).
