<!-- section: Fixed -->
- Python: a changed `return "..."` or `raise Error("...")` text now reads
  `exposed` when a test compares that exact text with `==`, even when the test
  reaches the line through several other functions. The text must stand
  nowhere else in the project (#21345).
