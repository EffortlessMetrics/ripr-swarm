<!-- section: Fixed -->
- Rust: a test that writes the expected collection first (`assert_eq!(vec![11], v)`, `assert_eq!(1, v.len())`, `assert_eq!(vec![11], b.0)`) now gets the same credit as `assert_eq!(v, vec![11])` when the expected side is a literal that names no binding. It read as a weak check before ([#18369](https://github.com/EffortlessMetrics/ripr-swarm/issues/18369)).
