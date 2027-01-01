<!-- section: Changed -->
- `ripr check` on a large Rust repo chooses the `ripr agent stub` commands it prints faster: the test files of the changed function are read on all cores, and several choices inside one function share their scans (#8629).
