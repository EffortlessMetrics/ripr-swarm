<!-- section: Fixed -->
- Python now credits an exact return assertion that notices a flag added
  beside an unchanged length check, such as `if len(xs) > 2 or strict:`.
  The flag must change the branch on the asserted call (#22359).
