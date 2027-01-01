<!-- section: Internal / CI -->
- Local `precommit` on a host with 15 to 24 GiB no longer holds a `covered_by`
  build of only small `ripr` integration tests to one job. Its one large
  unit is the `ripr` library, which now generates code in parallel. For a
  nine-target rebuild on a 4-core, 15 GB host: 252 s to 193 s with
  `CARGO_INCREMENTAL=0` (10.1 GB container peak), 52 s to 46 s incremental. Measured again on 2026-12-31 for the eight-target build precommit then selected: 561 s to 406 s, with 12.9 GB in use at the peak against 11.2 GB at one job. A host under 15 GiB keeps the one-job build, because the four-job peak (12.0 GiB in use) leaves a 12 GiB host no room. Every other child keeps the one-job cap (#14201).
