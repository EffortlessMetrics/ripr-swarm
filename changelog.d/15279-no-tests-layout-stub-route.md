<!-- section: Fixed -->
- `ripr repair <id>` on a package with no `tests/` directory and no inline
  test module names the `ripr agent stub` command that writes a fill-in test
  for the changed code. It used to stop at "package has no established tests/
  layout" and point to `ripr pilot`, which lists no repair for that package
  either (#15279).
