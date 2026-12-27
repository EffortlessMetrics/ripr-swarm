<!-- section: Fixed -->
- `ripr repair` starts for a Rust file that begins with a byte-order mark. It read the mark as code and refused the file as unparseable, although `ripr check` printed the repair command. The mark is kept, and a repair that adds or drops it is refused (#21155).
