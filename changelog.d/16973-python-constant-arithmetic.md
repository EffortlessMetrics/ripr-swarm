<!-- section: Fixed -->
- Python: a changed numeric literal inside arithmetic over the owner's
  parameters (`round(days / 30.5)` to `round(days / 30.4)`) no longer reads
  `exposed` when every related test input gives the same result under both
  versions; it reads `weakly_exposed` and names an input that tells them
  apart, such as `137` (#16973).
