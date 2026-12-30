<!-- section: Fixed -->
- Python: an edit that only adds, removes or retypes a `typing.cast` no longer produces a finding, because the call returns its value as it is. Before, removing one could read `exposed`. A changed value, a project's own `cast` and a type that may not be there at run time keep their finding (#21934).
