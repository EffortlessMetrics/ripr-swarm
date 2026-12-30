<!-- section: Fixed -->
- `ripr agent stub` no longer writes a boundary value such as `amount = 100`
  for a parameter that the function rebinds, reassigns or declares `mut`
  before the comparison, or for a constant declared inside the function
  body; that input stays a labelled fill-in (#20286).
