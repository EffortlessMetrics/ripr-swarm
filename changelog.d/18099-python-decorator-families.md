<!-- section: Fixed -->
- Python: a module-level function registered with a Django template library
  (`@register.filter`, `simple_tag`, `simple_block_tag`, `inclusion_tag`,
  `tag`) is no longer capped at `static_unknown` by `decorator_indirection`,
  because those registrations return the function unchanged. A pydantic
  validator now counts as reached by a test that builds its model and keeps
  `static_unknown` with a next step to build the model; a view behind a
  login or permission decorator keeps `static_unknown` with a next step to
  test it through a request as an allowed and a rejected caller. Neither is
  told to call the undecorated function any more (#18099).
