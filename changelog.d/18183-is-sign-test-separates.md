<!-- section: Fixed -->
- A boolean integer sign test that goes red on the edit, such as
  `assert!((size(100) - 2).is_negative())`, now reads `exposed` instead of
  `weakly_exposed` when the both-versions fold shows the sign test answers
  differently on the old and new owner values; a sign test that answers
  the same on both versions stays weak (#18183).
