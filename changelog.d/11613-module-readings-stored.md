<!-- section: Changed -->
- Repeated `ripr check` runs on large Rust workspaces are faster: what a file says about its modules and `cfg` gates is kept in the cache, so an unchanged file is not parsed again for it. No finding changes (#11613).
