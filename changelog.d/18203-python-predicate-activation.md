<!-- section: Fixed -->
- Python: two comparison edits now read `weakly_exposed` when every known
  strong call takes the same branch before and after: an `==` or `!=`
  condition added after `and` to an existing `==`, and `==` changed to `<=` or
  `>=` on a parameter assigned in an earlier `if` that every such call skips.
  This applies to undecorated module-level functions that do not call
  themselves; other comparison edits keep their own rules (#18203).
