<!-- section: Fixed -->
- `ripr check` credits an exact assertion on `result.current` when the test
  imports `renderHook` from a project helper module that passes Testing
  Library on unchanged (`export * from '@testing-library/react'` in
  `test-utils`), as it does for a direct import. A helper that declares,
  wraps, mocks or renames `renderHook` keeps the earlier reading (#23712).
