<!-- section: Fixed -->
- A text value written without quotes in `ripr.toml` (`mode = fast`, `enabled = [rust]`) now gets a next step under the TOML parser's message: write it in double quotes; only `true`, `false` and numbers go without. Before, the only reason shown was the parser's guess at the bare word, such as `invalid boolean, expected `false``. (#20604)
