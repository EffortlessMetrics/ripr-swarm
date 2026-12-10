<!-- section: Fixed -->
- Python: an edit that changes only what a function prints, writes to a
  stream or file, or sends to a passed-in collaborator no longer reads
  `exposed` through an exact assertion on the function's return value. The
  return value cannot carry that edit unless the function reads the channel
  back, so the finding reads `weakly_exposed` and asks for an assertion on the
  changed output; a test that reads captured output or pins the mock call
  keeps `exposed` (#17962).
