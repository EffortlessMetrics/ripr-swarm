<!-- section: Fixed -->
- TypeScript: a test table written one level down before its registration
  loop (`rows[0][0] = 3`) is no longer read as the literal it was declared
  with, so a test that never runs the changed line through that table no
  longer reads `exposed` (#22733).
