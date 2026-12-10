<!-- section: Fixed -->
- Generated workflow annotations: a "no test to suggest" notice for a seam on
  an unchanged line, displaced onto a changed line that already carries the
  same notice, is no longer printed a second time with a "Gap at line N"
  prefix; the notice about the changed line itself is kept, and actionable
  warnings stay one per card (#18043).
