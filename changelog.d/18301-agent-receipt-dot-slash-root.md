<!-- section: Fixed -->
- `ripr agent receipt --root ./` (and `.\` on Windows) no longer records an
  empty `provenance.repo_root`; the current-directory root is written as `.`,
  matching `--root .`. Other receipt identity paths are unchanged (#18301).
