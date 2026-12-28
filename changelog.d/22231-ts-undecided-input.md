<!-- section: Fixed -->
- TypeScript preview: when a test's input was anything but one plain number or
  string (`free(n)`, `free(3 + 1)`, `free(3, 4)`),
  or the call was under a cast (`free(3) as number`), the repair packet for a
  changed boundary was complete and asked for the call that test already makes.
  The packet now stays open and names the missing input (#22231).
