<!-- section: Fixed -->
- Python: `ripr init` at the root of a monorepo that holds both nested Rust crates and nested Python packages now enables both languages. It used to write `enabled = ["rust"]`, and `ripr doctor` then asked you to edit the new file (#21031).
