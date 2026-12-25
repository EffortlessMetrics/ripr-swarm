<!-- section: Fixed -->
- After a refresh fails, the editor server says that its answers are older.
  `ripr/listActionableItems` and `ripr.collectContext` carry a `stale` object
  naming the state and the way out, and code lens titles start with
  `stale · ` until a refresh succeeds (#20781).
