<!-- section: Fixed -->
- Windows: ripr sees an uncommitted edit even when Git warns that it will
  convert the file's line endings. The warning made ripr treat the edit as
  unknown instead of changed when it checked whether the working files still
  match a commit (#19665).
