<!-- section: Changed -->
- A warm `ripr check` on a Rust workspace reuses each unchanged file's macro-binding-site scan from the cache instead of parsing the file again, and rescans any file whose recorded module or drop-in crate answers changed. On bevy this cut about a quarter of the warm run's CPU time, with identical output (#11613).
