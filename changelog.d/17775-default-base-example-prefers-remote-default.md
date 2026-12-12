<!-- section: Fixed -->
- When no default base resolves, `ripr check` now lists a remote's default
  branch (for example `upstream/main` in a clone whose remote is not called
  `origin`) and any `main`/`master` first, and uses it as the `--base`
  example, instead of whichever branch sorts first, such as
  `upstream/base` (#17775).
