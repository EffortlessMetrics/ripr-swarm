<!-- section: Changed -->
- `ripr check` on a Rust workspace builds the tables behind the "reached through a tested production caller" note once per run instead of once per probe, which reduces classification CPU on a large workspace. Results are unchanged ([#19543](https://github.com/EffortlessMetrics/ripr-swarm/issues/19543)).
