<!-- section: Fixed -->

- A changed Rust method is no longer `exposed` when the same change also edits the constructor (`Size::new`, `Size::parse`, `FromStr`) that built the tested value and both versions give the same result there. (#22396)
