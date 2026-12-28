<!-- section: Fixed -->
- `ripr check` keeps Python findings when a data line in a multiline
  string gains or loses only a trailing comma, even if the line looks
  like a comment or bracket. It skips harmless separators in f-string
  fields and after closing quotes (#21928).
