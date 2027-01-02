<!-- section: Changed -->
- `ripr check` on a Rust change with many lines that no test checks is faster: where the call chain above a changed function stops is worked out once per function instead of once per finding. No finding changes (#11613).
