<!-- section: Fixed -->
- `ripr baseline diff` and `baseline update --remove-resolved` resolve a
  baselined gap whose seam a fix PR made strongly gripped. Such seams are off
  by default, so the gate's review scope reported them as dropped by policy
  and kept every absent entry `not_evaluated`; review-comments now discloses
  them as `analysis_scope.strongly_gripped_omitted_seams`, and other policy
  omissions still fail closed (#18050).
