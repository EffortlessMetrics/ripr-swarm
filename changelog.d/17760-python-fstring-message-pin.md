<!-- section: Fixed -->
- A Python raise-message edit no longer reads `exposed` when the message is an
  f-string or a literal `%` / `str.format` template and the only message
  pattern either fits both messages (`match="end must be -1"`) or pins another
  raise of the same function. Interpolated values are read as unknown text,
  and an edit is read only when both versions interpolate the same values. A
  multi-line `raise Exc(` whose message line also closes the call reads the
  same way (#17760, #9185, #16972).
