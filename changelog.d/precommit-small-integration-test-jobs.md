<!-- section: Internal / CI -->
- Local `precommit` on a host with 12 to 24 GiB no longer holds a `covered_by`
  build of only small `ripr` integration tests to one job. Its one large
  unit is the `ripr` library, which now generates code in parallel. For a
  nine-target rebuild on a 4-core, 15 GB host: 252 s to 193 s with
  `CARGO_INCREMENTAL=0` (10.1 GB container peak), 52 s to 46 s incremental. Every other child keeps the one-job cap (#14201).
