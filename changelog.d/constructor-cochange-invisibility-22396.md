<!-- section: Fixed -->

- A changed Rust method is no longer `exposed` when the same change also edits the constructor (`Size::new`, `Size::parse`, `FromStr`) that built the tested value and both versions give the same result there. (#22396)
- A Rust test that keeps the tested value in a plain `let` (`let acc = Acc { base: 0 };`) reads like one that writes it into the call: an input at which the old and the new line give the same result earns no credit there either. (#22396)
