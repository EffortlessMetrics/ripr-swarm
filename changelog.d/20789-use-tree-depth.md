<!-- section: Fixed -->
- A deeply nested `use` tree (`use a::{a::{a::{...}}};`) in a file `ripr check`
  reads no longer aborts the run with a stack overflow or stalls it; the
  imports it names are read at any depth (#20789).
