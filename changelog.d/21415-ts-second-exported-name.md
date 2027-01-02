<!-- section: Fixed -->
- `ripr check` counts a TypeScript test that calls the changed function by a second exported name (`export const h = f`), so a boundary tested only through that name no longer reads as a gap (#21415).
