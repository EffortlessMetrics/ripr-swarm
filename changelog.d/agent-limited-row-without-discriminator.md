<!-- section: Changed -->
- `ripr check --format agent` now prints a row for every limited finding, not
  only those with a producer discriminator. A limited finding without one
  prints `limit=KIND` (the producer's limit kind, `-` when none) in place of
  `missing=`, plus its `stages=` row and an `owner=` line, so an agent no
  longer learns of it only from the `limits=` count. `missing=` still carries
  only concrete discriminators; rows with one print first (#17795, #17745).
