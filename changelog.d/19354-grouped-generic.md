<!-- section: Fixed -->
- TypeScript analysis recognizes a checked boundary when parentheses
  surround a generic call such as `const r = (pick<number>(2))` and
  its value arguments wrap across lines (#19354).
