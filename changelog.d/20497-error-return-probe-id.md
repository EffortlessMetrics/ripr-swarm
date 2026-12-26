<!-- section: Fixed -->
- `ripr repair <finding-id>` and `ripr agent repair --seam-id <finding-id>`
  resolve the `error_path` finding ID `ripr check` prints for a
  `return Err(..)` statement. The ID is made from the whole statement while
  the gap it names holds only the returned error, so every such ID was refused
  as "stale or maps to no current gap" a moment after check printed it. An ID
  for a trailing `Err(..)` already resolved and is unchanged (#20497).
  A finding ID whose only match is an identical line the diff did not touch is
  refused, so repair never starts on unchanged code for it.
