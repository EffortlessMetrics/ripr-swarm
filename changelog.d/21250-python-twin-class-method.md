<!-- section: Fixed -->
- Python: a private method (`Client._init_transport`) is no longer
  `no_static_path` because an unrelated class in the file (`AsyncClient`) has a
  method of the same name (#21250).
