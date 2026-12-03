<!-- section: Internal / CI -->
- `cargo xtask check-capability-producers` no longer counts a directory under `analysis/language/` that holds only `tests.rs` as a language adapter. That directory is a module's out-of-line tests, so `router.rs` and `read_limit_disclosure.rs` can move their tests out of the published source (#16657, #15193).
