<!-- section: Fixed -->
- Python compound `if`/`or` conditions no longer read `exposed` through
  owner-result credit when the changed comparison atom reads receiver or
  derived state (`self.minor`, `version.patch`, …) and no related test input
  sits on that atom's boundary. Equivalent receiver edits and
  parameter-only sibling edits keep their prior exposure verdicts (#18217).