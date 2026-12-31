<!-- section: Fixed -->
- Python: a change in a module's own `__getattr__(name)` no longer reads "no test path" where tests read a name it serves, as `structlog.__version__`. ripr now names the test file and says it cannot tell. (#23403)
