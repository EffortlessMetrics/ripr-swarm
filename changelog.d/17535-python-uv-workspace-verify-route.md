<!-- section: Fixed -->
- Python: in a uv workspace, the verify command for a member package with no venv of its own now runs from the workspace root with the root `.venv` interpreter, where `uv sync` installs the members, instead of running PATH `python` from the member directory, which could not import them. The printed `cd` path no longer contains a `/./` segment (#17535).
