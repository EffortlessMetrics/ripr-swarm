<!-- section: Fixed -->
- `ripr agent stub --at` decodes the stable path text `ripr check` prints, so `--at src/a%5Cb.rs:LINE` stubs the Unix file `src/a\b.rs` even when a file literally named `src/a%5Cb.rs` also exists (#16087).
