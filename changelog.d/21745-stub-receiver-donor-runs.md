<!-- section: Fixed -->
- `ripr agent stub` no longer builds the receiver from a constructor call the existing test may never run: one after an early `return`, `?` or a macro defined elsewhere, under an `if`, `match` or loop, or in an `#[ignore]`d test or one carrying any attribute beyond `test`, lint levels and `doc` (so a `#[tokio::test]` no longer supplies a receiver) (#21745).
