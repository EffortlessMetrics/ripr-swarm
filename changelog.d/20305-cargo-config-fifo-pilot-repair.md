<!-- section: Fixed -->
- `ripr pilot` and `ripr repair` no longer hang forever when `.cargo/config` or `.cargo/config.toml` is a FIFO. The repository inventory now reads Cargo configuration only from a regular file, within the usual size limit, and treats anything else as it already treats an unreadable file (#20305).
