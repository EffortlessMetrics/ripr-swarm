<!-- section: Fixed -->
- `ripr init` in a repository with no Rust and a layout without the usual Python or JavaScript project files now enables the language whose source is there, instead of writing `enabled = ["rust"]` and leaving `ripr check` to report every change as not analyzed (#20301).
