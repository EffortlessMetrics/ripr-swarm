<!-- section: Fixed -->
- Python related-test rival-definition indexing shares one module-path table
  per function name instead of cloning every rival path onto each owner,
  cutting memory when many files define the same free function (#20761).