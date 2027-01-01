<!-- section: Fixed -->
- Python: changing an argument that an error class only stores in an attribute
  (`raise NotFound(message, status=404)` to `status=410`) no longer reads
  `exposed` from a test that checks the class or the message alone (#21907).
