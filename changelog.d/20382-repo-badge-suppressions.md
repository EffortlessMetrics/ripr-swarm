<!-- section: Fixed -->
- The repo `ripr` and `ripr+` badges now apply `exposure_gap` entries from
  `.ripr/suppressions.toml`. An accepted gap moves to `suppressed_exposure_gaps`
  and no longer keeps the badge above zero. `repo-exposure-summary-json` counts
  the same way. An entry that matches nothing or cannot be applied is named in
  `warnings`, and a malformed file is refused, as it already was for the diff
  badge. (#20382)
