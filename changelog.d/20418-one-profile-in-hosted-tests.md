<!-- section: Internal / CI -->
- Builds that hosted tests start reuse the finished dependencies again. Since
  test programs are linked without symbol names, a plain `cargo build` in the
  hosted Rust jobs recompiled nearly all of them (#20418).
