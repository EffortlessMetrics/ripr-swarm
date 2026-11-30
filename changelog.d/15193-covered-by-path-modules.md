<!-- section: Internal / CI -->
- `cargo xtask check-covered-by` resolves tests in a file reached by `#[path = "x.rs"] mod name;` under the declaring module path, so a `covered_by` claim keeps resolving after an owner's tests move to an owner-local file such as `agent_tests.rs` (#15193).
