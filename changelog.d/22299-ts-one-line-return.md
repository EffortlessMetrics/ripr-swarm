<!-- section: Fixed -->
- TypeScript preview: a function written on one line that returns a comparison
  with a computed operand (`{ return Math.abs(a) <= b; }`) no longer reads
  `exposed` for an input far from the boundary. A test at the boundary is still
  credited, and now also in an arrow function and in the same function over
  several lines (#22299).
