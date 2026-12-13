<!-- section: Fixed -->
- Python: a class that a unittest `setUp` builds (`self.parser = Parser()`),
  or that a test builds through a submodule (`from pkg import parser`, then
  `parser.Parser()`), now names the transitive-reach limitation for a private
  method its public methods reach, instead of a silent "no test path" that
  tells you to add a test that already exists (#18160).
