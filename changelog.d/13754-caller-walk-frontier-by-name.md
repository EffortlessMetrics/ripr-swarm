<!-- section: Changed -->
- A warm Rust `ripr check`, and with it an editor save refresh, spends less
  time crediting assertions through callers: the caller walk matches each call
  only against same-named functions. On ripr's own workspace a warm
  `ripr check --base HEAD~15` went from about 94 s to about 80 s wall (CPU
  about 225 s to 163 s) with byte-identical JSON output (#13754).
