<!-- section: Fixed -->
- A TypeScript `vi.mock(...)` / `jest.mock(...)` in one test file no longer
  puts the `mocked_module` static limit, and its "validate the real
  substitution" advice, on an `exposed` finding that a related test file
  which mocks nothing credits on its own: a module mock only replaces the
  module for the tests of the file that declares it. The finding names the
  deciding unmocked files in a `typescript_mock_scope:` evidence line. A
  mock in the observing test's own file, a runner setup-file mock, a weak
  or unknown finding, and a mocked changed-line callee (RIPR-SPEC-0243
  rule 8) keep the limit (#17532).
