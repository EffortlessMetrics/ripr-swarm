<!-- section: Changed -->
- Rust analysis remembers, for the length of one run, whether a file is a custom `[lib] path` root or a declared target entry, instead of reading the nearest manifest again for every indexed file of every owner crate (#11613).
