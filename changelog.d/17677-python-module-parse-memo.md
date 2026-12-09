<!-- section: Fixed -->
- Python analysis no longer reparses the same module for every question it
  asks about a change: each distinct source text is parsed once per worker
  thread and the tree is reused, so a five-function diff over two small files
  runs 52 parses instead of 123, with identical findings (#17677).
