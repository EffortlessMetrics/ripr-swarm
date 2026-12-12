<!-- section: Fixed -->
- A Rust test whose file renames an import to a workspace function's name
  (`use chan::alt::make_rx as sender;`), globs a crate outside the workspace
  that may supply that name (`use std::sync::mpsc::*;`), or aliases the
  owner's type name (`type Sender<T> = Receiver<T>;`) no longer has its
  receiver typed from the workspace declaration with the same spelling. The
  method it calls belongs to another type, so the change is not reported as
  `exposed` by that test (#17874).
