<!-- section: Fixed -->
- `ripr check` on Python no longer grows quadratically when a test module
  names the ASGI application in many tests' `dependency_overrides` cleanup, or
  when nested-class routes pair many entry methods with many tests; outer-class
  nested routes are recorded before alphabetically earlier classes under the
  nested-class entry cap (#21965).