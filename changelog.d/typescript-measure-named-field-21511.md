<!-- section: Fixed -->
- TypeScript: an assertion on a declared `size` or `length` field of a class
  instance (`expect(box.size)`) no longer credits an added call that cannot
  write that field, so such a call reads `weakly_exposed` instead of `exposed`
  (#21511).
