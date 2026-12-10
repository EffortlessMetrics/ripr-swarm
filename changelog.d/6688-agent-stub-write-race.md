<!-- section: Fixed -->
- On Unix, `ripr agent stub --write` opens the stub's directory once inside
  `--root` and reads, stages and renames through that handle without following
  links, so a directory swapped for a link after the containment check can no
  longer redirect the stub outside the workspace (#6688). A link at the stub
  file itself is refused rather than read through. Windows keeps the
  path-based check.
