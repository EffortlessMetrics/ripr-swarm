<!-- section: Fixed -->
- VS Code: when a run is `limited` only because a finding names a static
  limit (every analysis component completed), the status now says the
  changed behavior is beyond what ripr can trace statically and points at
  `ripr: Show Main Analysis Limit`, instead of claiming findings may be
  missing and asking for a retry that re-derives the same result (#17414).
