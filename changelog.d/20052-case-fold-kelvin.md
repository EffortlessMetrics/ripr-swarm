<!-- section: Fixed -->
- TypeScript: a test input such as KELVIN SIGN `K` no longer counts as
  matching an added `K` after `toUpperCase()`. JavaScript leaves that
  character unchanged, so the test can't notice the edit; ripr used to
  compare lowercase forms and read the change as noticed (#20052).
