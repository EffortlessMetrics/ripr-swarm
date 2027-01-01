<!-- section: Fixed -->
- `ripr init` keeps every language that `ripr check` reads without a config
  file. With a Rust crate three folders down beside Python packages it wrote
  `enabled = ["rust"]` and switched Python off, and below a `tsconfig.json` it
  left Rust out (#22083).
