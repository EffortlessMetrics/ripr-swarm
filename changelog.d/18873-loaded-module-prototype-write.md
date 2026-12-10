<!-- section: Fixed -->
- TypeScript preview: a class method that another module replaces on the
  prototype (`Cart.prototype.first = ...` in a plugin the test file loads) no
  longer counts that file's tests as noticing a change to the method body.
  Those tests call the replacement, so the finding read as noticed while the
  tests passed before and after the edit (#18873).
