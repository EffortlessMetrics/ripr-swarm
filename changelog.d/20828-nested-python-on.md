<!-- section: Fixed -->
- `ripr check` at the top of a Python monorepo whose packages all sit in
  subfolders (`libs/*/pyproject.toml`) reads those packages, and their tests,
  without a `ripr.toml`. It used to report no findings and ask for one.
  `ripr first-pr` accepts the same root (#20828).
