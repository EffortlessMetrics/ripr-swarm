<!-- section: Changed -->
- `ripr check` on a Rust workspace now runs the workspace call-identity scan on all cores before it classifies the changed lines. It used to run on one worker thread while the others waited for it. Results are unchanged ([#19525](https://github.com/EffortlessMetrics/ripr-swarm/issues/19525)).
