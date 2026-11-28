<!-- section: Internal / CI -->
- The mechanical test-relocation verifier (#15217) now also relocates owners that another file loads through `#[path]` or `include!`, moving each test module beside its owner under an explicit `#[path = "<stem>_tests.rs"]`, and `apply` refuses (and leaves the checkout untouched) when rustfmt output would not pass `verify` (#15193).
