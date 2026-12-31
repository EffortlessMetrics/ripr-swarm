<!-- section: Fixed -->
- `ripr check` no longer reads a changed helper line as `exposed` through a
  wrapper when the pinned call may not run it, for example a test whose
  argument returns at a guard above the change. Such a finding now reads
  `weakly_exposed` (#23587).
