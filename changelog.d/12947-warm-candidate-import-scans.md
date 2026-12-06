<!-- section: Changed -->
- Rust diff checks reuse one masked import scan for unseen-reach workspace
  tables and retain only trait-relevant foreign names, reducing warm-check
  preparation work with byte-identical output (#12947).
