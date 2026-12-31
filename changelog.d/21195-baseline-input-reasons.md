<!-- section: Fixed -->
- `ripr baseline diff` against a gate run that failed now says so in each
  entry's reason, instead of asking for a current build. The gate warns when
  entries of a baseline name no gap; it skipped them silently (#21195).
