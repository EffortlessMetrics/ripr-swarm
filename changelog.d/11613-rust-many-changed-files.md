<!-- section: Changed -->
- `ripr check` on a change that touches many files of a large Rust workspace is faster: three steps that ran on one core or repeated the same lookups now do less work or use all cores. No finding changes (#11613).
