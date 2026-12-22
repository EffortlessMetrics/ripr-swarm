<!-- section: Fixed -->
- A comparison inside a closure of an iterator-adaptor tail no longer reads
  `exposed` from an exact return pin when no pinned element sits on the
  boundary; the tail finding now pairs with the boundary like its predicate
  twin (#17961).
