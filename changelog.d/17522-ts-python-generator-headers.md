<!-- section: Changed -->
- `ripr check` now skips changed TypeScript, JavaScript and Python files
  whose first five lines carry a generator comment (`@generated`, or
  `generated ... DO NOT EDIT`, as protobuf-ts, ts-proto, Apollo, gRPC and
  protoc write), and names them in a limitation, instead of reporting "no
  test path" findings that ask for tests of generator output. Rust already
  did this (#17522).
