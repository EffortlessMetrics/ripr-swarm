<!-- section: Fixed -->
- Python: a changed `raise` message that the test's `match=` pattern still finds now reads `weakly_exposed` when the function also defines a nested `def`, `class` or `lambda`. Before, any nested scope made RIPR give up on the check and keep `exposed` (#23255).
