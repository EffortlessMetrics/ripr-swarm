<!-- section: Fixed -->
- Python: renaming a private name is now read as no behavior change when the
  old name appears only inside a longer word of strings written side by side,
  such as `"user_" "older"` for `_old`. ripr used to report findings on such
  renames (#22323).
