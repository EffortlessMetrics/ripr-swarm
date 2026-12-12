<!-- section: Fixed -->
- `ripr check` now says when a `--path`, positional PATH or `--exclude`
  pattern misses a changed file only by letter case (`SRC/EVAL.RS` for
  `src/eval.rs`, as Windows and macOS shells allow): the "matched nothing"
  refusal names the file that was meant, and an `--exclude` that removed
  nothing for that reason prints a warning instead of passing silently.
  Matching itself stays exact, as Git pathspecs are (#17936).
- A positional PATH (`ripr check <path>`) may be an absolute path under the
  root, or an existing path relative to the current directory when run from
  a subdirectory, as `explain` selectors already could. A path outside the
  root is refused with the route to fix it (#17936).
