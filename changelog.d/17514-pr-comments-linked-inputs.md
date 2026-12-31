<!-- section: Security -->
- `ripr pr-comments plan`, `existing`, `requests` and `summary` no longer read
  an input file that a link in the repository takes outside the project. The
  refusal names the file and the flag. A link that stays inside the project, an
  absolute path and a path that starts with `..` are read as before (#17514).
