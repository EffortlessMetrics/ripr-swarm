<!-- section: Fixed -->
- `ripr check` no longer hangs when a workspace member `Cargo.toml` or a
  module source is a FIFO, a device, or a link to one, in the out-of-root
  module graph read, package identity and mount-composition readers: they
  accept regular files only and read within a size bound (#17514).
