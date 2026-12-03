<!-- section: Fixed -->
- Grip: an `#[ignore]`d test (including `#[ignore = ".."]` and `cfg_attr(.., ignore)`) no longer counts as selecting a `match` arm. A default `cargo test` never runs it, so a return value in an arm only that test enters reads activation unknown instead of `strongly_gripped` (#16942).
