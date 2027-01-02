<!-- section: Internal / CI -->
- Admission ignores a pull request description's readiness marker when it
  continues a quoted paragraph or competes with another review state line.
  A direct retraction such as `No longer REVIEW_READY` counts even in a list,
  quote or code fence (#8157).
