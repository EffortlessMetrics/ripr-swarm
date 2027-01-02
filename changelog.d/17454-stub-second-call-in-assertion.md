<!-- section: Changed -->
- `ripr agent stub` now reads the second call of the changed function inside one assertion when the first one's values cannot be used: for `assert_ne!(tax(-1, 5), tax(77, 5))` with a guard on negative amounts, the stub gets `amount = 77` where it used to leave a `todo!()` (#17454).
