<!-- section: Fixed -->
- VS Code activates RIPR when a workspace root contains `deno.json` or
  `deno.jsonc`, so Deno projects can start the server before opening a
  source file (#15649). `ripr first-pr` names both files when it asks for
  a TypeScript project marker.
