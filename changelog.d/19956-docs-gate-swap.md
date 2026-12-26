<!-- section: Internal / CI -->
- `routed-rust.yml` docs gate adds the test shards' 8 GB swap before its test builds: five docs-only queue runs on 2026-12-25 lost their runner (exit 143) while the gate compiled the `ripr` library unit tests for the CI-settings contract. The logs show no memory reading, so running out of memory is the likely cause, not a confirmed one (#19956).
