<!-- section: Fixed -->
- `ripr check --suppression-policy`, `ripr annotations --comments` and the file `ripr annotations --check` compares against now refuse a path that is not a regular file, so a FIFO at one of those paths answers with the cause instead of blocking the command forever (#19227).
