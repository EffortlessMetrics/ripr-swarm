<!-- section: Fixed -->
- `ripr init`: the commented `[languages.rust]` example in the generated `ripr.toml` now parses when uncommented; a prose line inside the block made it a TOML error. The `handwritten_files` examples for Rust and Python are now separate lines with a placeholder path to replace, so the rest of each block validates as it stands (#20832).
