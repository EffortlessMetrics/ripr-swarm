<!-- section: Changed -->
- A first `ripr check` on a Rust workspace can skip a whole-workspace scan for type mentions when a changed line's tests reach it only weakly for another reason; the scan's answer was discarded in that case. On this repository a cold check went from about 89 s to about 81 s. Results are unchanged ([#19586](https://github.com/EffortlessMetrics/ripr-swarm/issues/19586)).
