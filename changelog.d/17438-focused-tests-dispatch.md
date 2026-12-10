<!-- section: Internal / CI -->
- A manual `Focused Tests` workflow runs chosen workspace packages and a
  nextest filterset on a GitHub-hosted runner, so sessions whose containers
  cannot build the `ripr` lib test can run it before enqueue instead of the
  merge queue being the first place it runs (#17438).
