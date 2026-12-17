<!-- section: Changed -->
- `ripr check` no longer prints `Terms: rerun with --legend` on a run that
  already prints the `Evidence terms:` legend (the first run in a build tree,
  and `--legend` itself). Later runs, which omit the legend, keep the one
  pointer line (#17342).
