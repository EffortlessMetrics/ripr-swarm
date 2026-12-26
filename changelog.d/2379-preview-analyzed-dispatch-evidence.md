<!-- section: Fixed -->
- Preview-language `analyzed` is positive dispatch evidence: the sealed
  completeness view must carry the language with a `complete`,
  `complete_zero` or `partial` outcome. A never-dispatched adapter leaves no
  run row either, so the absence of a failure alone no longer reads as
  analyzed. A limited preview run still counts as analyzed (its finding is
  advisory) and reports its limitations honestly (#2379).
