<!-- section: Internal / CI -->
- `cargo xtask check-covered-by` resolves tests in a file reached by `#[path = "x.rs"] mod name;` under the declaring module path, so a `covered_by` claim keeps resolving after an owner's tests move to an owner-local file such as `agent_tests.rs` (#15193).
- The cache payload tamper/recovery corpus resolves an `owner.rs::tests::name` anchor in the owner-local `owner/tests.rs` as well, so its test anchors keep their owner path after the owner's tests move out of line (#15193).
