<!-- section: Fixed -->
- A workspace member `Cargo.toml` that is a FIFO, a device, or a link to
  one no longer hangs or exhausts memory in `ripr check`: the module graph,
  package identity and member-manifest readers accept regular files only and
  read within a size bound (#17514).
