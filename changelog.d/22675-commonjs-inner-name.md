<!-- section: Fixed -->
- JavaScript: a function exported with `module.exports = name` keeps its tests
  when a variable inside the file's functions has the same name, as in fastify.
  A test of another function's error no longer counts for an error inside a
  function that the exported function only hands out (#22675).
