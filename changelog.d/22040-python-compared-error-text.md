<!-- section: Fixed -->
- Python: a changed error message no longer reads `exposed` when the only
  comparison of a caught error (`str(error.value) == "text"`, `error.value.args`)
  belongs to another `raise` of the function or of a function it calls
  (#22040). A comparison that the changed `raise` may meet keeps the credit.
