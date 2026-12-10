<!-- section: Changed -->
- A warm Rust `ripr check` builds one call-name index per run, so the caller
  walk visits only functions that call a frontier name instead of every
  function at each depth. On ripr's own workspace a warm
  `ripr check --base HEAD~15` went from about 80 s to about 74 s wall (CPU
  about 162 s to 145 s) with byte-identical JSON output (#13754).
