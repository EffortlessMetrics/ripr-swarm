<!-- section: Fixed -->
- A TypeScript `vi.mock(...)` / `jest.mock(...)` in one test file no longer
  puts the `mocked_module` static limit, and its mock advice, on an `exposed`
  finding that a related test file which mocks nothing credits on its own: a
  module mock only replaces the module for the tests of the file that declares
  it. The finding names the deciding unmocked files in a
  `typescript_mock_scope:` evidence line. A mock in the observing test's own
  file, a runner setup-file mock, a weak or unknown finding, and a mock of a
  function the changed line itself calls keep the limit (#17532).
