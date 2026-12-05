<!-- section: Fixed -->
- Before attributing a changed Rust constant to a single reader, `ripr check`
  verifies that it scanned every explicitly named Cargo target source and build
  script in the manifests it read. An unscanned target, such as an example with
  `path = "demo.txt"`, leaves the finding `static_unknown` with no suggested
  repair command (#16659, #16716).
