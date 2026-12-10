<!-- section: Fixed -->
- `ripr check` no longer hangs or exhausts memory when a workspace member
  `Cargo.toml` is a FIFO, a device, or a link to one, in the module graph,
  package identity, member-manifest, drop-in macro-root (`Cargo.toml` and
  `.cargo/config`), workspace constant-reader and mount-composition readers:
  they accept regular files only and read within a size bound (#17514).
