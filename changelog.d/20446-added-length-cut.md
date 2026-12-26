<!-- section: Fixed -->
- TypeScript: an added `.slice(0, 100)`, `.substring(0, 100)` or
  `.substr(0, 100)` on a returned string no longer reads `exposed` when every
  tested string is shorter than the cut, also inside an `if` arm that other
  tested calls skip. The finding asks for an input longer than the cut
  (#20446).
