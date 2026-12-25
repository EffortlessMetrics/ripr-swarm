<!-- section: Internal / CI -->
- Local `precommit` on a host with 12 to 24 GiB no longer holds a `covered_by`
  build of only small `ripr` integration tests to one job. Its one large
  unit is the `ripr` library, which now generates code in parallel: 252 s to
  193 s for a nine-target rebuild on a 4-core, 15 GB host, with a 10.1 GB
  container peak. Every other child keeps the one-job cap (#14201).
