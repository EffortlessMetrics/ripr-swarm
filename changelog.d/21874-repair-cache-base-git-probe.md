<!-- section: Fixed -->
- `ripr repair` starts fewer Git processes when a change leaves many branch
  functions in one file. It asked Git whether the same cache folder was
  tracked again while choosing each repair start; it now shares one answer
  across the selection, including parallel workers. A test fails if these
  listings grow with the number of functions (#21874).
