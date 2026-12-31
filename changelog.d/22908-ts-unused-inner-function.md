<!-- section: Fixed -->
- A TypeScript or JavaScript change inside an inner function that nothing uses,
  or that only other unused functions use, no longer reads as well tested: no
  call of the outer function runs it. (#22908)
