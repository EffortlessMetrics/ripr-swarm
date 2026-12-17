<!-- section: Fixed -->
- `ripr pr-summary --baseline` no longer reads a baseline without a numeric
  `gaps.total_actionable` as zero. That reading used to report every current
  gap as new. The delta fields are now null, and `gap_delta_note` names the
  missing baseline count (#19723).
