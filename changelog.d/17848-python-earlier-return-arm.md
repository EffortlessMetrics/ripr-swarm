<!-- section: Fixed -->
- Python: a test input that an earlier `if ...: return` catches no longer
  counts as entering a later guarded arm. With `if score >= 90: return "A"`
  before `if score >= 70: return "C"`, an edit to the second return read
  `exposed` from `grade(95)`, which never gets there. It now reads
  `weakly_exposed` and names the missing input
  `not (score >= 90) and score >= 70` (#17848).
