<!-- section: Changed -->
- `ripr check` on a Rust workspace reads each file's `#[path]` and `include!` composition on all cores while it selects the files to analyze. It used to parse those files one at a time on the main analysis thread. Results are unchanged ([#19570](https://github.com/EffortlessMetrics/ripr-swarm/issues/19570)).
